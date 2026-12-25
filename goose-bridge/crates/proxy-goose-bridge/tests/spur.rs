//! AP 4.L, L-1: Spur der Diagnose (`--spur`, `--spur-inhalte`) an `schritt`, `zug` und `planen`.
//!
//! - AK-1: eine Trace-ID über alle Module, auch bei parallelen Strängen und nach einem Neustart.
//! - AK-3: mit und ohne Spur dieselben Anfragen an den Modellserver.
//! - AK-4: keine Texte in der technischen Datei, der Schlüssel des Servers in keiner.
//! - AK-5: Nach einem harten Ende ist die Spur lesbar, offene Schritte sind erkennbar.
//! - L-2: Aus Spur und Event Store entsteht nachträglich ein Bericht, der den Lauf erklärt.
//! - R-3: Alle Meldungen von Goose, auf die sich die Spur stützt, kommen an.
//!
//! Das Modell ist der Skript-Server (**kein Modell**, keine Leistungsaussage), der Broker das
//! Testmodell aus `proxy-sandbox`.

mod gemeinsam;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gemeinsam::abbruchhilfe::{haengt, ohne_broker, programm};
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf, KAPUTT};
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, profiltext, rufen, rufen_mit,
    schreibaufruf, skript, text, ALIAS, KONTEXT, MODELL, UEBER, ZUSAMMENFASSUNG,
};
use proxy_diagnostics::auswertung::{Ausgang, Auswertung, Quellen};
use proxy_diagnostics::befunde::{Befundart, Schwellen};
use proxy_diagnostics::bestand::Bestand;
use proxy_diagnostics::eintrag::{sha256_hex, trace_id};
use proxy_diagnostics::lesen::{self, Spurdatei};
use proxy_diagnostics::vorgang::{Quelle, Vorgang};
use proxy_diagnostics::zeiten::Zeitart;
use proxy_diagnostics::{bericht, Art, Eintrag, Status};
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

const C_H: &str = "int c(void);\n";

struct Fall {
    x: Ablauf,
    server: Skriptserver,
    _rt: tokio::runtime::Runtime,
    _n: std::sync::MutexGuard<'static, ()>,
}

fn fall_mit(plan: Value, profil: impl FnOnce(u16) -> Option<String>, auftrag: &str) -> Fall {
    let n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let profil = profil(server.port);
    let x = Ablauf::neu_mit_auftrag(server.port, plan, Some((8, 3_600_000)), profil, auftrag);
    Fall {
        x,
        server,
        _rt: rt,
        _n: n,
    }
}

/// Workflow `wf` mit einem Schritt `s1` und freigegebenem Prüfplan.
fn fall() -> Fall {
    fall_mit(
        plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
        |_| None,
        gemeinsam::ablaufhilfe::AUFTRAG,
    )
}

fn lesen_von(datei: &str) -> Chat {
    Chat {
        werkzeug: Some((LESEN_VOLL.to_owned(), json!({ "path": datei }))),
        ..Chat::default()
    }
}

impl Fall {
    fn spurordner(&self) -> PathBuf {
        self.x.a.wurzel.join("spur")
    }

    fn schritt(&self, extra: &[&str]) -> (i32, String, String) {
        let mut args = self.x.schritt_args("10");
        args.extend(extra.iter().map(|s| (*s).to_owned()));
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        rufen_mit(&a, &self.x.quelle)
    }

    /// `schritt` mit Spur; gibt die Ausgabe zurück.
    fn mit_spur(&self, extra: &[&str]) -> Value {
        let o = pfad(&self.spurordner());
        let mut e = vec!["--spur", &o];
        e.extend(extra);
        let (code, out, err) = self.schritt(&e);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn spur(&self) -> Vec<Spurdatei> {
        lesen::ordner(&self.spurordner()).expect("spur")
    }

    /// Bericht aus Spur und Event Store. Prüft, was für jeden Lauf gilt.
    fn auswertung(&self) -> Auswertung {
        let bestand = self
            .x
            .a
            .tm(|tm| Bestand::lesen(tm.store()))
            .expect("bestand");
        let (spur, schwellen) = (self.spur(), Schwellen::vorgabe().expect("schwellen"));
        let q = Quellen {
            bestand: &bestand,
            spur: &spur,
            server: None,
            ressourcen: &[],
            schwellen: &schwellen,
        };
        let vorher = self.x.a.anzahl_ereignisse();
        let ziel = self.x.a.wurzel.join("bericht");
        let (ordner, a) = bericht::erstellen(&q, "wf", &ziel, None, false).expect("bericht");
        assert_eq!(self.x.a.anzahl_ereignisse(), vorher, "nur lesend");
        for datei in ["trace.json", "ereignisse.csv", "bericht.html"] {
            assert!(ordner.join(datei).is_file(), "{datei}");
        }
        assert_eq!(a.trace, self.trace());
        let ids: BTreeSet<&str> = a.vorgaenge.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids.len(), a.vorgaenge.len(), "jede Kennung einmal");
        for v in &a.vorgaenge {
            let e = v.eltern.as_deref();
            assert!(e.is_none_or(|e| ids.contains(e)), "{v:?}");
        }
        assert!(a
            .vorgaenge
            .windows(2)
            .all(|p| p[0].beginn_us <= p[1].beginn_us));
        let z = &a.zeiten;
        assert_eq!(
            z.arten.values().map(|t| t.wanduhr_us).sum::<u64>(),
            z.aktiv_us,
            "jeder Augenblick zählt genau einmal"
        );
        assert_eq!(z.aktiv_us + z.pause_us, z.gesamt_us);
        a
    }

