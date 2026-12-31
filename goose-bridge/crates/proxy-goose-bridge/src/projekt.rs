//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, ADR-036): ein eigenes C-Projekt des Menschen.
//!
//! Aufbau: `app/` mit dem Hauptprogramm, `src/` mit dem Code, `tests/` mit je einem Programm in
//! `test_*.c`. [`anlegen`] legt dafür einmal eine Vorlage an und überschreibt nie etwas. Aus dem
//! Ordner entstehen je Auftrag zwei Dateien außerhalb des Projekts:
//!
//! - [`regeln`]: Lesen im Projekt außer `.git`, Schreiben im ganzen Projekt, wenn es im
//!   eingestellten Arbeitsordner liegt ([`Projekt::im_arbeitsordner`]), sonst nur in [`ORDNER`]. In
//!   beiden Fällen sperrt [`crate::startwirkung`] `.git` und Dateien mit Startwirkung.
//! - [`pruefplan`]: Vorlage der Version 5 mit den Rezepten `programm` (baut `app` und `src`) und
//!   `tests` (baut `src` und jedes `tests/test_*.c` und führt sie nacheinander aus).
//!
//! Der Prüfplan gilt erst mit der Freigabe eines Menschen; Umfang und Grenzen prüft
//! `proxy_sandbox::pruefplan`.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

use proxy_policy::path::{canonicalize, PathFlavor};
use proxy_sandbox::gcc::MAX_QUELLEN;
use proxy_sandbox::pruefplan::{
    arbeitsordner_gueltig, Beigabe, Kommandorezept, PlanSprache, PlanVorlage, PlanZiel, Rezept,
    Testprogramme, Testschritt, MAX_KOMMANDO_WANDZEIT_S, PLAN_VERSION_KOMMANDO,
    PLAN_VERSION_TESTPROGRAMME,
};
use proxy_tasks::{Task, TaskManager, WriteAccess};
use serde_json::{json, Value};

use crate::bereiche::{Bereiche, REGEL_GESPERRT};

/// Projekt eines Auftrags und Ausgangsstand (`ordner`, `name`, `dateien` oder `null`,
/// `arbeitsbereich` oder `null`, `zugriff` nur mit Zugriff auf die Laufwerke), einmal beim Anlegen der
/// Aufgabe.
pub const EREIGNIS_PROJEKT: &str = "goose.projekt";
/// Wert von `zugriff` in [`EREIGNIS_PROJEKT`], in den Einstellungen und an der Befehlszeile.
pub const ZUGRIFF_LAUFWERK: &str = "laufwerk";

/// Ordner mit Quelltext; ohne Arbeitsordner darf das Modell nur hier schreiben.
pub const ORDNER: [&str; 3] = ["app", "src", "tests"];
/// Rezept, das das Programm baut.
pub const REZEPT_PROGRAMM: &str = "programm";
/// Rezept, das die Testprogramme baut und ausführt.
pub const REZEPT_TESTS: &str = "tests";
/// Rezept mit einem Prüfkommando in der Projekt-Shell (ADR-049).
pub const REZEPT_KOMMANDO: &str = "pruefkommando";
/// Längster Projektname: Prüfplan (64 Zeichen) und Aufgabenkennung mit Schrittkennung.
const MAX_NAME: usize = 48;
/// So viele Dateien hält ein Auftrag höchstens als Ausgangsstand fest.
pub const MAX_DATEIEN: usize = 1_000;
/// Ebenen unterhalb eines Ordners aus [`ORDNER`], die [`Projekt::dateien`] liest.
const MAX_EBENEN: usize = 8;
/// Längste Laufzeit aller Testprogramme zusammen.
const TEST_WANDZEIT_S: u32 = 60;
/// Gültigkeit der Freigabe des Prüfplans: ein Auftrag kann mehrere Stunden dauern.
const GUELTIGKEIT_MINUTEN: u32 = 1_440;

const OPTIONEN: [&str; 10] = [
    "-std=c11",
    "-Wall",
    "-Wextra",
    "-Wpedantic",
    "-Wstrict-prototypes",
    "-Wmissing-prototypes",
    "-Werror",
    "-O0",
    "-g",
    "-Isrc",
];
const LINK_OPTIONEN: [&str; 1] = ["-lm"];

/// Dateien der Vorlage (Name im Projekt, Inhalt).
const VORLAGE: [(&str, &str); 5] = [
    ("app/main.c", include_str!("../vorlagen/projekt/main.c")),
    (
        "src/beispiel.c",
        include_str!("../vorlagen/projekt/beispiel.c"),
    ),
    (
        "src/beispiel.h",
        include_str!("../vorlagen/projekt/beispiel.h"),
    ),
    (
        "tests/pruefen.h",
        include_str!("../vorlagen/projekt/pruefen.h"),
    ),
    (
        "tests/test_beispiel.c",
        include_str!("../vorlagen/projekt/test_beispiel.c"),
    ),
];
/// Aufbau eines eigenen Projekts für das Modell, in jeder Nachricht zum Planen und zu einem Schritt
/// (ADR-041). In der Praxisprobe legte es ein zweites Hauptprogramm in `src` an, weil ihm das niemand
/// gesagt hatte.
pub(crate) const AUFBAU: &str = "Project layout: app/ holds the main program, the only file with \
main() outside tests/. If it exists, change it instead of adding another one. src/ holds all other \
code (.c and .h), for the program and for the tests. Each tests/test_*.c is a test program with its \
own main() that returns 0 when it passes. Only .c files directly in these three directories are \
built. No file name may occur in both app/ and src/, and no .c or .h file may be empty.";

