//! T-1b: Prüfläufe für Rust mit dem echten `rustc` hinter dem Modellbroker ([`super::modell`]).
//!
//! Die Tests `angriff_*` gehören zur Tabelle „Sicherheit“ des Plans T-1b (ADR-047).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::faelle::{self, PAKETE};
use super::modell::{ort, rustc, sysroot};
use super::*;
use crate::harness::tests::{bis_ready, info, manager, mensch};
use crate::protokoll::RustUmgebung;
use crate::prueflauf::{
    ausfuehren_mit, freigegebener_plan, Fristen, PruefErgebnis, PruefFehler, Prueflauf,
    Werkzeugorte,
};
use crate::pruefplan::{BrokerBindung, PlanSprache, PlanZiel, Pruefplan, Rezept};
#[cfg(unix)]
use crate::rustpaket::{Paketdatei, LISTE, LISTE_VERSION};
use crate::testbroker::{bereit, TestBroker, BROKER_RUST};

type Dateien = Vec<(String, Vec<u8>)>;

fn s(x: &str) -> String {
    x.to_owned()
}

/// Ein Auftrag, wie ihn der Broker bekam: Programm, Argumente, Umgebungswerte.
type Aufruf = (String, Vec<String>, Vec<(String, String)>);

struct Aufbau {
    _d: tempfile::TempDir,
    tm: TaskManager,
    b: TestBroker,
    ort: RustOrt,
    aufrufe: Arc<Mutex<Vec<Aufruf>>>,
}

fn broker_info() -> BrokerInfo {
    BrokerInfo {
        version: BROKER_RUST.into(),
        ..info()
    }
}

impl Aufbau {
    fn neu() -> Aufbau {
        Aufbau::mit_ordner(&sysroot())
    }

    /// `ordner`: Rust-Ordner mit `bin/rustc`.
    fn mit_ordner(ordner: &str) -> Aufbau {
        let (_d, mut tm) = manager();
        let mut b = bereit(&mut tm, &mensch());
        let (programm, ort) = ort(ordner);
        let aufrufe = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&aufrufe);
        b.mit_rust(Box::new(move |a, u, d| {
            let werte = u.into_iter().flat_map(RustUmgebung::werte);
            log.lock().expect("log").push((
                a.programm.as_str().to_owned(),
                a.argv.clone(),
                werte.map(|(n, w)| (s(n), s(w))).collect(),
            ));
            rustc(&programm, a, u, d)
        }));
        Aufbau {
            _d,
            tm,
            b,
            ort,
            aufrufe,
        }
    }

    fn aufrufe(&self) -> Vec<Aufruf> {
        self.aufrufe.lock().expect("log").clone()
    }

    /// Haupt-Task `h` mit freigegebenem Plan.
    fn freigeben(&mut self, rezept: Rezept) {
        let jetzt = self.tm.store().now_ms();
        let p = Pruefplan {
            version: 6,
            projekt: s("p"),
            arbeitsordner: s("/w/p"),
            rezepte: vec![rezept],
            max_laeufe: 8,
            max_starts: None,
            gueltig_bis_ms: jetzt + 3_600_000,
            broker: BrokerBindung::from(&broker_info()),
            tabelle_version: self.b.garantien().tabelle_version,
        };
        p.pruefen(jetzt).expect("Plan gueltig");
        p.programme_pruefen(&self.b.programmnamen())
            .expect("rustc in der Allowlist");
        if self.tm.get("h").is_err() {
            bis_ready(&mut self.tm, "h");
            self.tm
                .transition(
                    "h",
                    TaskState::Running,
                    uebergang("arbeit".into()),
                    &Principal::System,
                )
                .expect("running");
        }
        let wert = serde_json::to_value(&p).expect("json");
        let a = self
            .tm
            .present_check_plan("h", p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        self.tm.decide(a.id, true, &mensch()).expect("freigeben");
    }

    fn lauf(&mut self, dateien: &Dateien) -> Result<Prueflauf, PruefFehler> {
        self.lauf_mit(dateien, &AtomicBool::new(false))
    }

    fn lauf_mit(
        &mut self,
        dateien: &Dateien,
        abbruch: &AtomicBool,
    ) -> Result<Prueflauf, PruefFehler> {
        let frei = freigegebener_plan(&self.tm, "h").expect("frei");
        let programme = self.b.programmnamen();
        let ort = self.ort.clone();
        ausfuehren_mit(
            &mut self.tm,
            "h",
            &frei,
            None,
            dateien,
            &mut self.b,
            &programme,
            &broker_info(),
            Fristen::default(),
            abbruch,
            None,
            Werkzeugorte {
                rust: Some(&ort),
                ..Default::default()
            },
        )
    }

    /// Freigeben, laufen, Stand der Pakete lesen.
    fn stand(&mut self, dateien: &Dateien) -> (Prueflauf, RustStand) {
        self.freigeben(rezept(None));
        let l = self.lauf(dateien).expect("Lauf");
        let st = stand_lesen(&self.tm, &l.ziehung.kind).expect("Stand");
        (l, st)
    }
}

