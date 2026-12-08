//! Abnahmelauf AP 3 (B-3): T1 und T2 ueber den Harness, fuer den Zielrechner und die CI.
//!
//! Anders als `e2e.rs` und `e2e_gcc.rs`:
//! * kein roher Client, keine Journal-Manipulation, keine Zeile ohne Absicht: jeder Start laeuft
//!   ueber `gcc_kette_ausfuehren` bzw. `im_sandbox_ausfuehren` (Freigabe, Absicht, Abgleich);
//! * setzt `PSB_ERHOEHT_ERLAUBT` nicht selbst (auf dem Zielrechner ungesetzt lassen; nur die CI
//!   setzt es, weil ihr Runner erhoeht laeuft);
//! * schreibt das Ergebnis je Test als JSON-Zeile (`PASS` / `FAIL` / `NOT_EXECUTED`) nach
//!   `PSB_ABN_ERGEBNIS` und bricht bei einem Fehler nicht ab, sondern scheitert am Ende.
//!
//! Ablauf:
//! * Phase A, Broker mit `PSB_ABN_KONFIG` (GCC-Allowlist): Journal-Genesis nur mit
//!   `PSB_ABN_FREIGABE=ja` (die Person, die den Lauf startet, gibt damit die Genesis frei);
//!   T1: C-Programm in Einzelschritten im Container bauen.
//! * Das gebaute Programm wird nach `PSB_ABN_T2_EXE` geschrieben (Ordner, den der AppContainer nicht
//!   beschreiben darf; das prueft der Broker beim Start, PE-6).
//! * Phase B, Broker mit `PSB_ABN_KONFIG_T2` (zusaetzlich `programm.t2 = PSB_ABN_T2_EXE`), Abgleich
//!   gegen dasselbe Journal; T2: das Programm laeuft im Container und meldet, dass sein Token ein
//!   AppContainer-Token ist.
//! * T0 und T3 bis T11 deckt dieser Lauf nicht ab: NOT_EXECUTED mit Begruendung.
#![cfg(windows)]

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::gcc::{gcc_kette_ausfuehren, GccAuftrag, Sprache, Ziel};
use proxy_sandbox::harness::{im_sandbox_ausfuehren, BrokerInfo, Lauf};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_sandbox::protokoll::{Ende, JobId, Programmname, Warten};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

const T2_QUELLE: &str = r#"#include <windows.h>
#include <stdio.h>
int main(void)
{
    HANDLE t;
    DWORD ist = 0, n = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        return 3;
    }
    if (!GetTokenInformation(t, TokenIsAppContainer, &ist, sizeof ist, &n)) {
        CloseHandle(t);
        return 4;
    }
    CloseHandle(t);
    printf("T2 lauf ok appcontainer=%lu summe=%d\n", (unsigned long)ist, 6 * 7);
    return 0;
}
"#;

struct Ergebnisse {
    zeilen: Vec<String>,
    fehler: Vec<String>,
}

impl Ergebnisse {
    fn eintragen(&mut self, test: &str, ergebnis: &str, detail: &str) {
        let z = serde_json::json!({ "test": test, "ergebnis": ergebnis, "detail": detail });
        println!("ABNAHME {test}: {ergebnis} - {detail}");
        if ergebnis == "FAIL" {
            self.fehler.push(format!("{test}: {detail}"));
        }
        self.zeilen.push(z.to_string());
    }
}

fn pfad(n: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(n).unwrap_or_else(|| panic!("{n} fehlt")))
}

fn start(konfig: PathBuf) -> BrokerStart {
    BrokerStart {
        exe: pfad("PSB_ABN_BROKER"),
        konfig,
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
        start_frist: Duration::from_secs(20),
    }
}

fn mensch() -> Principal {
    Principal::User("abnahme".into())
}

fn info() -> BrokerInfo {
    BrokerInfo {
        version: "abnahme".into(),
        konfig_sha256: "-".into(),
    }
}

