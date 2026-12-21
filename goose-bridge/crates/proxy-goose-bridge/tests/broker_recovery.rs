//! AP 4.J-a, J-V4 (Plan `ap4/AP4_4J_PLAN.md`, D-J4, ADR-026): Recovery des Brokers per Befehl.
//!
//! Ein Prüflauf verliert den Broker beim ersten Start eines Programms (Testbroker
//! `verloren_bei_start`, wie ein abgebrochener Prozess: die Startzeile steht im Journal, das Ende
//! nicht); der Prüf-Task geht nach `RECOVERY_REQUIRED`. Jeder Befehl `broker` startet einen neuen
//! Testbroker aus dem Journal (wie ein neuer Prozess, der beim Abgleich eine Zeile `oeffnen`
//! schreibt) und gleicht ihn ab. Die Bestätigung tippt der „Mensch“ dieser Tests nach dem Lesen der
//! Ausgabe (er liest den SHA-256 des Befunds aus der Frage).
//!
//! - KJ-4.1: `broker zeigen` → `broker recover` mit Bestätigung → Broker bereit, Prüf-Task `FAILED`
//!   mit Grund, Freigabe vom Menschen erteilt und verbraucht, Auftrag nicht wiederholt; der nächste
//!   `schritt` setzt den Schritt in seiner Sitzung fort, zieht einen neuen Prüflauf und schließt ab.
//!   Endet ein Prozess zwischen `recover` und dem Schließen des Prüf-Task, holt der nächste
//!   `broker recover` das Schließen ohne neue Frage nach.
//! - KJ-4.2: falsche Bestätigung, keine Eingabe, abgelaufene Frist, zweite Recovery, Freigabe aus
//!   einem früheren Prozess (Befund passt nicht mehr) und eine fremde Freigabe: abgelehnt, nichts
//!   geändert.
//! - KJ-4.3: ohne `--von` oder ohne Standardeingabe abgelehnt, bevor ein Broker startet.
//! - KJ-4.4: eine Freigabe entscheidet nur ein Mensch (System und Agent abgelehnt).
//!
//! KJ-4.5 (echter Broker, Abbruch des Programms) steht in `e2e_wiederaufnahme.rs` (nur Windows),
//! KJ-4.6 im Architekturtest (`proxy-sandbox/tests/architektur.rs`).
//!
//! Das Modell ist der Skript-Server (**kein Modell**). Nach jedem Fall ist die Hash-Kette gültig.

mod gemeinsam;