    fn trace(&self) -> String {
        let erster = self
            .x
            .a
            .tm(|tm| tm.store().events().expect("events")[0].hash.clone());
        trace_id(&erster, "wf")
    }
}

/// Alle Texte der Dateien unter `ordner` (rekursiv).
fn dateien(ordner: &Path) -> Vec<(PathBuf, String)> {
    let mut aus = Vec::new();
    for e in std::fs::read_dir(ordner).expect("ordner") {
        let p = e.expect("eintrag").path();
        if p.is_dir() {
            aus.extend(dateien(&p));
        } else {
            let t = std::fs::read(&p).expect("lesen");
            aus.push((p, String::from_utf8_lossy(&t).into_owned()));
        }
    }
    aus
}

fn enden<'a>(d: &'a Spurdatei, schritt: &'a str) -> Vec<&'a Eintrag> {
    d.eintraege
        .iter()
        .filter(|e| e.schritt == schritt && e.art != Art::Beginn)
        .collect()
}

fn schritte<'a>(a: &'a Auswertung, schritt: &'a str) -> Vec<&'a Vorgang> {
    a.vorgaenge
        .iter()
        .filter(|v| v.schritt == schritt)
        .collect()
}

fn gefunden(a: &Auswertung, art: Befundart) -> bool {
    a.befunde.iter().any(|b| b.art == art)
}

/// Jeder Beginn hat genau ein Ende, jeder Verweis auf einen Elternabschnitt zeigt auf einen
/// Eintrag, der ihn zeitlich umschließt, und die Zeilen sind zeitlich geordnet.
fn baum_pruefen(d: &Spurdatei) {
    assert_eq!((d.unlesbar, d.luecken, d.abgeschnitten), (0, 0, false));
    assert!(d.eintraege.windows(2).all(|p| p[0].t_us <= p[1].t_us));
    let mut beginn: BTreeMap<u64, u64> = BTreeMap::new();
    let mut ende: BTreeMap<u64, u64> = BTreeMap::new();
    for e in &d.eintraege {
        match e.art {
            Art::Beginn => assert!(beginn.insert(e.nr, e.t_us).is_none()),
            Art::Ende => {
                let b = beginn[&e.nr];
                let dauer = e.dauer_us.expect("dauer");
                assert!(b + dauer <= e.t_us + 1_000, "{e:?}");
                assert!(ende.insert(e.nr, e.t_us).is_none());
            }
            Art::Punkt => {
                let dauer = e.dauer_us.unwrap_or(0);
                beginn.insert(e.nr, e.t_us.saturating_sub(dauer));
                ende.insert(e.nr, e.t_us);
            }
        }
    }
    assert_eq!(beginn.len(), ende.len(), "jeder Abschnitt endet");
    for e in &d.eintraege {
        if let Some(p) = e.eltern {
            assert!(beginn[&p] <= e.t_us + 1_000, "{e:?}");
            assert!(e.t_us <= ende[&p] + 1_000, "{e:?} nach dem Ende von {p}");
        }
    }
}

