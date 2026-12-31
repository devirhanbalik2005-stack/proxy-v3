//! T-1b Schritt 2 (ADR-047): der Prüfweg für Rust in der Bridge, mit dem Modellbroker und dem echten
//! `rustc` der Toolchain, die diesen Test baut (`proxy-sandbox/tests/rust/modell.rs`). Kein Modell:
//! Die Züge kommen aus dem Skript-Server.
//!
//! - Der Proxy sammelt die Dateien der Pakete, ohne Links zu folgen und nach Rückfrage bei den Regeln.
//! - Fehler gehen mit Datei, Zeile und Vorschlag an das Modell.
//! - Ein bestandener Lauf sagt immer, dass Tests und Clippy nicht liefen: dem Modell, als Warnung des
//!   Stop-Gate, im Zustand des Auftrags (`COMPLETED_WITH_WARNINGS`) und im Bericht, der nie „fertig“
//!   schreibt.

mod gemeinsam;
#[path = "../../../../crates/proxy-sandbox/tests/rust/modell.rs"]
mod modell;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::pruefaufbau::{
    aufbau, bauen, client, info, kinder, mensch, rezept, s, schreiben, Aufbau,
};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::torlauf::{ende, ereignisse, runde_mit, zugende_mit, zustand};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{json_von, laufzeit, pfad, rufen, rufen_mit, skript, text, ALIAS};
use proxy_goose_bridge::cli::{AbgeglichenerBroker, BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::{BrokerZugang, Pruefung, Verbindung, EREIGNIS_TOR};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::prueflauf::Fristen;
use proxy_sandbox::pruefplan::{
    BrokerBindung, PlanSprache, PlanZiel, Pruefplan, Rezept, PLAN_VERSION_RUST,
};
use proxy_sandbox::rustpaket::RustOrt;
use proxy_sandbox::rustprojekt::RustRezept;
use proxy_sandbox::testbroker::{TestBroker, BROKER_RUST};
use proxy_sandbox::{protokoll, rustpaket};
use proxy_tasks::{Principal, TaskManager, TaskState};
use serde_json::json;

fn rust_info() -> BrokerInfo {
    BrokerInfo {
        version: BROKER_RUST.into(),
        ..info()
    }
}

fn rust_rezept() -> Rezept {
    Rezept {
        name: s("rust"),
        sprache: PlanSprache::Rust(RustRezept {
            pakete: vec![s("crates/*")],
            rust_paket: None,
        }),
        dateien: Vec::new(),
        quellen: Vec::new(),
        optionen: Vec::new(),
        link_optionen: Vec::new(),
        ziel: PlanZiel::Objekte(true),
        abbildung: Vec::new(),
        einzeldateien: Vec::new(),
        testprogramme: None,
        beigaben: Vec::new(),
        test: None,
    }
}

/// Zwei Pakete: `eins` (Bibliothek mit Modul und Tests) und `zwei` (Programm, braucht `eins`).
fn projekt_anlegen(p: &Path) {
    for (name, inhalt) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n",
        ),
        (
            "crates/eins/Cargo.toml",
            "[package]\nname = \"eins\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "crates/eins/src/lib.rs",
            "mod innen;\npub use innen::zahl;\n",
        ),
        ("crates/eins/src/innen/mod.rs", ZAHL),
        (
            "crates/eins/tests/aussen.rs",
            "#[test]\nfn t() { assert_eq!(eins::zahl(), 8); }\n",
        ),
        (
            "crates/zwei/Cargo.toml",
            "[package]\nname = \"zwei\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\neins = { path = \"../eins\" }\n",
        ),
        (
            "crates/zwei/src/main.rs",
            "fn main() { println!(\"{}\", eins::zahl()); }\n",
        ),
    ] {
        schreiben(p, name, inhalt);
    }
}

const INNEN: &str = "crates/eins/src/innen/mod.rs";
const ZAHL: &str = "pub fn zahl() -> u32 { 7 }\n";

struct RustZugang {
    broker: Option<TestBroker>,
    heim: Arc<Mutex<Option<TestBroker>>>,
    ort: Result<Option<RustOrt>, String>,
}

impl BrokerZugang for RustZugang {
    fn rust_ort(&self) -> Result<Option<RustOrt>, String> {
        self.ort.clone()
    }

    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        let b = self.broker.as_mut().ok_or("kein Broker")?;
        Ok(Verbindung {
            programme: b.programmnamen(),
            dienst: b,
            info: rust_info(),
            ablage: None,
        })
    }
}