use std::sync::atomic::Ordering;
use std::time::Duration;

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::bestaetigung::{bestaetigen, ganzer_hash, rufen_mit_mensch};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{bauaufruf, json_von, laufzeit, pfad, rufen_mit, skript, text, ALIAS};
use proxy_goose_bridge::cli::{BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::wiederaufnahme::{broker_recover, recovery_grund};
use proxy_sandbox::abgleich::{self, freigabe_anfordern, FreigabeArt, Lage, BROKER_AUFGABE};
use proxy_tasks::{Approval, ApprovalStatus, Principal, TaskManager, TaskState};
use serde_json::Value;

const PRUEF: &str = "wf.pruef-1";
const GRUND: &str = "proxy-goose stopped during a check run";

fn broker_args(x: &Ablauf) -> Vec<String> {
    vec![
        "--broker".into(),
        pfad(&x.a.wurzel.join("broker.exe")),
        "--broker-konfig".into(),
        pfad(&x.a.wurzel.join("broker.conf")),
    ]
}

fn angaben(x: &Ablauf) -> BrokerAngaben {
    BrokerAngaben {
        exe: x.a.wurzel.join("broker.exe"),
        konfig: x.a.wurzel.join("broker.conf"),
        pruefling: None,
    }
}

/// `broker recover --db … extra … --broker …`; Exit-Code, Ausgabe, Fehlerausgabe.
fn recover(
    x: &Ablauf,
    extra: &[&str],
    antwort: impl FnMut(&str) -> Option<String>,
) -> (i32, String, String) {
    let mut a: Vec<String> = vec![
        "broker".into(),
        "recover".into(),
        "--db".into(),
        x.a.db.clone(),
    ];
    a.extend(extra.iter().map(|s| (*s).to_owned()));
    a.extend(broker_args(x));
    rufen_mit_mensch(&a, &x.quelle, antwort)
}

fn mit_von(extra: &[&'static str]) -> Vec<&'static str> {
    let mut v = vec!["--von", "alice", "--grund", GRUND];
    v.extend_from_slice(extra);
    v
}

fn zeigen(x: &Ablauf) -> Value {
    let mut a: Vec<String> = vec![
        "broker".into(),
        "zeigen".into(),
        "--db".into(),
        x.a.db.clone(),
    ];
    a.extend(broker_args(x));
    let v: Vec<&str> = a.iter().map(String::as_str).collect();
    let (code, out, err) = rufen_mit(&v, &x.quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    json_von(&out)
}

/// Alle Freigaben im Event Store (fortlaufende Ids ab 1).
fn alle_freigaben(tm: &TaskManager) -> Vec<Approval> {
    (1..).map_while(|id| tm.approval(id).ok()).collect()
}

/// Freigaben des Brokers (Id, Status).
fn broker_freigaben(x: &Ablauf) -> Vec<(i64, ApprovalStatus)> {
    x.a.tm(|tm| {
        alle_freigaben(tm)
            .into_iter()
            .filter(|a| a.task_id == BROKER_AUFGABE)
            .map(|a| (a.id, a.status))
            .collect()
    })
}

/// Workflow mit einem Schritt; der erste Prüflauf verliert den Broker beim ersten Start.
fn verloren(server: &Skriptserver) -> Ablauf {
    let x = Ablauf::neu(
        server.port,
        plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
        Some((4, 3_600_000)),
    );
    x.quelle
        .heim
        .lock()
        .expect("heim")
        .as_mut()
        .expect("broker")
        .verloren_bei_start = Some(1);
    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n"), bauaufruf()].into()
    });
    let (code, out, err) = x.schritt_mit("2");
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(x.zustand(PRUEF), TaskState::RecoveryRequired);
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Running);
    x
}

/// Nichts geändert: Prüf-Task offen, Broker weiter mit offenem Auftrag, keine Recovery.
fn unveraendert(x: &Ablauf) {
    assert_eq!(x.zustand(PRUEF), TaskState::RecoveryRequired);
    assert!(x.a.ereignisse("sandbox.recover").is_empty());
    assert_eq!(zeigen(x)["lage"], "recovery");
}

/// KJ-4.1
#[test]
fn kj_4_1_recovery_und_fortsetzung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);

    let z = zeigen(&x);
    assert_eq!(z["lage"], "recovery", "{z}");
    let job = z["job_id"].as_str().expect("job").to_owned();
    assert_eq!(z["pruefauftrag"]["pruef_task"], PRUEF, "{z}");
    assert_eq!(z["pruefauftrag"]["zustand"], "RECOVERY_REQUIRED", "{z}");
    assert_eq!(z["pruefauftrag"]["workflow"], "wf", "{z}");
    assert_eq!(
        z["pruefauftrag"]["schritte_laufend"][0], "wf.schritt-s1",
        "{z}"
    );
    assert_eq!(z["befund_sha256"].as_str().map(str::len), Some(64), "{z}");

    let (code, out, err) = recover(&x, &mit_von(&[]), bestaetigen);
    assert_eq!(code, 0, "{err}\n{out}");
    assert!(err.contains(&job) && err.contains(PRUEF), "{err}");
    let e = json_von(&out);
    assert_eq!(e["lage"], "bereit", "{e}");
    assert_eq!(e["job_id"], job.as_str(), "{e}");
    assert_eq!(e["pruefauftrag"]["zustand"], "FAILED", "{e}");
    let id = e["approval_id"].as_i64().expect("id");

    // Freigabe vom Menschen erteilt, vom Broker verbraucht; Grund am Prüf-Task
    assert_eq!(
        broker_freigaben(&x).last(),
        Some(&(id, ApprovalStatus::Consumed))
    );
    let entschieden = x.a.ereignisse("approval.decided");
    let d = entschieden
        .iter()
        .find(|p| p["approval_id"] == id)
        .expect("entschieden");
    assert_eq!(d["by"]["type"], "user", "{d}");
    assert_eq!(d["by"]["name"], "alice", "{d}");
    let grund = x.a.tm(|tm| {
        tm.store()
            .task_events(PRUEF)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "task.transition")
            .map(|e| e.payload_value().expect("payload"))
            .next_back()
            .expect("transition")
    });
    assert_eq!(grund["to"], "FAILED");
    assert_eq!(grund["input"]["reason"], recovery_grund(id));
    // der Auftrag wurde nie wiederholt: genau eine Startzeile im Journal
    let journal = x
        .quelle
        .heim
        .lock()
        .expect("heim")
        .as_ref()
        .expect("broker")
        .zeilen
        .clone();
    let starts = journal
        .iter()
        .filter(|z| z.contains("\"art\":\"start\"") && z.contains(&job))
        .count();
    assert_eq!(starts, 1);
    assert!(journal
        .iter()
        .any(|z| z.contains("\"art\":\"recover\"") && z.contains(&job)));

    // der Schritt läuft in seiner Sitzung weiter und schließt mit einem neuen Prüflauf ab
    server.aendern(|sk| sk.folge = vec![text("Done.")].into());
    let s = x.schritt();
    assert_eq!(s["schritt"]["zustand"], "COMPLETED", "{s}");
    assert_eq!(s["schritt"]["sitzung_neu"], false, "{s}");
    assert_eq!(s["schritt"]["gezogen"], false, "{s}");
    assert_eq!(x.zustand("wf"), TaskState::Completed);
    assert_eq!(x.pruef_tasks().len(), 2, "{:?}", x.pruef_tasks());

    // KJ-4.2 (zweite Recovery): nichts mehr offen
    let (code, _, err) = recover(&x, &mit_von(&[]), bestaetigen);
    assert_eq!(code, 1);
    assert!(err.contains("nothing to recover"), "{err}");
    x.kette_ok();
}