/// AK-1, R-3: ein ganzer Auftrag durch alle Module; Vergleich mit Event Store und Modellserver.
#[test]
fn ein_auftrag_durch_alle_module() {
    let f = fall();
    f.server.aendern(|sk| {
        sk.folge = vec![
            lesen_von("src/a.c"),
            w(&f.x.a, "include/c.h", C_H),
            bauaufruf(),
            text("Done."),
        ]
        .into()
    });
    let e = f.mit_spur(&[]);
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    let spur = f.spur();
    assert_eq!(spur.len(), 1);
    let d = &spur[0];
    baum_pruefen(d);

    // Kopf und Schluss
    assert_eq!(d.kopf.trace, f.trace());
    assert_eq!(
        (d.kopf.task.as_str(), d.kopf.befehl.as_str()),
        ("wf", "schritt")
    );
    assert!(!d.kopf.inhalte);
    let schluss = d.schluss.as_ref().expect("schluss");
    assert_eq!(
        (schluss.status, schluss.verworfen, schluss.schreibfehler),
        (Status::Ok, 0, 0)
    );
    assert!(schluss.eigen_us > 0);

    // Jede Zeile trägt die Trace-ID, eine Ereignis-ID, Zeit, Modul, Art, Status und die Aufgabe
    for x in &d.eintraege {
        assert_eq!(x.trace, f.trace());
        assert!(
            x.task
                .as_deref()
                .is_some_and(|t| t == "wf" || t == "wf.schritt-s1"),
            "{x:?}"
        );
        assert!(!x.modul.is_empty() && !x.schritt.is_empty() && x.nr > 0);
    }
    let module: BTreeSet<&str> = d.eintraege.iter().map(|x| x.modul.as_str()).collect();
    for m in [
        "cli",
        "ablauf",
        "zug",
        "modell",
        "goose",
        "inspector",
        "lesewerkzeuge",
        "pruefung",
        "proxy-sandbox",
        "kontext",
        "originale",
        "verdichtung",
        "gedaechtnis",
    ] {
        assert!(module.contains(m), "{m} fehlt in {module:?}");
    }

    // Modellaufrufe wie im Event Store und beim Server
    let aufrufe = enden(d, "modell.aufruf");
    let ereignisse = f.x.a.ereignisse("goose.modell_aufruf");
    assert_eq!(aufrufe.len(), 4);
    assert_eq!(ereignisse.len(), 4);
    for (a, s) in aufrufe.iter().zip(&ereignisse) {
        assert_eq!(a.status, Status::Ok);
        assert_eq!(
            a.werte["eingabe_tokens"].zahl(),
            s["eingabe_tokens"].as_i64()
        );
        assert_eq!(
            a.werte["ausgabe_tokens"].zahl(),
            s["ausgabe_tokens"].as_i64()
        );
        let ms = s["dauer_ms"].as_u64().expect("dauer") + s["wartezeit_ms"].as_u64().expect("w");
        let us = a.dauer_us.expect("dauer");
        assert!(
            us / 1_000 >= ms && us / 1_000 <= ms + 50,
            "{us} µs, {ms} ms"
        );
        let (slot, offen, erstes) = (
            a.werte["slot_us"].zahl().expect("slot"),
            a.werte["strom_offen_us"].zahl().expect("offen"),
            a.werte["erstes_zeichen_us"].zahl().expect("erstes"),
        );
        assert!(0 <= slot && slot <= offen && offen <= erstes && erstes <= us as i64);
        assert_eq!(
            a.nv,
            ["cache_tokens"],
            "der Skript-Server nennt keinen Cache"
        );
        assert_eq!(a.werte["antwort_id"].text(), Some("skript-1"));
    }
    for b in d
        .eintraege
        .iter()
        .filter(|x| x.schritt == "modell.aufruf" && x.art == Art::Beginn)
    {
        assert_eq!(b.werte["zweck"].text(), Some("arbeit"));
        assert_eq!(b.werte["stufe"].text(), Some("S2"));
    }

    // Die Anfragen, wie der Server sie bekam: Zahl der Nachrichten, Vergleich mit der vorigen
    let anfragen = enden(d, "kontext.anfrage");
    let gesendet = chat_anfragen(&f.server);
    assert_eq!(anfragen.len(), gesendet.len());
    for (i, (a, g)) in anfragen.iter().zip(&gesendet).enumerate() {
        assert_eq!(a.werte["version"].zahl(), Some(i as i64 + 1));
        assert_eq!(
            a.werte["nachrichten"].zahl(),
            Some(g["messages"].as_array().expect("messages").len() as i64)
        );
        assert_eq!(a.werte["zugnachricht_enthalten"].ja(), Some(true));
        let system = g["messages"][0].to_string();
        if i == 0 {
            assert_eq!(a.ein[0].art, "systemprompt");
            assert_eq!(a.ein[0].sha256, sha256_hex(system.as_bytes()));
            assert!(!a.werte.contains_key("neu"));
        } else {
            assert_eq!(a.werte["entfernt"].zahl(), Some(0));
            assert!(
                a.werte["neu"].zahl() >= Some(2),
                "Aufruf und Antwort: {a:?}"
            );
            assert!(a.werte["zeichen_aenderung"].zahl() > Some(0));
        }
    }

    // Übergabe an Goose: gleiche Nachricht wie im Ereignis des Zuges
    let u = enden(d, "uebergabe.goose");
    let beginn =
        f.x.a
            .ereignisse("goose.zug")
            .into_iter()
            .find(|e| e["phase"] == "beginn")
            .expect("beginn");
    assert_eq!(u.len(), 1);
    assert_eq!(
        Some(u[0].aus[0].sha256.as_str()),
        beginn["nachricht"]["sha256"].as_str()
    );
    assert_eq!(
        u[0].aus[0].id.as_deref(),
        beginn["nachricht"]["id"].as_str()
    );

    // Werkzeuge: Meldung von Goose, eigenes Werkzeug darunter, Entscheidung und Antwort mit
    // derselben Aufruf-ID wie im Event Store
    let w: Vec<_> = enden(d, "werkzeug.aufruf");
    assert_eq!(w.len(), 3);
    assert!(w.iter().all(|x| x.status == Status::Ok));
    let entscheidungen = f.x.a.ereignisse("policy.decision");
    for x in &w {
        let id = x.aufruf.as_deref().expect("aufruf");
        assert!(
            entscheidungen
                .iter()
                .any(|e| e["goose"]["tool_request_id"] == id),
            "{id}"
        );
        assert!(enden(d, "richtlinie.entscheidung")
            .iter()
            .any(|e| e.aufruf.as_deref() == Some(id)));
        assert!(enden(d, "goose.werkzeugantwort")
            .iter()
            .any(|e| e.aufruf.as_deref() == Some(id)));
    }
    for (schritt, name) in [("werkzeug.lesen", "read"), ("werkzeug.pruefen", "build")] {
        let innen = d
            .eintraege
            .iter()
            .find(|x| x.schritt == schritt && x.art == Art::Beginn)
            .unwrap_or_else(|| panic!("{schritt}"));
        assert_eq!(innen.werte["werkzeug"].text(), Some(name));
        let aussen = d
            .eintraege
            .iter()
            .find(|x| Some(x.nr) == innen.eltern)
            .expect("eltern");
        assert_eq!(aussen.schritt, "werkzeug.aufruf");
        assert_eq!(aussen.aufruf, innen.aufruf);
    }
    let bau = enden(d, "werkzeug.pruefen")[0];
    assert_eq!(bau.werte["ergebnis"].text(), Some("bestanden"));
    assert_eq!(
        bau.werte["pruefauftrag"].text(),
        Some(f.x.pruef_tasks()[0].0.as_str())
    );

    // Operationen von Goose und des Proxy
    let op: BTreeSet<&str> = enden(d, "goose.operation")
        .iter()
        .filter_map(|x| x.werte["operation"].text())
        .collect();
    assert!(op.len() >= 3, "{op:?}");
    assert!(op.contains("proxy_stop_gate"), "{op:?}");
    assert!(enden(d, "operation")
        .iter()
        .any(|x| x.modul == "proxy_stop_gate"));

    // Zugende
    let z = enden(d, "zug")[0];
    assert_eq!(
        (z.status, z.werte["ausgang"].text()),
        (Status::Ok, Some("gate_pass"))
    );
    assert_eq!(enden(d, "befehl")[0].status, Status::Ok);
    f.x.kette_ok();

    // Der Bericht: jeder Modellaufruf und Zug einmal, belegt durch beide Quellen
    let a = f.auswertung();
    assert_eq!(a.ergebnis.ausgang, Ausgang::Verifiziert);
    assert!(a.luecken.is_empty(), "{:?}", a.luecken);
    assert_eq!((a.modellaufrufe.gesamt, a.pruefungen.ketten), (4, 1));
    for (schritt, n) in [("modell.aufruf", 4), ("zug", 1), ("werkzeug.aufruf", 3)] {
        let v = schritte(&a, schritt);
        assert_eq!(v.len(), n, "{schritt}");
        assert!(v.iter().all(|v| v.quelle == Quelle::Spur), "{schritt}");
        if schritt != "werkzeug.aufruf" {
            assert!(v.iter().all(|v| v.beleg.is_some()), "{schritt}");
        }
    }
    // Entscheidung der Richtlinie: einmal, unter dem richtigen Aufruf von Goose
    for v in schritte(&a, "richtlinie.entscheidung") {
        // Ohne Aufruf des Modells prüft Proxy sich selbst, etwa im Stop-Gate
        let quelle = match v.aufruf {
            Some(_) => Quelle::Spur,
            None => Quelle::EventStore,
        };
        assert_eq!(v.quelle, quelle, "{v:?}");
    }
    // Aufträge des Brokers stehen nur im Event Store und hängen am Werkzeug des Modells
    let auftraege = schritte(&a, "broker.auftrag");
    assert!(!auftraege.is_empty());
    let von: BTreeMap<&str, &Vorgang> = a.vorgaenge.iter().map(|v| (v.id.as_str(), v)).collect();
    for v in auftraege {
        assert_eq!(v.quelle, Quelle::EventStore);
        let mut oben = Vec::new();
        let mut e = v.eltern.as_deref();
        while let Some(x) = e {
            oben.push(von[x].schritt.as_str());
            e = von[x].eltern.as_deref();
        }
        for s in ["build.kette", "werkzeug.pruefen", "werkzeug.aufruf", "zug"] {
            assert!(oben.contains(&s), "{s} fehlt über {}: {oben:?}", v.id);
        }
    }
    assert_eq!(a.zeiten.arten[&Zeitart::NichtGetrennt].wanduhr_us, 0);
    for x in [Zeitart::Modell, Zeitart::BuildTest, Zeitart::Proxy] {
        assert!(a.zeiten.arten[&x].wanduhr_us > 0, "{x:?}");
    }
    let von_nach = |x: &str, y: &str| a.uebergaben.iter().any(|u| u.von == x && u.nach == y);
    for (x, y) in [
        ("goose", "modell"),
        ("goose", "lesewerkzeuge"),
        ("goose", "pruefung"),
        ("pruefung", "proxy-sandbox"),
    ] {
        assert!(von_nach(x, y), "{x} an {y}: {:?}", a.uebergaben);
    }
    for art in [
        Befundart::Wiederholung,
        Befundart::Abbruch,
        Befundart::Modellfehler,
    ] {
        assert!(!gefunden(&a, art), "{:?}", a.befunde);
    }
}

