//! AP 4.H, H-V9 (Plan `ap4/AP4_4H_PLAN.md`, W-1, R-H7, D-H3, D-H11): stabiler Prompt-Anfang.
//! Innerhalb eines Zuges sind Systemprompt, Werkzeugliste und alle übrigen Felder einer Anfrage an
//! das Modell (außer den Nachrichten) in jeder Anfrage gleich, der Verlauf wächst nur am Ende
//! (außer bei einer Verdichtung), und jede neue Schicht der Context Engine steht am Ende. Züge mit
//! Skript-Server (**kein Modell**); die Trefferquote eines Prefix-Cache misst das nicht (Messung
//! separat).
//!
//! „Anfang“ heißt hier: alle Felder der Anfrage außer `messages`, dazu die Systemnachrichten am
//! Anfang, als JSON-Text mit sortierten Schlüsseln (Listen wie gesendet). Gleicher Text heißt
//! gleiche Bytes in dieser Form; die Anfrage zur Verdichtung hat ihre eigene Vorlage von Goose und
//! zählt nicht mit.
//!
//! KF-9.1 drei Anfragen eines Zuges mit Verdichtung und Schicht: gleicher Anfang, Schichten am
//! Ende. KF-9.2 Gegenprobe: ein veränderter Systemprompt (und eine andere Reihenfolge der
//! Werkzeuge, eine Schicht mitten im Verlauf) wird erkannt. KF-9.3 Kontrollfall `AGENTS.md` im
//! Unterordner: Goose hängt die Hinweise an den Systemprompt an (`### Subdirectory Hints`); die
//! Abweichung wird erkannt und als bekannt markiert, an Goose ändert sich nichts (D-H11).
//! Kontrollfall Stundenwechsel: Goose `9cb35ed` rendert kein Datum in den Systemprompt (die Zeit
//! steht im Zugkontext im Gespräch); der Test hält das fest. Über die Grenze zweier Züge wächst der
//! Verlauf ebenfalls nur am Ende.

mod gemeinsam;

use gemeinsam::originalhilfe::{stellen, textzeilen};
use gemeinsam::schichthilfe::{am_ende, aufbau, zug};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{schichten, schreibaufruf, text, texte, UEBER, ZUSAMMENFASSUNG};
use serde_json::Value;

/// Anfang der Anfrage, mit der Goose verdichtet (eigene Vorlage).
const VERDICHTUNG: &str = "This conversation is being compacted";
/// Kopf der Hinweise aus einem Unterordner (Goose `hints/load_hints.rs`).
const UNTERORDNER: &str = "### Subdirectory Hints (";
/// Bekannte Ursache: Hinweisdateien eines Unterordners (D-H11, außerhalb von 4.H).
const BEKANNT_UNTERORDNER: &str = "unterordner_hinweise";

fn ist_verdichtung(anfrage: &Value) -> bool {
    anfrage["messages"].to_string().contains(VERDICHTUNG)
}

