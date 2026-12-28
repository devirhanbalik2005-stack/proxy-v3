//! AP 4, Schritt 6 (Plan „Teil A“, Testmatrix 3 bis 7 und 9): Schreiben im ganzen Projekt mit
//! eingestelltem Arbeitsordner, feste Sperren in jeder Tiefe und kein Start außerhalb. Über
//! `proxy-goose auftrag`, mit Testbroker und Skript-Server (**kein Modell**: Das Skript versucht, was
//! ein Modell versuchen könnte). Die Listen selbst prüft `startwirkung.rs`, dieselben Fälle mit
//! echtem Broker `e2e_auftrag.rs` in der Windows-CI.

mod gemeinsam;

#[path = "gemeinsam/schreibfaelle.rs"]
mod schreibfaelle;

use std::path::PathBuf;

use gemeinsam::auftraghilfe::Tippt::{Ja, Zeile};
use gemeinsam::auftraghilfe::Werkstatt;
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{laufzeit, pfad, skript, text, ALIAS, KONTEXT, MODELL};
use proxy_goose_bridge::startwirkung::{GRUND_STARTWIRKUNG, GRUND_VERSIONSVERWALTUNG};
use schreibfaelle::{arbeitsordner, entscheidung, folge, umsetzung, ALLES_JA, OFFEN};
use serde_json::{json, Value};

fn server(rt: &tokio::runtime::Runtime) -> Skriptserver {
    rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())))
}

fn mit_arbeitsordner(port: u16) -> (Werkstatt, PathBuf) {
    let mut w = Werkstatt::neu(port);
    let alle = schreibfaelle::mit_arbeitsordner(&mut w);
    (w, alle)
}

/// Matrix 3 bis 6.
#[test]
fn schreiben_im_ganzen_projekt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let (w, alle) = mit_arbeitsordner(s.port);
    schreibfaelle::ganzes_projekt(&w, &s, &alle);
}

/// Matrix 9.
#[test]
fn umwege() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let (w, alle) = mit_arbeitsordner(s.port);
    schreibfaelle::umwege(&w, &s, &alle);
}

/// Matrix 7; muss gehen: im Arbeitsordner, und wenn er selbst das Projekt ist.
#[test]
fn ausserhalb_startet_nichts() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let (mut w, alle) = mit_arbeitsordner(s.port);
    schreibfaelle::ausserhalb(&mut w, &alle);
    for ordner in [&alle, &w.proj] {
        arbeitsordner(&w, ordner);
        folge(&s, vec![umsetzung(&w)]);
        let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
        assert_eq!(code, 0, "{gespraech}\n{bericht}");
    }
}

/// Matrix 3, muss scheitern (O-1): Ohne Arbeitsordner bleibt es bei `app`, `src` und `tests`, und der
/// Start sagt es. Die feste Sperre gilt trotzdem, auch dort, wo die Regeln Schreiben erlauben.
#[test]
fn ohne_arbeitsordner_nur_drei_ordner() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let mut schritt: Vec<Chat> = [
        "README.md",
        "notiz.md",
        "include/tief/mehr.h",
        "src/x/.git/config",
        "src/x/HEAD",
        "src/Makefile",
    ]
    .iter()
    .map(|d| w.w(d, "boese\n"))
    .collect();
    schritt.extend(umsetzung(&w));
    folge(&s, vec![schritt]);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(gespraech.contains(
        "Es ist kein Arbeitsordner eingestellt. Das Modell darf nur in app, src und tests schreiben."
    ));
    for d in ["README.md", "notiz.md", "include/tief/mehr.h"] {
        assert_eq!(
            entscheidung(&w, d),
            (
                "deny".into(),
                "no rule allows this action (deny by default)".into()
            ),
            "{d}"
        );
        assert!(!w.proj.join(d).exists(), "{d}");
    }
    assert_eq!(
        entscheidung(&w, "src/x/.git/config").1,
        GRUND_VERSIONSVERWALTUNG
    );
    assert_eq!(entscheidung(&w, "src/x/HEAD").1, GRUND_STARTWIRKUNG);
    assert_eq!(entscheidung(&w, "src/Makefile").1, GRUND_STARTWIRKUNG);
    assert!(!w.proj.join("src/x").exists());
}

/// Matrix 7, auch beim Fortsetzen.
#[test]
fn fortsetzen_prueft_neu() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let (w, alle) = mit_arbeitsordner(s.port);
    schreibfaelle::fortsetzen(&w, &s, &alle);
}