/// [`AUFBAU`] für den Auftrag `wf`; `None`: Er hat kein eigenes C-Projekt mit den Rezepten des Proxy.
pub(crate) fn aufbau(tm: &TaskManager, wf: &str) -> Result<Option<&'static str>, String> {
    if ausgangslage(tm, wf)?.is_none() {
        return Ok(None);
    }
    let kommando = match tm.check_plan(wf).map_err(|e| e.to_string())? {
        Some(_) => crate::shell::im_plan(&proxy_sandbox::prueflauf::vorgelegter_plan(tm, wf)?.0),
        None => false,
    };
    Ok((!kommando).then_some(AUFBAU))
}

const HUELLE: &str = include_str!("../vorlagen/projekt/huelle.h");
const ALLE: &str = include_str!("../vorlagen/projekt/alle.c");
const REGELN: &str = include_str!("../vorlagen/projekt/regeln.toml");

/// Womit ein Projekt gebaut wird. Etwas anderes als [`Bauart::C`] gibt es nur mit Projekt-Shell (ADR-049).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bauart {
    /// `app`, `src` und `tests`, gebaut mit den Rezepten des Proxy.
    C,
    Cmake,
    Cargo,
}

impl Bauart {
    /// Nach der Baudatei im Projektordner; `Cargo.toml` geht vor, der Mensch sieht das Kommando.
    pub fn von(ordner: &Path) -> Bauart {
        let da = |n: &str| ordner.join(n).is_file();
        if da("Cargo.toml") {
            Bauart::Cargo
        } else if da("CMakeLists.txt") {
            Bauart::Cmake
        } else {
            Bauart::C
        }
    }

    /// Prüfkommando für `cmd.exe`, im Projektordner der frischen Kopie. Ohne einen einzigen Test gilt es
    /// bei CMake als gescheitert.
    pub fn kommando(self) -> Option<&'static str> {
        match self {
            Bauart::C => None,
            Bauart::Cmake => Some(
                "cmake -S . -B ..\\bau\\cmake && cmake --build ..\\bau\\cmake && ctest --test-dir \
                 ..\\bau\\cmake --output-on-failure --no-tests=error",
            ),
            Bauart::Cargo => Some("cargo test --workspace --offline"),
        }
    }

    /// Wie der Mensch dasselbe selbst tut.
    pub(crate) fn selbst(self) -> Option<&'static str> {
        match self {
            Bauart::C => None,
            Bauart::Cmake => Some(
                "cmake -S . -B build && cmake --build build && ctest --test-dir build \
                 --output-on-failure",
            ),
            Bauart::Cargo => Some("cargo test --workspace"),
        }
    }
}

/// Ein Projektordner in der Schreibweise, die Richtlinie und Prüfplan verlangen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projekt {
    /// Absolut, ohne Links und Kurznamen.
    pub ordner: PathBuf,
    /// Name aus dem letzten Teil des Ordners (`[A-Za-z0-9._-]`).
    pub name: String,
    /// Der eingestellte Arbeitsordner, in dem das Projekt liegt (absolut, ohne Links). `None`: Es ist
    /// keiner eingestellt, das Modell schreibt nur in [`ORDNER`].
    pub arbeitsbereich: Option<PathBuf>,
    /// Der Auftrag entstand mit `zugriff = laufwerk` ([`crate::bereiche`]): Das Modell darf auch
    /// außerhalb des Projekts lesen und nach Rückfrage ändern. Wie `arbeitsbereich` wächst das nicht
    /// nachträglich.
    pub laufwerk: bool,
}

/// Was [`anlegen`] getan hat (Namen relativ zum Projekt).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Angelegt {
    pub neu: Vec<String>,
    /// Gab es schon; unverändert.
    pub vorhanden: Vec<String>,
    /// Das Projekt hat eigenen Quelltext: Beispieldateien wurden nicht dazugelegt.
    pub eigener_quelltext: bool,
}

/// Projektname aus dem Ordnernamen: andere Zeichen werden zu `-`.
fn name_aus(ordner: &Path) -> Result<String, String> {
    let roh = ordner.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
        format!(
            "{}: Ein ganzes Laufwerk kann kein Projekt sein.",
            zeige(ordner)
        )
    })?;
    let name: String = roh
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let name: String = name.chars().take(MAX_NAME).collect();
    if name.is_empty() {
        return Err(format!(
            "{}: Der Ordnername braucht mindestens einen Buchstaben oder eine Ziffer (a bis z, 0 \
             bis 9).",
            zeige(ordner)
        ));
    }
    Ok(name)
}