fn rezept(rust_paket: Option<&str>) -> Rezept {
    Rezept {
        name: s("rust"),
        sprache: PlanSprache::Rust(RustRezept {
            pakete: vec![s(PAKETE)],
            rust_paket: rust_paket.map(s),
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

fn dateien(liste: &[(&str, &str)]) -> Dateien {
    liste
        .iter()
        .map(|(n, d)| (s(n), d.as_bytes().to_vec()))
        .collect()
}

fn ersetzen(d: &mut Dateien, name: &str, inhalt: &str) {
    match d.iter_mut().find(|(n, _)| n == name) {
        Some((_, x)) => *x = inhalt.as_bytes().to_vec(),
        None => d.push((s(name), inhalt.as_bytes().to_vec())),
    }
}

const KOPF: &str = "version.workspace = true\nedition.workspace = true\n";

/// Drei Pakete: `eins` (Bibliothek), `zwei-b` (braucht `eins`, mit Tests), `drei` (Programm, für sich).
fn projekt() -> Dateien {
    dateien(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n[workspace.package]\nversion = \"0.3.1\"\n\
             edition = \"2021\"\n[workspace.dependencies]\neins = { path = \"crates/eins\" }\n",
        ),
        (
            "crates/eins/Cargo.toml",
            &format!("[package]\nname = \"eins\"\n{KOPF}"),
        ),
        (
            "crates/eins/src/lib.rs",
            "mod innen;\npub use innen::zahl;\npub const V: &str = env!(\"CARGO_PKG_VERSION\");\n",
        ),
        (
            "crates/eins/src/innen/mod.rs",
            "pub fn zahl() -> u32 { 7 }\n",
        ),
        (
            "crates/zwei/Cargo.toml",
            &format!("[package]\nname = \"zwei-b\"\n{KOPF}[dependencies]\neins.workspace = true\n"),
        ),
        (
            "crates/zwei/src/lib.rs",
            "pub fn doppelt() -> u32 { 2 * eins::zahl() }\n\
             #[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { assert_eq!(super::doppelt(), 14); }\n}\n",
        ),
        (
            "crates/zwei/tests/aussen.rs",
            "#[test]\nfn t() { assert_eq!(zwei_b::doppelt() + eins::zahl(), 21); }\n",
        ),
        (
            "crates/drei/Cargo.toml",
            &format!("[package]\nname = \"drei\"\n{KOPF}"),
        ),
        ("crates/drei/src/main.rs", "fn main() {}\n"),
    ])
}

fn ausgabe(l: &Prueflauf) -> &str {
    match &l.ergebnis {
        PruefErgebnis::Gescheitert { ausgabe, .. } => ausgabe,
        e => panic!("kein FAIL: {e:?}"),
    }
}

fn paketstand<'a>(st: &'a RustStand, name: &str) -> &'a Paketstand {
    st.pakete
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} fehlt in {st:?}"))
}

/// Nur `name` ist nicht geprüft, mit diesem Grund; der Lauf besteht mit dem Rest.
fn nur_ungeprueft(d: &Dateien, name: &str, grund: &str) {
    let mut a = Aufbau::neu();
    let (l, st) = a.stand(d);
    assert!(
        matches!(l.ergebnis, PruefErgebnis::Bestanden { .. }),
        "{l:?}"
    );
    let p = paketstand(&st, name);
    assert_eq!(p.stand, Stand::NichtGeprueft, "{st:?}");
    assert!(p.grund.as_deref().expect("grund").contains(grund), "{p:?}");
    for q in st.pakete.iter().filter(|q| q.name != name) {
        assert_eq!(q.stand, Stand::Uebersetzt, "{st:?}");
    }
}

#[test]
fn ein_gutes_projekt_ist_uebersetzt_und_nichts_laeuft() {
    let mut a = Aufbau::neu();
    let (l, st) = a.stand(&projekt());
    let PruefErgebnis::Bestanden { gcc_version, .. } = &l.ergebnis else {
        panic!("{l:?}");
    };
    assert_eq!(*gcc_version, format!("rustc {}", st.rustc_version));
    assert_eq!((l.dateien, l.quellen), (9, 5));
    assert!(st.pakete.iter().all(|p| p.stand == Stand::Uebersetzt));
    assert_eq!(st.nicht_uebersetzt, Vec::<String>::new());
    let kind = a.tm.get(&l.ziehung.kind).expect("kind");
    assert_eq!(kind.state, TaskState::Completed);

    // Sonde, drei Bibliotheken und Programme, dann die Tests von zwei-b (Quelltext und Datei)
    let r = a.aufrufe();
    assert_eq!(r[0].1, ["-vV"]);
    assert!(r[0].2.is_empty());
    let rest: Vec<String> = r[1..]
        .iter()
        .map(|(_, v, _)| {
            format!(
                "{} {}",
                v[1],
                if v.contains(&s("--test")) { "t" } else { "-" }
            )
        })
        .collect();
    assert_eq!(
        rest,
        ["drei -", "eins -", "zwei_b -", "zwei_b t", "aussen t"]
    );
    for (p, v, u) in &r[1..] {
        assert_eq!(p, "rustc");
        // Es entsteht nie ein Programm: nur Metadaten, und nichts anderes schreibt eine Datei
        let emit: Vec<&String> = v.iter().filter(|x| x.starts_with("--emit")).collect();
        assert_eq!(emit.len(), 1, "{v:?}");
        assert!(emit[0].starts_with("--emit=metadata="), "{v:?}");
        assert!(
            !v.iter().any(|x| x == "-o"
                || x.starts_with("--out-dir")
                || x.starts_with("-Clinker")
                || x.starts_with('@')
                || x == "proc-macro"),
            "{v:?}"
        );
        assert_eq!(u.len(), 2);
        assert_eq!(u[1], (s("CARGO_PKG_VERSION"), s("0.3.1")));
    }
    assert_eq!(r[2].2[0], (s("CARGO_MANIFEST_DIR"), s("eins")));
}

#[test]
fn ein_fehler_haelt_nur_die_abhaengigen_an() {
    let mut a = Aufbau::neu();
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/eins/src/innen/mod.rs",
        "pub fn zahl() -> u32 { \"sieben\" }\n",
    );
    ersetzen(
        &mut d,
        "crates/drei/src/main.rs",
        "fn main() { fehlt(); }\n",
    );
    let (l, st) = a.stand(&d);
    // Beide Fehler auf einmal, mit den Namen im Arbeitsordner
    let t = ausgabe(&l);
    assert!(
        t.contains("crates/eins/src/innen/mod.rs:1:24: error: ") && t.contains("[E0308]"),
        "{t}"
    );
    assert!(
        t.contains("crates/drei/src/main.rs:1:13: error: ") && t.contains("[E0425]"),
        "{t}"
    );
    assert!(!t.contains("aborting due to"), "{t}");
    assert_eq!(paketstand(&st, "eins").stand, Stand::Fehler);
    assert_eq!(paketstand(&st, "drei").stand, Stand::Fehler);
    let z = paketstand(&st, "zwei-b");
    assert_eq!(z.stand, Stand::NichtGeprueft);
    assert_eq!(
        z.grund.as_deref(),
        Some("it depends on eins, which has errors")
    );
    // Derselbe Fehler hat denselben Fingerabdruck (IK-2)
    let fp = crate::prueflauf::fehler_fingerabdruck(&a.tm, &l.ziehung.kind);
    assert!(fp.is_some());
    let l2 = a.lauf(&d).expect("Lauf");
    assert_eq!(
        fp,
        crate::prueflauf::fehler_fingerabdruck(&a.tm, &l2.ziehung.kind)
    );
}

