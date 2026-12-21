//! AP 4.I-b, I-V11 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, Abschnitt 4, SW-1 bis SW-8,
//! UW-1 bis UW-9, S-A, S-B): Workspace Manager mit genau einem Strang. Die Kopie gibt es bis I-V12
//! (Planfeld `parallel`) nur im Test: `cli::run_mit_schrittoptionen` mit
//! `Schrittoptionen { kopie: true }`. Skript-Server (**kein Modell**, keine Leistungsaussage),
//! Testbroker mit nachgebautem GCC.
//!
//! - KI-11.1 (AK-5): Kopie anlegen, Inhalt und Hashes gleich, Dateien ohne Leseerlaubnis und
//!   Ordner der Versionsverwaltung nicht kopiert, Ereignis `goose.strang`, Basis als Artefakt;
//!   ohne bestandenen Prüflauf keine Übernahme (AK-6).
//! - KI-11.2 (AK-3): Link, Abzweigung, harter Verweis, `:` im Namen, reservierter Name: kein Strang
//!   (je Plattform, was dort möglich ist); unter Linux sind Namen, die sich nur in der Groß- und
//!   Kleinschreibung unterscheiden, erlaubt (SW-4 nur unter Windows und macOS).
//! - KI-11.3 (AK-1, AK-2, AK-4): Entscheidung über den logischen Pfad, Sperre im Hauptordner gilt
//!   in der Kopie; Pfade in den Hauptordner, in eine andere Kopie und mit `..` abgelehnt; Link oder
//!   Abzweigung in der Kopie: Schreiben abgelehnt, Übernahme nur als Konflikt.
//! - KI-11.4 / KI-11.5: der Prüflauf baut die Kopie, ihr Dateistand ist nach der Übernahme der
//!   des Hauptordners; Übernahme als schneller Vorlauf, Schritt `COMPLETED`, Kopie entfernt.
//!   KI-11.5b: fehlt der Kopie eine Datei eines Rezepts (Leseverbot), schreibt die Übernahme
//!   nichts (Konflikt), weil der Nachweis nicht für den Hauptordner gälte.
//! - KI-11.5c (UW-7): Schreibverbot zum Zeitpunkt der Übernahme: Konflikt, nichts geschrieben.
//! - KI-11.6 (AK-8, AK-6): Hauptordner ohne Überschneidung geändert: Auffrischen, der alte PASS gilt
//!   nicht mehr, neuer Prüflauf, dann Übernahme; KI-11.6b: höchstens 3 Auffrischungen.
//! - KI-11.7 (AK-7): Überschneidung: Konflikt, nichts geschrieben, Schritt und Workflow `BLOCKED`;
//!   dieselbe Änderung in Strang und Hauptordner ist keine Überschneidung.
//! - KI-11.8: in der Kopie gelöschte Datei: Konflikt; im Hauptordner gelöschte Datei: Konflikt.
//! - KI-11.9 (AK-9): Abbruch zwischen `beginn` und `ende` der Übernahme, **nachgebildet** über ein
//!   echtes Scheitern des Schreibens (ADR-014); der nächste Aufruf setzt ohne Zug fort, oder
//!   Konflikt, wenn eine Datei weder den alten noch den neuen Inhalt hat (UW-8). Den externen
//!   Killer kann es erst mit I-V12 geben (das Programm legt bis dahin keine Kopien an).
//! - KI-11.10 (AK-15): Grenzen (Dateien, Bytes, Zahl der Kopien): kein Strang, Meldung, der
//!   Schritt arbeitet im Hauptordner.

mod gemeinsam;

use std::path::{Path, PathBuf};

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, Ablauf};
use gemeinsam::pruefaufbau::schreiben;
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, schreibaufruf, skript, text, ALIAS,
};
use proxy_goose_bridge::ablauf::Schrittoptionen;
use proxy_goose_bridge::cli::run_mit_schrittoptionen;
use proxy_goose_bridge::pruefung::TOR_WERKZEUG;
use proxy_goose_bridge::strang::{
    self, AUSSERHALB, EREIGNIS_STRANG, EREIGNIS_UEBERNAHME, MAX_DATEIEN, MAX_KOPIEN,
    WERKZEUG as WERKZEUG_STRANG, WERKZEUG_UEBERNAHME,
};
use proxy_goose_bridge::Bridge;
use proxy_policy::fs::RealFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_sandbox::pruefplan::dateistand;
use proxy_tasks::{TaskState, CHECK_PLAN_EVIDENCE, STEP_EVIDENCE};
use serde_json::{json, Value};

const TASK: &str = "wf.schritt-s1";
const C_H: &str = "int c(void);\n";
const C_C: &str = "int c(void){return 3;}\n";

// ---------------------------------------------------------------------------------------------
// Aufbau

/// Ein Workflow `wf` mit einem Schritt `s1` (Rolle `coder`, Dateien `include/c.h` und `src/c.c`),
/// Prüfplan mit 8 Läufen.
struct Fall {
    x: Ablauf,
    server: Skriptserver,
    _rt: tokio::runtime::Runtime,
    _n: std::sync::MutexGuard<'static, ()>,
}

impl Fall {
    fn neu() -> Fall {
        let n = nacheinander();
        let rt = laufzeit();
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        let mut s1 = schritt_json("s1", "Implement c", "src/c.c", &[]);
        s1["dateien"] = json!(["include/c.h", "src/c.c"]);
        let x = Ablauf::neu(server.port, plan_mit(vec![s1]), Some((8, 3_600_000)));
        Fall {
            x,
            server,
            _rt: rt,
            _n: n,
        }
    }

    fn folge(&self, folge: Vec<Chat>) {
        self.server.aendern(|sk| sk.folge = folge.into());
    }

