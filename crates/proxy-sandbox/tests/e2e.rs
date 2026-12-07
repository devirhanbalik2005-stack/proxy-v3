//! End-to-End-Tests: Rust-Harness <-> echter Broker <-> AppContainer (AP 3, Paket 3, Schritt 3.7).
//!
//! Laufen NUR in der Windows-CI (Job `broker-e2e`) mit einem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-sandbox --test e2e -- --ignored --test-threads=1
//! ```
//!
//! Umgebung:
//! * `PSB_E2E_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_E2E_KONFIG`: Broker-Konfiguration mit `programm.testprog` (psb_testprog.exe)
//! * `PSB_ERHOEHT_ERLAUBT=ci`: der CI-Runner laeuft erhoeht
//!
//! Fehlt `PSB_E2E_BROKER`, meldet jeder Test "NICHT AUSGEFUEHRT" und endet ohne Pruefung; die CI
//! prueft deshalb ausdruecklich, dass die Variable gesetzt ist. Alle Faelle laufen nacheinander in
//! einem Test, weil sich alle Broker dasselbe Journal teilen (ein Broker zur Zeit).
#![cfg(windows)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_sandbox::client::SandboxFehler;
use proxy_sandbox::harness::{im_sandbox_ausfuehren, BrokerInfo, Lauf};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_sandbox::protokoll::{
    Abbruch, Ende, FehlerCode, Grenzen, JobId, Modus, OffenerZustand, Programmname, StartAuftrag,
    Warten, Zustand, ZustandErgebnis,
};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

fn umgebung() -> Option<BrokerStart> {
    let exe = std::env::var_os("PSB_E2E_BROKER")?;
    let konfig = std::env::var_os("PSB_E2E_KONFIG").expect("PSB_E2E_KONFIG fehlt");
    Some(BrokerStart {
        exe: PathBuf::from(exe),
        konfig: PathBuf::from(konfig),
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
        start_frist: Duration::from_secs(20),
    })
}

fn prog() -> Programmname {
    Programmname::neu("testprog").expect("name")
}

fn auftrag(argv: &[&str], grenzen: Option<Grenzen>, warten: Warten) -> StartAuftrag {
    StartAuftrag {
        job_id: JobId::zufaellig().expect("zufall"),
        approval_id: "e2e".into(),
        programm: prog(),
        argv: argv.iter().map(|s| (*s).to_string()).collect(),
        grenzen,
        warten,
    }
}

fn code(e: &SandboxFehler) -> Option<FehlerCode> {
    e.broker_code()
}

/// Wartet bis `beendet` (hoechstens `sekunden`).
fn bis_beendet<T: proxy_sandbox::client::Transport>(
    c: &mut proxy_sandbox::client::Client<T>,
    job: &JobId,
    sekunden: u32,
) -> ZustandErgebnis {
    for _ in 0..sekunden.div_ceil(5) {
        let z = c.wait(job, 5000).expect("wait");
        if z.zustand == Zustand::Beendet {
            return z;
        }
    }
    panic!("Auftrag nicht in {sekunden} s beendet");
}

/// Startet, wartet, liest die Ausgabe und gibt frei.
fn lauf_text(
    c: &mut proxy_sandbox::client::Client<proxy_sandbox::launcher::PipeTransport>,
    a: &StartAuftrag,
) -> (proxy_sandbox::protokoll::Ergebnis, String) {
    let z = c.start(a).expect("start");
    assert_eq!(z.zustand, Zustand::Laeuft);
    let z = bis_beendet(c, &a.job_id, 60);
    let erg = z.ergebnis.expect("ergebnis");
    let aus = c.ausgabe(&a.job_id).expect("ausgabe");
    let z = c.release(&a.job_id).expect("release");
    assert_eq!(z.zustand, Zustand::Freigegeben);
    (erg, String::from_utf8(aus.daten).expect("utf-8"))
}