/// Pfad für Meldungen.
pub(crate) fn zeige(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Ordner ohne Links, Kurznamen und `\\?\`; er muss vorhanden sein.
pub(crate) fn echter_ordner(p: &Path) -> Result<PathBuf, String> {
    let c = std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", zeige(p)))?;
    if !c.is_dir() {
        return Err(format!("{}: Das ist kein Ordner.", zeige(p)));
    }
    let t = c
        .to_str()
        .ok_or_else(|| format!("{}: Der Pfad ist kein gültiges Unicode.", zeige(p)))?;
    Ok(PathBuf::from(t.strip_prefix(r"\\?\").unwrap_or(t)))
}

/// `p` ohne Links und Kurznamen, soweit es den Pfad schon gibt; der Rest bleibt, wie er geschrieben
/// ist.
pub(crate) fn echter_pfad(p: &Path) -> PathBuf {
    let Ok(c) = std::fs::canonicalize(p) else {
        return match (p.parent(), p.file_name()) {
            (Some(oben), Some(name)) => echter_pfad(oben).join(name),
            _ => p.to_path_buf(),
        };
    };
    match c.to_str().and_then(|t| t.strip_prefix(r"\\?\")) {
        Some(t) => PathBuf::from(t),
        None => c,
    }
}

impl Projekt {
    /// Öffnet einen vorhandenen Projektordner. Abgelehnt werden Pfade, die Richtlinie oder Prüfplan
    /// nicht annehmen (Netzlaufwerke, `'` im Namen).
    pub fn oeffnen(ordner: &Path) -> Result<Projekt, String> {
        let echt = echter_ordner(ordner)?;
        let t = zeige(&echt);
        if !arbeitsordner_gueltig(&t) || t.contains('\'') || t.contains('"') {
            return Err(format!(
                "{t}: Dieser Pfad geht nicht. Möglich ist ein Ordner auf einem lokalen Laufwerk, \
                 höchstens 240 Bytes lang, ohne Anführungszeichen."
            ));
        }
        canonicalize(&t, PathFlavor::native())
            .map_err(|e| format!("{t}: Dieser Pfad geht nicht ({e})."))?;
        Ok(Projekt {
            name: name_aus(&echt)?,
            ordner: echt,
            arbeitsbereich: None,
            laufwerk: false,
        })
    }

    /// Dasselbe Projekt im eingestellten Arbeitsordner `arbeitsordner` (Schritt 6, ADR-037); `Err`: Es
    /// liegt nicht darin. Verglichen werden die wirklichen Ordner, Teil für Teil: Ein Link aus dem
    /// Arbeitsordner heraus zählt nicht, ein ähnlicher Name auch nicht.
    pub fn im_arbeitsordner(mut self, arbeitsordner: &Path) -> Result<Projekt, String> {
        let a = echter_ordner(arbeitsordner).map_err(|e| format!("Arbeitsordner {e}"))?;
        if !self.ordner.starts_with(&a) {
            return Err(format!(
                "Das Projekt {} liegt nicht im Arbeitsordner {}. Verschieben Sie das Projekt dorthin \
                 oder ändern Sie arbeitsordner in der Einstellungsdatei.",
                zeige(&self.ordner),
                zeige(&a)
            ));
        }
        self.arbeitsbereich = Some(a);
        Ok(self)
    }

    /// Das Projekt liegt noch am selben Ort, nicht hinter einem Link, und in seinem Arbeitsordner. Vor
    /// jedem Zug, nicht nur beim Start des Auftrags.
    pub(crate) fn an_seinem_ort(&self) -> Result<(), String> {
        let jetzt = Projekt::oeffnen(&self.ordner)?;
        if jetzt.ordner != self.ordner {
            return Err(format!(
                "Der Projektordner {} führt jetzt nach {}. Der Auftrag gilt nur für den alten Ort.",
                zeige(&self.ordner),
                zeige(&jetzt.ordner)
            ));
        }
        match &self.arbeitsbereich {
            Some(a) => jetzt.im_arbeitsordner(a).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Projekt und Verwaltung des Proxy (Ordner des Event Store) liegen getrennt: Sonst könnte ein
    /// Auftrag seine eigenen Freigaben, Regeln oder Berichte lesen, und der Bericht läge im Projekt.
    pub fn getrennt_von(&self, verwaltung: &Path) -> Result<(), String> {
        let v = echter_ordner(verwaltung)?;
        if v.starts_with(&self.ordner) || self.ordner.starts_with(&v) {
            return Err(format!(
                "Das Projekt {} und der Ordner des Event Store {} dürfen nicht ineinander liegen.",
                zeige(&self.ordner),
                zeige(&v)
            ));
        }
        Ok(())
    }

    /// Dateien unter [`ORDNER`], relativ mit `/`, sortiert; Links werden nicht verfolgt. `None`: mehr
    /// als [`MAX_DATEIEN`].
    pub fn dateien(&self) -> Result<Option<BTreeSet<String>>, String> {
        let mut aus = BTreeSet::new();
        for o in ORDNER {
            if !sammeln(&self.ordner.join(o), o, MAX_EBENEN, &mut aus)? {
                return Ok(None);
            }
        }
        Ok(Some(aus))
    }

    /// Was einem Auftrag in diesem Projekt im Weg steht, in Worten; leer: nichts.
    pub fn maengel(&self) -> Result<Vec<String>, String> {
        let Some(dateien) = self.dateien()? else {
            return Ok(vec![format!(
                "Unter app, src und tests liegen mehr als {MAX_DATEIEN} Dateien."
            )]);
        };
        let zahl = |ordner: &str, vorn: &str| {
            dateien
                .iter()
                .filter(|d| quelle_in(d, ordner).is_some_and(|n| n.starts_with(vorn)))
                .count()
        };
        let (app, src, tests) = (zahl("app", ""), zahl("src", ""), zahl("tests", "test_"));
        let mut aus = Vec::new();
        if app == 0 {
            aus.push("In app liegt keine C-Datei mit dem Hauptprogramm.".to_owned());
        }
        if tests == 0 {
            aus.push(
                "In tests liegt kein Testprogramm (test_*.c). Ohne Test gilt kein Auftrag als \
                 geprüft."
                    .to_owned(),
            );
        }
        // alle.c zählt im Rezept `tests` mit
        for (was, n) in [
            ("app und src", app + src),
            ("src und tests", src + tests + 1),
        ] {
            if n > MAX_QUELLEN {
                aus.push(format!(
                    "In {was} liegen zu viele C-Dateien für einen Prüflauf ({n}, höchstens \
                     {MAX_QUELLEN})."
                ));
            }
        }
        let tief: Vec<&str> = dateien
            .iter()
            .filter(|d| d.ends_with(".c") && d.matches('/').count() > 1)
            .map(String::as_str)
            .take(5)
            .collect();
        if !tief.is_empty() {
            aus.push(format!(
                "C-Dateien in Unterordnern baut der Prüfplan nicht: {}.",
                tief.join(", ")
            ));
        }
        Ok(aus)
    }
}

impl Projekt {
    /// Inhalt von [`EREIGNIS_PROJEKT`] mit den Dateien von jetzt.
    pub(crate) fn als_ereignis(&self) -> Result<Value, String> {
        let mut v = json!({
            "ordner": zeige(&self.ordner),
            "name": self.name,
            "dateien": self.dateien()?,
            "arbeitsbereich": self.arbeitsbereich.as_deref().map(zeige),
        });
        if self.laufwerk {
            v["zugriff"] = json!(ZUGRIFF_LAUFWERK);
        }
        Ok(v)
    }
}

/// Projekt eines Auftrags, wie es beim Anlegen festgehalten wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ausgangslage {
    pub projekt: Projekt,
    /// `None`: Es waren mehr als [`MAX_DATEIEN`].
    pub dateien: Option<BTreeSet<String>>,
}

/// [`EREIGNIS_PROJEKT`] der Aufgabe `wf`; `None`: Sie hat kein Projekt.
pub fn ausgangslage(tm: &TaskManager, wf: &str) -> Result<Option<Ausgangslage>, String> {
    let ereignis = tm
        .store()
        .task_events(wf)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|e| e.kind == EREIGNIS_PROJEKT);
    let Some(e) = ereignis else {
        return Ok(None);
    };
    let p = e.payload_value().map_err(|e| e.to_string())?;
    let (Some(ordner), Some(name)) = (p["ordner"].as_str(), p["name"].as_str()) else {
        return Err(format!("{EREIGNIS_PROJEKT} of task {wf} is malformed"));
    };
    Ok(Some(Ausgangslage {
        projekt: Projekt {
            ordner: PathBuf::from(ordner),
            name: name.to_owned(),
            arbeitsbereich: p["arbeitsbereich"].as_str().map(PathBuf::from),
            laufwerk: p["zugriff"] == ZUGRIFF_LAUFWERK,
        },
        dateien: p["dateien"].as_array().map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        }),
    }))
}