fn nachrichten(anfrage: &Value) -> &[Value] {
    anfrage["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Systemnachrichten am Anfang.
fn system(anfrage: &Value) -> Vec<Value> {
    nachrichten(anfrage)
        .iter()
        .take_while(|m| m["role"] == "system")
        .cloned()
        .collect()
}

/// Der Verlauf: alle Nachrichten nach den Systemnachrichten.
fn verlauf(anfrage: &Value) -> Vec<Value> {
    nachrichten(anfrage)
        .iter()
        .skip_while(|m| m["role"] == "system")
        .cloned()
        .collect()
}

/// Der Anfang einer Anfrage (siehe Moduldoku).
fn anfang(anfrage: &Value) -> String {
    let mut v = anfrage.clone();
    let o = v.as_object_mut().expect("anfrage");
    o.remove("messages");
    o.insert("system".to_owned(), Value::Array(system(anfrage)));
    serde_json::to_string(&v).expect("json")
}

fn systemtext(anfrage: &Value) -> String {
    system(anfrage)
        .iter()
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Abweichung {
    /// Der Anfang der Anfrage `nr` ist anders als in der Agent-Anfrage davor; `bekannt` nennt eine
    /// bekannte Ursache.
    Anfang {
        nr: usize,
        bekannt: Option<&'static str>,
    },
    /// Der Verlauf der Anfrage `nr` setzt den der Agent-Anfrage davor nicht nur fort (ohne
    /// Verdichtung dazwischen).
    Verlauf { nr: usize },
    /// In der Anfrage `nr` steht eine neue Schicht nicht am Ende.
    Schicht { nr: usize },
}

/// Bekannte Ursache einer Änderung des Anfangs von `vorher` zu `jetzt`: Hinweise aus einem
/// Unterordner kamen zum Systemprompt hinzu, alles andere ist gleich.
fn bekannte_ursache(vorher: &Value, jetzt: &Value) -> Option<&'static str> {
    let (alt, neu) = (systemtext(vorher), systemtext(jetzt));
    let neu_hinweise = neu.matches(UNTERORDNER).count() > alt.matches(UNTERORDNER).count();
    let ohne_system = |a: &Value| {
        let mut v = a.clone();
        let o = v.as_object_mut().expect("anfrage");
        o.remove("messages");
        serde_json::to_string(&v).expect("json")
    };
    (neu_hinweise && ohne_system(vorher) == ohne_system(jetzt)).then_some(BEKANNT_UNTERORDNER)
}

/// Prüft die Anfragen eines Zuges in ihrer Reihenfolge (Nummern ab 0, wie in `anfragen`).
fn pruefen(anfragen: &[Value]) -> Vec<Abweichung> {
    let mut aus = Vec::new();
    let mut vorher: Option<&Value> = None;
    let mut verdichtet = false;
    for (nr, a) in anfragen.iter().enumerate() {
        if ist_verdichtung(a) {
            verdichtet = true;
            continue;
        }
        let neu_ab = match vorher {
            Some(v) => {
                if anfang(v) != anfang(a) {
                    aus.push(Abweichung::Anfang {
                        nr,
                        bekannt: bekannte_ursache(v, a),
                    });
                }
                let (alt, jetzt) = (verlauf(v), verlauf(a));
                if verdichtet {
                    0
                } else if jetzt.len() >= alt.len() && jetzt[..alt.len()] == alt[..] {
                    alt.len()
                } else {
                    aus.push(Abweichung::Verlauf { nr });
                    0
                }
            }
            None => 0,
        };
        // Schichten in den neuen Nachrichten müssen am Ende stehen.
        let neu: Value = serde_json::json!({ "messages": verlauf(a)[neu_ab..].to_vec() });
        for s in schichten(&neu) {
            if !am_ende(a, &s) {
                aus.push(Abweichung::Schicht { nr });
            }
        }
        vorher = Some(a);
        verdichtet = false;
    }
    aus
}

/// Zwei Züge: der erste schreibt `src/c.c`; der zweite beginnt mit einer Schicht (Zugbeginn),
/// schreibt `src/d.c` mit vielen Eingabe-Tokens (Goose verdichtet, danach die Schicht der
/// Verdichtung), dann `src/e.c` und endet. Gibt die Anfragen beider Züge zurück.
fn zuege_mit_verdichtung(
    a: &Zugaufbau,
    server: &gemeinsam::skriptserver::Skriptserver,
) -> (Vec<Value>, Vec<Value>) {
    let src = a.proj.join("src");
    let (_, erste) = zug(
        a,
        server,
        vec![
            schreibaufruf(&src.join("c.c"), "int c(void){return 3;}\n", 42),
            text("Written."),
        ],
        None,
        false,
    );
    let (_, zweite) = zug(
        a,
        server,
        vec![
            schreibaufruf(&src.join("d.c"), "int d(void){return 4;}\n", UEBER),
            text(ZUSAMMENFASSUNG),
            schreibaufruf(&src.join("e.c"), "int e(void){return 5;}\n", 42),
            text("Done."),
        ],
        None,
        false,
    );
    (erste, zweite)
}

/// KF-9.1: Im zweiten Zug drei Anfragen an das Modell (Zugbeginn mit Schicht, nach der Verdichtung
/// mit Schicht, danach) und eine Anfrage zur Verdichtung: gleicher Anfang in allen drei, der
/// Verlauf wächst nur am Ende, beide Schichten stehen am Ende ihrer Anfrage. Auch der erste Zug hat
/// denselben Anfang, und im Systemprompt steht kein Datum (Kontrollfall Stundenwechsel).
#[test]
fn kf_9_1_gleicher_anfang_im_zug_mit_verdichtung_und_schicht() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let (erste, zweite) = zuege_mit_verdichtung(&a, &server);
    assert_eq!(pruefen(&erste), []);
    assert_eq!(pruefen(&zweite), []);
    // Auch über die Grenze der Züge wächst der Verlauf nur am Ende (D-H3: kein Ausblenden
    // früherer Schichten).
    assert_eq!(pruefen(&[erste.clone(), zweite.clone()].concat()), []);

    let agent: Vec<&Value> = zweite.iter().filter(|x| !ist_verdichtung(x)).collect();
    assert_eq!(agent.len(), 3, "{zweite:#?}");
    assert_eq!(zweite.iter().filter(|x| ist_verdichtung(x)).count(), 1);
    // Schicht zu Zugbeginn in der ersten, Schicht der Verdichtung in der zweiten Anfrage
    let s0 = schichten(agent[0]);
    assert_eq!(s0.len(), 1, "{s0:?}");
    assert!(am_ende(agent[0], &s0[0]));
    let s1 = schichten(agent[1]);
    assert!(!s1.is_empty());
    assert!(am_ende(agent[1], s1.last().expect("schicht")));
    assert!(s1.last().expect("schicht").contains("--- layer dateien "));
    // AP 4.K-e: der Auftrag beider Züge steht wörtlich als eigene Nachricht davor
    let wortlaut =
        |x: &Value| stellen(&textzeilen(x), |z| z == "Build the library and finish.").len();
    assert_eq!(wortlaut(agent[1]), 2);
    assert_eq!(wortlaut(agent[2]), 2);
    // Der Anfang ist byte-gleich, der Systemprompt nicht leer, Werkzeuge sind dabei.
    let erster = anfang(agent[0]);
    for x in &agent {
        assert_eq!(anfang(x), erster);
    }
    assert!(!systemtext(agent[0]).is_empty());
    assert!(agent[0]["tools"].as_array().is_some_and(|t| !t.is_empty()));
    // Der Verlauf der dritten setzt den der zweiten fort.
    let (v1, v2) = (verlauf(agent[1]), verlauf(agent[2]));
    assert!(v2.len() > v1.len() && v2[..v1.len()] == v1[..]);
    // Über Züge gleich (kein Zug-eigener Inhalt im Anfang)
    assert_eq!(anfang(&erste[0]), erster);
    // Kontrollfall Stundenwechsel: das Datum steht im Zugkontext, nicht im Systemprompt.
    let zeit = texte(agent[0])
        .concat()
        .split("<current-time>")
        .nth(1)
        .and_then(|r| r.get(..10))
        .expect("current-time im Zugkontext")
        .to_owned();
    assert!(
        !systemtext(agent[0]).contains(&zeit),
        "Datum {zeit} im Systemprompt"
    );
}

/// KF-9.2: Gegenproben auf den Anfragen aus KF-9.1. Ein Zeichen mehr im Systemprompt, eine andere
/// Reihenfolge der Werkzeuge und eine Schicht mitten im Verlauf werden erkannt (keine als
/// bekannt).
#[test]
fn kf_9_2_gegenproben_werden_erkannt() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let (_, zweite) = zuege_mit_verdichtung(&a, &server);
    assert_eq!(pruefen(&zweite), []);
    let letzte = zweite.len() - 1;
    assert!(!ist_verdichtung(&zweite[letzte]));

    let mut x = zweite.clone();
    let t = x[letzte]["messages"][0]["content"]
        .as_str()
        .expect("system")
        .to_owned();
    x[letzte]["messages"][0]["content"] = Value::String(format!("{t} "));
    assert_eq!(
        pruefen(&x),
        [Abweichung::Anfang {
            nr: letzte,
            bekannt: None
        }]
    );

    let mut x = zweite.clone();
    let werkzeuge = x[letzte]["tools"].as_array_mut().expect("tools");
    assert!(werkzeuge.len() > 1);
    werkzeuge.swap(0, 1);
    assert_eq!(
        pruefen(&x),
        [Abweichung::Anfang {
            nr: letzte,
            bekannt: None
        }]
    );

    // Die Schicht der Verdichtung an den Anfang des Verlaufs der letzten Anfrage verschoben
    let mut x = zweite.clone();
    let m = x[letzte]["messages"].as_array_mut().expect("messages");
    let i = m
        .iter()
        .position(|n| {
            n["role"] == "user"
                && n["content"]
                    .as_str()
                    .is_some_and(|t| t.contains(proxy_context::BEGINN))
        })
        .expect("schicht");
    let erste_gespraech = m
        .iter()
        .position(|n| n["role"] != "system")
        .expect("verlauf");
    let n = m.remove(i);
    m.insert(erste_gespraech, n);
    let gefunden = pruefen(&x);
    assert!(
        gefunden.contains(&Abweichung::Verlauf { nr: letzte }),
        "{gefunden:?}"
    );
}