#[test]
fn fehler_nur_in_tests_zaehlen() {
    for (name, inhalt) in [
        ("crates/zwei/tests/aussen.rs", "#[test]\nfn t() { zwei_b::weg(); }\n"),
        (
            "crates/zwei/src/lib.rs",
            "pub fn doppelt() -> u32 { 2 * eins::zahl() }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { weg(); }\n}\n",
        ),
    ] {
        let mut a = Aufbau::neu();
        let mut d = projekt();
        ersetzen(&mut d, name, inhalt);
        let (l, st) = a.stand(&d);
        assert!(ausgabe(&l).contains("[E0425]"), "{}", ausgabe(&l));
        assert_eq!(paketstand(&st, "zwei-b").stand, Stand::Fehler);
        assert_eq!(paketstand(&st, "eins").stand, Stand::Uebersetzt);
    }
}

#[test]
fn doppelte_meldungen_stehen_nur_einmal_im_text() {
    // Bibliothek mit und ohne --test meldet dieselbe Warnung; Warnungen allein sind kein Fehler
    let mut a = Aufbau::neu();
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/eins/src/lib.rs",
        "pub fn zahl() -> u32 { 7 }\nfn leer() {}\n#[cfg(test)]\nmod tests { }\n",
    );
    ersetzen(&mut d, "crates/eins/src/innen/mod.rs", "");
    let (l, st) = a.stand(&d);
    assert!(matches!(l.ergebnis, PruefErgebnis::Bestanden { .. }));
    // Eine Datei, die niemand mit `mod` einbindet, ist nicht übersetzt
    assert_eq!(st.nicht_uebersetzt, ["crates/eins/src/innen/mod.rs"]);

    let mut a = Aufbau::neu();
    ersetzen(
        &mut d,
        "crates/zwei/src/lib.rs",
        "pub fn doppelt() -> u32 { eins::zahl() }\npub fn x() { weg() }\n#[cfg(test)]\nmod tests { }\n",
    );
    let (l, _) = a.stand(&d);
    assert_eq!(ausgabe(&l).matches("[E0425]").count(), 1, "{}", ausgabe(&l));
}

#[test]
fn was_der_container_nicht_hat_ist_nicht_geprueft() {
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/drei/src/main.rs",
        "const T: &str = include_str!(\"../daten/x.json\");\nfn main() { let _ = T; }\n",
    );
    nur_ungeprueft(&d, "drei", "it reads the file x.json while compiling");
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/drei/src/main.rs",
        "fn main() { let _ = env!(\"CARGO_PKG_NAME\"); }\n",
    );
    nur_ungeprueft(
        &d,
        "drei",
        "it uses CARGO_PKG_NAME, a value that only cargo sets",
    );
}

/// Grundlage von RP-2 in `tests/e2e_rust.rs`: Am Ergebnis ist zu sehen, ob `rustc` die Datei lesen konnte.
#[test]
fn gelesene_datei_ausserhalb_der_kette_ist_zu_erkennen() {
    let ordner = tempfile::tempdir().expect("tempdir");
    let da = ordner.path().join("da.txt");
    std::fs::write(&da, "4711").expect("schreiben");
    let mut d = projekt();
    ersetzen(&mut d, "crates/drei/src/main.rs", &faelle::liest(&da));
    let (_, st) = Aufbau::neu().stand(&d);
    assert_eq!(paketstand(&st, "drei").stand, Stand::Uebersetzt, "{st:?}");

    let weg = faelle::liest(&ordner.path().join("weg.txt"));
    ersetzen(&mut d, "crates/drei/src/main.rs", &weg);
    nur_ungeprueft(&d, "drei", "it reads the file weg.txt while compiling");
}

/// Stellt sich erst beim Übersetzen heraus, dass kein Paket prüfbar ist, ist der Lauf nicht bestanden.
#[test]
fn nichts_geprueft_ist_nicht_bestanden() {
    let mut d = projekt();
    d.retain(|(n, _)| n == "Cargo.toml" || n.starts_with("crates/drei/"));
    ersetzen(
        &mut d,
        "crates/drei/src/main.rs",
        "const T: &str = include_str!(\"x.json\");\nfn main() { let _ = T; }\n",
    );
    let (l, st) = Aufbau::neu().stand(&d);
    let PruefErgebnis::Gescheitert { grund, ausgabe, .. } = &l.ergebnis else {
        panic!("{l:?}");
    };
    assert!(
        grund.contains("no Rust package could be checked (drei: it reads the file x.json"),
        "{grund}"
    );
    assert_eq!((ausgabe.as_str(), st.uebersetzt()), ("", 0));
}

/// Dieselben Meldungen mit einem Grund im Quelltext sind Fehler.
#[test]
fn fehlende_quelle_und_eigener_wert_sind_fehler() {
    for (inhalt, erwartet) in [
        ("mod weg;\nfn main() {}\n", "[E0583]"),
        ("include!(\"weg.rs\");\nfn main() {}\n", "couldn't read"),
        ("fn main() { let _ = env!(\"MEIN_WERT\"); }\n", "MEIN_WERT"),
        ("extern crate weg;\nfn main() {}\n", "[E0463]"),
    ] {
        let mut a = Aufbau::neu();
        let mut d = projekt();
        ersetzen(&mut d, "crates/drei/src/main.rs", inhalt);
        let (l, st) = a.stand(&d);
        assert!(ausgabe(&l).contains(erwartet), "{inhalt}: {}", ausgabe(&l));
        assert_eq!(paketstand(&st, "drei").stand, Stand::Fehler);
    }
}

#[test]
fn angriff_bauskript_und_eigenes_makro_laufen_nie() {
    let mut d = projekt();
    ersetzen(&mut d, "crates/drei/build.rs", "fn main() { panic!() }\n");
    nur_ungeprueft(&d, "drei", "build scripts never run");
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/drei/Cargo.toml",
        &format!("[package]\nname = \"drei\"\nbuild = \"src/main.rs\"\n{KOPF}"),
    );
    nur_ungeprueft(&d, "drei", "build scripts never run");
    for schluessel in ["proc-macro", "proc_macro"] {
        let mut d = projekt();
        ersetzen(
            &mut d,
            "crates/drei/Cargo.toml",
            &format!("[package]\nname = \"drei\"\n{KOPF}[lib]\n{schluessel} = true\n"),
        );
        ersetzen(&mut d, "crates/drei/src/lib.rs", "");
        nur_ungeprueft(&d, "drei", "it is a macro package");
    }
}