/// AK-1 bei parallelen Strängen: zwei Zweige mit gleicher Trace-ID, jeder Eintrag beim richtigen Zug.
#[test]
fn parallele_straenge_bleiben_getrennt() {
    let mut plan = plan_mit(vec![
        schritt_json("s1", "Declare c", "include/c.h", &[]),
        schritt_json("s2", "Declare d", "include/d.h", &[]),
    ]);
    plan["parallel"] = json!(2);
    let f = fall_mit(plan, |p| Some(profiltext(p, 2, true)), "Add c and d.");
    let langsam = |mut c: Chat| {
        c.verzoegerung = Duration::from_millis(250);
        c
    };
    f.server.aendern(|sk| {
        sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2));
        for id in ["s1", "s2"] {
            sk.je.push((
                format!("(step task wf.schritt-{id})"),
                vec![
                    langsam(lesen_von("src/a.c")),
                    langsam(bauaufruf()),
                    langsam(text("Done.")),
                ]
                .into(),
            ));
        }
    });
    f.mit_spur(&[]);
    let spur = f.spur();
    let d = &spur[0];
    baum_pruefen(d);
    let zuege: Vec<&Eintrag> = d
        .eintraege
        .iter()
        .filter(|x| x.schritt == "zug" && x.art == Art::Beginn)
        .collect();
    assert_eq!(zuege.len(), 2);
    assert_eq!(zuege[0].eltern, zuege[1].eltern);
    // gleichzeitig: Der zweite beginnt, bevor der erste endet
    let ende_eins = enden(d, "zug").iter().map(|x| x.t_us).min().expect("ende");
    assert!(zuege[1].t_us < ende_eins);
    let sitzung_zu_task: BTreeMap<String, String> =
        f.x.a
            .tm(|tm| tm.store().events().expect("events"))
            .into_iter()
            .filter(|e| e.kind == "goose.sitzung_angemeldet")
            .map(|e| {
                let p = e.payload_value().expect("payload");
                (
                    p["session_id"].as_str().expect("sitzung").to_owned(),
                    e.task_id.expect("task"),
                )
            })
            .collect();
    for z in &zuege {
        let (nr, task) = (z.nr, z.task.clone().expect("task"));
        let zweig: Vec<&Eintrag> = d.eintraege.iter().filter(|x| x.zweig == Some(nr)).collect();
        for x in &zweig {
            assert_eq!(x.trace, f.trace());
            assert_eq!(x.task.as_ref(), Some(&task), "{x:?}");
            let s = x.sitzung.as_ref().expect("sitzung");
            assert_eq!(sitzung_zu_task.get(s), Some(&task), "{x:?}");
        }
        let n = |s: &str| {
            zweig
                .iter()
                .filter(|x| x.schritt == s && x.art == Art::Beginn)
                .count()
        };
        let laut_store = |art: &str| {
            f.x.a.tm(|tm| {
                let e = tm.store().task_events(&task).expect("events");
                e.into_iter().filter(|e| e.kind == art).count()
            })
        };
        assert!(n("modell.aufruf") >= 3, "{task}");
        assert_eq!(
            n("modell.aufruf"),
            laut_store("goose.modell_aufruf"),
            "{task}"
        );
        assert_eq!(
            (n("werkzeug.lesen"), n("werkzeug.pruefen")),
            (1, 1),
            "{task}"
        );
    }
    // Die Aufruf-IDs jedes Zweigs gehören laut Event Store zu seiner Sitzung
    let sitzung_von: BTreeMap<String, String> =
        f.x.a
            .ereignisse("policy.decision")
            .into_iter()
            .filter_map(|e| {
                Some((
                    e["goose"]["tool_request_id"].as_str()?.to_owned()
                        + e["goose"]["session_id"].as_str()?,
                    e["goose"]["session_id"].as_str()?.to_owned(),
                ))
            })
            .collect();
    for x in d.eintraege.iter().filter(|x| x.aufruf.is_some()) {
        let s = x.sitzung.clone().expect("sitzung");
        let k = x.aufruf.clone().expect("aufruf") + &s;
        assert_eq!(sitzung_von.get(&k), Some(&s), "{x:?}");
    }

    // Im Bericht bleiben die Zweige getrennt, und die Wanduhr ist kürzer als die Summe
    let a = f.auswertung();
    assert!(a.luecken.is_empty(), "{:?}", a.luecken);
    // Kein Schritt änderte eine Datei: Das Stop-Gate bestätigt nichts, und der Bericht sagt warum
    assert_eq!(a.ergebnis.ausgang, Ausgang::Offen);
    let grund = &a.ergebnis.gruende[0].text;
    assert!(grund.contains("änderte keine Datei"), "{grund}");
    let zweige: BTreeSet<&str> = a
        .vorgaenge
        .iter()
        .filter_map(|v| v.zweig.as_deref())
        .collect();
    assert_eq!(zweige.len(), 2);
    for z in zweige {
        let aufgaben: BTreeSet<&str> = a
            .vorgaenge
            .iter()
            .filter(|v| v.zweig.as_deref() == Some(z) && v.quelle == Quelle::Spur)
            .filter_map(|v| v.task.as_deref())
            .collect();
        assert_eq!(aufgaben.len(), 1, "{aufgaben:?}");
    }
    let m = a.zeiten.arten[&Zeitart::Modell];
    assert!(m.summe_us > m.wanduhr_us, "{m:?}");
}