impl Drop for RustZugang {
    fn drop(&mut self) {
        *self.heim.lock().expect("heim") = self.broker.take();
    }
}

/// Broker mit Rust-Kette und der Ordner seines `rustc`.
fn mit_rust(b: &mut TestBroker) -> RustOrt {
    let (programm, ort) = modell::ort(&modell::sysroot());
    b.mit_rust(Box::new(move |a, u, d| modell::rustc(&programm, a, u, d)));
    ort
}

struct Fall {
    a: Aufbau,
    p: Pruefung,
    /// Diese Tests starten `rustc`. Unter Linux hält ein neuer Prozess bis zu seinem `exec` eine offene
    /// `harness.lock` eines anderen Tests mit; der hielte seinen Event Store dann für belegt.
    _n: MutexGuard<'static, ()>,
}

impl Fall {
    fn neu(name: &str) -> Fall {
        Fall::mit(name, vec![rust_rezept()], Ok)
    }

    fn mit(
        name: &str,
        rezepte: Vec<Rezept>,
        ort: impl FnOnce(Option<RustOrt>) -> Result<Option<RustOrt>, String>,
    ) -> Fall {
        let _n = nacheinander();
        let a = aufbau(name, |_| FakeFs::default());
        projekt_anlegen(&a.proj);
        let mut b = a.broker();
        let o = mit_rust(&mut b);
        plan_freigeben(
            &a.proj,
            rezepte,
            b.garantien().tabelle_version,
            |f| a.tm(f),
            "t1",
        );
        let p = a.bridge.pruefung(
            Box::new(RustZugang {
                broker: Some(b),
                heim: Arc::default(),
                ort: ort(Some(o)),
            }),
            Fristen::default(),
        );
        Fall { a, p, _n }
    }

    async fn bauen(&self) -> (bool, String) {
        let c = client().await;
        let a = bauen(&c, Some(&self.a.sitzung), json!({})).await;
        (a.fehler, a.text)
    }

    /// Zugende, nachdem das Modell `datei` geschrieben hat.
    async fn zugende(&self, datei: &str) -> String {
        ende(runde_mit(&self.a, zugende_mit("write", datei, true)).await)
    }

    fn ziehungen(&self) -> usize {
        kinder(&self.a).len()
    }
}

