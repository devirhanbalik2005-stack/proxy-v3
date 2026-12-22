//! Externer Killer für Abbruchtests (ADR-014, keine Testhaken im Produktionscode): das Programm
//! `proxy-goose schritt` als eigener Prozess (ohne Broker), hart beendet an einer von außen
//! sichtbaren Stelle. Aus `ablauf_abbruch.rs` (I-V8) hierher verschoben für AP 4.J.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::ablaufhilfe::Ablauf;
use super::skriptserver::Chat;
use super::zughilfe::json_von;

/// Das Programm `proxy-goose` aus diesem Paket.
pub const PROGRAMM: &str = env!("CARGO_BIN_EXE_proxy-goose");

/// Eine Antwort, die erst nach Ende des Tests käme: der Aufruf wartet im Modellaufruf.
pub fn haengt() -> Chat {
    Chat {
        text: "Thinking.".into(),
        verzoegerung: Duration::from_secs(600),
        ..Chat::default()
    }
}

/// Argumente von `schritt` ohne `--broker` und `--broker-konfig`: der eigene Prozess hat keinen
/// Broker (der Testbroker lebt nur im Testprozess).
pub fn ohne_broker(args: Vec<String>) -> Vec<String> {
    let mut aus = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--broker" || a == "--broker-konfig" {
            it.next();
        } else {
            aus.push(a);
        }
    }
    aus
}

pub fn prozess_befehl(x: &Ablauf) -> Command {
    programm(&ohne_broker(x.schritt_args("10")))
}

/// Das Programm `proxy-goose` mit `args`, ohne Standardeingabe.
pub fn programm(args: &[String]) -> Command {
    let mut c = Command::new(PROGRAMM);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

pub fn ausgabe(k: &mut Child) -> String {
    let mut t = String::new();
    if let Some(mut o) = k.stdout.take() {
        let _ = o.read_to_string(&mut t);
    }
    if let Some(mut e) = k.stderr.take() {
        let _ = e.read_to_string(&mut t);
    }
    t
}

/// Startet `proxy-goose schritt` als eigenen Prozess und beendet ihn hart von außen, sobald
/// `stelle` gilt (ADR-014: externer Killer, kein Testhaken).
pub fn abbrechen_bei(x: &Ablauf, stelle: impl Fn() -> bool) {
    befehl_abbrechen_bei(prozess_befehl(x), stelle);
}

/// Wie [`abbrechen_bei`] für einen beliebigen Befehl des Programms (AP 4.K-a).
pub fn befehl_abbrechen_bei(mut befehl: Command, stelle: impl Fn() -> bool) {
    let mut k = befehl.spawn().expect("proxy-goose starten");
    let bis = Instant::now() + Duration::from_secs(180);
    while !stelle() {
        if let Some(st) = k.try_wait().expect("try_wait") {
            panic!(
                "proxy-goose endete vor dem Abbruch ({st}): {}",
                ausgabe(&mut k)
            );
        }
        if Instant::now() > bis {
            let _ = k.kill();
            let _ = k.wait();
            panic!("Abbruchstelle nicht erreicht: {}", ausgabe(&mut k));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    k.kill().expect("kill");
    let st = k.wait().expect("wait");
    assert!(!st.success(), "abgebrochen, nicht beendet: {st}");
}

/// `proxy-goose schritt` als eigener Prozess bis zum Ende: Exit-Code und Ausgabe.
pub fn prozess_bis_ende(x: &Ablauf) -> (i32, Value) {
    let aus = prozess_befehl(x).output().expect("proxy-goose");
    let code = aus.status.code().unwrap_or(-1);
    let text = String::from_utf8_lossy(&aus.stdout).into_owned();
    assert_eq!(code, 0, "{text}\n{}", String::from_utf8_lossy(&aus.stderr));
    (code, json_von(&text))
}

/// Ziehungen je Gegenstand: Workflow-Start (`None`) und Schritte.
pub fn ziehungen_von(x: &Ablauf, schritt: Option<&str>) -> usize {
    x.ziehungen()
        .iter()
        .filter(|e| e["schritt"].as_str() == schritt)
        .count()
}

/// Erfolgreiche Abschlüsse von `task` (Übergänge nach `COMPLETED` oder mit Warnungen).
pub fn abschluesse(x: &Ablauf, task: &str) -> usize {
    x.a.tm(|tm| {
        tm.store()
            .task_events(task)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "task.transition")
            .map(|e| e.payload_value().expect("payload"))
            .filter(|p| p["to"] == "COMPLETED" || p["to"] == "COMPLETED_WITH_WARNINGS")
            .count()
    })
}