fn bis_ready(m: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    m.create(id, "abnahme", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(
            id,
            s,
            TransitionInput {
                reason: "abnahme".into(),
                ..Default::default()
            },
            &sys,
        )
        .expect("transition");
    }
    let a = m.request_approval(id, "abnahme", &sys).expect("request");
    m.decide(a.id, true, &mensch()).expect("grant");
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

#[test]
#[ignore = "Abnahmelauf: nur mit PSB_ABN_* (CI-Wegwerfprofil oder Zielrechner nach Freigabe)"]
fn abnahme_t1_t2() {
    if std::env::var_os("PSB_ABN_BROKER").is_none() {
        println!("NICHT AUSGEFUEHRT - PSB_ABN_BROKER nicht gesetzt");
        return;
    }
    let ergebnis_datei = pfad("PSB_ABN_ERGEBNIS");
    let t2_exe = pfad("PSB_ABN_T2_EXE");
    let mut e = Ergebnisse {
        zeilen: Vec::new(),
        fehler: Vec::new(),
    };
    let db = tempfile::tempdir().expect("tempdir");
    let mut tm =
        TaskManager::new(Store::open(&db.path().join("abnahme.db")).expect("store")).expect("tm");
    let abbruch = AtomicBool::new(false);

    // --- Phase A: Broker mit GCC-Allowlist, Genesis nur mit ausdruecklicher Freigabe ---------
    let broker = Broker::starten(&start(pfad("PSB_ABN_KONFIG"))).expect("Broker A startet");
    let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
    match verbinden(&mut tm, &mut c0, broker.token()).expect("Abgleich") {
        Lage::OhneJournal {
            befund,
            befund_sha256,
        } => {
            assert_eq!(
                std::env::var("PSB_ABN_FREIGABE").as_deref(),
                Ok("ja"),
                "Journal-Genesis braucht PSB_ABN_FREIGABE=ja"
            );
            let a = freigabe_anfordern(
                &mut tm,
                &befund,
                &befund_sha256,
                FreigabeArt::JournalGenesis,
                Duration::from_secs(600),
            )
            .expect("anfordern");
            tm.decide(a.id, true, &mensch()).expect("erteilen");
            assert_eq!(
                journal_anlegen(&mut tm, &mut c0, a.id).expect("Genesis"),
                Lage::Bereit
            );
        }
        Lage::Bereit => {}
        andere => panic!("Abnahme nur mit leerem Testjournal oder Lage Bereit: {andere:?}"),
    }
    drop(c0);
    let anker = anker_lesen(&tm).expect("anker").expect("Anker");
    let (mut c, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
    let programme: Vec<Programmname> = hello.programme.clone();

    // --- T1: C-Programm im Container in Einzelschritten --------------------------------------
    bis_ready(&mut tm, "t1");
    let auftrag = GccAuftrag {
        sprache: Sprache::C,
        dateien: vec![("t2.c".to_owned(), T2_QUELLE.as_bytes().to_vec())],
        quellen: vec!["t2.c".to_owned()],
        optionen: vec!["-O2".to_owned(), "-Wall".to_owned()],
        link_optionen: Vec::new(),
        ziel: Ziel::Programm("t2.exe".to_owned()),
        grenzen: None,
        max_dauer_schritt: Duration::from_secs(150),
        max_dauer_kette: Some(Duration::from_secs(900)),
        gcc_version: Some("15.2.0".to_owned()),
    };
    let exe = match gcc_kette_ausfuehren(
        &mut tm,
        "t1",
        &mut c,
        &auftrag,
        &programme,
        &info(),
        &abbruch,
    ) {
        Ok(r) if r.endzustand == TaskState::Validating && r.ergebnisse.len() == 1 => {
            let (name, daten, sha) = &r.ergebnisse[0];
            e.eintragen(
                "T1",
                "PASS",
                &format!(
                    "GCC {} im Container, {} Einzelschritte, {name} {} Bytes, SHA-256 {}",
                    r.gcc_version,
                    r.schritte.len(),
                    daten.len(),
                    sha.as_str()
                ),
            );
            Some(daten.clone())
        }
        Ok(r) => {
            e.eintragen(
                "T1",
                "FAIL",
                &format!("unerwarteter Endzustand {:?}", r.endzustand),
            );
            None
        }
        Err(f) => {
            e.eintragen("T1", "FAIL", &format!("Kette: {f}"));
            None
        }
    };
    drop(c);
    broker
        .beenden(Duration::from_secs(10))
        .expect("Broker A beendet");

    // --- T2: das gebaute Programm im Container ausfuehren ------------------------------------
    match exe {
        None => e.eintragen("T2", "NOT_EXECUTED", "T1 lieferte kein Programm"),
        Some(daten) => {
            std::fs::write(&t2_exe, &daten).expect("Programm fuer T2 ablegen");
            let broker =
                Broker::starten(&start(pfad("PSB_ABN_KONFIG_T2"))).expect("Broker B startet");
            let mut c = broker.verbinden_ohne_hello().expect("verbinden");
            let lage = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich B");
            assert_eq!(
                lage,
                Lage::Bereit,
                "Journal nach Neustart unveraendert bereit"
            );
            bis_ready(&mut tm, "t2");
            let lauf = Lauf {
                job_id: JobId::zufaellig().expect("zufall"),
                programm: Programmname::neu("t2").expect("name"),
                argv: Vec::new(),
                grenzen: None,
                warten: Warten::Job,
                max_dauer: Duration::from_secs(60),
            };
            match im_sandbox_ausfuehren(&mut tm, "t2", &mut c, &lauf, &info(), &abbruch) {
                Ok(b) => {
                    let text = String::from_utf8_lossy(&b.ausgabe.daten).into_owned();
                    let ok = b.ergebnis.ende == Ende::Normal
                        && b.ergebnis.exit_code == 0
                        && text.trim() == "T2 lauf ok appcontainer=1 summe=42";
                    e.eintragen(
                        "T2",
                        if ok { "PASS" } else { "FAIL" },
                        &format!(
                            "ende {:?} exit {} ausgabe {:?} endzustand {:?}",
                            b.ergebnis.ende,
                            b.ergebnis.exit_code,
                            text.trim(),
                            b.endzustand
                        ),
                    );
                }
                Err(f) => e.eintragen("T2", "FAIL", &format!("Lauf: {f}")),
            }
            drop(c);
            let _ = broker.beenden(Duration::from_secs(10));
        }
    }

    for (t, grund) in [
        ("T0", "Vorbedingungen und Rechte: eigene Pruefung auf dem Zielrechner (AP3_LOKALE_ABNAHME.md)"),
        ("T3", "Netzwerk: nicht in diesem Lauf (Testprogramm noetig)"),
        ("T4", "Schreiben ausserhalb: nicht in diesem Lauf"),
        ("T5", "Lesen geschuetzter Ordner: nicht in diesem Lauf"),
        ("T6", "CPU und Zeit: nicht in diesem Lauf"),
        ("T7", "Speicher: nicht in diesem Lauf"),
        ("T8", "Prozessanzahl: nicht in diesem Lauf"),
        ("T9", "Abbruch des Elternprozesses: nicht in diesem Lauf"),
        ("T10", "Ausgabelimit: nicht in diesem Lauf"),
        ("T11", "Herkunft der Toolchain: Abgleich gegen das Manifest, eigener Schritt"),
    ] {
        e.eintragen(t, "NOT_EXECUTED", grund);
    }

    let mut f = std::fs::File::create(&ergebnis_datei).expect("Ergebnisdatei");
    for z in &e.zeilen {
        writeln!(f, "{z}").expect("schreiben");
    }
    assert!(e.fehler.is_empty(), "Abnahme mit FAIL: {:?}", e.fehler);
    println!("ABNAHME-ENDE ok");
}