/// Vor jedem Zug für `wf`: Ein eigenes Projekt liegt noch an seinem Ort und in seinem Arbeitsordner.
pub(crate) fn ort_pruefen(tm: &TaskManager, wf: &str) -> Result<(), String> {
    ausgangslage(tm, wf)?.map_or(Ok(()), |a| a.projekt.an_seinem_ort())
}

/// Alle Aufträge im Projektordner `ordner`, ältester zuerst.
pub fn auftraege(tm: &TaskManager, ordner: &Path) -> Result<Vec<Task>, String> {
    let mut aus = Vec::new();
    for e in tm.store().events().map_err(|e| e.to_string())? {
        if e.kind != EREIGNIS_PROJEKT {
            continue;
        }
        let p = e.payload_value().map_err(|e| e.to_string())?;
        let hier = p["ordner"].as_str().is_some_and(|o| Path::new(o) == ordner);
        if let Some(id) = e.task_id.as_deref().filter(|_| hier) {
            aus.push(tm.get(id).map_err(|e| e.to_string())?);
        }
    }
    Ok(aus)
}

/// Name der C-Quelle `datei` ohne Ordner, wenn sie direkt in `ordner` liegt.
fn quelle_in<'a>(datei: &'a str, ordner: &str) -> Option<&'a str> {
    let n = datei.strip_prefix(ordner)?.strip_prefix('/')?;
    (n.ends_with(".c") && !n.contains('/')).then_some(n)
}