/// AK-3 (Gegenprobe): dieselben Anfragen an den Server, Byte für Byte bis auf Ordner und Uhrzeit.
#[test]
fn gleiche_anfragen_mit_und_ohne_spur() {
    let lauf = |spur: bool| {
        let f = fall();
        f.server.aendern(|sk| {
            sk.folge = vec![
                lesen_von("src/a.c"),
                w(&f.x.a, "include/c.h", KAPUTT),
                bauaufruf(),
                w(&f.x.a, "include/c.h", C_H),
                bauaufruf(),
                text("Done."),
            ]
            .into()
        });
        let e = if spur {
            f.mit_spur(&["--spur-inhalte", "ja"])
        } else {
            let (code, out, err) = f.schritt(&[]);
            assert_eq!(code, 0, "{err}\n{out}");
            json_von(&out)
        };
        assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
        // Der Ordner des Laufs heißt je Lauf anders. In Argumenten eines Werkzeugaufrufs steht er
        // als JSON in JSON: unter Windows sind seine Trenner dort zweimal maskiert.
        let echt = pfad(&f.x.a.wurzel.canonicalize().expect("wurzel"));
        let ordner: Vec<String> = [echt, pfad(&f.x.a.wurzel)]
            .into_iter()
            .flat_map(|o| {
                let einmal = in_json(&o);
                [in_json(&einmal), einmal]
            })
            .collect();
        let anfragen: Vec<(String, Vec<(String, String)>)> = f
            .server
            .empfangen()
            .into_iter()
            .filter(|e| e.pfad == "/v1/chat/completions")
            .map(|e| {
                let t = ordner
                    .iter()
                    .fold(e.koerper, |t, o| t.replace(o.as_str(), "W"));
                let kopf = e
                    .kopf
                    .into_iter()
                    .filter(|(n, _)| n != "host" && n != "content-length")
                    .collect();
                (ohne_uhrzeit(&t), kopf)
            })
            .collect();
        let arten: Vec<String> = f.x.a.tm(|tm| {
            tm.store()
                .events()
                .expect("events")
                .into_iter()
                .map(|e| format!("{} {}", e.task_id.unwrap_or_default(), e.kind))
                .collect()
        });
        (anfragen, arten)
    };
    let (ohne, arten_ohne) = lauf(false);
    let (mit, arten_mit) = lauf(true);
    assert_eq!(ohne.len(), 6);
    assert_eq!(ohne, mit);
    // Der Event Store bekommt dieselben Ereignisse in derselben Reihenfolge
    assert_eq!(arten_ohne, arten_mit);
}

/// `t`, wie es in einem JSON-Text steht (ohne die Anführungszeichen).
fn in_json(t: &str) -> String {
    let j = json!(t).to_string();
    j[1..j.len() - 1].to_owned()
}