fn plan_freigeben(
    ordner: &Path,
    rezepte: Vec<Rezept>,
    tabelle_version: u32,
    tm: impl FnOnce(&mut dyn FnMut(&mut TaskManager)),
    task: &str,
) {
    let mut rezepte = Some(rezepte);
    tm(&mut |tm| {
        let jetzt = tm.store().now_ms();
        let p = Pruefplan {
            version: PLAN_VERSION_RUST,
            projekt: s("clib"),
            arbeitsordner: pfad(ordner),
            rezepte: rezepte.take().expect("einmal"),
            max_laeufe: 8,
            max_starts: None,
            gueltig_bis_ms: jetzt + 3_600_000,
            broker: BrokerBindung::from(&rust_info()),
            tabelle_version,
        };
        p.pruefen(jetzt).expect("Plan gueltig");
        let wert = serde_json::to_value(&p).expect("json");
        let ap = tm
            .present_check_plan(task, p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        tm.decide(ap.id, true, &mensch()).expect("freigeben");
    });
}

fn enthaelt(text: &str, teile: &[&str]) {
    for t in teile {
        assert!(text.contains(t), "{t:?} fehlt in: {text}");
    }
}

// ---------------------------------------------------------------------------------------------
// Antwort an das Modell und Stop-Gate

#[tokio::test]
async fn bestanden_heisst_nur_uebersetzt() {
    let f = Fall::neu("rust-bestanden");
    let (fehler, t) = f.bauen().await;
    assert!(!fehler, "{t}");
    enthaelt(
        &t,
        &[
            "PASS: recipe 'rust' compiled (check run 1 of 8; 7 files, 4 sources, rustc ",
            "no test ran and Clippy did not run",
        ],
    );
    assert!(!t.contains("GCC") && !t.contains("tests passed"), "{t}");
    // Dieselben Dateien: keine neue Ziehung, dieselbe Aussage
    let (_, t) = f.bauen().await;
    assert_eq!(f.ziehungen(), 1);
    enthaelt(&t, &["no test ran and Clippy did not run"]);

    let notiz = f.zugende(INNEN).await;
    let warnung = "recipe 'rust' was only compiled (2 of 2 packages); tests and Clippy did not run";
    enthaelt(&notiz, &["Proxy check passed", warnung]);
    let tor = ereignisse(&f.a, EREIGNIS_TOR);
    assert_eq!(tor.last().expect("Tor")["ergebnis"], "PASS");
    assert_eq!(tor.last().expect("Tor")["warnungen"], json!([warnung]));
    drop(f.p);
}

#[tokio::test]
async fn fehler_kommen_mit_stelle_und_vorschlag() {
    let f = Fall::neu("rust-fehler");
    schreiben(
        &f.a.proj,
        INNEN,
        "pub fn zahl() -> u32 {\n    let mut wert = 7;\n    wert += 1;\n    wrt\n}\n",
    );
    let (fehler, t) = f.bauen().await;
    assert!(!fehler && t.starts_with("FAIL: "), "{t}");
    enthaelt(
        &t,
        &[
            "crates/eins/src/innen/mod.rs:4:5: error: [E0425] cannot find value `wrt` in this scope",
            "replace it with `wert`",
            "Not compiled in this run: zwei",
        ],
    );
    let states: Vec<TaskState> = kinder(&f.a).into_iter().map(|(_, z)| z).collect();
    assert_eq!(states, [TaskState::Failed]);
}

#[tokio::test]
async fn was_nicht_geprueft_ist_steht_ueberall_da() {
    let f = Fall::neu("rust-ungeprueft");
    schreiben(
        &f.a.proj,
        "crates/drei/Cargo.toml",
        "[package]\nname = \"drei\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [dependencies]\nserde = \"1\"\n",
    );
    schreiben(&f.a.proj, "crates/drei/src/lib.rs", "pub fn x() {}\n");
    schreiben(&f.a.proj, "crates/eins/src/lose.rs", "fehler hier\n");
    let (fehler, t) = f.bauen().await;
    assert!(!fehler, "{t}");
    enthaelt(
        &t,
        &[
            "Not checked: drei: ",
            "serde",
            "No `mod` line includes these files, so they were not compiled: crates/eins/src/lose.rs.",
        ],
    );
    let notiz = f.zugende("crates/eins/src/lose.rs").await;
    enthaelt(
        &notiz,
        &[
            "was only compiled (2 of 3 packages)",
            "not checked: drei: ",
            "changed files that were not compiled: crates/eins/src/lose.rs",
        ],
    );
}

/// Kein Paket prüfbar: nicht bestanden, und das Modell erfährt, dass es kein Fehler im Code ist.
#[tokio::test]
async fn nichts_pruefbar_ist_nicht_bestanden() {
    let f = Fall::neu("rust-nichts");
    std::fs::remove_dir_all(f.a.proj.join("crates/eins")).expect("weg");
    schreiben(
        &f.a.proj,
        "crates/zwei/Cargo.toml",
        "[package]\nname = \"zwei\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    schreiben(
        &f.a.proj,
        "crates/zwei/src/main.rs",
        "const T: &str = include_str!(\"x.json\");\nfn main() { let _ = T; }\n",
    );
    let (_, t) = f.bauen().await;
    assert!(t.starts_with("FAIL: "), "{t}");
    enthaelt(
        &t,
        &[
            "it reads the file x.json",
            "That is not an error in the code",
        ],
    );
    assert!(!t.contains("only compiled"), "{t}");
}

// ---------------------------------------------------------------------------------------------
// Dateien sammeln

#[cfg(unix)]
#[tokio::test]
async fn angriff_ein_link_haelt_vor_der_ziehung_an() {
    use std::os::unix::fs::symlink;
    let ausserhalb = tempfile::tempdir().expect("tempdir");
    schreiben(ausserhalb.path(), "src/lib.rs", "pub fn x() {}\n");
    schreiben(ausserhalb.path(), "geheim.rs", "// geheim\n");
    let f = Fall::neu("rust-links");
    for (link, ziel) in [
        ("crates/fremd", ausserhalb.path().to_path_buf()),
        ("crates/zwei/tests", ausserhalb.path().to_path_buf()),
        ("crates/zwei/src/mehr", ausserhalb.path().to_path_buf()),
        (
            "crates/zwei/src/geheim.rs",
            ausserhalb.path().join("geheim.rs"),
        ),
        ("crates/zwei/build.rs", ausserhalb.path().join("geheim.rs")),
    ] {
        let p = f.a.proj.join(link);
        symlink(&ziel, &p).expect("symlink");
        let (fehler, t) = f.bauen().await;
        assert!(fehler, "{link}: {t}");
        assert!(
            t.contains(&format!("{link} is a link"))
                || t.contains(&format!("{link} goes through a link")),
            "{link}: {t}"
        );
        std::fs::remove_file(&p).expect("weg");
    }
    assert_eq!(f.ziehungen(), 0);
    assert!(!f.bauen().await.0);
}

#[tokio::test]
async fn regeln_gelten_fuer_jede_datei() {
    let f = Fall::mit(
        "rust-regeln",
        vec![Rezept {
            sprache: PlanSprache::Rust(RustRezept {
                pakete: vec![s("crates/*"), s("geheim/*")],
                rust_paket: None,
            }),
            ..rust_rezept()
        }],
        Ok,
    );
    schreiben(
        &f.a.proj,
        "geheim/x/Cargo.toml",
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    let (fehler, t) = f.bauen().await;
    assert!(fehler, "{t}");
    enthaelt(&t, &["geheim/x/Cargo.toml"]);
    assert_eq!(f.ziehungen(), 0);
}

#[tokio::test]
async fn leere_dateien_gleiche_namen_und_fremde_ordner() {
    let f = Fall::neu("rust-namen");
    // Beides lehnt der Weg für C ab; bei Rust ist es üblich
    schreiben(&f.a.proj, "crates/eins/src/leer/mod.rs", "");
    schreiben(
        &f.a.proj,
        "crates/eins/src/lib.rs",
        "mod innen;\nmod leer;\npub use innen::zahl;\n",
    );
    // Gehören nicht zu src oder tests
    schreiben(&f.a.proj, "crates/eins/target/x.rs", "kaputt");
    schreiben(&f.a.proj, "crates/eins/examples/x.rs", "kaputt");
    schreiben(&f.a.proj, "crates/eins/src/daten.json", "{}");
    schreiben(&f.a.proj, "crates/kein_paket/notiz.txt", "x");
    let (fehler, t) = f.bauen().await;
    assert!(!fehler, "{t}");
    enthaelt(&t, &["8 files, 5 sources"]);
}

// ---------------------------------------------------------------------------------------------
// Broker

#[tokio::test]
async fn ohne_rust_werkzeuge_wird_nichts_gezogen() {
    for (name, ort, grund) in [
        ("rust-ohne-ort", Ok(None), "names no rustc"),
        (
            "rust-ort-kaputt",
            Err(s("--broker-konfig passt nicht")),
            "--broker-konfig passt nicht",
        ),
    ] {
        let f = Fall::mit(name, vec![rust_rezept()], |_| ort);
        let (fehler, t) = f.bauen().await;
        assert!(fehler, "{t}");
        enthaelt(&t, &[grund]);
        enthaelt(&f.zugende(INNEN).await, &[grund]);
        assert_eq!(f.ziehungen(), 0);
        assert_eq!(zustand(&f.a), TaskState::NotVerified);
    }
}

/// C und Rust in einem Plan: Das Rezept für C läuft wie bisher.
#[tokio::test]
async fn neben_einem_rezept_fuer_c() {
    let f = Fall::mit(
        "rust-mit-c",
        vec![rezept(&["src/*.c", "include/*.h"]), rust_rezept()],
        Ok,
    );
    let notiz = f.zugende(INNEN).await;
    enthaelt(&notiz, &["(2 recipes)", "recipe 'rust' was only compiled"]);
    assert_eq!(f.ziehungen(), 2);
}

// ---------------------------------------------------------------------------------------------
// Ganzer Auftrag

struct RustQuelle {
    heim: Arc<Mutex<Option<TestBroker>>>,
    ort: RustOrt,
}

impl BrokerQuelle for RustQuelle {
    fn abgleichen(
        &self,
        _angaben: &BrokerAngaben,
        _tm: &mut TaskManager,
    ) -> Result<Box<dyn AbgeglichenerBroker>, String> {
        Err(s("hier nicht gebraucht"))
    }

    fn starten(
        &self,
        _angaben: &BrokerAngaben,
        _tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        Ok(Box::new(RustZugang {
            broker: self.heim.lock().expect("heim").take(),
            heim: Arc::clone(&self.heim),
            ort: Ok(Some(self.ort.clone())),
        }))
    }
}

struct Auftrag {
    x: Ablauf,
    quelle: RustQuelle,
}

impl Auftrag {
    fn neu(port: u16, dateien: &[&str]) -> Auftrag {
        let schritte = dateien
            .iter()
            .enumerate()
            .map(|(i, d)| schritt_json(&format!("s{}", i + 1), "Change the crate", d, &[]))
            .collect();
        let x = Ablauf::neu(port, plan_mit(schritte), None);
        projekt_anlegen(&x.a.proj);
        let mut b = x.quelle.heim.lock().expect("heim").take().expect("broker");
        let ort = mit_rust(&mut b);
        plan_freigeben(
            &x.a.proj,
            vec![rust_rezept()],
            x.a.tabelle,
            |f| x.a.tm(f),
            "wf",
        );
        let quelle = RustQuelle {
            heim: Arc::new(Mutex::new(Some(b))),
            ort,
        };
        Auftrag { x, quelle }
    }

    fn schritt(&self) -> serde_json::Value {
        let args = self.x.schritt_args("10");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, out, err) = rufen_mit(&args, &self.quelle);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn bericht(&self) -> String {
        let (code, out, err) = rufen(&["bericht", "--db", &self.x.a.db, "--task", "wf"]);
        assert_eq!(code, 0, "{err}");
        out
    }
}

/// `COMPLETED_WITH_WARNINGS`, und der Bericht sagt „übersetzt, Tests nicht ausgeführt“, nie „fertig“.
#[test]
fn auftrag_endet_mit_warnung_und_nie_fertig() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let test = "crates/eins/tests/neu.rs";
    let au = Auftrag::neu(server.port, &[INNEN, test]);
    server.aendern(|sk| {
        sk.folge = vec![
            w(&au.x.a, INNEN, "pub fn zahl() -> u32 { 8 }\n"),
            text("Done."),
            w(
                &au.x.a,
                test,
                "#[test]\nfn n() { assert_eq!(eins::zahl(), 9); }\n",
            ),
            text("Done."),
        ]
        .into()
    });
    let e = au.schritt();
    assert_eq!(e["schritt"]["zustand"], "COMPLETED_WITH_WARNINGS", "{e}");
    let mitte = au.bericht();
    enthaelt(
        &mitte,
        &[
            "Ergebnis: unterbrochen",
            "Von 2 Schritten sind 1 abgeschlossen.",
        ],
    );
    assert!(!mitte.contains("fertig"), "{mitte}");

    let e = au.schritt();
    assert_eq!(e["zustand"], "COMPLETED_WITH_WARNINGS", "{e}");
    assert_eq!(au.x.zustand("wf"), TaskState::CompletedWithWarnings);
    let b = au.bericht();
    enthaelt(
        &b,
        &[
            "Ergebnis: übersetzt, Tests nicht ausgeführt",
            "2 von 2 Rust-Paketen übersetzt mit rustc ",
            "Tests und Clippy nicht ausgeführt (",
            "Diese Testdateien hat das Modell selbst geschrieben oder geändert, bitte ansehen: \
             crates/eins/tests/neu.rs.",
            "Der Prüflauf hat nur übersetzt.",
            "2 von 2 Schritten abgeschlossen",
        ],
    );
    assert!(!b.contains("fertig") && !b.contains("bestanden"), "{b}");
    au.x.kette_ok();
}

/// Eine geänderte Datei, die kein `mod` einbindet, macht aus „übersetzt“ ein „nicht geprüft“.
#[test]
fn nicht_uebersetzte_aenderung_ist_nicht_geprueft() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let datei = "crates/eins/src/lose.rs";
    let au = Auftrag::neu(server.port, &[datei]);
    server
        .aendern(|sk| sk.folge = vec![w(&au.x.a, datei, "pub fn x() {}\n"), text("Done.")].into());
    let e = au.schritt();
    assert_eq!(e["zustand"], "COMPLETED_WITH_WARNINGS", "{e}");
    let b = au.bericht();
    enthaelt(
        &b,
        &[
            "Ergebnis: nicht geprüft",
            "Diese geänderten Dateien hat der Prüflauf nicht übersetzt: crates/eins/src/lose.rs.",
        ],
    );
    assert!(!b.contains("fertig"), "{b}");
}

/// Ein Baufehler, den das Modell nicht behebt, ist gescheitert und steht mit Stelle im Bericht.
#[test]
fn baufehler_ist_gescheitert() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let au = Auftrag::neu(server.port, &[INNEN]);
    server.aendern(|sk| {
        let mut folge = vec![w(&au.x.a, INNEN, "pub fn zahl() -> u32 { \"x\" }\n")];
        folge.extend(vec![text("Done."); 9]);
        sk.folge = folge.into()
    });
    au.schritt();
    let b = au.bericht();
    enthaelt(
        &b,
        &[
            "Ergebnis: gescheitert",
            "crates/eins/src/innen/mod.rs:1:24: error: [E0308] mismatched types",
            "Rezept rust: Übersetzen gescheitert",
        ],
    );
    assert!(!b.contains("fertig"), "{b}");
}