    /// `schritt` mit Arbeitskopie und höchstens `max` Modellschritten.
    fn rufen(&self, max: &str) -> (i32, String, String) {
        let args = self.x.schritt_args(max);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_mit_schrittoptionen(
            &args,
            &mut out,
            &mut err,
            &self.x.quelle,
            Schrittoptionen {
                kopie: true,
                ..Default::default()
            },
        );
        (
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    fn schritt(&self, max: &str) -> Value {
        let (code, out, err) = self.rufen(max);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn fehler(&self, max: &str) -> String {
        let (code, out, err) = self.rufen(max);
        assert_eq!(code, 1, "schritt sollte scheitern: {out}");
        err
    }

    fn proj(&self) -> &Path {
        &self.x.a.proj
    }

    /// `<Ordner des Event Store>/straenge/wf.schritt-s1`.
    fn kopie(&self) -> PathBuf {
        self.x.a.wurzel.join(strang::ORDNER).join(TASK)
    }

    fn anfragen(&self) -> usize {
        chat_anfragen(&self.server).len()
    }

    /// Ereignisse `kind` mit `art`.
    fn arten(&self, kind: &str, art: &str) -> Vec<Value> {
        self.x
            .a
            .ereignisse(kind)
            .into_iter()
            .filter(|p| p["art"] == art)
            .collect()
    }

    fn entscheidungen(&self) -> Vec<Value> {
        self.x.a.ereignisse("policy.decision")
    }

    /// Eine Bridge auf dem Event Store (nur solange kein Aufruf läuft; R-2).
    fn bridge(&self) -> Bridge<RealFs> {
        let regeln = std::fs::read_to_string(&self.x.a.regeln).expect("regeln");
        let policy = Policy::from_toml(&regeln, PathFlavor::native()).expect("policy");
        let ablage =
            proxy_sandbox::ablage::oeffnen(Path::new(&self.x.a.db)).expect("ablage oeffnen");
        Bridge::new(policy, RealFs, ablage).expect("bridge")
    }

    fn regel_anhaengen(&self, regel: &str) {
        let mut r = std::fs::read_to_string(&self.x.a.regeln).expect("regeln");
        r.push_str(regel);
        std::fs::write(&self.x.a.regeln, r).expect("regeln");
    }
}

/// `write` mit einem Pfad relativ zum Arbeitsverzeichnis der Goose-Sitzung (in einem Strang: die
/// Kopie).
fn relativ(rel: &str, inhalt: &str) -> Chat {
    Chat {
        werkzeug: Some((
            "write".to_owned(),
            json!({ "path": rel, "content": inhalt }),
        )),
        ..Chat::default()
    }
}

fn unter(wurzel: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(wurzel.to_path_buf(), |p, t| p.join(t))
}

fn lies(wurzel: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(unter(wurzel, rel)).ok()
}

fn sha(inhalt: &str) -> String {
    Sha256Hex::von_bytes(inhalt.as_bytes()).as_str().to_owned()
}

/// Dateistand des Rezepts `lib` (`src/*.c`, `include/*.h`) unabhängig von der Bridge berechnet.
fn stand_von(wurzel: &Path) -> String {
    let mut d = Vec::new();
    for (ordner, endung) in [("include", ".h"), ("src", ".c")] {
        let mut namen: Vec<String> = std::fs::read_dir(wurzel.join(ordner))
            .expect("ordner")
            .map(|e| {
                e.expect("eintrag")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|n| n.ends_with(endung) && !n.starts_with('.'))
            .collect();
        namen.sort();
        for n in namen {
            let rel = format!("{ordner}/{n}");
            let b = std::fs::read(unter(wurzel, &rel)).expect("lesen");
            d.push((rel, b));
        }
    }
    d.sort();
    dateistand(&d).as_str().to_owned()
}

#[cfg(unix)]
fn ordner_link(ziel: &Path, link: &Path) {
    std::os::unix::fs::symlink(ziel, link).expect("symlink");
}

/// Abzweigung (Junction): ohne Administratorrechte anlegbar.
#[cfg(windows)]
fn ordner_link(ziel: &Path, link: &Path) {
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(ziel)
        .status()
        .expect("mklink");
    assert!(st.success(), "mklink /J");
}

fn nachweis(f: &Fall, task: &str, check: &str) -> Option<String> {
    f.x.nachweise(task)
        .into_iter()
        .find(|b| b["check"] == check)
        .and_then(|b| b["reference"].as_str().map(str::to_owned))
}

// ---------------------------------------------------------------------------------------------
// KI-11.1

/// KI-11.1 (AK-5): Kopie im Ordner des Event Store; jede lesbare Datei mit gleichem Inhalt und
/// Hash, `geheim/` (Leseverbot) und `.git/` nicht kopiert; je Datei eine Leseentscheidung
/// (`proxy_strang`); `goose.strang` mit Ordner, logischem Ordner, Basis, Zahl und Summe; die Basis
/// liegt als Artefakt. Das Modell schreibt nur in die Kopie, die Entscheidung nennt beide Pfade.
/// Ohne bestandenen Prüflauf übernimmt niemand (AK-6); der nächste Aufruf arbeitet im selben
/// Strang weiter (kein zweites Anlegen) bis zur Übernahme.
#[test]
fn ki_11_1_kopie_anlegen_inhalt_hashes_ereignisse() {
    let f = Fall::neu();
    schreiben(f.proj(), "geheim/schluessel.txt", "GEHEIM-11-1\n");
    schreiben(f.proj(), ".git/config", "[core]\n");
    schreiben(f.proj(), "docs/readme.txt", "Readme\n");
    f.folge(vec![relativ("include/c.h", C_H)]);

    let e = f.schritt("1");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    assert!(e["meldung"].is_null(), "{e}");
    let sid = e["schritt"]["session_id"].as_str().expect("sid").to_owned();
    let kopie = f.kopie();
    assert_eq!(e["strang"]["kopie"], pfad(&kopie), "{e}");
    assert_eq!(e["strang"]["entfernt"], false);
    assert_eq!(e["strang"]["auffrischungen"], 0);

    // Inhalt: lesbare Dateien gleich, verbotene und Versionsverwaltung fehlen
    let lesbar = ["docs/readme.txt", "include/a.h", "src/a.c", "src/b.c"];
    for rel in lesbar {
        assert_eq!(lies(&kopie, rel), lies(f.proj(), rel), "{rel}");
    }
    assert!(!kopie.join("geheim").exists(), "Leseverbot nicht kopiert");
    assert!(
        !kopie.join(".git").exists(),
        "Versionsverwaltung nicht kopiert"
    );
    // Das Modell schrieb in die Kopie, nicht in den Hauptordner
    assert_eq!(lies(&kopie, "include/c.h").as_deref(), Some(C_H));
    assert!(lies(f.proj(), "include/c.h").is_none());

    // Ereignis goose.strang (SW-7) und Basis (Artefakt)
    let anlegen = f.arten(EREIGNIS_STRANG, "anlegen");
    assert_eq!(anlegen.len(), 1, "{anlegen:?}");
    let a = &anlegen[0];
    assert_eq!(a["ordner"], pfad(&kopie));
    assert_eq!(a["logisch"], pfad(f.proj()));
    assert_eq!(a["session_id"], sid.as_str());
    assert_eq!(a["dateien"], lesbar.len());
    assert_eq!(a["ausgelassen"], 1, "geheim/schluessel.txt");
    let summe: usize = lesbar
        .iter()
        .map(|r| lies(f.proj(), r).expect("datei").len())
        .sum();
    assert_eq!(a["bytes"], summe);
    let basis = strang::basis_lesen(&f.x.a.wurzel, a["basis"].as_str().expect("basis"))
        .expect("basis lesbar");
    assert_eq!(basis.len(), lesbar.len());
    for rel in lesbar {
        assert_eq!(
            basis.get(rel),
            Some(&sha(&lies(f.proj(), rel).expect("datei"))),
            "{rel}"
        );
    }

    // SW-5: je Datei eine Leseentscheidung auf dem Pfad im Hauptordner
    let d = f.entscheidungen();
    let lesen: Vec<&Value> = d
        .iter()
        .filter(|p| p["goose"]["werkzeug"] == WERKZEUG_STRANG)
        .collect();
    assert_eq!(lesen.len(), lesbar.len() + 1, "{lesen:?}");
    for p in &lesen {
        assert_eq!(p["action"]["category"], "read");
        assert_eq!(p["action"]["task_id"], TASK);
        let ziel = p["action"]["path"].as_str().expect("pfad");
        assert!(ziel.starts_with(&pfad(f.proj())), "{ziel}");
        let erlaubt = p["decision"]["effect"] == "allow";
        assert_eq!(erlaubt, !ziel.contains("geheim"), "{p}");
    }
    // S-A: Schreibentscheidung über den logischen Pfad, der physische steht dabei
    let schreiben_d: Vec<&Value> = d
        .iter()
        .filter(|p| p["action"]["category"] == "write" && p["action"]["task_id"] == TASK)
        .collect();
    assert_eq!(schreiben_d.len(), 1, "{schreiben_d:?}");
    let w = schreiben_d[0];
    assert_eq!(w["decision"]["effect"], "allow");
    assert_eq!(
        w["action"]["path"],
        pfad(&unter(f.proj(), "include/c.h")),
        "{w}"
    );
    let physisch = w["goose"]["strang_pfad"].as_str().expect("strang_pfad");
    assert!(
        physisch.starts_with(&pfad(&kopie)) && physisch.ends_with("c.h"),
        "{physisch}"
    );

    // AK-6: ohne bestandenen Prüflauf keine Übernahme, nichts geschrieben
    {
        let b = f.bridge();
        let g = strang::uebernehmen(&b, &sid).expect_err("ohne PASS");
        assert!(g.contains("no passing check run"), "{g}");
    }
    assert!(lies(f.proj(), "include/c.h").is_none());
    assert!(f.x.a.ereignisse(EREIGNIS_UEBERNAHME).is_empty());

    // Weiter im selben Strang bis zur Übernahme
    f.folge(vec![relativ("src/c.c", C_C), text("Done.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["session_id"], sid.as_str(), "{e}");
    assert_eq!(e["schritt"]["sitzung_neu"], false);
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    assert_eq!(
        f.arten(EREIGNIS_STRANG, "anlegen").len(),
        1,
        "kein zweites Anlegen"
    );
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/c.c").as_deref(), Some(C_C));
    assert_eq!(
        lies(f.proj(), "geheim/schluessel.txt").as_deref(),
        Some("GEHEIM-11-1\n")
    );
    f.x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KI-11.2, KI-11.10: kein Strang

/// Bereitet `vorbereiten` den Hauptordner (oder den Ordner der Kopien) vor, legt `schritt` keine
/// Kopie an: Meldung mit `erwartet`, kein Ereignis `goose.strang`, kein Ordner; der Schritt
/// arbeitet im Hauptordner.
fn ohne_strang(vorbereiten: impl FnOnce(&Fall), erwartet: &str) {
    let f = Fall::neu();
    vorbereiten(&f);
    f.folge(vec![relativ("include/c.h", C_H)]);
    let e = f.schritt("1");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    let m = e["meldung"].as_str().unwrap_or_default();
    assert!(
        m.contains("no working copy for step s1")
            && m.contains("the step works in the main folder")
            && m.contains(erwartet),
        "{erwartet}: {m}"
    );
    assert!(e.get("strang").is_none(), "{e}");
    assert!(!f.kopie().exists(), "keine Kopie zurückgelassen");
    assert!(f.x.a.ereignisse(EREIGNIS_STRANG).is_empty());
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    f.x.kette_ok();
}

/// KI-11.2 (AK-3, SW-3, SW-4): Link, Abzweigung, harter Verweis, `:` und reservierter Name im
/// Hauptordner: kein Strang. Unter Linux sind zwei Namen, die sich nur in der Schreibweise
/// unterscheiden, erlaubt (Kopie enthält beide).
#[test]
fn ki_11_2_link_abzweigung_harter_verweis_namen_kein_strang() {
    // Abzweigung (Windows: Junction, sonst Link auf einen Ordner)
    ohne_strang(
        |f| {
            std::fs::create_dir_all(f.proj().join("docs")).expect("docs");
            ordner_link(
                &f.proj().join("src"),
                &f.proj().join("docs").join("abzweig"),
            );
        },
        "docs/abzweig is a link or junction",
    );
    // harter Verweis (alle Plattformen)
    ohne_strang(
        |f| {
            std::fs::create_dir_all(f.proj().join("docs")).expect("docs");
            std::fs::hard_link(unter(f.proj(), "src/b.c"), unter(f.proj(), "docs/zweit.c"))
                .expect("hard link");
        },
        "more than one hard link",
    );
    #[cfg(unix)]
    {
        // Link auf eine Datei
        ohne_strang(
            |f| {
                std::fs::create_dir_all(f.proj().join("docs")).expect("docs");
                std::os::unix::fs::symlink(
                    unter(f.proj(), "src/a.c"),
                    unter(f.proj(), "docs/verweis.c"),
                )
                .expect("symlink");
            },
            "docs/verweis.c is a link or junction",
        );
        // `:` (unter Windows ein alternativer Datenstrom) und reservierter Name
        ohne_strang(|f| schreiben(f.proj(), "docs/a:b.c", "x\n"), "docs/a:b.c");
        ohne_strang(|f| schreiben(f.proj(), "docs/con.c", "x\n"), "docs/con.c");
    }
    #[cfg(target_os = "linux")]
    {
        // Linux unterscheidet die Schreibweise: beide Dateien kommen in die Kopie
        let f = Fall::neu();
        schreiben(f.proj(), "docs/X.txt", "gross\n");
        schreiben(f.proj(), "docs/x.txt", "klein\n");
        f.folge(vec![relativ("include/c.h", C_H)]);
        let e = f.schritt("1");
        assert!(e["meldung"].is_null(), "{e}");
        assert_eq!(lies(&f.kopie(), "docs/X.txt").as_deref(), Some("gross\n"));
        assert_eq!(lies(&f.kopie(), "docs/x.txt").as_deref(), Some("klein\n"));
    }
}

/// KI-11.10 (AK-15, SW-8): mehr als 20.000 Dateien, mehr als 256 MiB, schon 4 Kopien: kein Strang,
/// Meldung; der Schritt arbeitet im Hauptordner.
#[test]
fn ki_11_10_grenzen_kein_strang() {
    ohne_strang(
        |f| {
            let o = f.proj().join("viele");
            std::fs::create_dir_all(&o).expect("viele");
            for i in 0..=MAX_DATEIEN {
                std::fs::write(o.join(format!("f{i:05}.txt")), b"x").expect("datei");
            }
        },
        &format!("more than {MAX_DATEIEN} files"),
    );
    ohne_strang(
        |f| {
            std::fs::create_dir_all(f.proj().join("docs")).expect("docs");
            let d = std::fs::File::create(unter(f.proj(), "docs/gross.bin")).expect("gross");
            d.set_len(strang::MAX_BYTES + 1).expect("set_len");
        },
        "larger than 256 MiB",
    );
    ohne_strang(
        |f| {
            let s = f.x.a.wurzel.join(strang::ORDNER);
            for i in 0..MAX_KOPIEN {
                std::fs::create_dir_all(s.join(format!("andere-{i}"))).expect("kopie");
            }
        },
        &format!("{MAX_KOPIEN} working copies exist already"),
    );
}

// ---------------------------------------------------------------------------------------------
// KI-11.3

/// KI-11.3 (AK-1, AK-2, AK-4, S-A): in der Kopie entscheidet die Richtlinie über den logischen
/// Pfad: `src/c.c` erlaubt die Regel `proj-write` (die Kopie nennt keine Regel), `include/c.h`
/// sperrt die Regel des Menschen für `<proj>/include` auch in der Kopie. Absoluter Pfad in den
/// Hauptordner und Pfad in eine andere Kopie: ohne Regelprüfung abgelehnt ([`AUSSERHALB`]); `..`
/// lehnt schon die lexikalische Prüfung ab. Übernommen wird nur `src/c.c`.
#[test]
fn ki_11_3_logischer_pfad_sperren_und_ausserhalb() {
    let f = Fall::neu();
    f.regel_anhaengen(&format!(
        "\n[[rule]]\nid = \"include-sperre\"\neffect = \"deny\"\ncategories = [\"write\"]\n\
         paths = ['{}']\n",
        pfad(&f.proj().join("include"))
    ));
    let andere = f.x.a.wurzel.join(strang::ORDNER).join("wf.schritt-s9");
    let mut folge = vec![
        relativ("src/c.c", C_C),
        relativ("include/c.h", C_H),
        schreibaufruf(&unter(f.proj(), "src/x.c"), "int x;\n", 42),
        schreibaufruf(&unter(&andere, "src/x.c"), "int x;\n", 42),
        relativ("../../proj/src/y.c", "int y;\n"),
    ];
    #[cfg(windows)]
    folge.extend([
        relativ("D:\\fremd\\z.c", "int z;\n"),
        relativ("\\\\server\\freigabe\\z.c", "int z;\n"),
    ]);
    let n = folge.len();
    folge.push(text("Done."));
    f.folge(folge);

    let e = f.schritt("10");
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["strang"]["ergebnis"], "uebernommen", "{e}");
    assert_eq!(e["strang"]["dateien"], json!(["src/c.c"]), "{e}");
    assert_eq!(lies(f.proj(), "src/c.c").as_deref(), Some(C_C));
    for rel in ["include/c.h", "src/x.c", "src/y.c"] {
        assert!(lies(f.proj(), rel).is_none(), "{rel}");
    }
    assert!(!andere.exists());
    assert!(!f.kopie().exists(), "Kopie nach der Übernahme entfernt");

    let d = f.entscheidungen();
    let pfad_d = |rel: &str| -> Value {
        d.iter()
            .find(|p| {
                p["action"]["category"] == "write"
                    && p["action"]["path"] == pfad(&unter(f.proj(), rel))
                    && p["goose"]["strang_pfad"].is_string()
            })
            .cloned()
            .unwrap_or_else(|| panic!("keine Entscheidung für {rel}: {d:?}"))
    };
    let c = pfad_d("src/c.c");
    assert_eq!(c["decision"]["effect"], "allow", "{c}");
    assert!(c["decision"]["matched_rules"]
        .as_array()
        .expect("regeln")
        .contains(&json!("proj-write")));
    let h = pfad_d("include/c.h");
    assert_eq!(h["decision"]["effect"], "deny", "{h}");
    assert!(
        h["decision"]["matched_rules"]
            .as_array()
            .expect("regeln")
            .contains(&json!("include-sperre")),
        "die Sperre des Menschen gilt in der Kopie: {h}"
    );
    let aussen: Vec<&Value> = d
        .iter()
        .filter(|p| p["decision"]["reason"] == AUSSERHALB)
        .collect();
    // absoluter Pfad in den Hauptordner, andere Kopie; unter Windows dazu das andere Laufwerk
    // (UNC lehnt je nach Form schon die lexikalische Prüfung ab)
    let erwartet = if cfg!(windows) { 3..=4 } else { 2..=2 };
    assert!(erwartet.contains(&aussen.len()), "{aussen:?}");
    assert!(aussen
        .iter()
        .all(|p| p["decision"]["effect"] == "deny" && p["action"]["task_id"] == TASK));
    // `..` lehnt schon die lexikalische Prüfung ab (ADR-005), ebenfalls ohne Regelprüfung
    assert!(
        d.iter().any(|p| p["action"]["tool"] == "write"
            && p["decision"]["effect"] == "deny"
            && p["decision"]["reason"]
                .as_str()
                .is_some_and(|r| r.contains("'..' segments are not allowed"))),
        "{d:?}"
    );
    // Alle Pfade außerhalb der Kopie (auch unter Windows Laufwerk und UNC) abgelehnt: je Aufruf
    // genau eine Ablehnung (Werkzeug `write` ohne Regelprüfung oder Kategorie `write` per Regel)
    let abgelehnt = d
        .iter()
        .filter(|p| {
            (p["action"]["tool"] == "write" || p["action"]["category"] == "write")
                && p["action"]["task_id"] == TASK
                && p["decision"]["effect"] == "deny"
        })
        .count();
    assert_eq!(abgelehnt, n - 1, "alle außer src/c.c: {d:?}");
    f.x.kette_ok();
}

/// KI-11.3b (AK-3 in der Kopie): Ein Link oder eine Abzweigung in der Kopie (hier vom Test
/// angelegt) führt nicht aus ihr heraus: Schreiben dadurch abgelehnt (physische Prüfung); die
/// Übernahme sieht den Link und endet als Konflikt, nichts wird in den Hauptordner geschrieben.
#[test]
fn ki_11_3b_link_in_der_kopie() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H)]);
    let e = f.schritt("1");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    let kopie = f.kopie();
    std::fs::create_dir_all(kopie.join("docs")).expect("docs");
    ordner_link(&f.proj().join("src"), &kopie.join("docs").join("weg"));

    f.folge(vec![relativ("docs/weg/z.c", "int z;\n"), text("Done.")]);
    let e = f.schritt("10");
    assert!(lies(f.proj(), "src/z.c").is_none(), "nicht durch den Link");
    let durch_link: Vec<Value> = f
        .entscheidungen()
        .into_iter()
        .filter(|p| {
            p["action"]["tool"] == "write"
                && p["decision"]["effect"] == "deny"
                && p["decision"]["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("link or reparse point"))
        })
        .collect();
    assert_eq!(durch_link.len(), 1, "{e}");
    assert_eq!(e["strang"]["ergebnis"], "konflikt", "{e}");
    assert!(
        e["strang"]["grund"]
            .as_str()
            .is_some_and(|g| g.contains("is a link or junction")),
        "{e}"
    );
    assert_eq!(f.x.zustand(TASK), TaskState::Blocked);
    assert_eq!(f.x.zustand("wf"), TaskState::Blocked);
    assert!(lies(f.proj(), "include/c.h").is_none(), "nichts übernommen");
    assert!(f.arten(EREIGNIS_UEBERNAHME, "beginn").is_empty());
}

// ---------------------------------------------------------------------------------------------
// KI-11.4, KI-11.5

/// KI-11.4: Der Prüflauf des Stop-Gate liest die Dateien aus der Kopie (Leseentscheidungen mit
/// beiden Pfaden), sein Dateistand ist der der Kopie und nach der Übernahme der des Hauptordners.
/// KI-11.5: Übernahme als schneller Vorlauf (`beginn`, je Datei eine Schreibentscheidung
/// `proxy_uebernahme`, `ende` mit dem Dateistand), danach Hauptordner gleich Kopie, Schritt und
/// Workflow `COMPLETED` mit den Nachweisen des Laufs, Kopie entfernt.
#[test]
fn ki_11_4_11_5_pruefung_in_der_kopie_und_schneller_vorlauf() {
    let f = Fall::neu();
    let vorher = stand_von(f.proj());
    f.folge(vec![
        relativ("include/c.h", C_H),
        relativ("src/c.c", C_C),
        text("Done."),
    ]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true);
    assert!(e["meldung"].is_null(), "{e}");
    assert_eq!(
        e["strang"],
        json!({ "ergebnis": "uebernommen", "dateien": ["include/c.h", "src/c.c"],
                "nachweise": e["strang"]["nachweise"], "kopie_entfernt": true }),
        "{e}"
    );

    // KI-11.4: der Lauf las die Kopie
    let kopie = f.kopie();
    let gelesen: Vec<Value> = f
        .entscheidungen()
        .into_iter()
        .filter(|p| p["goose"]["werkzeug"] == TOR_WERKZEUG && p["action"]["category"] == "read")
        .collect();
    assert!(!gelesen.is_empty());
    for p in &gelesen {
        let l = p["action"]["path"].as_str().expect("pfad");
        let ph = p["goose"]["strang_pfad"].as_str().expect("strang_pfad");
        assert!(l.starts_with(&pfad(f.proj())), "{p}");
        assert!(ph.starts_with(&pfad(&kopie)), "{p}");
    }
    let nachher = stand_von(f.proj());
    assert_ne!(vorher, nachher);
    let pruefplan = nachweis(&f, TASK, CHECK_PLAN_EVIDENCE).expect("nachweis pruefplan");
    assert_eq!(
        pruefplan,
        format!("wf.pruef-1:{nachher}"),
        "Stand der Kopie"
    );
    assert_eq!(
        nachweis(&f, TASK, STEP_EVIDENCE).as_deref(),
        Some("wf.pruef-1")
    );

    // KI-11.5: Übernahme
    let beginn = f.arten(EREIGNIS_UEBERNAHME, "beginn");
    assert_eq!(beginn.len(), 1);
    assert_eq!(
        beginn[0]["dateien"],
        json!([
            { "pfad": "include/c.h", "vorher": null, "nachher": sha(C_H) },
            { "pfad": "src/c.c", "vorher": null, "nachher": sha(C_C) },
        ])
    );
    assert_eq!(beginn[0]["nachweise"], json!([pruefplan]));
    let ende = f.arten(EREIGNIS_UEBERNAHME, "ende");
    assert_eq!(ende.len(), 1);
    assert_eq!(
        ende[0]["dateistand"],
        json!([{ "rezept": "lib", "dateistand": nachher }])
    );
    let schreiben_u: Vec<Value> = f
        .entscheidungen()
        .into_iter()
        .filter(|p| {
            p["goose"]["werkzeug"] == WERKZEUG_UEBERNAHME && p["action"]["category"] == "write"
        })
        .collect();
    assert_eq!(schreiben_u.len(), 2, "{schreiben_u:?}");
    // UW-3: der Hauptordner wurde mit Leseentscheidungen gelesen (drei Dateien vor der Übernahme)
    let gelesen_u = f
        .entscheidungen()
        .into_iter()
        .filter(|p| {
            p["goose"]["werkzeug"] == WERKZEUG_UEBERNAHME
                && p["action"]["category"] == "read"
                && p["action"]["tool"] == WERKZEUG_UEBERNAHME
        })
        .count();
    assert_eq!(gelesen_u, 3);
    for (p, rel) in schreiben_u.iter().zip(["include/c.h", "src/c.c"]) {
        assert_eq!(p["decision"]["effect"], "allow");
        assert_eq!(p["action"]["category"], "write");
        assert_eq!(p["action"]["tool"], WERKZEUG_UEBERNAHME);
        assert_eq!(p["action"]["path"], pfad(&unter(f.proj(), rel)));
    }
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/c.c").as_deref(), Some(C_C));
    assert!(!kopie.exists(), "Kopie entfernt");
    assert_eq!(f.arten(EREIGNIS_STRANG, "entfernt").len(), 1);
    let z = f.x.ok(&["aufgabe", "zeigen", "--task", "wf"]);
    assert!(
        z["arbeitsplan"]["schritte"][0].get("kopie").is_none(),
        "{z}"
    );
    assert_eq!(f.x.pruef_tasks().len(), 1, "ein Lauf");
    // Keine Hilfsdatei zurückgelassen
    for o in ["include", "src"] {
        for d in std::fs::read_dir(f.proj().join(o)).expect("ordner") {
            let n = d
                .expect("eintrag")
                .file_name()
                .to_string_lossy()
                .into_owned();
            assert!(!n.ends_with(".proxy-neu"), "{n}");
        }
    }
    f.x.kette_ok();
}

/// KI-11.5b (UW-9 vorab): Eine Datei eines Rezepts, die die Richtlinie nicht lesen lässt
/// (`src/intern.c`), fehlt in der Kopie; der Prüflauf der Kopie besteht, gilt aber nicht für den
/// Hauptordner. Die Übernahme erkennt das vor dem ersten Schreiben: Konflikt, nichts geschrieben.
#[test]
fn ki_11_5b_rezeptdatei_ohne_leseerlaubnis_konflikt_vor_dem_schreiben() {
    let f = Fall::neu();
    f.regel_anhaengen(&format!(
        "\n[[rule]]\nid = \"intern-lesen\"\neffect = \"deny\"\ncategories = [\"read\"]\n\
         paths = ['{}']\n",
        pfad(&unter(f.proj(), "src/intern.c"))
    ));
    schreiben(f.proj(), "src/intern.c", "int intern;\n");
    f.folge(vec![
        relativ("include/c.h", C_H),
        relativ("src/c.c", C_C),
        text("Done."),
    ]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert!(lies(&f.kopie(), "src/intern.c").is_none(), "nicht kopiert");
    assert!(
        lies(f.proj(), "include/c.h").is_none(),
        "nichts geschrieben"
    );
    assert!(lies(f.proj(), "src/c.c").is_none(), "nichts geschrieben");
    assert!(f.entscheidungen().iter().all(
        |p| p["goose"]["werkzeug"] != WERKZEUG_UEBERNAHME || p["action"]["category"] != "write"
    ));
    konflikt_pruefen(
        &f,
        &e,
        json!(["include/c.h", "src/c.c"]),
        "would not have the tested file state",
    );
}

/// KI-11.5c (UW-7): Die Schreibentscheidung der Übernahme gilt für den Zeitpunkt der Übernahme.
/// Sperrt der Mensch `include/` nach dem Schreiben in der Kopie, endet die Übernahme als Konflikt,
/// bevor irgendetwas geschrieben wird.
#[test]
fn ki_11_5c_schreibverbot_bei_der_uebernahme_konflikt() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H), relativ("src/c.c", C_C)]);
    let e = f.schritt("2");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    f.regel_anhaengen(&format!(
        "\n[[rule]]\nid = \"include-sperre\"\neffect = \"deny\"\ncategories = [\"write\"]\n\
         paths = ['{}']\n",
        pfad(&f.proj().join("include"))
    ));
    f.folge(vec![text("Done.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert!(
        lies(f.proj(), "include/c.h").is_none(),
        "nichts geschrieben"
    );
    assert!(
        lies(f.proj(), "src/c.c").is_none(),
        "auch die erlaubte Datei nicht"
    );
    let abgelehnt: Vec<Value> = f
        .entscheidungen()
        .into_iter()
        .filter(|p| {
            p["goose"]["werkzeug"] == WERKZEUG_UEBERNAHME && p["decision"]["effect"] == "deny"
        })
        .collect();
    assert_eq!(abgelehnt.len(), 1, "{abgelehnt:?}");
    assert_eq!(
        abgelehnt[0]["action"]["path"],
        pfad(&unter(f.proj(), "include/c.h"))
    );
    konflikt_pruefen(
        &f,
        &e,
        json!(["include/c.h"]),
        "writing include/c.h into the main folder is not allowed",
    );
}

// ---------------------------------------------------------------------------------------------
// KI-11.6

/// KI-11.6 (AK-8, AK-6): Der Mensch ändert `src/b.c` im Hauptordner, während der Strang
/// `include/c.h` und `src/c.c` schreibt. Nach dem PASS frischt die Übernahme die Kopie auf (1 von
/// 3) und schreibt nichts; der alte PASS gilt nicht für den neuen Stand (direkter Aufruf
/// scheitert an UW-2). Der nächste Aufruf baut neu (zweiter Lauf) und übernimmt.
#[test]
fn ki_11_6_auffrischen_neuer_lauf_dann_uebernahme() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H)]);
    let e = f.schritt("1");
    let sid = e["schritt"]["session_id"].as_str().expect("sid").to_owned();
    let b_neu = "int b(void){return 22;}\n";
    schreiben(f.proj(), "src/b.c", b_neu);

    f.folge(vec![relativ("src/c.c", C_C), text("Done.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    assert_eq!(
        e["strang"],
        json!({ "ergebnis": "aufgefrischt", "nr": 1, "dateien": ["src/b.c"] })
    );
    let m = e["meldung"].as_str().expect("meldung");
    assert!(m.contains("refreshed (1 of 3)"), "{m}");
    assert_eq!(lies(&f.kopie(), "src/b.c").as_deref(), Some(b_neu));
    assert!(lies(f.proj(), "src/c.c").is_none(), "nichts übernommen");
    assert!(lies(f.proj(), "include/c.h").is_none());
    assert_eq!(f.arten(EREIGNIS_STRANG, "auffrischung").len(), 1);
    assert!(f.arten(EREIGNIS_UEBERNAHME, "beginn").is_empty());

    // AK-8 / AK-6: der PASS des alten Stands trägt keine Übernahme
    {
        let b = f.bridge();
        let g = strang::uebernehmen(&b, &sid).expect_err("alter PASS");
        assert!(g.contains("no passing check run"), "{g}");
    }

    f.folge(vec![text("Done again.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["strang"]["ergebnis"], "uebernommen", "{e}");
    assert_eq!(
        f.x.pruef_tasks().len(),
        2,
        "neuer Lauf nach dem Auffrischen"
    );
    assert_eq!(lies(f.proj(), "src/b.c").as_deref(), Some(b_neu));
    assert_eq!(lies(f.proj(), "src/c.c").as_deref(), Some(C_C));
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    let stand = stand_von(f.proj());
    assert_eq!(
        nachweis(&f, TASK, CHECK_PLAN_EVIDENCE),
        Some(format!("wf.pruef-2:{stand}"))
    );
    f.x.kette_ok();
}

/// KI-11.6b (UW-5): Höchstens 3 Auffrischungen; ändert der Mensch den Hauptordner ein viertes Mal,
/// ist das ein Konflikt.
#[test]
fn ki_11_6b_hoechstens_drei_auffrischungen() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H)]);
    f.schritt("1");
    for nr in 1..=4u32 {
        // Inhalte, die es vorher nicht gab: sonst gälte ein früherer PASS für denselben Stand
        schreiben(
            f.proj(),
            "src/b.c",
            &format!("int b(void){{return {};}}\n", 10 + nr),
        );
        f.folge(vec![text("Done.")]);
        let e = f.schritt("10");
        assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
        if nr <= 3 {
            assert_eq!(e["strang"]["ergebnis"], "aufgefrischt", "{e}");
            assert_eq!(e["strang"]["nr"], nr, "{e}");
            assert_eq!(f.x.zustand(TASK), TaskState::Running);
        } else {
            assert!(
                lies(f.proj(), "include/c.h").is_none(),
                "nichts geschrieben"
            );
            konflikt_pruefen(&f, &e, json!(["src/b.c"]), "after 3 refreshes");
        }
    }
    assert_eq!(f.x.pruef_tasks().len(), 4, "je Auffrischung ein neuer Lauf");
}