/// KJ-4.2: falsche Bestätigung, keine Eingabe, abgelaufene Frist: Freigabe zurückgezogen, nichts
/// geändert. Danach gelingt die Recovery mit richtiger Bestätigung.
#[test]
fn kj_4_2_ohne_gueltige_bestaetigung_aendert_sich_nichts() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);

    let (code, _, err) = recover(&x, &mit_von(&[]), |_| Some("0123456789abcdef".into()));
    assert_eq!(code, 1);
    assert!(err.contains("does not match"), "{err}");
    unveraendert(&x);
    let (code, _, err) = recover(&x, &mit_von(&[]), |_| None);
    assert_eq!(code, 1);
    assert!(err.contains("does not match"), "{err}");
    unveraendert(&x);
    let (code, _, err) = recover(&x, &mit_von(&["--frist-s", "1"]), |f| {
        std::thread::sleep(Duration::from_millis(1_200));
        bestaetigen(f)
    });
    assert_eq!(code, 1);
    assert!(
        err.contains("time for the confirmation has passed"),
        "{err}"
    );
    unveraendert(&x);
    let f = broker_freigaben(&x);
    assert_eq!(f.len(), 4, "Genesis und drei Versuche: {f:?}");
    assert!(
        f[1..].iter().all(|(_, s)| *s == ApprovalStatus::Cancelled),
        "{f:?}"
    );

    // der ganze SHA-256 gilt auch als Bestätigung
    let (code, out, err) = recover(&x, &mit_von(&[]), ganzer_hash);
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(x.zustand(PRUEF), TaskState::Failed);
    x.kette_ok();
}

/// KJ-4.2: Eine Freigabe, die in einem früheren Prozess angefordert und erteilt wurde, passt nach
/// einem Neustart des Brokers nicht mehr zum Befund (Zeile `oeffnen`): der Broker lehnt ab, nichts
/// ändert sich. Ebenso eine fremde Freigabe (die des Arbeitsplans).
#[test]
fn kj_4_2_freigabe_aus_frueherem_prozess_und_fremde_freigabe() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);
    let mensch = Principal::User("alice".into());
    let alt = x.a.tm(|tm| {
        let b = x.quelle.abgleichen(&angaben(&x), tm).expect("abgleichen");
        let Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } = b.lage().clone()
        else {
            panic!("recovery erwartet");
        };
        let a = freigabe_anfordern(
            tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(job_id),
            Duration::from_secs(600),
        )
        .expect("anfordern");
        tm.decide(a.id, true, &mensch).expect("erteilen");
        a.id
    });
    let fremd = x.a.tm(|tm| {
        alle_freigaben(tm)
            .into_iter()
            .find(|a| a.task_id == "wf" && a.status == ApprovalStatus::Granted)
            .expect("Freigabe des Arbeitsplans")
            .id
    });
    for (id, warum) in [
        (alt, "befund_sha256 passt nicht"),
        (fremd, "keine erteilte Broker-Freigabe"),
    ] {
        let r = x.a.tm(|tm| {
            let mut b = x.quelle.abgleichen(&angaben(&x), tm).expect("abgleichen");
            broker_recover(tm, b.dienst(), id, GRUND)
        });
        let e = r.expect_err("abgelehnt");
        assert!(e.contains(warum), "{id}: {e}");
        unveraendert(&x);
    }
    assert!(broker_freigaben(&x).contains(&(alt, ApprovalStatus::Granted)));
    x.kette_ok();
}