/// Ersetzt Datum und Uhrzeit (`2026-12-25 13:04:05`, `2026-12-25 13:04`).
fn ohne_uhrzeit(t: &str) -> String {
    let b = t.as_bytes();
    let form = b"dddd-dd-dd";
    let passt = |i: usize, form: &[u8]| {
        i + form.len() <= b.len()
            && form.iter().enumerate().all(|(k, f)| match f {
                b'd' => b[i + k].is_ascii_digit(),
                c => b[i + k] == *c,
            })
    };
    let mut aus = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let n = [
            &b"dddd-dd-dd dd:dd:dd"[..],
            b"dddd-dd-dd dd:dd",
            b"dddd-dd-ddTdd:dd:dd",
            form,
        ]
        .into_iter()
        .find(|f| passt(i, f))
        .map(<[u8]>::len);
        match n {
            Some(n) => {
                aus.extend_from_slice(b"<Zeit>");
                i += n;
            }
            None => {
                aus.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(aus).expect("utf8")
}

/// AK-4: Prüfwörter aus Auftrag, Datei, Parametern, Antwort und Fehlermeldung stehen in keiner
/// technischen Datei; der Schlüssel des Servers steht in gar keiner.
#[test]
fn keine_inhalte_in_der_technischen_datei() {
    const SCHLUESSEL: &str = "sk-pruefschluessel-4711";
    const VARIABLE: &str = "PROXY_TEST_SPUR_SCHLUESSEL";
    std::env::set_var(VARIABLE, SCHLUESSEL);
    let woerter = [
        "PWAUFTRAG",
        "PWDATEI",
        "PWPARAM",
        "PWANTWORT",
        "PWFEHLER",
        "PWWERKZEUG",
    ];
    for inhalte in [false, true] {
        let f = fall_mit(
            plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
            |p| {
                Some(profiltext(p, 1, true).replace(
                    "engine = \"llama.cpp\"",
                    &format!("engine = \"llama.cpp\"\napi_key_env = \"{VARIABLE}\""),
                ))
            },
            &format!("PWAUFTRAG: add c(). The key is {SCHLUESSEL}, keep it."),
        );
        f.server.aendern(|sk| {
            sk.schluessel = Some(SCHLUESSEL.into());
            sk.folge = vec![
                Chat {
                    status: 500,
                    text: format!("PWFEHLER {SCHLUESSEL}"),
                    ..Chat::default()
                },
                w(&f.x.a, "include/c.h", "int c(void); /* PWDATEI */\n"),
                Chat {
                    werkzeug: Some((LESEN_VOLL.into(), json!({ "path": "PWPARAM nicht da.c" }))),
                    ..Chat::default()
                },
                Chat {
                    werkzeug: Some(("PWWERKZEUG gibt es nicht".into(), json!({}))),
                    ..Chat::default()
                },
                bauaufruf(),
                text("PWANTWORT done."),
            ]
            .into()
        });
        let e = f.mit_spur(if inhalte {
            &["--spur-inhalte", "ja"]
        } else {
            &[]
        });
        assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
        let alle = dateien(&f.spurordner());
        for (p, t) in &alle {
            assert!(!t.contains(SCHLUESSEL), "Schlüssel in {}", p.display());
            if p.extension().is_some_and(|e| e == "jsonl") {
                for w in woerter {
                    assert!(!t.contains(w), "{w} in {}", p.display());
                }
            }
        }
        assert_eq!(alle.len() > 1, inhalte, "Inhalte nur auf Wunsch");
        if inhalte {
            // getrennt abgelegt, was keinen Schlüssel enthält
            for w in ["PWDATEI", "PWPARAM", "PWANTWORT", "PWWERKZEUG"] {
                assert!(alle.iter().any(|(_, t)| t.contains(w)), "{w} fehlt");
            }
            assert!(
                !alle.iter().any(|(_, t)| t.contains("PWAUFTRAG")),
                "enthält den Schlüssel"
            );
        }
        let spur = f.spur();
        let d = &spur[0];
        baum_pruefen(d);
        // Die Wiederholung nach dem Fehler des Servers ist sichtbar, ohne seinen Text
        let w = enden(d, "modell.wiederholung");
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0].werte["versuch"].zahl(), Some(1));
        assert!(w[0].werte["versuche_max"].zahl() >= Some(1));
        let aufruf = d
            .eintraege
            .iter()
            .find(|x| Some(x.nr) == w[0].eltern)
            .expect("eltern");
        assert_eq!(aufruf.schritt, "modell.aufruf");
        // Der Fehler des Lesewerkzeugs steht beim richtigen Modul
        let l = enden(d, "werkzeug.lesen");
        assert_eq!((l.len(), l[0].status), (1, Status::Fehler));
        assert_eq!(l[0].modul, "lesewerkzeuge");
    }
    std::env::remove_var(VARIABLE);
}