// ---------------------------------------------------------------------------------------------
// KI-11.7, KI-11.8

fn konflikt_pruefen(f: &Fall, e: &Value, dateien: Value, grund: &str) {
    assert_eq!(e["strang"]["ergebnis"], "konflikt", "{e}");
    assert_eq!(e["strang"]["dateien"], dateien, "{e}");
    assert!(
        e["strang"]["grund"]
            .as_str()
            .is_some_and(|g| g.contains(grund)),
        "{e}"
    );
    let m = e["meldung"].as_str().expect("meldung");
    assert!(
        m.contains("cannot be taken over") && m.contains("BLOCKED"),
        "{m}"
    );
    assert_eq!(f.x.zustand(TASK), TaskState::Blocked);
    assert_eq!(f.x.zustand("wf"), TaskState::Blocked);
    assert!(f.kopie().exists(), "Kopie bleibt zur Ansicht");
    assert!(f.arten(EREIGNIS_UEBERNAHME, "beginn").is_empty());
    assert_eq!(f.arten(EREIGNIS_UEBERNAHME, "konflikt").len(), 1);
    // `aufgabe zeigen` nennt die liegengebliebene Kopie (Spezifikation 4.4)
    let z = f.x.ok(&["aufgabe", "zeigen", "--task", "wf"]);
    assert_eq!(
        z["arbeitsplan"]["schritte"][0]["kopie"]["ordner"],
        pfad(&f.kopie()),
        "{z}"
    );
    assert_eq!(z["arbeitsplan"]["schritte"][0]["kopie"]["konflikt"], true);
    let err = f.fehler("10");
    assert!(err.contains("workflow wf is BLOCKED"), "{err}");
    f.x.kette_ok();
}