#[test]
fn ohne_rust_paket_ist_ein_paket_mit_fremden_nicht_geprueft() {
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/drei/Cargo.toml",
        &format!("[package]\nname = \"drei\"\n{KOPF}[dependencies]\nserde = \"1\"\n"),
    );
    nur_ungeprueft(&d, "drei", "external package `serde`");
}

#[test]
fn kaputte_cargo_toml_kostet_keinen_lauf() {
    let mut a = Aufbau::neu();
    let mut d = projekt();
    ersetzen(&mut d, "crates/drei/Cargo.toml", "[package]\nname = drei\n");
    a.freigeben(rezept(None));
    let f = a.lauf(&d).expect_err("kein Lauf");
    assert!(f.ziehung.is_none(), "{f:?}");
    assert!(
        f.grund.starts_with("crates/drei/Cargo.toml:2:8: error: "),
        "{f}"
    );
    // Kein Paket prüfbar: ebenfalls kein Lauf
    let d = dateien(&[
        (
            "crates/drei/Cargo.toml",
            "[package]\nname = \"drei\"\nedition = \"2021\"\nbuild = \"b.rs\"\n",
        ),
        ("crates/drei/src/lib.rs", ""),
    ]);
    let f = a.lauf(&d).expect_err("kein Lauf");
    assert!(
        f.ziehung.is_none() && f.grund.contains("no Rust package can be checked"),
        "{f}"
    );
    assert!(a.aufrufe().is_empty());
}

/// Ordner mit Verweisen auf die echte Toolchain und einem Rust-Paket. Unter Windows prüft dasselbe der
/// Lauf mit echtem Broker (`tests/e2e_rust.rs`, RP-3).
#[cfg(unix)]
struct Paketordner {
    d: tempfile::TempDir,
    sha: String,
}

/// Baut ein Rust-Paket aus einer fremden Bibliothek `fremd` 1.4.0 mit dem echten `rustc`.
#[cfg(unix)]
fn rust_paket(aendern: impl FnOnce(&mut Paketliste)) -> Paketordner {
    rust_paket_aus(|inhalt| inhalt, aendern)
}

/// Wie [`rust_paket`]; `inhalt` ersetzt die Datei der Bibliothek, bevor die Liste entsteht.
#[cfg(unix)]
fn rust_paket_aus(
    ersetzen: impl FnOnce(Vec<u8>) -> Vec<u8>,
    aendern: impl FnOnce(&mut Paketliste),
) -> Paketordner {
    let d = tempfile::tempdir().expect("tempdir");
    let echt = sysroot();
    // Die Toolchain selbst bleibt, wo sie ist: gleiche Unterordner, keine Kopie
    for o in ["bin", "lib"] {
        std::os::unix::fs::symlink(std::path::Path::new(&echt).join(o), d.path().join(o))
            .expect("verweis");
    }
    let bau = d.path().join("bau");
    std::fs::create_dir(&bau).expect("bau");
    std::fs::write(bau.join("fremd.rs"), "pub fn fremd() -> u32 { 5 }\n").expect("quelle");
    let (programm, _) = ort(&echt);
    let aus = std::process::Command::new(&programm)
        .args([
            "--crate-name",
            "fremd",
            "--edition=2021",
            "--crate-type",
            "lib",
        ])
        .args(["--emit=metadata=libfremd-1.rmeta", "fremd.rs"])
        .current_dir(&bau)
        .status()
        .expect("rustc");
    assert!(aus.success());
    let vv = std::process::Command::new(&programm)
        .arg("-vV")
        .output()
        .expect("rustc -vV");
    let (rustc, commit, ziel) =
        compiler_lesen(&String::from_utf8_lossy(&vv.stdout)).expect("Version");
    let inhalt = ersetzen(std::fs::read(bau.join("libfremd-1.rmeta")).expect("rmeta"));
    let mut liste = Paketliste {
        version: LISTE_VERSION,
        rustc,
        commit,
        ziel,
        dateien: vec![Paketdatei {
            name: s("libfremd-1.rmeta"),
            groesse: inhalt.len() as u64,
            sha256: Sha256Hex::von_bytes(&inhalt).to_string(),
        }],
        pakete: vec![crate::rustpaket::Fremdpaket {
            name: s("fremd"),
            version: s("1.4.0"),
            krate: s("fremd"),
            features: vec![s("mehr")],
            vorgabe: true,
            lizenz: s("MIT"),
            datei: s("libfremd-1.rmeta"),
        }],
    };
    aendern(&mut liste);
    let text = serde_json::to_vec(&liste).expect("json");
    let sha = Sha256Hex::von_bytes(&text).to_string();
    let o = d.path().join(rustpaket::ORDNER).join(&sha);
    std::fs::create_dir_all(&o).expect("ordner");
    std::fs::write(o.join(LISTE), text).expect("liste");
    std::fs::write(o.join("libfremd-1.rmeta"), inhalt).expect("rmeta");
    Paketordner { d, sha }
}

#[cfg(unix)]
impl Paketordner {
    fn aufbau(&self) -> Aufbau {
        // Der Compiler bleibt der echte; nur `--sysroot` und der Paketordner zeigen hierher
        let mut a = Aufbau::mit_ordner(&sysroot());
        let (_, o) = ort(self.d.path().to_str().expect("utf8"));
        a.ort = o;
        a.freigeben(rezept(Some(&self.sha)));
        a
    }

    fn datei(&self, name: &str) -> std::path::PathBuf {
        self.d
            .path()
            .join(rustpaket::ORDNER)
            .join(&self.sha)
            .join(name)
    }
}

#[cfg(unix)]
fn projekt_mit_fremd(angabe: &str) -> Dateien {
    let mut d = projekt();
    ersetzen(
        &mut d,
        "crates/drei/Cargo.toml",
        &format!("[package]\nname = \"drei\"\n{KOPF}[dependencies]\n{angabe}\n"),
    );
    ersetzen(
        &mut d,
        "crates/drei/src/main.rs",
        "fn main() { let _: u32 = fremd::fremd(); }\n",
    );
    d
}