/// KJ-4.1 (Abbruch zwischen `recover` und dem Schließen des Prüf-Task): Der Broker hat den
/// Auftrag mit der Freigabe eines Menschen abgeschlossen, der Prüf-Task blieb `RECOVERY_REQUIRED`.
/// `broker recover` fragt dann nicht erneut, sondern schließt den Prüf-Task mit dem Grund der
/// erteilten Freigabe; danach ist nichts mehr offen.
#[test]
fn kj_4_1_pruef_task_nach_abbruch_nachgeholt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);
    let id = x.a.tm(|tm| {
        let mut b = x.quelle.abgleichen(&angaben(&x), tm).expect("abgleichen");
        let Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } = b.lage().clone()
        else {
            panic!("recovery erwartet");
        };
        let a = freigabe_anfordern(
            tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(job_id),
            Duration::from_secs(600),
        )
        .expect("anfordern");
        tm.decide(a.id, true, &Principal::User("alice".into()))
            .expect("erteilen");
        let l = abgleich::recover(tm, b.dienst(), a.id, GRUND).expect("recover");
        assert_eq!(l, Lage::Bereit);
        a.id
    });
    assert_eq!(x.zustand(PRUEF), TaskState::RecoveryRequired);

    let (code, out, err) = recover(&x, &mit_von(&[]), |frage| {
        panic!("keine neue Frage erwartet: {frage}")
    });
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["lage"], "bereit", "{e}");
    assert_eq!(e["nachgeholt"][0]["pruef_task"], PRUEF, "{e}");
    assert_eq!(e["nachgeholt"][0]["zustand"], "FAILED", "{e}");
    assert_eq!(x.zustand(PRUEF), TaskState::Failed);
    let grund = x.a.tm(|tm| {
        tm.store()
            .task_events(PRUEF)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "task.transition")
            .map(|e| e.payload_value().expect("payload"))
            .next_back()
            .expect("transition")
    });
    assert_eq!(grund["input"]["reason"], recovery_grund(id));
    assert_eq!(broker_freigaben(&x).len(), 2, "keine neue Freigabe");

    let (code, _, err) = recover(&x, &mit_von(&[]), bestaetigen);
    assert_eq!(code, 1);
    assert!(err.contains("nothing to recover"), "{err}");
    x.kette_ok();
}

/// KJ-4.3: Ohne `--von` oder ohne Standardeingabe wird `broker recover` abgelehnt, bevor ein
/// Broker startet oder eine Freigabe entsteht.
#[test]
fn kj_4_3_ohne_menschen_abgelehnt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);
    let starts = x.quelle.starts.load(Ordering::SeqCst);
    let freigaben = broker_freigaben(&x);
    let (code, _, err) = recover(&x, &["--grund", GRUND], bestaetigen);
    assert_eq!(code, 1);
    assert!(err.contains("--von is required"), "{err}");
    let (code, _, err) = recover(&x, &["--von", " ", "--grund", GRUND], bestaetigen);
    assert_eq!(code, 1);
    assert!(err.contains("1 to 64 characters"), "{err}");
    // ohne Standardeingabe (`run_mit`)
    let mut a: Vec<String> = vec![
        "broker".into(),
        "recover".into(),
        "--db".into(),
        x.a.db.clone(),
    ];
    a.extend(mit_von(&[]).iter().map(|s| (*s).to_owned()));
    a.extend(broker_args(&x));
    let v: Vec<&str> = a.iter().map(String::as_str).collect();
    let (code, _, err) = rufen_mit(&v, &x.quelle);
    assert_eq!(code, 1);
    assert!(err.contains("standard input"), "{err}");
    assert_eq!(
        x.quelle.starts.load(Ordering::SeqCst),
        starts,
        "kein Broker gestartet"
    );
    assert_eq!(
        broker_freigaben(&x),
        freigaben,
        "keine Freigabe angefordert"
    );
    unveraendert(&x);
    x.kette_ok();
}

/// KJ-4.4: Eine Freigabe des Brokers entscheidet nur ein Mensch: System und Agent werden
/// abgelehnt, die Freigabe bleibt offen.
#[test]
fn kj_4_4_freigabe_nur_durch_menschen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = verloren(&server);
    x.a.tm(|tm| {
        let b = x.quelle.abgleichen(&angaben(&x), tm).expect("abgleichen");
        let Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        } = b.lage().clone()
        else {
            panic!("recovery erwartet");
        };
        let a = freigabe_anfordern(
            tm,
            &befund,
            &befund_sha256,
            FreigabeArt::Recover(job_id),
            Duration::from_secs(600),
        )
        .expect("anfordern");
        for p in [Principal::System, Principal::Agent("coder".into())] {
            assert!(tm.decide(a.id, true, &p).is_err(), "{p:?}");
        }
        assert_eq!(
            tm.approval(a.id).expect("approval").status,
            ApprovalStatus::Pending
        );
    });
    unveraendert(&x);
    x.kette_ok();
}