/// Dateien unter `p` sammeln; `false`: Grenze erreicht.
fn sammeln(
    p: &Path,
    relativ: &str,
    ebenen: usize,
    aus: &mut BTreeSet<String>,
) -> Result<bool, String> {
    let lesen = |e: std::io::Error| format!("{}: {e}", zeige(p));
    let eintraege = match std::fs::read_dir(p) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(lesen(e)),
    };
    for e in eintraege {
        let e = e.map_err(lesen)?;
        let name = format!("{relativ}/{}", e.file_name().to_string_lossy());
        let art = e.file_type().map_err(lesen)?;
        if art.is_dir() {
            if ebenen > 0 && !sammeln(&e.path(), &name, ebenen - 1, aus)? {
                return Ok(false);
            }
        } else if art.is_file() {
            if aus.len() >= MAX_DATEIEN {
                return Ok(false);
            }
            aus.insert(name);
        }
    }
    Ok(true)
}

/// Legt die Vorlage in `ordner` an (der Ordner entsteht, wenn es ihn nicht gibt). Vorhandene Dateien
/// bleiben, wie sie sind. Hat das Projekt schon eigenen Quelltext, entstehen nur fehlende Ordner:
/// Beispieldateien neben fremdem Code könnten ihn stören.
pub fn anlegen(ordner: &Path) -> Result<(Projekt, Angelegt), String> {
    std::fs::create_dir_all(ordner).map_err(|e| format!("{}: {e}", zeige(ordner)))?;
    let p = Projekt::oeffnen(ordner)?;
    let mut a = Angelegt::default();
    for o in ORDNER {
        let ziel = p.ordner.join(o);
        match std::fs::symlink_metadata(&ziel) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{}: Das ist kein Ordner.", zeige(&ziel))),
            Err(_) => {
                std::fs::create_dir(&ziel).map_err(|e| format!("{}: {e}", zeige(&ziel)))?;
                a.neu.push(format!("{o}/"));
            }
        }
    }
    a.eigener_quelltext = p.dateien()?.is_none_or(|d| {
        d.iter().any(|n| {
            !VORLAGE.iter().any(|(v, _)| v == n) && (n.ends_with(".c") || n.ends_with(".h"))
        })
    });
    if a.eigener_quelltext {
        return Ok((p, a));
    }
    for (name, inhalt) in VORLAGE {
        let ziel = p.ordner.join(name);
        let neu = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&ziel);
        match neu {
            Ok(mut f) => {
                f.write_all(inhalt.as_bytes())
                    .map_err(|e| format!("{}: {e}", zeige(&ziel)))?;
                a.neu.push(name.to_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                a.vorhanden.push(name.to_owned());
            }
            Err(e) => return Err(format!("{}: {e}", zeige(&ziel))),
        }
    }
    Ok((p, a))
}

/// Regeln der Richtlinie für einen Auftrag in `p` (TOML). Schreiben im ganzen Projekt nur, wenn es in
/// einem eingestellten Arbeitsordner liegt.
pub fn regeln(p: &Projekt) -> String {
    let schreiben = match p.arbeitsbereich {
        Some(_) => "'@PROJEKT@'".to_owned(),
        None => ORDNER.map(|o| format!("'@PROJEKT@/{o}'")).join(", "),
    };
    REGELN
        .replace("@SCHREIBEN@", &schreiben)
        .replace(
            "@PROJEKT@/",
            &format!("{}{MAIN_SEPARATOR}", zeige(&p.ordner)),
        )
        .replace("@PROJEKT@", &zeige(&p.ordner))
}

/// Wie [`regeln`], für einen Auftrag mit Zugriff auf die Laufwerke (Schritt 6b, ADR-038): Lesen auf
/// ihnen, die gesperrten Ordner, und je Zustimmung des Menschen eine Regel zum Schreiben. Allein
/// genügen diese Regeln nicht: [`crate::startwirkung`] prüft jeden Zugriff noch einmal selbst.
pub fn regeln_mit(p: &Projekt, bereiche: &Bereiche, freigaben: &[WriteAccess]) -> String {
    // Ein Pfad als Text in TOML: die Maskierung ist dieselbe wie in JSON
    let pfade = |l: &[String]| {
        l.iter()
            .map(|p| format!("    {}", json!(p)))
            .collect::<Vec<_>>()
            .join(",\n")
    };
    let gesperrt: Vec<String> = bereiche.gesperrte().into_iter().map(|(p, _)| p).collect();
    let mut t = format!(
        "{}\n# Zugriff auf die Laufwerke (Schritt 6b, ADR-038).\n\n\
         [[rule]]\nid = \"laufwerke-lesen\"\neffect = \"allow\"\ncategories = [\"read\"]\npaths = \
         [\n{}\n]\n\n\
         [[rule]]\nid = \"{REGEL_GESPERRT}\"\neffect = \"deny\"\ncategories = [\"read\", \
         \"write\"]\npaths = [\n{}\n]\n",
        regeln(p),
        pfade(&bereiche.lesbar()),
        pfade(&gesperrt),
    );
    for (i, f) in freigaben.iter().enumerate() {
        t.push_str(&format!(
            "\n[[rule]]\nid = \"freigabe-{}\"\neffect = \"allow\"\ncategories = [\"write\"]\npaths = \
             [\n{}\n]\ntask_states = [\"RUNNING\"]\n",
            i + 1,
            pfade(std::slice::from_ref(&f.path)),
        ));
    }
    t
}