/// KI-11.7 (AK-7, UW-6): Strang und Mensch ändern `src/b.c` verschieden: Konflikt, nichts
/// geschrieben (auch nicht `include/c.h`), Schritt und Workflow `BLOCKED`, Kopie bleibt.
#[test]
fn ki_11_7_ueberschneidung_konflikt() {
    let f = Fall::neu();
    f.folge(vec![relativ("src/b.c", "int b(void){return 7;}\n")]);
    f.schritt("1");
    let mensch = "int b(void){return 8;}\n";
    schreiben(f.proj(), "src/b.c", mensch);
    f.folge(vec![relativ("include/c.h", C_H), text("Done.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(lies(f.proj(), "src/b.c").as_deref(), Some(mensch));
    assert!(lies(f.proj(), "include/c.h").is_none());
    assert_eq!(
        lies(&f.kopie(), "src/b.c").as_deref(),
        Some("int b(void){return 7;}\n")
    );
    konflikt_pruefen(
        &f,
        &e,
        json!(["src/b.c"]),
        "changed in the strand and in the main folder",
    );
}

/// KI-11.7b: Dieselbe Änderung in Strang und Hauptordner ist keine Überschneidung: schneller
/// Vorlauf, nur die übrigen Dateien werden geschrieben.
#[test]
fn ki_11_7b_gleiche_aenderung_keine_ueberschneidung() {
    let f = Fall::neu();
    let gleich = "int b(void){return 9;}\n";
    f.folge(vec![relativ("src/b.c", gleich)]);
    f.schritt("1");
    schreiben(f.proj(), "src/b.c", gleich);
    f.folge(vec![relativ("include/c.h", C_H), text("Done.")]);
    let e = f.schritt("10");
    // `src/b.c` steht nicht im Plan: Abweichung wie in 4.I-a (auf dem logischen Pfad)
    assert_eq!(e["schritt"]["zustand"], "COMPLETED_WITH_WARNINGS", "{e}");
    assert_eq!(e["schritt"]["abweichung"], json!(["src/b.c"]), "{e}");
    assert_eq!(e["strang"]["ergebnis"], "uebernommen", "{e}");
    assert_eq!(e["strang"]["dateien"], json!(["include/c.h"]), "{e}");
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/b.c").as_deref(), Some(gleich));
}

/// KI-11.8 (UW-3): In der Kopie fehlt eine Datei der Basis (hier vom Test gelöscht; ein Werkzeug
/// zum Löschen hat das Modell nicht): Konflikt, nichts geschrieben.
#[test]
fn ki_11_8_geloescht_in_der_kopie_konflikt() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H)]);
    f.schritt("1");
    std::fs::remove_file(unter(&f.kopie(), "src/b.c")).expect("loeschen");
    f.folge(vec![text("Done.")]);
    let e = f.schritt("10");
    assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert!(lies(f.proj(), "src/b.c").is_some(), "nichts gelöscht");
    assert!(
        lies(f.proj(), "include/c.h").is_none(),
        "nichts geschrieben"
    );
    konflikt_pruefen(&f, &e, json!(["src/b.c"]), "deleting is not taken over");
}

