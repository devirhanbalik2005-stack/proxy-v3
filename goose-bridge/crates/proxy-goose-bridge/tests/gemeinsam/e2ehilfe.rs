//! Hilfen der Windows-E2E des Arbeitsplans (AP 4.I, I-V9; AP 4.I-b, I-V13): echter Broker über den
//! Launcher, frisches Journal mit der Freigabe eines Menschen, Event Store lesen.

use std::path::{Path, PathBuf};
use std::time::Duration;

use proxy_goose_bridge::planung::WERKZEUG_VOLL;
use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_tasks::{TaskManager, TaskState};
use serde_json::{json, Value};

use super::pruefaufbau::{mensch, schreiben};
use super::skriptserver::Chat;

pub struct Umgebung {
    pub exe: PathBuf,
    pub konfig: PathBuf,
    pub erhoeht: bool,
}

/// `PSB_GCC_BROKER` und die Broker-Konfiguration aus der Variablen `konfig` (eigenes, leeres
/// `zustand_basis` je Test: frisches Journal); `None`, wenn eine fehlt.
pub fn umgebung(konfig: &str) -> Option<Umgebung> {
    Some(Umgebung {
        exe: PathBuf::from(std::env::var_os("PSB_GCC_BROKER")?),
        konfig: PathBuf::from(std::env::var_os(konfig)?),
        erhoeht: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
    })
}

pub fn tm<T>(db: &Path, f: impl FnOnce(&mut TaskManager) -> T) -> T {
    let mut ablage = proxy_sandbox::ablage::oeffnen(db).expect("ablage");
    f(ablage.tm())
}

pub fn ereignisse(db: &Path, art: &str) -> Vec<Value> {
    tm(db, |tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == art)
            .map(|e| e.payload_value().expect("payload"))
            .collect()
    })
}

pub fn zustand(db: &Path, task: &str) -> TaskState {
    tm(db, |tm| tm.get(task).expect("task").state)
}

/// Einmalig, mit der Freigabe eines Menschen: Journal des Brokers anlegen (Genesis) und mit dem
/// Event Store abgleichen (wie `e2e_zug.rs`). Danach endet der Broker; `schritt` startet ihn
/// selbst. Liefert, woran der Prüfplan gebunden wird.
pub fn journal_mit_freigabe(db: &Path, u: &Umgebung) -> (BrokerInfo, u32) {
    let broker = Broker::starten(&BrokerStart {
        exe: u.exe.clone(),
        konfig: u.konfig.clone(),
        erhoeht_erlaubt_ci: u.erhoeht,
        start_frist: Duration::from_secs(20),
    })
    .expect("Broker startet");
    let (info, tabelle) = tm(db, |tm| {
        let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(tm, &mut c0, broker.token()).expect("Abgleich")
        else {
            panic!("frisches Journal erwartet");
        };
        let f = freigabe_anfordern(
            tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
            Duration::from_secs(600),
        )
        .expect("anfordern");
        tm.decide(f.id, true, &mensch()).expect("erteilen");
        assert_eq!(
            journal_anlegen(tm, &mut c0, f.id).expect("Genesis"),
            Lage::Bereit
        );
        drop(c0);
        let anker = anker_lesen(tm).expect("anker").expect("Anker");
        let (client, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
        (
            BrokerInfo {
                version: hello.broker.clone(),
                konfig_sha256: hello.konfig_sha256.as_str().to_owned(),
            },
            client.garantien().tabelle_version,
        )
    });
    broker
        .beenden(Duration::from_secs(10))
        .expect("Broker endet");
    (info, tabelle)
}

/// Einreichung eines Arbeitsplans im PLAN-Zug.
pub fn einreichen(p: Value) -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({ "plan": p }))),
        ..Chat::default()
    }
}

/// Projekt mit zwei Quellen und einem Header (baut mit `-std=c11 -Wall -Iinclude`).
pub fn projekt(wurzel: &Path) -> PathBuf {
    let proj = wurzel.join("proj");
    schreiben(
        &proj,
        "src/a.c",
        "#include \"a.h\"\nint a(void){return 1;}\n",
    );
    schreiben(&proj, "src/b.c", "int b(void){return 2;}\n");
    schreiben(&proj, "include/a.h", "int a(void);\n");
    proj
}