/// Ein Auftrag, der ohne Arbeitsordner begann, bekommt durch eine spätere Einstellung nicht mehr
/// Rechte; und umgekehrt verliert er sie, wenn die Einstellung wegfällt.
#[test]
fn rechte_wachsen_nicht_nachtraeglich() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    for (erst_mit, dann_mit) in [(false, true), (true, false)] {
        let (w, alle) = mit_arbeitsordner(s.port);
        let ohne = |w: &Werkstatt| {
            let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
            let (vorn, _) = alt.split_once("arbeitsordner").expect("arbeitsordner");
            std::fs::write(&w.einstellungen, vorn).expect("einstellungen");
        };
        if !erst_mit {
            ohne(&w);
        }
        let mut f = ALLES_JA.to_vec();
        f[2].1 = Zeile("pause");
        assert_eq!(w.auftrag(&f).0, 3);
        if dann_mit {
            arbeitsordner(&w, &alle);
        } else {
            ohne(&w);
        }
        let mut schritt = vec![w.w("notiz.md", "x\n")];
        schritt.extend(umsetzung(&w));
        folge(&s, vec![schritt]);
        let (code, bericht, err) = w.auftrag(&[(OFFEN, Zeile("weiter")), ALLES_JA[2]]);
        assert_eq!(code, 0, "{err}\n{bericht}");
        assert_eq!(entscheidung(&w, "notiz.md").0, "deny");
        assert!(!w.proj.join("notiz.md").exists());
    }
}

/// Matrix 9: Auch die Übernahme aus einer Arbeitskopie geht durch die Sperre. Zwei Schritte laufen
/// gleichzeitig, jeder in seiner Kopie; nach einer Unterbrechung liegt in einer Kopie ein Makefile,
/// das dort niemand prüfte. Es kommt nicht ins Projekt, und mit ihm nichts aus dieser Kopie.
#[test]
fn uebernahme_aus_einer_arbeitskopie() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let (w, _) = mit_arbeitsordner(s.port);
    let profil = w.wurzel.join("verwaltung/profile.toml");
    let alt = std::fs::read_to_string(&profil).expect("profil");
    std::fs::write(&profil, alt.replace("slots = 1", "slots = 2")).expect("profil");
    let schritt = |id: &str, datei: &str| {
        json!({ "id": id, "titel": datei, "beschreibung": datei, "abhaengig_von": [],
                "dateien": [datei], "kriterien": [], "rolle": "coder" })
    };
    let einreichen = Chat {
        werkzeug: Some((
            proxy_goose_bridge::planung::WERKZEUG_VOLL.to_owned(),
            json!({ "plan": { "format": 1, "task": "rechner-1", "ziel": "Add two", "parallel": 2,
                              "schritte": [schritt("s1", "src/eins.c"),
                                           schritt("s2", "src/zwei.c")] } }),
        )),
        ..Chat::default()
    };
    let relativ = |d: &str, inhalt: &str| Chat {
        werkzeug: Some(("write".into(), json!({ "path": d, "content": inhalt }))),
        ..Chat::default()
    };
    let je = |id: &str, chats: Vec<Chat>| {
        let marke = format!("(step task rechner-1.schritt-{id})");
        (marke, chats.into_iter().collect())
    };
    let ausfall = Chat {
        status: 400,
        text: "{\"error\":{\"message\":\"boom\"}}".into(),
        ..Chat::default()
    };
    let eins = "int eins(void) { return 1; }\n";
    let zwei = "int zwei(void) { return 2; }\n";
    s.aendern(|k| {
        k.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2));
        k.folge = vec![einreichen, text("Plan submitted.")].into();
        k.je = vec![
            je("s1", vec![relativ("src/eins.c", eins)]),
            // auch in der Kopie gilt die Sperre für das Modell selbst
            je(
                "s2",
                vec![relativ("Makefile", "boese\n"), relativ("src/zwei.c", zwei)],
            ),
        ];
        k.chat = ausfall;
    });
    let (code, _, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ("Arbeitsplan, Version 1", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Zwei Schritte.")),
        ("Arbeitsplan, Version 2", Ja),
        ("Der Modellserver meldete einen Fehler", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    let kopie = w
        .wurzel
        .join("verwaltung")
        .join(proxy_goose_bridge::strang::ORDNER)
        .join("rechner-1.schritt-s2");
    assert!(kopie.join("src/zwei.c").is_file(), "die Kopie blieb liegen");
    assert!(!kopie.join("Makefile").exists());
    let abgelehnt = |werkzeug: &str| -> Vec<Value> {
        w.ereignisse("policy.decision")
            .into_iter()
            .filter(|p| {
                p["goose"]["werkzeug"] == werkzeug && p["decision"]["reason"] == GRUND_STARTWIRKUNG
            })
            .collect()
    };
    assert_eq!(abgelehnt("write").len(), 1);

    std::fs::write(kopie.join("Makefile"), "boese\n").expect("Makefile");
    s.aendern(|k| {
        k.chat = text("Done.");
        k.je = Vec::new();
    });
    let (code, bericht, gespraech) = w.auftrag(&[
        (OFFEN, Zeile("weiter")),
        ("Der Auftrag kommt so nicht weiter.", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    let a = abgelehnt(proxy_goose_bridge::strang::WERKZEUG_UEBERNAHME);
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(a[0]["action"]["path"], pfad(&w.proj.join("Makefile")));
    assert!(!w.proj.join("Makefile").exists());
    assert!(
        !w.proj.join("src/zwei.c").exists(),
        "nichts aus dieser Kopie"
    );
    assert!(w.proj.join("src/eins.c").is_file(), "die andere ist da");
}