/// KI-11.8b: Der Mensch löscht `src/b.c` im Hauptordner, der Strang ändert sie nicht: Konflikt
/// (gelöschte Dateien frischt das System nicht auf; Entscheidung in ADR-025).
#[test]
fn ki_11_8b_geloescht_im_hauptordner_konflikt() {
    let f = Fall::neu();
    f.folge(vec![relativ("include/c.h", C_H)]);
    f.schritt("1");
    std::fs::remove_file(unter(f.proj(), "src/b.c")).expect("loeschen");
    f.folge(vec![text("Done.")]);
    let e = f.schritt("10");
    assert!(
        lies(f.proj(), "include/c.h").is_none(),
        "nichts geschrieben"
    );
    assert!(lies(&f.kopie(), "src/b.c").is_some());
    konflikt_pruefen(&f, &e, json!(["src/b.c"]), "deleted or no longer readable");
}

// ---------------------------------------------------------------------------------------------
// KI-11.9

/// Sperrt das Schreiben von `src/c.c` im Hauptordner: ein Ordner an der Stelle der Hilfsdatei
/// (`.c.c.proxy-neu`). `include/c.h` kommt in der Reihenfolge der Übernahme vorher.
fn sperre(f: &Fall) -> PathBuf {
    let s = f.proj().join("src").join(".c.c.proxy-neu");
    std::fs::create_dir_all(&s).expect("sperre");
    s
}