#[cfg(unix)]
#[test]
fn fremde_pakete_kommen_nur_aus_dem_rust_paket() {
    let p = rust_paket(|_| {});
    let mut a = p.aufbau();
    let l = a.lauf(&projekt_mit_fremd("fremd = \"1.2\"")).expect("Lauf");
    let st = stand_lesen(&a.tm, &l.ziehung.kind).expect("Stand");
    assert!(
        st.pakete.iter().all(|p| p.stand == Stand::Uebersetzt),
        "{st:?} {l:?}"
    );
    for (angabe, grund) in [
        ("fremd = \"2\"", "in version `2`"),
        (
            "fremd = { version = \"1\", features = [\"weg\"] }",
            "without the feature `weg`",
        ),
        (
            "fremd = { git = \"https://x/y\" }",
            "does not come from crates.io",
        ),
        (
            "anders = \"1\"",
            "`anders` is not in the approved Rust package",
        ),
        (
            "fremd = { path = \"../../../fremd\" }",
            "outside of the working directory",
        ),
        (
            "fremd = { path = \"/tmp/fremd\" }",
            "outside of the working directory",
        ),
        (
            "fremd = { path = \"../../fremd\" }",
            "which this recipe does not read",
        ),
    ] {
        let l = a.lauf(&projekt_mit_fremd(angabe)).expect("Lauf");
        let st = stand_lesen(&a.tm, &l.ziehung.kind).expect("Stand");
        let p = paketstand(&st, "drei");
        assert_eq!(p.stand, Stand::NichtGeprueft, "{angabe}");
        assert!(
            p.grund.as_deref().is_some_and(|g| g.contains(grund)),
            "{p:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn angriff_ausgetauschtes_rust_paket_haelt_vor_dem_start_an() {
    type Eingriff = fn(&Paketordner);
    let faelle: [(&str, Eingriff); 5] = [
        ("passt nicht zur Liste", |p| {
            std::fs::write(p.datei("libfremd-1.rmeta"), b"anders").expect("schreiben");
        }),
        ("anderen Hash", |p| {
            let mut t = std::fs::read(p.datei(LISTE)).expect("lesen");
            t.push(b' ');
            std::fs::write(p.datei(LISTE), t).expect("schreiben");
        }),
        ("unerwartete Datei", |p| {
            std::fs::write(p.datei("libboese-1.so"), b"x").expect("schreiben");
        }),
        ("ist ein Link", |p| {
            let echt = p.d.path().join("echt.rmeta");
            std::fs::rename(p.datei("libfremd-1.rmeta"), &echt).expect("verschieben");
            std::os::unix::fs::symlink(echt, p.datei("libfremd-1.rmeta")).expect("verweis");
        }),
        ("nicht lesbar", |p| {
            std::fs::rename(p.datei(""), p.d.path().join("weg")).expect("verschieben");
        }),
    ];
    for (grund, eingriff) in faelle {
        let p = rust_paket(|_| {});
        let mut a = p.aufbau();
        eingriff(&p);
        let f = a
            .lauf(&projekt_mit_fremd("fremd = \"1\""))
            .expect_err(grund);
        assert!(f.grund.contains(grund), "{grund}: {f}");
        assert!(f.ziehung.is_none() && a.aufrufe().is_empty(), "{grund}");
    }
}

#[cfg(unix)]
#[test]
fn rust_paket_eines_anderen_compilers_ist_eine_stoerung() {
    let p = rust_paket(|l| l.commit = s("0000"));
    let mut a = p.aufbau();
    let l = a.lauf(&projekt_mit_fremd("fremd = \"1\"")).expect("Lauf");
    let PruefErgebnis::Gescheitert { grund, ausgabe, .. } = &l.ergebnis else {
        panic!("{l:?}");
    };
    assert!(grund.contains("passt nicht zum Rust-Paket"), "{grund}");
    // Keine Diagnose für das Modell, und nach der Sonde startete nichts
    assert_eq!(ausgabe, "");
    assert_eq!(a.aufrufe().len(), 1);
    assert!(crate::prueflauf::fehler_fingerabdruck(&a.tm, &l.ziehung.kind).is_none());
}

/// Der freigegebene Plan entscheidet, was `rustc` bekommt, nicht der Auftrag.
/// Ein unlesbares fremdes Paket hat das Modell nicht verursacht: keine Diagnose, kein Bestehen.
#[cfg(unix)]
#[test]
fn defektes_rust_paket_ist_kein_baufehler() {
    let p = rust_paket_aus(|x| vec![b'x'; x.len()], |_| {});
    let mut a = p.aufbau();
    let l = a.lauf(&projekt_mit_fremd("fremd = \"1\"")).expect("Lauf");
    let PruefErgebnis::Gescheitert { grund, ausgabe, .. } = &l.ergebnis else {
        panic!("{l:?}");
    };
    assert!(grund.contains("drei/src/main.rs"), "{grund}");
    assert_eq!(ausgabe, "");
    assert!(stand_lesen(&a.tm, &l.ziehung.kind).is_none());
}

#[test]
fn angriff_auftrag_neben_dem_plan_startet_nicht() {
    let mut a = Aufbau::neu();
    a.freigeben(rezept(None));
    let aid = freigegebener_plan(&a.tm, "h").expect("frei").approval_id;
    let ort = a.ort.clone();
    let auftrag = rezept(None)
        .rust_auftrag(&projekt(), &ort, Duration::from_secs(60), None)
        .expect("auftrag");
    let programme = a.b.programmnamen();
    let nicht_abbrechen = AtomicBool::new(false);
    type Aenderung = fn(&mut RustAuftrag);
    let aendern: [(&str, Aenderung); 4] = [
        ("optionen", |a| a.optionen.push(s("-Aunused"))),
        ("pakete", |a| a.rezept.pakete = vec![s("crates/eins")]),
        ("datei daneben", |a| {
            a.dateien.push((s("zusatz/x.rs"), b"x".to_vec()))
        }),
        ("schalter", |a| {
            a.optionen.push(s("-Clinker=C:/Windows/System32/cmd.exe"))
        }),
    ];
    for (n, (was, f)) in aendern.into_iter().enumerate() {
        let mut anders = auftrag.clone();
        f(&mut anders);
        let kind = format!("h.pruef-{}", n + 1);
        a.tm.create(&kind, "p", Some("h"), &[], &Principal::System)
            .expect("create");
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            a.tm.transition(&kind, z, uebergang("t".into()), &Principal::System)
                .expect("t");
        }
        a.tm.draw_check_run(&kind, aid, "p", &Principal::System)
            .expect("ziehen");
        let e = rust_kette_ausfuehren(
            &mut a.tm,
            &kind,
            &mut a.b,
            &anders,
            &programme,
            &broker_info(),
            &nicht_abbrechen,
        )
        .expect_err(was);
        assert!(matches!(e, HarnessFehler::NichtZulaessig(_)), "{was}: {e}");
        assert_eq!(a.tm.get(&kind).expect("kind").state, TaskState::Ready);
    }
    // Eine einzelne Freigabe ohne Prüfplan trägt keine Rust-Kette
    bis_ready(&mut a.tm, "einzeln");
    let e = rust_kette_ausfuehren(
        &mut a.tm,
        "einzeln",
        &mut a.b,
        &auftrag,
        &programme,
        &broker_info(),
        &nicht_abbrechen,
    )
    .expect_err("ohne Plan");
    assert!(e.to_string().contains("Ziehung aus einem Pruefplan"), "{e}");
    assert!(a.aufrufe().is_empty());
}

#[test]
fn abbruch_beendet_die_kette() {
    let mut a = Aufbau::neu();
    a.freigeben(rezept(None));
    let ab = AtomicBool::new(false);
    ab.store(true, Ordering::SeqCst);
    let l = a.lauf_mit(&projekt(), &ab).expect("Lauf");
    let PruefErgebnis::Gescheitert { endzustand, .. } = l.ergebnis else {
        panic!("{l:?}");
    };
    assert_eq!(endzustand, TaskState::Cancelled);
    assert!(a.aufrufe().is_empty());
}

#[test]
fn absturz_von_rustc_ist_kein_baufehler() {
    let mut a = Aufbau::neu();
    let mut n = 0;
    let (programm, _) = ort(&sysroot());
    a.b.rust_simulator = Some(Box::new(move |x, u, d| {
        n += 1;
        if n == 3 {
            return (101, b"thread 'rustc' panicked at 'x'\n".to_vec());
        }
        rustc(&programm, x, u, d)
    }));
    a.freigeben(rezept(None));
    let l = a.lauf(&projekt()).expect("Lauf");
    assert!(matches!(l.ergebnis, PruefErgebnis::Gescheitert { .. }));
    assert!(stand_lesen(&a.tm, &l.ziehung.kind).is_none());
    assert!(crate::prueflauf::fehler_fingerabdruck(&a.tm, &l.ziehung.kind).is_none());
}

#[test]
fn broker_ohne_rust_kette_oder_ohne_rustc() {
    let namen = |n: &[&str]| -> Vec<Programmname> {
        n.iter()
            .map(|p| Programmname::neu(p).expect("name"))
            .collect()
    };
    let mit = namen(&["gcc", "rustc"]);
    programm_pruefen(&mit, "0.6.0").expect("0.6.0");
    programm_pruefen(&mit, "1.0.0").expect("1.0.0");
    for v in ["0.5.0", "0.5.9", "", "x.y"] {
        assert!(programm_pruefen(&mit, v).is_err(), "{v}");
    }
    let e = programm_pruefen(&namen(&["gcc"]), "0.6.0").expect_err("ohne rustc");
    assert!(e.contains("kein Programm rustc"), "{e}");
}

#[test]
fn fehlertext_bleibt_in_ganzen_zeilen() {
    let d = |n: usize| Diagnose {
        datei: Some(format!("crates/a/src/{n}.rs")),
        zeile: Some(1),
        spalte: Some(1),
        schwere: Schwere::Fehler,
        text: "x".repeat(100),
    };
    let viele: Vec<Diagnose> = (0..200).map(d).collect();
    let t = fehlertext(&viele);
    assert!(t.len() <= MAX_AUSZUG && t.len() > MAX_AUSZUG - 200);
    assert!(t.ends_with("x\n"));
}

/// Alle Fälle aus K2 bis K3b mit dem Rust-Paket der eingefrorenen Basis. Nur mit `RUST_FAELLE` (Ordner von
/// `rustprobe/faelle.py`), `RUST_PAKETE` (Ordner von `rustprobe/paket.py`) und dessen Hash
/// `RUST_PAKET_SHA`; die CI prüft auf `RUST-FAELLE ok`.
#[cfg(unix)]
#[test]
fn faelle_aus_den_messungen() {
    let (Some(ordner), Some(pakete), Ok(sha)) = (
        std::env::var_os("RUST_FAELLE"),
        std::env::var_os("RUST_PAKETE"),
        std::env::var("RUST_PAKET_SHA"),
    ) else {
        println!("NICHT AUSGEFUEHRT - RUST_FAELLE, RUST_PAKETE oder RUST_PAKET_SHA nicht gesetzt");
        return;
    };
    let d = tempfile::tempdir().expect("tempdir");
    let echt = std::path::PathBuf::from(sysroot());
    for (von, nach) in [
        (echt.join("bin"), "bin"),
        (echt.join("lib"), "lib"),
        (std::path::PathBuf::from(pakete), rustpaket::ORDNER),
    ] {
        std::os::unix::fs::symlink(von, d.path().join(nach)).expect("verweis");
    }
    let alle = faelle::lesen(std::path::Path::new(&ordner));
    let mut maengel = Vec::new();
    let mut rot = 0;
    let naechster = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        let faeden: Vec<_> = (0..4)
            .map(|_| {
                s.spawn(|| {
                    let mut m = Vec::new();
                    while let Some(f) = alle.get(naechster.fetch_add(1, Ordering::SeqCst)) {
                        m.push((f, ein_fall(f, d.path(), &sha)));
                    }
                    m
                })
            })
            .collect();
        for x in faeden {
            for (f, r) in x.join().expect("faden") {
                rot += usize::from(!f.fehler.is_empty());
                if let Err(e) = r {
                    maengel.push(format!("{}: {e}", f.name));
                }
            }
        }
    });
    // Rezept der Neumessung (bench/k2/vorlage-rust.json, mit -Dwarnings): keine Referenzlösung wird
    // aufgehalten, ein Baufehler schon
    let vorlage = include_str!("../../../../bench/k2/vorlage-rust.json");
    let vorlage: serde_json::Value = serde_json::from_str(vorlage).expect("vorlage");
    let optionen: Vec<String> =
        serde_json::from_value(vorlage["rezepte"][0]["optionen"].clone()).expect("optionen");
    let kaputt = alle.iter().find(|f| !f.fehler.is_empty());
    let referenzen: Vec<_> = alle.iter().filter(|f| f.name.starts_with("ref-")).collect();
    assert_eq!(referenzen.len(), 7);
    for f in referenzen.into_iter().chain(kaputt) {
        if let Err(e) = mit_optionen(f, d.path(), &sha, &optionen) {
            maengel.push(format!("vorlage-rust, {}: {e}", f.name));
        }
    }
    assert!(maengel.is_empty(), "{}", maengel.join("\n\n"));
    println!(
        "RUST-FAELLE ok: {} Faelle, {rot} mit Baufehlern",
        alle.len()
    );
}

