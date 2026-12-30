//! End-to-End-Test des Prüfwegs für Rust (T-1b Schritt 2, ADR-047): Prüfplan mit Rezept für Rust <-> echter
//! Broker ab 0.6.0 <-> AppContainer <-> `rustc` 1.95.0 mit Rust-Paket.
//!
//! Läuft NUR in der Windows-CI (Workflow `Rust-Probe`, Job `pruefweg`) mit einem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-sandbox --test e2e_rust -- --ignored --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_RUST_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_RUST_KONFIG`: Broker-Konfiguration mit `programm.rustc`
//! * `PSB_RUST_ZUSTAND`: sein leerer `zustand_basis`
//! * `PSB_RUST_FAELLE`: Ordner von `rustprobe/faelle.py`
//! * `PSB_RUST_PAKET`: Hash des Rust-Pakets von `rustprobe/paket.py` (liegt im Rust-Ordner)
//! * `PSB_RUST_TEIL`: `<k>/<n>`, jeder `n`-te Fall ab dem `k`-ten (die Jobs teilen sich die Fälle)
//! * `PSB_ERHOEHT_ERLAUBT=ci`
//!
//! RP-1: alle Fälle aus K2 bis K3b wie `cargo check`. RP-2: Dateien im Benutzerprofil und im
//! Repository kann der Code beim Übersetzen nicht lesen. RP-3: Eine zusätzliche oder geänderte Datei
//! im Rust-Paket hält vor dem ersten Start an.
//!
//! Fehlt `PSB_RUST_BROKER`, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft die Zeile
//! `RUST-PRUEFWEG ok`.
#![cfg(windows)]

#[path = "rust/faelle.rs"]
mod faelle;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::client::Client;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::Programmname;
use proxy_sandbox::prueflauf::{
    ausfuehren_mit, freigegebener_plan, Fristen, PruefErgebnis, PruefFehler, Prueflauf,
    Werkzeugorte,
};
use proxy_sandbox::pruefplan::{
    BrokerBindung, PlanSprache, PlanZiel, Pruefplan, Rezept, PLAN_VERSION_RUST,
};
use proxy_sandbox::rustkette::{stand_lesen, RustStand, Stand};
use proxy_sandbox::rustpaket::{RustOrt, LISTE};
use proxy_sandbox::rustprojekt::RustRezept;
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

type Dateien = Vec<(String, Vec<u8>)>;

fn s(x: &str) -> String {
    x.to_owned()
}

fn mensch() -> Principal {
    Principal::User("ci".into())
}

fn variable(n: &str) -> String {
    std::env::var(n).unwrap_or_else(|_| panic!("{n} fehlt"))
}

struct Aufbau {
    tm: TaskManager,
    client: Client<PipeTransport>,
    programme: Vec<Programmname>,
    info: BrokerInfo,
    ort: RustOrt,
    paket: String,
    /// Bisherige Aufträge (`h1`, `h2`, …).
    nr: usize,
}