/// Erster Aufruf von KI-11.9: PASS, `beginn`, `include/c.h` geschrieben, `src/c.c` scheitert;
/// der Aufruf endet mit Fehler, der Schritt bleibt `RUNNING`.
fn abbruch_mitten_in_der_uebernahme(f: &Fall) -> PathBuf {
    let s = sperre(f);
    f.folge(vec![
        relativ("include/c.h", C_H),
        relativ("src/c.c", C_C),
        text("Done."),
    ]);
    let err = f.fehler("10");
    assert!(
        err.contains("src/c.c: the helper file is a link or a directory"),
        "{err}"
    );
    assert_eq!(f.x.zustand(TASK), TaskState::Running);
    assert_eq!(f.arten(EREIGNIS_UEBERNAHME, "beginn").len(), 1);
    assert!(f.arten(EREIGNIS_UEBERNAHME, "ende").is_empty());
    assert_eq!(
        lies(f.proj(), "include/c.h").as_deref(),
        Some(C_H),
        "halb übernommen"
    );
    assert!(lies(f.proj(), "src/c.c").is_none());
    assert!(f.kopie().exists());
    let z = f.x.ok(&["aufgabe", "zeigen", "--task", "wf"]);
    assert_eq!(
        z["arbeitsplan"]["schritte"][0]["kopie"]["unterbrochen"], true,
        "{z}"
    );
    s
}