#[cfg(unix)]
fn ein_fall(f: &faelle::Fall, rust_ordner: &std::path::Path, sha: &str) -> Result<(), String> {
    mit_optionen(f, rust_ordner, sha, &[s(faelle::OPTION)])
}

#[cfg(unix)]
fn mit_optionen(
    f: &faelle::Fall,
    rust_ordner: &std::path::Path,
    sha: &str,
    optionen: &[String],
) -> Result<(), String> {
    let mut a = Aufbau::neu();
    a.ort = ort(rust_ordner.to_str().expect("utf8")).1;
    let mut r = rezept(Some(sha));
    r.optionen = optionen.to_vec();
    a.freigeben(r);
    let l = a.lauf(&f.dateien).map_err(|e| e.to_string())?;
    let st = stand_lesen(&a.tm, &l.ziehung.kind).ok_or(format!("Kette endete: {l:?}"))?;
    let aus = match &l.ergebnis {
        PruefErgebnis::Bestanden { .. } => None,
        PruefErgebnis::Gescheitert { ausgabe, .. } => Some(ausgabe.as_str()),
    };
    faelle::vergleichen(f, aus, &st.ungeprueft())
}

#[test]
fn stand_sagt_welche_datei_uebersetzt_ist() {
    let p = |name: &str, ordner: &str, stand| Paketstand {
        name: s(name),
        ordner: s(ordner),
        stand,
        grund: None,
    };
    let st = RustStand {
        rustc_version: s("1.95.0"),
        pakete: vec![
            p("a", "crates/a", Stand::Uebersetzt),
            p("ab", "crates/ab", Stand::NichtGeprueft),
            p("c", "crates/c", Stand::OhneTests),
        ],
        nicht_uebersetzt: vec![s("crates/a/src/lose.rs")],
    };
    for (datei, da) in [
        ("crates/a/src/lib.rs", true),
        ("crates/a/Cargo.toml", true),
        ("crates/a/src/lose.rs", false),
        ("crates/ab/src/lib.rs", false),
        ("crates/ab/Cargo.toml", false),
        ("crates/c/src/lib.rs", true),
        ("crates/c/tests/t.rs", false),
        ("Cargo.toml", true),
    ] {
        assert_eq!(st.deckt(datei, false), da, "{datei}");
        assert_eq!(st.deckt(&datei.to_ascii_uppercase(), true), da, "{datei}");
    }
}

