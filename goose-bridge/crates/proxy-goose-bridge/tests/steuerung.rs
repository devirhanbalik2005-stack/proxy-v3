//! AP 4.K-a, K-V4 (F-K9, ADR-028): `--frist-s` und `--mitschrift` für `zug` und `schritt`,
//! `kennzahlen` während eines Zuges.
//!
//! - KK-4.3: Die Frist endet mitten in einem Prüflauf: Der laufende Auftrag der Kette endet, kein
//!   weiterer beginnt, beim Broker bleibt keiner offen, der Prüf-Task ist beendet, und der nächste
//!   Aufruf arbeitet ohne `broker recover` weiter.
//! - Frist im Modellaufruf: der Zug endet sofort, der Task bleibt `RUNNING`, die Sitzung geht weiter.
//! - Mitschrift: eine JSON-Zeile je Nachricht, sobald sie da ist; nur neue Dateien, nie im
//!   Arbeitsordner; jede Ablehnung vor dem Zug.
//!
//! Das Modell ist der Skript-Server (**kein Modell**, keine Leistungsaussage), der Broker das
//! Testmodell aus `proxy-sandbox`. Nach jedem Fall ist die Hash-Kette gültig.

mod gemeinsam;

use std::time::{Duration, Instant};

use gemeinsam::abbruchhilfe::haengt;
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, rufen, rufen_mit, skript, text, ALIAS,
};
use proxy_sandbox::testbroker::gcc_modell;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

struct Fall {
    x: Ablauf,
    server: Skriptserver,
    _rt: tokio::runtime::Runtime,
    _n: std::sync::MutexGuard<'static, ()>,
}

/// Workflow `wf` mit einem Schritt `s1` und freigegebenem Prüfplan.
fn fall() -> Fall {
    let n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(
        server.port,
        plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
        Some((4, 3_600_000)),
    );
    Fall {
        x,
        server,
        _rt: rt,
        _n: n,
    }
}

impl Fall {
    fn schritt(&self, extra: &[&str]) -> (i32, String, String) {
        let mut args = self.x.schritt_args("10");
        args.extend(extra.iter().map(|s| (*s).to_owned()));
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        rufen_mit(&a, &self.x.quelle)
    }

    fn kennzahlen(&self) -> Value {
        let (code, out, err) = rufen(&["kennzahlen", "--db", &self.x.a.db, "--task", "wf"]);
        assert_eq!(code, 0, "{err}");
        json_von(&out)
    }

    fn letztes_ende(&self) -> Value {
        self.x
            .a
            .ereignisse("goose.zug")
            .into_iter()
            .rfind(|e| e["phase"] == "ende")
            .expect("ende")
    }
}