/// KI-11.9 (AK-9, UW-8), nachgebildet: Abbruch zwischen `beginn` und `ende`. Der nächste Aufruf
/// setzt ohne Zug und ohne neuen Lauf fort (jede Datei hat den alten oder den neuen Inhalt),
/// schreibt den Rest, hält `ende` fest und schließt Schritt und Workflow ab.
#[test]
fn ki_11_9_abbruch_in_der_uebernahme_fortsetzen() {
    let f = Fall::neu();
    let s = abbruch_mitten_in_der_uebernahme(&f);
    std::fs::remove_dir(&s).expect("sperre weg");
    let anfragen = f.anfragen();
    let laeufe = f.x.pruef_tasks().len();

    let e = f.schritt("10");
    let m = e["meldung"].as_str().expect("meldung");
    assert!(
        m.contains("the interrupted takeover of step s1 was finished without a turn"),
        "{m}"
    );
    assert_eq!(e["strang"]["ergebnis"], "uebernommen", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(f.x.zustand(TASK), TaskState::Completed);
    assert_eq!(f.anfragen(), anfragen, "kein Zug");
    assert_eq!(f.x.pruef_tasks().len(), laeufe, "kein neuer Lauf");
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(C_H));
    assert_eq!(lies(f.proj(), "src/c.c").as_deref(), Some(C_C));
    assert_eq!(
        f.arten(EREIGNIS_UEBERNAHME, "beginn").len(),
        1,
        "kein zweiter beginn"
    );
    let ende = f.arten(EREIGNIS_UEBERNAHME, "ende");
    assert_eq!(ende.len(), 1);
    assert_eq!(
        ende[0]["dateistand"],
        json!([{ "rezept": "lib", "dateistand": stand_von(f.proj()) }])
    );
    assert!(!f.kopie().exists());
    f.x.kette_ok();
}