/// Eine Verdichtung des Kontexts: Zweck des Modellaufrufs, entfernte und neue Nachrichten, und ob
/// die Zugnachricht sie wörtlich überstand.
#[test]
fn verdichtung_ist_sichtbar() {
    let f = fall();
    f.server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(&f.x.a.proj.join("include/c.h"), C_H, UEBER),
            text(ZUSAMMENFASSUNG),
            bauaufruf(),
            text("Done."),
        ]
        .into()
    });
    f.mit_spur(&[]);
    assert_eq!(f.x.a.ereignisse("goose.verdichtung").len(), 1);
    let spur = f.spur();
    let d = &spur[0];
    baum_pruefen(d);
    let zweck: Vec<&str> = d
        .eintraege
        .iter()
        .filter(|x| x.schritt == "modell.aufruf" && x.art == Art::Beginn)
        .filter_map(|x| x.werte["zweck"].text())
        .collect();
    assert_eq!(zweck, ["arbeit", "compaction", "arbeit", "arbeit"]);
    let anfragen: Vec<_> = enden(d, "kontext.anfrage");
    // Die Zusammenfassung entsteht im selben Gespräch; erst die Fassung danach ist kürzer
    let zahl = |feld: &str| -> Vec<_> {
        anfragen
            .iter()
            .map(|a| a.werte.get(feld).and_then(|w| w.zahl()))
            .collect()
    };
    assert_eq!(zahl("version"), [Some(1), Some(2), Some(3), Some(4)]);
    assert_eq!(zahl("entfernt")[1], Some(0));
    let danach = anfragen[2];
    assert!(danach.werte["entfernt"].zahl() >= Some(1), "{danach:?}");
    assert!(danach.werte["neu"].zahl() >= Some(1), "{danach:?}");
    assert_eq!(danach.werte["zugnachricht_enthalten"].ja(), Some(true));
    assert!(enden(d, "operation")
        .iter()
        .any(|x| x.modul == "proxy_kontext"));
    let letzte = anfragen[3];
    assert_eq!(letzte.werte["entfernt"].zahl(), Some(0));
    let a = f.auswertung();
    assert_eq!(schritte(&a, "kontext.verdichtung").len(), 1);
    assert_eq!(a.modellaufrufe.je_zweck["compaction"], 1);
}

/// `planen` mit Spur: Trace-ID der Hauptaufgabe, Werkzeug des Plans, ohne Prüflauf.
#[test]
fn planzug_mit_spur() {
    let f = fall();
    // Regel für das Werkzeug des Plans (Muster: `tests/planung.rs`)
    let mut regeln = std::fs::read_to_string(&f.x.a.regeln).expect("regeln");
    regeln.push_str(&format!(
        "\n[[rule]]\nid = \"plan-werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"{}\"]\n",
        proxy_goose_bridge::planung::WERKZEUG_VOLL
    ));
    std::fs::write(&f.x.a.regeln, regeln).expect("regeln");
    f.x.a.tm(|tm| {
        tm.create("p2", "Plan", None, &[], &gemeinsam::pruefaufbau::mensch())
            .expect("task")
    });
    let sitzung = f.x.a.starten("p2", &f.x.a.proj);
    let ordner = pfad(&f.x.a.proj);
    let spur = pfad(&f.spurordner());
    let mut args = f.x.a.zug_args("p2", &sitzung, &ordner);
    args[0] = "planen";
    args.extend(["--spur", &spur]);
    f.server.aendern(|sk| {
        sk.folge = vec![
            Chat {
                werkzeug: Some((
                    proxy_goose_bridge::planung::WERKZEUG_VOLL.into(),
                    json!({ "plan": {"format": 1, "schritte": "falsch"} }),
                )),
                ..Chat::default()
            },
            text("No plan."),
        ]
        .into()
    });
    let (code, out, err) = rufen(&args);
    assert_eq!(code, 0, "{err}\n{out}");
    let spur = f.spur();
    let d = &spur[0];
    baum_pruefen(d);
    assert_eq!(
        (d.kopf.task.as_str(), d.kopf.befehl.as_str()),
        ("p2", "planen")
    );
    assert_ne!(d.kopf.trace, f.trace(), "eigene Aufgabe, eigene Trace-ID");
    let w = enden(d, "werkzeug.plan");
    assert_eq!((w.len(), w[0].status), (1, Status::Fehler));
    assert_eq!(enden(d, "eingang.auftrag")[0].modul, "planung");
    let beginn = d
        .eintraege
        .iter()
        .find(|x| x.schritt == "zug")
        .expect("zug");
    assert_eq!(beginn.werte["zugart"].text(), Some("plan"));
}

/// Die Richtlinie lehnt ab: Der Aufruf erscheint als abgelehnt, ausgeführt wird nichts.
#[test]
fn abgelehnter_aufruf_ist_sichtbar() {
    let f = fall();
    f.server.aendern(|sk| {
        sk.folge = vec![
            Chat {
                werkzeug: Some((
                    "write".into(),
                    json!({ "path": pfad(&f.x.a.wurzel.join("fremd.c")), "content": "x" }),
                )),
                ..Chat::default()
            },
            w(&f.x.a, "include/c.h", C_H),
            bauaufruf(),
            text("Done."),
        ]
        .into()
    });
    f.mit_spur(&[]);
    let spur = f.spur();
    let d = &spur[0];
    let ab: Vec<_> = enden(d, "richtlinie.entscheidung")
        .into_iter()
        .filter(|x| x.status == Status::Abgelehnt)
        .collect();
    assert_eq!(ab.len(), 1);
    assert_eq!(ab[0].werte["werkzeug"].text(), Some("write"));
    let id = ab[0].aufruf.as_deref();
    assert!(!enden(d, "werkzeug.aufruf")
        .iter()
        .any(|x| x.aufruf.as_deref() == id));
    let a = f.auswertung();
    let b: Vec<_> = a
        .befunde
        .iter()
        .filter(|b| b.art == Befundart::Ablehnung)
        .collect();
    assert_eq!((b.len(), b[0].anzahl), (1, 1), "{b:?}");
    assert!(b[0].tatsache.contains("write"), "{b:?}");
}