/// KK-4.3 und `kennzahlen` während des Zuges.
#[test]
fn kk_4_3_frist_mitten_im_prueflauf_laesst_keinen_auftrag_offen() {
    let f = fall();
    f.server.aendern(|sk| {
        sk.folge = vec![w(&f.x.a, "include/c.h", "int c(void);\n"), bauaufruf()].into()
    });
    // Der erste Compiler-Lauf dauert bis nach der Frist
    let beginn = Instant::now();
    let bis = beginn + Duration::from_millis(7_500);
    {
        let mut heim = f.x.quelle.heim.lock().expect("heim");
        let b = heim.as_mut().expect("broker");
        b.simulator = Some(Box::new(move |a, dateien| {
            if a.programm.as_str() == "cc1" {
                std::thread::sleep(bis.saturating_duration_since(Instant::now()));
            }
            gcc_modell(a, dateien)
        }));
    }
    let (mitten, aus) = std::thread::scope(|s| {
        let h = s.spawn(|| f.schritt(&["--frist-s", "6"]));
        // Ein anderer Leser sieht den laufenden Prüflauf, ohne den Zug zu stören
        let mitten = loop {
            let k = f.kennzahlen();
            if k["prueflaeufe"]["offen"] == 1 || h.is_finished() {
                break k;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        (mitten, h.join().expect("schritt"))
    });
    assert_eq!(mitten["prueflaeufe"]["offen"], 1, "{mitten}");
    assert_eq!(mitten["zuege"]["ohne_ende"], 1, "{mitten}");
    let (code, out, err) = aus;
    assert_eq!(code, 0, "{err}\n{out}");
    assert!(
        beginn.elapsed() >= Duration::from_millis(7_500),
        "der laufende Auftrag der Kette endet zuerst"
    );
    let e = json_von(&out);
    assert_eq!(e["schritt"]["frist_abgelaufen"], true, "{e}");
    assert!(out.contains("--frist-s"), "Meldung an den Benutzer: {out}");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    let ende = f.letztes_ende();
    assert_eq!(ende["ausgang"], "abgebrochen", "{ende}");
    assert_eq!(ende["frist"], true, "{ende}");

    // Kein Auftrag offen: Broker, Event Store und Kennzahlen sagen dasselbe
    {
        let heim = f.x.quelle.heim.lock().expect("heim");
        let b = heim.as_ref().expect("broker zurück");
        assert_eq!(b.befund().offener_job, "-");
        assert!(b.kette.is_none(), "Kette geschlossen");
    }
    let k = f.kennzahlen();
    assert_eq!(k["prueflaeufe"]["gezogen"], 1, "{k}");
    assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
    assert_eq!(k["zuege"]["ohne_ende"], 0, "{k}");
    // Nach dem Ende des Compilers begann kein weiterer Auftrag: Versionsabfrage und Plan, cc1
    let starts =
        f.x.quelle
            .heim
            .lock()
            .expect("heim")
            .as_ref()
            .map(|b| b.starts);
    let kinder = f.x.pruef_tasks();
    assert_eq!(kinder.len(), 1, "{kinder:?}");
    assert_ne!(f.x.zustand(&kinder[0].0), TaskState::Completed);

    // Der nächste Aufruf arbeitet weiter, ohne `broker recover`
    f.x.quelle
        .heim
        .lock()
        .expect("heim")
        .as_mut()
        .expect("broker")
        .mit_gcc();
    f.server
        .aendern(|sk| sk.folge = vec![bauaufruf(), text("Done.")].into());
    let (code, out, err) = f.schritt(&["--frist-s", "86400"]);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    assert!(e["schritt"].get("frist_abgelaufen").is_none(), "{e}");
    let nachher =
        f.x.quelle
            .heim
            .lock()
            .expect("heim")
            .as_ref()
            .map(|b| b.starts);
    let (starts, nachher) = (starts.expect("starts"), nachher.expect("starts"));
    assert!(
        starts < nachher - starts,
        "abgebrochene Kette {starts} Starts, ganze Kette {}",
        nachher - starts
    );
    f.x.kette_ok();
}

/// Frist im Modellaufruf, mit Mitschrift; danach derselbe Schritt in derselben Sitzung.
#[test]
fn frist_im_modellaufruf_und_mitschrift() {
    let f = fall();
    f.server
        .aendern(|sk| sk.folge = vec![w(&f.x.a, "include/c.h", "int c(void);\n"), haengt()].into());
    let mitschrift = pfad(&f.x.a.wurzel.join("mitschrift-1.jsonl"));
    let beginn = Instant::now();
    let (code, out, err) = f.schritt(&["--frist-s", "6", "--mitschrift", &mitschrift]);
    assert_eq!(code, 0, "{err}\n{out}");
    let dauer = beginn.elapsed();
    assert!(
        dauer >= Duration::from_secs(6) && dauer < Duration::from_secs(60),
        "{dauer:?}"
    );
    let e = json_von(&out);
    assert_eq!(e["schritt"]["frist_abgelaufen"], true, "{e}");
    assert_eq!(f.letztes_ende()["frist"], true);
    assert_eq!(f.letztes_ende()["ausgang"], "abgebrochen");
    assert_eq!(f.x.zustand("wf.schritt-s1"), TaskState::Running);
    assert_eq!(chat_anfragen(&f.server).len(), 2);

    // Jede Zeile eine Nachricht in der Form von `goose run --output-format stream-json`
    let zeilen: Vec<Value> = std::fs::read_to_string(&mitschrift)
        .expect("mitschrift")
        .lines()
        .map(|z| serde_json::from_str(z).expect("json"))
        .collect();
    assert!(zeilen.len() >= 2, "{zeilen:?}");
    let sitzung = f.letztes_ende()["session_id"].clone();
    for z in &zeilen {
        assert_eq!(z["type"], "message", "{z}");
        assert_eq!(z["session_id"], sitzung, "{z}");
        assert!(z["message"]["content"].is_array(), "{z}");
    }
    let art = |n: usize| zeilen[n]["message"]["content"][0]["type"].clone();
    assert_eq!(art(0), "toolRequest", "{}", zeilen[0]);
    assert!(
        zeilen
            .iter()
            .any(|z| z["message"]["content"][0]["type"] == "toolResponse"),
        "{zeilen:?}"
    );

    // Dieselbe Datei nicht noch einmal: abgelehnt vor dem Zug
    let vorher = (f.x.a.anzahl_ereignisse(), f.x.starts());
    let (code, _, err) = f.schritt(&["--mitschrift", &mitschrift]);
    assert_eq!(code, 1);
    assert!(err.contains("--mitschrift"), "{err}");
    assert_eq!((f.x.a.anzahl_ereignisse(), f.x.starts()), vorher);

    f.server
        .aendern(|sk| sk.folge = vec![bauaufruf(), text("Done.")].into());
    let zweite = pfad(&f.x.a.wurzel.join("mitschrift-2.jsonl"));
    let (code, out, err) = f.schritt(&["--mitschrift", &zweite]);
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(json_von(&out)["schritt"]["zustand"], "COMPLETED", "{out}");
    assert_eq!(f.letztes_ende()["session_id"], sitzung, "dieselbe Sitzung");
    let t = std::fs::read_to_string(&zweite).expect("mitschrift");
    assert!(t.lines().any(|z| z.contains("\"text\":\"Done.\"")), "{t}");
    f.x.kette_ok();
}

/// Ungültige Angaben: abgelehnt vor dem Zug, nichts verändert, für `zug` und `schritt`.
#[test]
fn ungueltige_frist_und_mitschrift() {
    let f = fall();
    let im_ordner = pfad(&f.x.a.proj.join("mitschrift.jsonl"));
    let darunter = pfad(&f.x.a.proj.join("src").join("m.jsonl"));
    let ohne_ordner = pfad(&f.x.a.wurzel.join("fehlt").join("m.jsonl"));
    let vorher = (f.x.a.anzahl_ereignisse(), f.x.starts());
    let ordner = pfad(&f.x.a.proj);
    for (option, angabe, teil) in [
        ("--frist-s", "0", "1 to 86400"),
        ("--frist-s", "86401", "1 to 86400"),
        ("--frist-s", "-1", "1 to 86400"),
        ("--frist-s", "1.5", "1 to 86400"),
        ("--mitschrift", im_ordner.as_str(), "working directory"),
        ("--mitschrift", darunter.as_str(), "working directory"),
        ("--mitschrift", ohne_ordner.as_str(), "--mitschrift"),
        ("--mitschrift", f.x.a.db.as_str(), "--mitschrift"),
    ] {
        let (code, out, err) = f.schritt(&[option, angabe]);
        assert_eq!(code, 1, "schritt {option} {angabe}: {out}");
        assert!(err.contains(teil), "schritt {option} {angabe}: {err}");
        let mut zug = f.x.a.zug_args("t1", &f.x.a.session, &ordner);
        zug.extend([option, angabe]);
        let (code, out, err) = rufen(&zug);
        assert_eq!(code, 1, "zug {option} {angabe}: {out}");
        assert!(err.contains(teil), "zug {option} {angabe}: {err}");
    }
    assert_eq!((f.x.a.anzahl_ereignisse(), f.x.starts()), vorher);
    assert!(chat_anfragen(&f.server).is_empty(), "kein Modellaufruf");
    assert!(!f.x.a.proj.join("mitschrift.jsonl").exists());
    f.x.kette_ok();
}

/// `zug` mit Frist: der Zug der gewöhnlichen Aufgabe endet, der nächste geht weiter.
#[test]
fn frist_im_ausfuehrungszug() {
    let f = fall();
    f.server.aendern(|sk| sk.folge = vec![haengt()].into());
    let ordner = pfad(&f.x.a.proj);
    let mitschrift = pfad(&f.x.a.wurzel.join("zug.jsonl"));
    let mut args = f.x.a.zug_args("t1", &f.x.a.session, &ordner);
    args.extend(["--frist-s", "4"]);
    let (code, out, err) = rufen(&args);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["frist_abgelaufen"], true, "{e}");
    assert_eq!(e["zustand"], "RUNNING", "{e}");
    assert!(e["meldung"]
        .as_str()
        .expect("meldung")
        .contains("--frist-s"));
    assert_eq!(f.letztes_ende()["ausgang"], "abgebrochen");
    f.server
        .aendern(|sk| sk.folge = vec![text("Hello.")].into());
    let mut args = f.x.a.zug_args("t1", &f.x.a.session, &ordner);
    args.extend(["--mitschrift", &mitschrift]);
    let (code, out, err) = rufen(&args);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert!(e.get("frist_abgelaufen").is_none(), "{e}");
    assert_eq!(f.letztes_ende().get("frist"), None);
    let t = std::fs::read_to_string(&mitschrift).expect("mitschrift");
    let z: Value = serde_json::from_str(t.lines().next().expect("zeile")).expect("json");
    assert_eq!(z["message"]["content"][0]["text"], json!("Hello."), "{z}");
    f.x.kette_ok();
}