/// KI-11.9b (UW-8): Hat nach dem Abbruch eine Datei weder den alten noch den neuen Inhalt (hier
/// ändert der Mensch `include/c.h`), ist das ein Konflikt; `src/c.c` wird nicht mehr geschrieben.
#[test]
fn ki_11_9b_abbruch_dritter_inhalt_konflikt() {
    let f = Fall::neu();
    let s = abbruch_mitten_in_der_uebernahme(&f);
    std::fs::remove_dir(&s).expect("sperre weg");
    let dritter = "int c(void); /* Mensch */\n";
    schreiben(f.proj(), "include/c.h", dritter);

    let e = f.schritt("10");
    assert_eq!(e["strang"]["ergebnis"], "konflikt", "{e}");
    assert_eq!(e["strang"]["dateien"], json!(["include/c.h"]), "{e}");
    assert_eq!(f.x.zustand(TASK), TaskState::Blocked);
    assert_eq!(f.x.zustand("wf"), TaskState::Blocked);
    assert_eq!(lies(f.proj(), "include/c.h").as_deref(), Some(dritter));
    assert!(lies(f.proj(), "src/c.c").is_none());
    assert!(f.arten(EREIGNIS_UEBERNAHME, "ende").is_empty());
    assert!(f.kopie().exists());
    f.x.kette_ok();
}