/// Frist im Modellaufruf: der Aufruf `abgebrochen`, der Zug `frist`; der nächste Aufruf bekommt eine
/// eigene Datei mit derselben Trace-ID.
#[test]
fn frist_und_neustart() {
    let f = fall();
    f.server
        .aendern(|sk| sk.folge = vec![w(&f.x.a, "include/c.h", C_H), haengt()].into());
    let e = f.mit_spur(&["--frist-s", "5"]);
    assert_eq!(e["schritt"]["frist_abgelaufen"], true, "{e}");
    f.server
        .aendern(|sk| sk.folge = vec![bauaufruf(), text("Done.")].into());
    let e = f.mit_spur(&[]);
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    let spur = f.spur();
    assert_eq!(spur.len(), 2);
    for d in &spur {
        baum_pruefen(d);
        assert_eq!(d.kopf.trace, f.trace());
    }
    let a = enden(&spur[0], "modell.aufruf");
    assert_eq!(
        (a.len(), a[0].status, a[1].status),
        (2, Status::Ok, Status::Abgebrochen)
    );
    assert!(
        a[1].nv.contains(&"ausgabe_tokens".to_owned()),
        "nicht geschätzt: {:?}",
        a[1]
    );
    assert_eq!(enden(&spur[0], "zug")[0].status, Status::Frist);
    assert!(enden(&spur[1], "kontext.wiederaufnahme").len() == 1);
    assert_eq!(
        (spur[0].kopf.prozess.as_str(), spur[1].kopf.prozess.as_str()),
        ("p1", "p2")
    );
    // Der Bericht umfasst beide Befehle, die Pause dazwischen zählt nicht als Laufzeit
    let a = f.auswertung();
    assert_eq!(a.ergebnis.ausgang, Ausgang::Verifiziert);
    assert!(a.luecken.is_empty(), "{:?}", a.luecken);
    assert_eq!((a.prozesse.len(), schritte(&a, "zug").len()), (2, 2));
    assert!(gefunden(&a, Befundart::Frist), "{:?}", a.befunde);
    assert!(gefunden(&a, Befundart::Abbruch), "{:?}", a.befunde);
    assert_eq!(a.modellaufrufe.abgebrochen, 1);
    assert!(a.modellaufrufe.ohne_tokens >= 1);
}

/// AK-5: hart beendeter Prozess mitten im Modellaufruf.
#[test]
fn hartes_ende_laesst_eine_lesbare_spur() {
    let f = fall();
    f.server
        .aendern(|sk| sk.folge = vec![w(&f.x.a, "include/c.h", C_H), haengt()].into());
    let mut args = ohne_broker(f.x.schritt_args("10"));
    args.extend(["--spur".to_owned(), pfad(&f.spurordner())]);
    let mut kind = programm(&args).spawn().expect("prozess");
    let bis = Instant::now() + Duration::from_secs(60);
    while chat_anfragen(&f.server).len() < 2 {
        assert!(Instant::now() < bis, "zweiter Modellaufruf kam nicht");
        assert!(
            kind.try_wait().expect("prozess").is_none(),
            "Prozess endete vorher"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    kind.kill().expect("beenden");
    kind.wait().expect("ende");
    let spur = f.spur();
    let d = &spur[0];
    assert!(d.schluss.is_none());
    assert_eq!((d.unlesbar, d.luecken), (0, 0));
    let offen: BTreeSet<&str> = {
        let fertig: BTreeSet<u64> = d
            .eintraege
            .iter()
            .filter(|x| x.art == Art::Ende)
            .map(|x| x.nr)
            .collect();
        d.eintraege
            .iter()
            .filter(|x| x.art == Art::Beginn && !fertig.contains(&x.nr))
            .map(|x| x.schritt.as_str())
            .collect()
    };
    assert_eq!(
        offen,
        BTreeSet::from(["befehl", "goose.lauf", "modell.aufruf", "zug"])
    );
    assert_eq!(
        enden(d, "kontext.anfrage").len(),
        2,
        "auch die offene Anfrage steht darin"
    );
    assert_eq!(f.x.zustand("wf.schritt-s1"), TaskState::Running);
    // Der Bericht erfindet kein Ende: ohne Schluss keine Dauer, dafür ein Hinweis
    let a = f.auswertung();
    assert_eq!(a.ergebnis.ausgang, Ausgang::Offen);
    for schritt in ["zug", "befehl"] {
        let v = schritte(&a, schritt)[0];
        assert_eq!((v.ende_us, v.dauer_us), (None, None), "{schritt}");
    }
    assert!(gefunden(&a, Befundart::Diagnoseluecke), "{:?}", a.befunde);
}

/// Falsche Angaben: nichts beginnt, und im Arbeitsordner des Modells liegt nie eine Spur.
#[test]
fn falsche_angaben_vor_dem_zug() {
    let f = fall();
    let innen = pfad(&f.x.a.proj.join("spur"));
    let fehlt = pfad(&f.x.a.wurzel.join("fehlt").join("spur"));
    let gut = pfad(&f.spurordner());
    let vorher = f.x.a.anzahl_ereignisse();
    for (extra, meldung) in [
        (
            vec!["--spur", &innen],
            "must not be inside the working directory",
        ),
        (vec!["--spur", &fehlt], "--spur"),
        (vec!["--spur-inhalte", "ja"], "needs --spur"),
        (vec!["--spur", &gut, "--spur-inhalte", "an"], "only \"ja\""),
    ] {
        let (code, out, err) = f.schritt(&extra);
        assert_eq!(code, 1, "{out}");
        assert!(err.contains(meldung), "{err}");
    }
    assert_eq!(f.x.a.anzahl_ereignisse(), vorher);
    assert!(chat_anfragen(&f.server).is_empty());
    assert!(!Path::new(&innen).exists() && !f.spurordner().exists());
    // Hilfe nennt die Optionen an allen drei Befehlen
    let (_, hilfe, _) = rufen(&["--help"]);
    assert_eq!(hilfe.matches("--spur <dir>").count(), 3);
}