#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer (Job broker-e2e)"]
fn broker_e2e() {
    let Some(start) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_E2E_BROKER nicht gesetzt");
        return;
    };

    // --- E2E-01: Start, hello, Allowlist ----------------------------------------------------
    let broker = Broker::starten(&start).expect("Broker startet");
    let (mut c, hello) = broker.verbinden().expect("verbinden");
    assert_eq!(hello.proto, 1);
    assert_eq!(hello.modus, Modus::Bereit, "Journal ist sauber");
    assert_eq!(hello.programme, vec![prog()]);
    println!("E2E-01 ok: hello, broker {}", hello.broker);

    // --- E2E-02: echo und Quoting der Argumente --------------------------------------------
    let (erg, text) = lauf_text(
        &mut c,
        &auftrag(&["echo", "hallo", "welt"], None, Warten::Hauptprozess),
    );
    assert_eq!(erg.ende, Ende::Normal);
    assert_eq!(erg.exit_code, 0);
    assert_eq!(text.trim_end(), "hallo welt");
    let schwierig = [
        "argv",
        "",
        "mit leer",
        "a\"b",
        "ende\\",
        "\\\\\"x",
        "& | ^ % !",
        "\u{e4}\u{f6}\u{fc}\u{df}\u{20ac}",
    ];
    let (erg, text) = lauf_text(&mut c, &auftrag(&schwierig, None, Warten::Hauptprozess));
    assert_eq!(erg.ende, Ende::Normal);
    let soll: String = schwierig[1..].iter().map(|a| format!("[{a}]\n")).collect();
    assert_eq!(
        text.replace("\r\n", "\n"),
        soll,
        "Argumente kommen unveraendert an"
    );
    println!("E2E-02 ok: echo und Quoting");

    // --- E2E-03: Exit-Code -----------------------------------------------------------------
    let (erg, _) = lauf_text(
        &mut c,
        &auftrag(&["exit", "42"], None, Warten::Hauptprozess),
    );
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 42));
    println!("E2E-03 ok: exit_code 42");

    // --- E2E-04: BUSY bei zweitem Start, E_DUPLICATE, E_PATH, E_LIMIT --------------------------
    let lang = auftrag(&["schlafen", "20000"], None, Warten::Hauptprozess);
    c.start(&lang).expect("start lang");
    let zweit = c
        .start(&auftrag(&["echo", "x"], None, Warten::Hauptprozess))
        .expect_err("zweiter Start");
    assert_eq!(code(&zweit), Some(FehlerCode::Busy), "{zweit}");
    assert!(c.verbunden(), "BUSY trennt nicht");
    let z = c.cancel(&lang.job_id).expect("cancel");
    assert!(matches!(z.zustand, Zustand::BrichtAb | Zustand::Beendet));
    let z = bis_beendet(&mut c, &lang.job_id, 30);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!((erg.ende, erg.abbruch), (Ende::Abbruch, Abbruch::Auftrag));
    assert!(erg.wall_ms < 15000, "Abbruch wirkt sofort");
    c.release(&lang.job_id).expect("release");
    let dup = c.start(&lang).expect_err("gleiche job_id");
    assert_eq!(code(&dup), Some(FehlerCode::Duplicate), "{dup}");
    let mut fremd = auftrag(&["x"], None, Warten::Hauptprozess);
    fremd.programm = Programmname::neu("cmd").expect("name");
    let e = c.start(&fremd).expect_err("nicht in der Allowlist");
    assert_eq!(code(&e), Some(FehlerCode::Path), "{e}");
    let zu_viel = Grenzen {
        prozesse: Some(64),
        ..Grenzen::default()
    };
    let e = c
        .start(&auftrag(&["echo"], Some(zu_viel), Warten::Hauptprozess))
        .expect_err("ueber der Obergrenze");
    assert_eq!(code(&e), Some(FehlerCode::Limit), "{e}");
    println!("E2E-04 ok: BUSY, Abbruch, E_DUPLICATE, E_PATH, E_LIMIT");

    // --- E2E-05: Wandzeit ------------------------------------------------------------------
    let wz = Grenzen {
        wandzeit_ms: Some(1500),
        ..Grenzen::default()
    };
    let (erg, _) = lauf_text(
        &mut c,
        &auftrag(&["schleife"], Some(wz), Warten::Hauptprozess),
    );
    assert_eq!(erg.ende, Ende::Wandzeit);
    assert!(erg.alle_beendet);
    println!("E2E-05 ok: Wandzeit nach {} ms", erg.wall_ms);

    // --- E2E-06: Ausgabe ueber 64 KiB wird gekuerzt, Pruefsumme stimmt ------------------------
    let a = auftrag(&["ausgabe", "70000"], None, Warten::Hauptprozess);
    c.start(&a).expect("start");
    let z = bis_beendet(&mut c, &a.job_id, 60);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!(erg.ausgabe_erzeugt, 70000);
    assert_eq!(erg.ausgabe_gespeichert, 65536);
    assert!(erg.ausgabe_gekuerzt);
    let aus = c.ausgabe(&a.job_id).expect("ausgabe (prueft SHA-256)");
    assert_eq!(aus.daten.len(), 65536);
    assert!(aus.gekuerzt);
    assert!(aus.daten.iter().all(|&b| b == b'x'));
    c.release(&a.job_id).expect("release");
    println!("E2E-06 ok: Ausgabe gekuerzt");

    // --- E2E-07: Verbindungsverlust bricht ab (PE-2) ------------------------------------------
    let a = auftrag(&["schlafen", "20000"], None, Warten::Hauptprozess);
    c.start(&a).expect("start");
    drop(c);
    let (mut c, hello) = broker.verbinden().expect("neu verbinden");
    assert_eq!(hello.modus, Modus::Bereit);
    let z = bis_beendet(&mut c, &a.job_id, 30);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!(
        (erg.ende, erg.abbruch),
        (Ende::Abbruch, Abbruch::Verbindung)
    );
    c.release(&a.job_id).expect("release");
    println!("E2E-07 ok: Abbruch bei Verbindungsverlust");

    // --- E2E-08: geordnetes Ende ueber stdin ---------------------------------------------------
    drop(c);
    let status = broker
        .beenden(Duration::from_secs(10))
        .expect("geordnetes Ende");
    assert!(status.success(), "Broker endet mit 0: {status:?}");
    println!("E2E-08 ok: geordnetes Ende");

    // --- E2E-09: Absturz waehrend eines Auftrags -> recovery, keine Wiederholung ---------------
    let broker = Broker::starten(&start).expect("Broker startet");
    let (mut c, hello) = broker.verbinden().expect("verbinden");
    assert_eq!(hello.modus, Modus::Bereit);
    let offen = auftrag(&["schlafen", "20000"], None, Warten::Hauptprozess);
    c.start(&offen).expect("start");
    drop(c);
    broker.hart_beenden().expect("hart beenden");
    let broker = Broker::starten(&start).expect("Broker startet nach Absturz");
    let (mut c, hello) = broker.verbinden().expect("verbinden");
    assert_eq!(hello.modus, Modus::Recovery);
    assert_eq!(hello.offener_job.as_ref(), Some(&offen.job_id));
    assert_eq!(hello.offener_zustand, Some(OffenerZustand::Gestartet));
    let e = c
        .start(&auftrag(&["echo", "x"], None, Warten::Hauptprozess))
        .expect_err("kein Start in recovery");
    assert_eq!(code(&e), Some(FehlerCode::Recovery), "{e}");
    let r = c
        .recover(&offen.job_id, "E2E: Absturz absichtlich ausgeloest")
        .expect("recover");
    assert_eq!(r.modus, Modus::Bereit);
    let e = c.start(&offen).expect_err("offene job_id bleibt gesperrt");
    assert_eq!(code(&e), Some(FehlerCode::Duplicate), "{e}");
    println!("E2E-09 ok: recovery, keine automatische Wiederholung");

    // --- E2E-10: Harness-Lauf ueber den Task-Manager -----------------------------------------
    let d = tempfile::tempdir().expect("tempdir");
    let mut tm = TaskManager::new(Store::open(&d.path().join("t.db")).expect("store")).expect("tm");
    bis_ready(&mut tm, "e2e-1");
    let lauf = Lauf {
        job_id: JobId::zufaellig().expect("zufall"),
        programm: prog(),
        argv: vec!["echo".into(), "harness".into()],
        grenzen: None,
        warten: Warten::Job,
        max_dauer: Duration::from_secs(60),
    };
    let info = BrokerInfo {
        version: hello.broker.clone(),
        konfig_sha256: hello.konfig_sha256.as_str().to_string(),
    };
    let bericht = im_sandbox_ausfuehren(
        &mut tm,
        "e2e-1",
        &mut c,
        &lauf,
        &info,
        &AtomicBool::new(false),
    )
    .expect("Lauf");
    assert_eq!(bericht.endzustand, TaskState::Validating);
    assert_eq!(bericht.ergebnis.ende, Ende::Normal);
    assert_eq!(
        String::from_utf8_lossy(&bericht.ausgabe.daten).trim_end(),
        "harness"
    );
    assert_eq!(tm.get("e2e-1").expect("task").state, TaskState::Validating);
    println!("E2E-10 ok: Harness-Lauf -> VALIDATING");

    // --- E2E-11: falsches Token -> E_AUTH, Broker endet -----------------------------------------
    drop(c);
    let mut roh = broker.verbinden_ohne_hello().expect("verbinden");
    let e = roh.hello(&"0".repeat(64)).expect_err("falsches Token");
    assert_eq!(code(&e), Some(FehlerCode::Auth), "{e}");
    for _ in 0..100 {
        if !broker.laeuft() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!broker.laeuft(), "Broker beendet sich nach E_AUTH");
    println!("E2E-11 ok: E_AUTH beendet den Broker");
}

fn bis_ready(m: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    m.create(id, "e2e", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(
            id,
            s,
            TransitionInput {
                reason: "e2e".into(),
                ..Default::default()
            },
            &sys,
        )
        .expect("transition");
    }
    let a = m.request_approval(id, "e2e", &sys).expect("request");
    m.decide(a.id, true, &Principal::User("ci".into()))
        .expect("grant");
    m.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            reason: "frei".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
}