const LOCK: &str = "version = 4\n\n[[package]]\nname = \"drei\"\nversion = \"0.3.1\"\n\n[[package]]\n\
    name = \"eins\"\nversion = \"0.3.1\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\
    source = \"registry\"\n\n[[package]]\nname = \"zwei-b\"\nversion = \"0.3.1\"\ndependencies = [\n \"eins\",\n]\n";

/// ADR-052: Woran `cargo --locked` scheitert, ist ein Fehler, mit der Zeile, die ihn behebt.
#[test]
fn cargo_lock_muss_zu_den_paketen_passen() {
    let mut a = Aufbau::neu();
    let mut d = projekt();
    ersetzen(&mut d, "Cargo.lock", LOCK);
    assert!(matches!(
        a.stand(&d).0.ergebnis,
        PruefErgebnis::Bestanden { .. }
    ));
    for (alt, neu, meldung) in [
        (" \"eins\",\n", "", "Cargo.lock:17:1: error: package `zwei-b` needs `eins` in its Cargo.toml; add the line \"eins\","),
        (" \"eins\",\n", " \"eins\",\n \"serde\",\n", "does not need `serde` any more"),
        ("name = \"drei\"\nversion = \"0.3.1\"", "name = \"drei\"\nversion = \"0.3.0\"", "has version 0.3.1 in its Cargo.toml, but 0.3.0 here"),
        ("name = \"drei\"", "name = \"vier\"", "the package `drei` has no [[package]] entry"),
        ("version = 4", "version = ", "Cargo.lock: error: the file is not valid TOML"),
    ] {
        let mut a = Aufbau::neu();
        let neu = LOCK.replacen(alt, neu, 1);
        assert_ne!(neu, LOCK);
        ersetzen(&mut d, "Cargo.lock", &neu);
        let (l, _) = a.stand(&d);
        assert!(ausgabe(&l).contains(meldung), "{}", ausgabe(&l));
    }
    // Zweite Version, Reihenfolge, unbekanntes Paket, Umbenennung, Ziel und gemeinsame Angabe
    let fall = |toml: &str, lock: &str| {
        let mut d = dateien(&[
            (
                "Cargo.toml",
                "[workspace]\n[workspace.dependencies]\neins = { path = \"crates/eins\" }\n",
            ),
            (
                "crates/eins/Cargo.toml",
                "[package]\nname = \"eins\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
            ),
            ("crates/eins/src/lib.rs", ""),
            (
                "crates/b/Cargo.toml",
                &format!(
                    "[package]\nname = \"b\"\nversion = \"1.0.0\"\nedition = \"2021\"\n{toml}"
                ),
            ),
            ("crates/b/src/lib.rs", ""),
        ]);
        let p = |n: &str, v: &str| format!("[[package]]\nname = \"{n}\"\nversion = \"{v}\"\n");
        let lock = format!(
            "{}{}{}{}{}dependencies = [{lock}]\n",
            p("eins", "1.0.0"),
            p("serde", "1.0.0"),
            p("serde", "2.0.0"),
            p("toml", "1.0.0"),
            p("b", "1.0.0")
        );
        ersetzen(&mut d, "Cargo.lock", &lock);
        match Aufbau::neu().stand(&d).0.ergebnis {
            PruefErgebnis::Bestanden { .. } => String::new(),
            PruefErgebnis::Gescheitert { ausgabe, .. } => ausgabe,
        }
    };
    let anders = if cfg!(windows) { "unix" } else { "windows" };
    let toml = format!(
        "[dependencies]\neins.workspace = true\n[target.'cfg({anders})'.dependencies]\n\
         s = {{ package = \"serde\", version = \"1\" }}\n"
    );
    assert_eq!(fall(&toml, "\"eins\", \"serde 1.0.0\""), "");
    assert!(fall(&toml, "\"serde 1.0.0\", \"eins\"").contains("not in alphabetical order"));
    assert!(fall(&toml, "\"eins\"").contains("\"serde <one of 1.0.0, 2.0.0>\""));
    let toml = format!("[target.'cfg({anders})'.dependencies]\nrand = \"1\"\n");
    assert!(fall(&toml, "").contains("has no package `rand`"));
}