/// Regel für das Werkzeug der Projekt-Shell; nur, wenn die Einstellungen sie erlauben. Ohne Freigabe und
/// Arbeitskopie des Auftrags bleibt es trotzdem gesperrt ([`crate::shell`]).
pub fn regel_shell() -> String {
    format!(
        "\n# Projekt-Shell (ADR-049).\n[[rule]]\nid = \"projekt-shell\"\neffect = \"allow\"\n\
         categories = [\"mcp\"]\ntools = [\"{}\"]\ntask_states = [\"RUNNING\"]\n",
        crate::shell::WERKZEUG_VOLL
    )
}

/// Vorlage mit dem Prüfkommando der Bauart; `None`: Es gelten die Rezepte aus [`pruefplan`].
pub fn pruefplan_kommando(p: &Projekt, art: Bauart) -> Option<PlanVorlage> {
    Some(PlanVorlage {
        version: PLAN_VERSION_KOMMANDO,
        projekt: p.name.clone(),
        arbeitsordner: zeige(&p.ordner),
        rezepte: vec![Rezept {
            name: REZEPT_KOMMANDO.to_owned(),
            sprache: PlanSprache::Kommando(Kommandorezept {
                text: art.kommando()?.to_owned(),
                wandzeit_s: MAX_KOMMANDO_WANDZEIT_S,
            }),
            dateien: Vec::new(),
            quellen: Vec::new(),
            optionen: Vec::new(),
            link_optionen: Vec::new(),
            ziel: PlanZiel::Objekte(true),
            abbildung: Vec::new(),
            einzeldateien: Vec::new(),
            beigaben: Vec::new(),
            testprogramme: None,
            test: None,
        }],
        max_laeufe: None,
        gueltigkeit_minuten: Some(GUELTIGKEIT_MINUTEN),
    })
}

/// Vorlage des Prüfplans für `p`; Läufe, Ablaufzeit und Broker setzt `plan vorlegen` ein.
pub fn pruefplan(p: &Projekt) -> PlanVorlage {
    let s = |l: &[&str]| l.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let mut test_optionen = s(&OPTIONEN);
    test_optionen.push("-Itests".to_owned());
    PlanVorlage {
        version: PLAN_VERSION_TESTPROGRAMME,
        projekt: p.name.clone(),
        arbeitsordner: zeige(&p.ordner),
        rezepte: vec![
            Rezept {
                name: REZEPT_PROGRAMM.to_owned(),
                sprache: PlanSprache::C,
                dateien: s(&["src/*.c", "src/*.h", "app/*.c", "app/*.h"]),
                quellen: s(&["src/*.c", "app/*.c"]),
                optionen: s(&OPTIONEN),
                link_optionen: s(&LINK_OPTIONEN),
                ziel: PlanZiel::Programm("programm.exe".to_owned()),
                abbildung: Vec::new(),
                einzeldateien: Vec::new(),
                beigaben: Vec::new(),
                testprogramme: None,
                test: None,
            },
            Rezept {
                name: REZEPT_TESTS.to_owned(),
                sprache: PlanSprache::C,
                dateien: s(&[
                    "src/*.c",
                    "src/*.h",
                    "tests/*.c",
                    "tests/*.h",
                    // für `proxy_verify__start` (ADR-041)
                    "app/*.c",
                    "app/*.h",
                    "huelle.h",
                    "alle.c",
                    crate::start::BEIGABE,
                ]),
                quellen: s(&["src/*.c", "alle.c"]),
                optionen: test_optionen,
                link_optionen: s(&LINK_OPTIONEN),
                ziel: PlanZiel::Programm("tests.exe".to_owned()),
                abbildung: Vec::new(),
                einzeldateien: Vec::new(),
                beigaben: [
                    ("huelle.h", HUELLE),
                    ("alle.c", ALLE),
                    (crate::start::BEIGABE, crate::start::START_H),
                ]
                .into_iter()
                .map(|(name, inhalt)| Beigabe {
                    name: name.to_owned(),
                    inhalt: inhalt.to_owned(),
                })
                .collect(),
                testprogramme: Some(Testprogramme {
                    muster: s(&["tests/test_*.c"]),
                    huelle: "huelle.h".to_owned(),
                    einzeln: s(&["src/*.c", "alle.c"]),
                }),
                test: Some(Testschritt {
                    argumente: Vec::new(),
                    wandzeit_s: TEST_WANDZEIT_S,
                }),
            },
        ],
        max_laeufe: None,
        gueltigkeit_minuten: Some(GUELTIGKEIT_MINUTEN),
    }
}