impl Aufbau {
    /// Broker ohne Journal, Genesis mit Freigabe, dann der Rust-Ordner aus genau seiner Konfiguration.
    fn neu(broker: &Broker, konfig: &Path, db: &Path) -> Aufbau {
        let mut tm = TaskManager::new(Store::open(db).expect("store")).expect("tm");
        let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(&mut tm, &mut c0, broker.token()).expect("Abgleich")
        else {
            panic!("ohne Journal erwartet");
        };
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
        drop(c0);
        let anker = anker_lesen(&tm).expect("anker").expect("Anker");
        let (client, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
        let inhalt = std::fs::read(konfig).expect("Konfiguration");
        let ort = RustOrt::aus_konfig(&inhalt, hello.konfig_sha256.as_str())
            .expect("Konfiguration des laufenden Brokers")
            .expect("programm.rustc");
        println!(
            "RP-0 ok: Broker {} bereit, Rust-Ordner {}",
            hello.broker,
            ort.ordner()
        );
        Aufbau {
            tm,
            client,
            info: BrokerInfo {
                version: hello.broker.clone(),
                konfig_sha256: hello.konfig_sha256.as_str().to_owned(),
            },
            programme: hello.programme,
            ort,
            paket: variable("PSB_RUST_PAKET"),
            nr: 0,
        }
    }

    /// Neuer Auftrag mit freigegebenem Prüfplan, ein Prüflauf über `dateien`.
    fn lauf(&mut self, dateien: &Dateien) -> Result<Prueflauf, PruefFehler> {
        self.nr += 1;
        let h = format!("h{}", self.nr);
        self.bis_running(&h);
        let jetzt = self.tm.store().now_ms();
        let p = Pruefplan {
            version: PLAN_VERSION_RUST,
            projekt: s("messung"),
            arbeitsordner: s(r"C:\messung"),
            rezepte: vec![Rezept {
                name: s("rust"),
                sprache: PlanSprache::Rust(RustRezept {
                    pakete: vec![s(faelle::PAKETE)],
                    rust_paket: Some(self.paket.clone()),
                }),
                dateien: Vec::new(),
                quellen: Vec::new(),
                optionen: vec![s(faelle::OPTION)],
                link_optionen: Vec::new(),
                ziel: PlanZiel::Objekte(true),
                abbildung: Vec::new(),
                einzeldateien: Vec::new(),
                testprogramme: None,
                beigaben: Vec::new(),
                test: None,
            }],
            max_laeufe: 1,
            max_starts: None,
            gueltig_bis_ms: jetzt + 3_600_000,
            broker: BrokerBindung::from(&self.info),
            tabelle_version: self.client.garantien().tabelle_version,
        };
        p.pruefen(jetzt).expect("Plan gueltig");
        p.programme_pruefen(&self.programme).expect("rustc");
        let wert = serde_json::to_value(&p).expect("json");
        let a = self
            .tm
            .present_check_plan(&h, p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        self.tm.decide(a.id, true, &mensch()).expect("freigeben");
        let frei = freigegebener_plan(&self.tm, &h).expect("frei");
        ausfuehren_mit(
            &mut self.tm,
            &h,
            &frei,
            None,
            dateien,
            &mut self.client,
            &self.programme,
            &self.info,
            Fristen::default(),
            &AtomicBool::new(false),
            None,
            Werkzeugorte {
                rust: Some(&self.ort),
                ..Default::default()
            },
        )
    }

    fn bis_running(&mut self, id: &str) {
        let sys = Principal::System;
        self.tm
            .create(id, "e2e-rust", None, &[], &sys)
            .expect("create");
        let mut freigabe = None;
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
            TaskState::Ready,
            TaskState::Running,
        ] {
            if z == TaskState::Ready {
                let a = self.tm.request_approval(id, "rust", &sys).expect("request");
                self.tm.decide(a.id, true, &mensch()).expect("grant");
                freigabe = Some(a.id);
            }
            let eingabe = TransitionInput {
                reason: "e2e".into(),
                approval_id: freigabe.take(),
                ..Default::default()
            };
            self.tm
                .transition(id, z, eingabe, &sys)
                .expect("transition");
        }
    }

    fn stand(&self, l: &Prueflauf) -> Option<RustStand> {
        stand_lesen(&self.tm, &l.ziehung.kind)
    }

    /// Aufträge, die der Broker bisher gestartet hat.
    fn starts(zustand: &Path) -> usize {
        std::fs::read_to_string(zustand.join("jobs.log"))
            .expect("Journal")
            .lines()
            .filter(|z| z.contains("\"art\":\"start\""))
            .count()
    }
}

fn ein_fall(a: &mut Aufbau, f: &faelle::Fall) -> Result<(), String> {
    let l = a.lauf(&f.dateien).map_err(|e| e.to_string())?;
    let st = a.stand(&l).ok_or(format!("Kette endete: {l:?}"))?;
    let aus = match &l.ergebnis {
        PruefErgebnis::Bestanden { .. } => None,
        PruefErgebnis::Gescheitert { ausgabe, .. } => Some(ausgabe.as_str()),
    };
    faelle::vergleichen(f, aus, &st.ungeprueft())
}

/// Ein kleines Projekt mit zwei Paketen; das Programm bekommt `main_rs`.
fn klein(main_rs: String) -> Dateien {
    [
        ("Cargo.toml", s("[workspace]\nmembers = [\"crates/*\"]\n")),
        (
            "crates/gut/Cargo.toml",
            s("[package]\nname = \"gut\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ),
        ("crates/gut/src/lib.rs", s("pub fn eins() -> u32 { 1 }\n")),
        (
            "crates/x/Cargo.toml",
            s("[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ),
        ("crates/x/src/main.rs", main_rs),
    ]
    .into_iter()
    .map(|(n, t)| (s(n), t.into_bytes()))
    .collect()
}

#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer und Rust-Paket (Workflow Rust-Probe, Job pruefweg)"]
fn rust_pruefweg_e2e() {
    let Ok(exe) = std::env::var("PSB_RUST_BROKER") else {
        println!("NICHT AUSGEFUEHRT - PSB_RUST_BROKER nicht gesetzt");
        return;
    };
    let konfig = PathBuf::from(variable("PSB_RUST_KONFIG"));
    let zustand = PathBuf::from(variable("PSB_RUST_ZUSTAND"));
    let d = tempfile::tempdir().expect("tempdir");
    let broker = Broker::starten(&BrokerStart {
        exe: PathBuf::from(exe),
        konfig: konfig.clone(),
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
        start_frist: Duration::from_secs(20),
    })
    .expect("Broker startet");
    let mut a = Aufbau::neu(&broker, &konfig, &d.path().join("t.db"));

    // Jeder Teil läuft auch, wenn ein anderer scheitert: Ein Lauf zeigt alle Mängel
    let mut maengel = Vec::new();
    for (name, teil) in [
        ("RP-2", rp2 as fn(&mut Aufbau, &Path)),
        ("RP-3", rp3),
        ("RP-1", rp1),
    ] {
        let r = catch_unwind(AssertUnwindSafe(|| teil(&mut a, &zustand)));
        if r.is_err() {
            maengel.push(name);
        }
    }
    assert!(maengel.is_empty(), "gescheitert: {maengel:?}");
    println!("RUST-PRUEFWEG ok: Teil {}", variable("PSB_RUST_TEIL"));
}

/// Dateien außerhalb der Kette, wie G-09 bei C: weder das Benutzerprofil noch der Ordner dieses
/// Repositorys sind im Container lesbar, wohl aber Dateien von Windows (Gegenprobe im Container).
fn rp2(a: &mut Aufbau, _: &Path) {
    let profil = tempfile::tempdir_in(variable("USERPROFILE")).expect("tempdir");
    let geheim = profil.path().join("geheim.txt");
    std::fs::write(&geheim, "4711").expect("schreiben");
    let hosts = Path::new(&variable("SystemRoot")).join(r"System32\drivers\etc\hosts");
    for (pfad, lesbar) in [
        (geheim, false),
        (
            Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
            false,
        ),
        (hosts, true),
    ] {
        std::fs::read_to_string(&pfad).expect("ausserhalb des Containers lesbar");
        let l = a.lauf(&klein(faelle::liest(&pfad))).expect("Lauf");
        let st = a.stand(&l).expect("Stand");
        let x = st.pakete.iter().find(|p| p.name == "x").expect("x");
        println!("  {}: {:?} {:?}", pfad.display(), x.stand, x.grund);
        if lesbar {
            assert_eq!(x.stand, Stand::Uebersetzt, "{l:?}");
        } else {
            assert_eq!(x.stand, Stand::NichtGeprueft, "{l:?}");
            let grund = x.grund.as_deref().unwrap_or_default();
            assert!(grund.contains("it reads the file "), "{grund}");
        }
    }
    println!("RP-2 ok: Profil und Repository nicht lesbar, Dateien von Windows lesbar");
}

/// Ein ausgetauschtes Rust-Paket hält vor dem ersten Start an.
fn rp3(a: &mut Aufbau, zustand: &Path) {
    let ordner = PathBuf::from(a.ort.paketordner(&a.paket));
    let gut = klein(s("fn main() {}\n"));
    let vorher = Aufbau::starts(zustand);
    let fremd = ordner.join("fremd-0123456789abcdef.dll");
    std::fs::write(&fremd, b"MZ").expect("zusaetzliche Datei");
    let e = a.lauf(&gut).expect_err("zusaetzliche Datei");
    assert!(
        e.ziehung.is_none() && e.grund.contains("unerwartete Datei"),
        "{e}"
    );
    std::fs::remove_file(&fremd).expect("entfernen");
    let makro = std::fs::read_dir(&ordner)
        .expect("Rust-Paket")
        .map(|e| e.expect("Eintrag").path())
        .find(|p| p.extension().is_some_and(|x| x == "dll"))
        .expect("ein Makro im Rust-Paket");
    for datei in [makro, ordner.join(LISTE)] {
        let echt = std::fs::read(&datei).expect("lesen");
        let mut falsch = echt.clone();
        let mitte = falsch.len() / 2;
        falsch[mitte] ^= 1;
        std::fs::write(&datei, &falsch).expect("austauschen");
        let e = a.lauf(&gut).expect_err("ausgetauschte Datei");
        std::fs::write(&datei, &echt).expect("zurueck");
        assert!(e.ziehung.is_none(), "{e}");
    }
    assert_eq!(Aufbau::starts(zustand), vorher, "nichts gestartet");
    let l = a.lauf(&gut).expect("wieder echt");
    assert!(
        matches!(l.ergebnis, PruefErgebnis::Bestanden { .. }),
        "{l:?}"
    );
    println!("RP-3 ok: ausgetauschtes Rust-Paket haelt vor dem Start an");
}

/// Die Fälle aus den Messungen wie `cargo check`.
fn rp1(a: &mut Aufbau, zustand: &Path) {
    let teil = variable("PSB_RUST_TEIL");
    let (k, n) = teil.split_once('/').expect("<k>/<n>");
    let (k, n): (usize, usize) = (k.parse().expect("k"), n.parse().expect("n"));
    assert!((1..=n).contains(&k));
    let alle = faelle::lesen(Path::new(&variable("PSB_RUST_FAELLE")));
    let (mut maengel, mut rot, mut zahl) = (Vec::new(), 0, 0);
    for f in alle.iter().skip(k - 1).step_by(n) {
        let (beginn, vorher) = (Instant::now(), Aufbau::starts(zustand));
        let r = ein_fall(a, f);
        println!(
            "  {:<12} {} Fehler laut cargo, {} Starts, {:.1} s: {}",
            f.name,
            f.fehler.len(),
            Aufbau::starts(zustand) - vorher,
            beginn.elapsed().as_secs_f32(),
            if r.is_ok() { "ok" } else { "MANGEL" }
        );
        zahl += 1;
        rot += usize::from(!f.fehler.is_empty());
        if let Err(e) = r {
            maengel.push(format!("{}: {e}", f.name));
        }
    }
    assert!(maengel.is_empty(), "{}", maengel.join("\n\n"));
    println!(
        "RP-1 ok: Teil {teil}, {zahl} von {} Faellen, {rot} mit Baufehlern",
        alle.len()
    );
}