/// ADR-052: `unwrap()` zählt nur, wenn das Projekt es verbietet, und im Zweifel nicht.
#[test]
fn verbotenes_unwrap_ist_ein_fehler() {
    let lauf = |lint: &str, warnungen: bool, mehr: &[(&str, &str)]| {
        let mut d = projekt();
        let zwei = format!(
            "[package]\nname = \"zwei-b\"\n{KOPF}[lints]\nworkspace = true\n[dependencies]\neins.workspace = true\n"
        );
        ersetzen(&mut d, "crates/zwei/Cargo.toml", &zwei);
        let wurzel = String::from_utf8(d[0].1.clone()).expect("utf8")
            + &format!("[workspace.lints.clippy]\n{lint}\n");
        ersetzen(&mut d, "Cargo.toml", &wurzel);
        ersetzen(
            &mut d,
            "crates/zwei/tests/aussen.rs",
            "// .unwrap()\n#[test]\nfn t() {\n    let _ = \".unwrap()\";\n    Some(1).unwrap();\n    \
             Some(2).expect(\"x\");\n    Some(3).unwrap_or(4);\n}\n",
        );
        // Ohne [lints] gilt die Regel dort nicht
        ersetzen(
            &mut d,
            "crates/drei/src/main.rs",
            "fn main() { Some(1).unwrap(); }\n",
        );
        for (n, t) in mehr {
            ersetzen(&mut d, n, t);
        }
        let mut a = Aufbau::neu();
        let mut r = rezept(None);
        if warnungen {
            r.optionen = vec![s("-Dwarnings")];
        }
        a.freigeben(r);
        let l = a.lauf(&d).expect("lauf");
        let st = stand_lesen(&a.tm, &l.ziehung.kind).expect("stand");
        let text = match l.ergebnis {
            PruefErgebnis::Bestanden { .. } => String::new(),
            PruefErgebnis::Gescheitert { ausgabe, .. } => ausgabe,
        };
        (text, st)
    };
    let (t, st) = lauf("unwrap_used = \"warn\"", true, &[]);
    assert_eq!(t.lines().count(), 1, "{t}");
    assert!(
        t.starts_with(
            "crates/zwei/tests/aussen.rs:5:13: error: `unwrap()` is not allowed in this project, also \
             not in tests (clippy::unwrap_used in Cargo.toml); use `expect("
        ),
        "{t}"
    );
    assert_eq!(paketstand(&st, "zwei-b").stand, Stand::Fehler);
    assert_eq!(paketstand(&st, "drei").stand, Stand::Uebersetzt);
    let (t, _) = lauf(
        "unwrap_used = { level = \"deny\", priority = 1 }\nexpect_used = \"deny\"",
        false,
        &[],
    );
    assert!(
        t.contains(":5:13: ") && t.contains("aussen.rs:6:13: error: `expect()`"),
        "{t}"
    );
    assert!(!t.contains("reason"), "{t}");

    for (lint, warnungen, mehr) in [
        ("unwrap_used = \"warn\"", false, &[][..]),
        ("unwrap_used = \"allow\"", true, &[]),
        ("todo = \"deny\"", true, &[]),
        (
            "unwrap_used = \"deny\"",
            true,
            &[("clippy.toml", "allow-unwrap-in-tests = true\n")],
        ),
        (
            "unwrap_used = \"deny\"",
            true,
            &[(
                "crates/zwei/src/lib.rs",
                "#![allow(clippy::unwrap_used)]\npub fn doppelt() -> u32 { eins::zahl() }\n",
            )],
        ),
        (
            "unwrap_used = \"deny\"",
            true,
            &[(
                "crates/eins/src/innen/mod.rs",
                "#![allow(dead_code)]\npub struct A;\nimpl A { pub fn unwrap(&self) {} }\npub fn zahl() -> u32 { 7 }\n",
            )],
        ),
        // Eine Datei, die kein `mod` nennt, liest auch Clippy nicht
        (
            "unwrap_used = \"deny\"",
            true,
            &[
                ("crates/zwei/tests/aussen.rs", "#[test]\nfn t() {}\n"),
                (
                    "crates/zwei/src/lose.rs",
                    "pub fn x() { Some(1).unwrap(); }\n",
                ),
            ],
        ),
    ] {
        assert_eq!(lauf(lint, warnungen, mehr).0, "", "{lint} {mehr:?}");
    }
    // Baufehler und Verstoß stehen in einer Antwort
    let (t, _) = lauf(
        "unwrap_used = \"deny\"",
        true,
        &[(
            "crates/zwei/src/lib.rs",
            "pub fn doppelt() -> u32 { weg(); Some(1).unwrap() }\n",
        )],
    );
    assert!(
        t.contains("[E0425]") && t.contains("lib.rs:1:42: error: `unwrap()`"),
        "{t}"
    );
}