/// Befehl, mit dem der Mensch das Programm selbst baut (im Projektordner), aus den Namen der Dateien.
/// Ohne Platzhalter, damit er in PowerShell und in einer Unix-Shell gleich wirkt.
pub fn gcc_befehl(name: &str, dateien: &BTreeSet<String>) -> Option<String> {
    let quellen: Vec<&str> = ["src", "app"]
        .iter()
        .flat_map(|o| dateien.iter().filter(|d| quelle_in(d, o).is_some()))
        .map(String::as_str)
        .collect();
    if quellen.is_empty() {
        return None;
    }
    let teile: Vec<String> = ["gcc"]
        .into_iter()
        .chain(OPTIONEN)
        .chain(quellen)
        .chain(LINK_OPTIONEN)
        .map(|t| {
            if t.contains(' ') {
                format!("\"{t}\"")
            } else {
                t.to_owned()
            }
        })
        .collect();
    Some(format!("{} -o {name}.exe", teile.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxy_sandbox::harness::BrokerInfo;
    use proxy_sandbox::protokoll::Programmname;

    fn ordner() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().expect("tempdir");
        let p = echter_ordner(t.path()).expect("ordner").join("rechner");
        (t, p)
    }

    fn lesen(p: &Projekt, name: &str) -> String {
        std::fs::read_to_string(p.ordner.join(name)).expect("lesen")
    }

    fn schreiben(p: &Projekt, name: &str, inhalt: &str) {
        let ziel = p.ordner.join(name);
        std::fs::create_dir_all(ziel.parent().expect("ordner")).expect("mkdir");
        std::fs::write(ziel, inhalt).expect("schreiben");
    }

    /// Neues Projekt: alle Dateien der Vorlage, ohne Mängel; ein zweiter Aufruf ändert nichts, eine
    /// geänderte Datei bleibt.
    #[test]
    fn anlegen_ueberschreibt_nie() {
        let (_t, o) = ordner();
        let (p, a) = anlegen(&o).expect("anlegen");
        assert_eq!(p.name, "rechner");
        assert_eq!(a.neu.len(), ORDNER.len() + VORLAGE.len());
        assert!(a.vorhanden.is_empty() && !a.eigener_quelltext);
        assert!(p.maengel().expect("maengel").is_empty());
        schreiben(&p, "app/main.c", "int main(void) { return 7; }\n");
        std::fs::remove_file(p.ordner.join("src/beispiel.h")).expect("rm");
        let (_, b) = anlegen(&o).expect("noch einmal");
        assert_eq!(b.neu, ["src/beispiel.h"]);
        assert_eq!(b.vorhanden.len(), VORLAGE.len() - 1);
        assert_eq!(lesen(&p, "app/main.c"), "int main(void) { return 7; }\n");
    }

    /// Eigener Quelltext: nur fehlende Ordner, keine Beispieldateien.
    #[test]
    fn eigener_quelltext_bleibt_allein() {
        let (_t, o) = ordner();
        std::fs::create_dir_all(o.join("src")).expect("mkdir");
        std::fs::write(o.join("src/liste.c"), "int liste;\n").expect("datei");
        let (p, a) = anlegen(&o).expect("anlegen");
        assert!(a.eigener_quelltext);
        assert_eq!(a.neu, ["app/", "tests/"]);
        let d = p.dateien().expect("dateien").expect("grenze");
        assert_eq!(d.into_iter().collect::<Vec<_>>(), ["src/liste.c"]);
        let m = p.maengel().expect("maengel");
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m[0].contains("Hauptprogramm") && m[1].contains("test_*.c"));
    }

    /// Mängel: zu viele Quellen für einen Lauf und C-Dateien in Unterordnern.
    #[test]
    fn maengel_nennen_grenzen() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        schreiben(&p, "src/tief/x.c", "int x;\n");
        for i in 0..MAX_QUELLEN {
            schreiben(&p, &format!("src/m{i}.c"), "int m;\n");
        }
        let m = p.maengel().expect("maengel");
        assert_eq!(m.len(), 3, "{m:?}");
        assert!(m[0].contains("app und src") && m[0].contains("34"), "{m:?}");
        assert!(
            m[1].contains("src und tests") && m[1].contains("35"),
            "{m:?}"
        );
        assert!(m[2].contains("src/tief/x.c"), "{m:?}");
    }

    #[test]
    fn namen_und_pfade() {
        for (ordner, name) in [
            ("/p/rechner", "rechner"),
            ("/p/Mein Projekt (2)", "Mein-Projekt--2"),
            ("/p/.versteckt", "versteckt"),
        ] {
            assert_eq!(name_aus(Path::new(ordner)).expect(ordner), name);
        }
        assert!(name_aus(Path::new("/")).is_err());
        assert!(name_aus(Path::new("/p/---")).is_err());
        assert_eq!(
            name_aus(Path::new(&format!("/p/{}", "x".repeat(200)))).expect("lang"),
            "x".repeat(MAX_NAME)
        );
        let (_t, o) = ordner();
        assert!(Projekt::oeffnen(&o).is_err(), "Ordner fehlt");
        let strich = o.with_file_name("it's");
        std::fs::create_dir_all(&strich).expect("mkdir");
        assert!(Projekt::oeffnen(&strich).is_err());
    }

    /// Projekt und Ordner des Event Store: getrennt, in beiden Richtungen.
    #[test]
    fn projekt_und_verwaltung_getrennt() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        let neben = o.with_file_name("verwaltung");
        let innen = o.join("verwaltung");
        for d in [&neben, &innen] {
            std::fs::create_dir_all(d).expect("mkdir");
        }
        p.getrennt_von(&neben).expect("getrennt");
        for v in [&innen, &o, &o.parent().expect("oben").to_path_buf()] {
            let g = p.getrennt_von(v).expect_err("ineinander");
            assert!(g.contains("nicht ineinander"), "{g}");
        }
    }

    /// Arbeitsordner: der wirkliche Ordner zählt, Teil für Teil; der Arbeitsordner selbst geht auch.
    #[test]
    fn nur_im_arbeitsordner() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        let oben = o.parent().expect("oben").to_path_buf();
        for a in [&oben, &o] {
            let q = p.clone().im_arbeitsordner(a).expect("darin");
            assert_eq!(q.arbeitsbereich.as_ref(), Some(a));
            q.an_seinem_ort().expect("noch da");
        }
        // `rechner-2` beginnt mit denselben Buchstaben und liegt doch daneben
        let (daneben, _) = anlegen(&o.with_file_name("rechner-2")).expect("anlegen");
        for a in [&o, &o.join("src")] {
            let g = daneben.clone().im_arbeitsordner(a).expect_err("daneben");
            assert!(g.contains("liegt nicht im Arbeitsordner"), "{g}");
        }
        assert!(p.clone().im_arbeitsordner(&oben.join("fehlt")).is_err());
        #[cfg(unix)]
        {
            let a = oben.join("arbeit");
            std::fs::create_dir(&a).expect("mkdir");
            std::os::unix::fs::symlink(&o, a.join("rechner")).expect("Link");
            let q = Projekt::oeffnen(&a.join("rechner")).expect("oeffnen");
            assert!(q.im_arbeitsordner(&a).is_err(), "der Link führt hinaus");
        }
    }

    /// Wird der Ordner nach dem Start durch einen Link ersetzt, läuft kein Zug mehr.
    #[cfg(unix)]
    #[test]
    fn ersetzter_ordner_haelt_an() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        let fremd = o.with_file_name("fremd");
        std::fs::rename(&o, &fremd).expect("mv");
        assert!(p.an_seinem_ort().is_err(), "Ordner fehlt");
        std::os::unix::fs::symlink(&fremd, &o).expect("Link");
        let g = p.an_seinem_ort().expect_err("Link");
        assert!(g.contains("führt jetzt nach"), "{g}");
    }

    /// Schreibregel: ohne Arbeitsordner die drei Ordner, mit ihm das ganze Projekt, sonst gleich.
    #[test]
    fn schreibregel() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        let schmal = regeln(&p);
        let weit = regeln(&p.clone().im_arbeitsordner(&o).expect("darin"));
        let wo = |d: &str| zeige(&o.join(d));
        assert!(schmal.contains(&format!(
            "paths = ['{}', '{}', '{}']",
            wo("app"),
            wo("src"),
            wo("tests")
        )));
        assert!(
            !schmal.contains('@') && !weit.contains('@'),
            "{schmal}{weit}"
        );
        let anders: Vec<&str> = weit.lines().filter(|z| !schmal.contains(z)).collect();
        assert!(anders.is_empty(), "{anders:?}");
        let anders = schmal.lines().zip(weit.lines()).filter(|(a, b)| a != b);
        assert_eq!(anders.count(), 1);
        for t in [&schmal, &weit] {
            proxy_policy::Policy::from_toml(t, PathFlavor::native()).expect("gueltig");
        }
    }

    /// Die Vorlage ergibt einen gültigen Plan der Version 5 mit genau einem Testschritt; das Rezept
    /// nennt jede Datei, die es braucht.
    #[test]
    fn pruefplan_ist_gueltig() {
        let (_t, o) = ordner();
        let (p, _) = anlegen(&o).expect("anlegen");
        let text = serde_json::to_string(&pruefplan(&p)).expect("json");
        let v = PlanVorlage::aus_json(&text).expect("vorlage");
        let info = BrokerInfo {
            version: "1.0.0".into(),
            konfig_sha256: "ab".repeat(32),
        };
        let programme: Vec<Programmname> =
            ["gcc", "gxx", "cc1", "cc1plus", "as", "ld", "pruefling"]
                .iter()
                .map(|n| Programmname::neu(n).expect("name"))
                .collect();
        let plan = v.plan(0, &info, 1, &programme).expect("plan");
        plan.pruefen(1).expect("gueltig");
        assert_eq!(plan.version, 5);
        let testet: Vec<&str> = plan
            .rezepte
            .iter()
            .filter(|r| r.test.is_some())
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(testet, [REZEPT_TESTS]);
    }

    #[test]
    fn gcc_befehl_nennt_jede_quelle() {
        let d: BTreeSet<String> = [
            "app/main.c",
            "src/beispiel.c",
            "src/beispiel.h",
            "src/tief/x.c",
            "tests/test_a.c",
            "src/zwei worte.c",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let b = gcc_befehl("rechner", &d).expect("befehl");
        assert!(b.starts_with("gcc -std=c11 -Wall"), "{b}");
        assert!(
            b.ends_with("src/beispiel.c \"src/zwei worte.c\" app/main.c -lm -o rechner.exe"),
            "{b}"
        );
        assert!(gcc_befehl("rechner", &BTreeSet::new()).is_none());
    }
}