/// KF-9.3: Kontrollfall `AGENTS.md` im Unterordner `src/`. Nach dem Schreibaufruf in `src/` hängt
/// Goose die Hinweise an den Systemprompt an; der Anfang ändert sich genau einmal, die Abweichung
/// wird erkannt und als bekannt markiert (D-H11: Hinweisdateien außerhalb von 4.H, keine Änderung
/// an Goose). Danach bleibt der neue Anfang gleich.
#[test]
fn kf_9_3_agents_md_im_unterordner_bekannt() {
    let _n = nacheinander();
    let (_rt, server, a) = aufbau();
    let hinweis = "Use four spaces in this folder.";
    std::fs::write(a.proj.join("src").join("AGENTS.md"), hinweis).expect("AGENTS.md");
    let src = a.proj.join("src");
    let (_, anfragen) = zug(
        &a,
        &server,
        vec![
            schreibaufruf(&src.join("c.c"), "int c(void){return 3;}\n", 42),
            schreibaufruf(&src.join("d.c"), "int d(void){return 4;}\n", 42),
            text("Done."),
        ],
        None,
        false,
    );
    assert_eq!(anfragen.len(), 3);
    assert_eq!(
        pruefen(&anfragen),
        [Abweichung::Anfang {
            nr: 1,
            bekannt: Some(BEKANNT_UNTERORDNER)
        }]
    );
    assert!(!systemtext(&anfragen[0]).contains(hinweis));
    let s = systemtext(&anfragen[1]);
    assert!(s.contains(UNTERORDNER) && s.contains(hinweis), "{s}");
    assert_eq!(anfang(&anfragen[1]), anfang(&anfragen[2]));
}
