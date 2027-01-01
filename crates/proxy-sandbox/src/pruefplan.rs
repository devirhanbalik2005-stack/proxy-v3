//! AP 4.E-1: Prüfplan für die Freigabe je Prüfplan (Spezifikation 4.E-1, freigegeben am
//! 11.12.2026; ADR-019).
//!
//! Ein Prüfplan ist ein festes Rezept für die Prüfläufe eines Task. Ein Mensch gibt ihn über seinen
//! SHA-256 frei (Gegenstand `pruefplan:<sha256>`) und erteilt damit ein Kontingent von höchstens
//! [`MAX_LAEUFE`] Läufen, gültig bis `gueltig_bis_ms` (höchstens [`MAX_GUELTIGKEIT_MS`] nach der
//! Anforderung). Jede Änderung am Plan ergibt einen anderen Hash und braucht eine neue Freigabe.
//!
//! - Kanonische Form: JSON mit sortierten Schlüsseln und ohne Leerraum ([`Pruefplan::kanonisch`]);
//!   der Hash hängt nicht von der Schreibweise der Eingabe ab.
//! - Prüfung ohne Dateisystem ([`Pruefplan::pruefen`]): Arbeitsordner absolut, Muster relativ mit
//!   höchstens einem `*` im letzten Segment, Endungen nur Quellen und Header (wie die Eingaben einer
//!   Kette), Optionen aus der Allowlist von [`crate::gcc`]. Unbekannte Felder werden abgelehnt.
//! - Ein Prüflauf baut **ein** Rezept als **eine** GCC-Kette; jede Kette ist eine Ziehung aus dem
//!   Kontingent.
//! - Die Vorlage des Proxy je Projekt ([`PlanVorlage`]) liegt außerhalb des Projekt-Repositorys
//!   (F-E3). Gültigkeit und Broker-Bindung setzt das System beim Vorlegen ([`PlanVorlage::plan`]).
//!
//! **Version 2 (AP 4.E-b, Spezifikation 4.E-b, freigegeben am 11.12.2026, 17:42):** Ein Rezept mit
//! Ziel `programm` darf einen Testschritt ([`Testschritt`]) tragen: das in der Ziehung gelinkte
//! Programm läuft danach einmal im Container, über den festen Allowlist-Eintrag [`PRUEFLING`]
//! (F-B1). Ein Plan hat genau dann Version 2, wenn er einen Testschritt hat; Pläne der Version 1
//! behalten ihre Form und ihren Hash. Ein Plan mit Testschritt braucht einen Broker mit
//! [`PRUEFLING`] in der Allowlist ([`Pruefplan::programme_pruefen`]).
//!
//! **Version 3 (AP 4.K-a, Spezifikation K-V1, freigegeben am 22.12.2026, 11:53; ADR-028):** Ein
//! Rezept darf Ordner abbilden ([`Abbildung`]: kurzer Name in der Kette für einen tiefen Ordner im
//! Arbeitsordner) und feste Textdateien mitbringen ([`Beigabe`]). `dateien`, `quellen` und `-I`
//! nennen immer die Namen in der Kette. Beigaben stehen im Plan selbst und zählen damit zum
//! freigegebenen Hash; der Kern prüft ihren Inhalt vor jeder Kette ([`Rezept::deckt`]). Ein Plan hat
//! genau dann Version 3, wenn ein Rezept eines der Felder benutzt; Pläne der Versionen 1 und 2
//! behalten ihre Form und ihren Hash.
//!
//! **Version 4 (AP 4.K-d, V4, entschieden am 24.12.2026):** Ein Rezept darf zusätzlich einzelne
//! Dateien des Arbeitsordners nennen, die keine Quellen sind ([`Einzeldatei`], etwa `library.json`).
//! In der Kette tragen sie einen Namen mit der Endung `.inc`; die Regel P-1 des Brokers (nur Namen
//! von Quellen und Headern) bleibt. Übersetzt werden sie nicht: Eine Quelle liest sie mit `#embed`.
//! Ein Plan hat genau dann Version 4, wenn ein Rezept das Feld benutzt.
//!
//! **Version 5 (Paket 1, MA-03, freigegeben am 25.12.2026; ADR-033):** Ein Rezept darf eigene
//! Testprogramme nennen ([`Testprogramme`]): Jede Datei nach einem Muster (etwa `unit/test_*.c`) hat
//! ihr eigenes `main` und wird mit gebaut und ausgeführt, auch wenn das Modell sie erst anlegt. Der
//! Kern erzeugt dazu je Datei eine Quelle mit zwei Angaben (Nummer, Dateiname) und eine Liste
//! ([`TESTPROGRAMM_LISTE`]); alles andere steht in Beigaben des Plans. Ein Lauf darf auch nur eines
//! dieser Programme bauen ([`Rezept::auftrag_einzeln`]). Er heißt `<rezept>:<datei>` und belegt das
//! Rezept nie. Ein Plan hat genau dann Version 5, wenn ein Rezept das Feld benutzt.
//!
//! **Version 6 (T-1b Schritt 2, freigegeben am 30.12.2026, 17:53; ADR-047):** Ein Rezept darf Rust-Pakete
//! übersetzen ([`PlanSprache::Rust`] mit [`RustRezept`]: Ordner der Pakete und, für fremde Pakete, der
//! Hash des Rust-Pakets). `dateien` und `quellen` sind dann leer: Welche Dateien es liest, folgt aus den
//! Ordnern. Ein Lauf ist eine Kette von `rustc`-Aufrufen ([`crate::rustkette`]); er übersetzt nur und
//! führt nichts aus. Ein Plan hat genau dann Version 6, wenn er ein solches Rezept hat; Rezepte für C
//! dürfen daneben stehen.
//!
//! Das Einlesen der Dateien aus dem Arbeitsordner (Links, Grenzen beim Lesen) gehört nicht hierher:
//! der Aufrufer übergibt die gefundenen Dateien, [`Rezept::auftrag`] wählt nach den Mustern aus, und
//! [`crate::gcc::auftrag_pruefen`] prüft den Auftrag vor jeder Kette wie bisher.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use proxy_tasks::{CheckDraw, TaskManager};
use serde::{Deserialize, Serialize};

use crate::gcc::{
    link_optionen_pruefen, optionen_pruefen, stamm, GccAuftrag, Sprache, Ziel, MAX_QUELLEN,
};
use crate::harness::BrokerInfo;
use crate::protokoll::{dateiname_gueltig, eingabename_gueltig, Programmname, Sha256Hex};
use crate::rustkette::RustAuftrag;
use crate::rustpaket::RustOrt;
use crate::rustprojekt::RustRezept;

pub use proxy_tasks::{
    CHECK_PLAN_SUBJECT_PREFIX as GEGENSTAND_PRAEFIX,
    MAX_CHECK_PLAN_VALIDITY_MS as MAX_GUELTIGKEIT_MS, MAX_CHECK_RUNS_TOTAL as MAX_LAEUFE,
};

/// Version des Planformats ohne Testschritt (nur Bauen).
pub const PLAN_VERSION: u32 = 1;
/// Version des Planformats mit Testschritt (AP 4.E-b).
pub const PLAN_VERSION_TEST: u32 = 2;
/// Version des Planformats mit Abbildung oder Beigaben (AP 4.K-a), mit oder ohne Testschritt.
pub const PLAN_VERSION_ABBILDUNG: u32 = 3;
/// Version des Planformats mit einzelnen Dateien (AP 4.K-d, V4); alles aus Version 3 bleibt erlaubt.
pub const PLAN_VERSION_EINZELDATEI: u32 = 4;
/// Version des Planformats mit eigenen Testprogrammen (MA-03); alles aus Version 4 bleibt erlaubt.
pub const PLAN_VERSION_TESTPROGRAMME: u32 = 5;
/// Version des Planformats mit einem Rezept für Rust (T-1b); alles aus Version 5 bleibt erlaubt.
pub const PLAN_VERSION_RUST: u32 = 6;
/// Version des Planformats mit einem festen Kommando in der Projekt-Shell (ADR-049); alles aus Version 6
/// bleibt erlaubt.
pub const PLAN_VERSION_KOMMANDO: u32 = 7;
/// Länge eines Prüfkommandos in Bytes.
pub const MAX_KOMMANDO_BYTES: usize = 512;
/// Längste Wandzeit eines Prüfkommandos in Sekunden.
pub const MAX_KOMMANDO_WANDZEIT_S: u32 = 900;
/// Vom Kern erzeugte Liste der Testprogramme eines Laufs: je Programm eine Zeile
/// `PROGRAMM(<nummer>, "<name>", "<datei>")`, bei einem Lauf mit nur einem Programm davor
/// `#define PROGRAMM_EINZELN 1`.
pub const TESTPROGRAMM_LISTE: &str = "programme.inc";
/// Einzelne Dateien je Rezept.
pub const MAX_EINZELDATEIEN: usize = 4;
/// Endung einer einzelnen Datei in der Kette: keine Quelle, wird nie für sich übersetzt.
pub const ENDUNG_EINZELDATEI: &str = ".inc";
/// Abbildungen je Rezept.
pub const MAX_ABBILDUNGEN: usize = 8;
/// Ebenen eines abgebildeten Ordners (`von`).
pub const MAX_ABBILDUNG_EBENEN: usize = 8;
/// Länge des Namens in der Kette (`nach`).
pub const MAX_ABBILDUNG_NACH: usize = 32;
/// Beigaben je Rezept.
pub const MAX_BEIGABEN: usize = 16;
/// Größe einer Beigabe; der ganze Plan bleibt unter [`MAX_PLAN_BYTES`].
pub const MAX_BEIGABE_BYTES: usize = 16 * 1024;
/// Zusatz hinter dem Namen einer Beigabe in Meldungen an das Modell.
pub const BEIGABE_ZUSATZ: &str = "(check plan file)";
/// Allowlist-Eintrag des Brokers, unter dem das gebaute Programm eines Testschritts läuft (F-B1).
pub const PRUEFLING: &str = "pruefling";
/// Argumente eines Testschritts.
pub const MAX_TEST_ARGUMENTE: usize = 8;
/// Länge eines Arguments.
pub const MAX_ARGUMENT_BYTES: usize = 64;
/// Wandzeit eines Testschritts in Sekunden.
pub const MAX_TEST_WANDZEIT_S: u32 = 300;
/// F-E2: Standard 8 Läufe.
pub const STANDARD_LAEUFE: u32 = 8;
/// F-E2: Standard 4 Stunden gültig.
pub const STANDARD_GUELTIGKEIT_MS: i64 = 4 * 60 * 60 * 1000;
/// Rezepte je Plan.
pub const MAX_REZEPTE: usize = 4;
/// Muster je Liste (`dateien`, `quellen`).
pub const MAX_MUSTER: usize = 32;
/// Größe einer Plan- oder Vorlagendatei.
pub const MAX_PLAN_BYTES: usize = 64 * 1024;
/// Länge des Arbeitsordners.
pub const MAX_ORDNER_BYTES: usize = 240;

/// Sprache eines Rezepts: `"c"`, `"c++"` oder `{"rust": {"pakete": [...], "rust_paket": "<sha256>"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanSprache {
    #[serde(rename = "c")]
    C,
    #[serde(rename = "c++")]
    Cxx,
    /// Nur Version 6 (T-1b).
    #[serde(rename = "rust")]
    Rust(RustRezept),
    /// Nur Version 7 (ADR-049): kein Compiler des Kerns, sondern ein festes Kommando im Profil `shell`.
    #[serde(rename = "kommando")]
    Kommando(Kommandorezept),
}

/// Ein festes Prüfkommando (ADR-049). Es läuft in einer frischen Arbeitskopie mit allen Projektdateien;
/// bestanden heißt Ende von selbst mit Exit-Code 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kommandorezept {
    /// Eine Zeile für `cmd.exe`, höchstens [`MAX_KOMMANDO_BYTES`].
    pub text: String,
    /// 1 bis [`MAX_KOMMANDO_WANDZEIT_S`]; die Broker-Konfiguration bleibt Obergrenze.
    pub wandzeit_s: u32,
}

impl Kommandorezept {
    fn pruefen(&self) -> Result<(), String> {
        let t = &self.text;
        if t.trim() != t
            || t.is_empty()
            || t.len() > MAX_KOMMANDO_BYTES
            || t.contains(char::is_control)
        {
            return Err(format!(
                "das Kommando muss eine Zeile mit 1..{MAX_KOMMANDO_BYTES} Bytes sein"
            ));
        }
        if !(1..=MAX_KOMMANDO_WANDZEIT_S).contains(&self.wandzeit_s) {
            return Err(format!("wandzeit_s muss 1..{MAX_KOMMANDO_WANDZEIT_S} sein"));
        }
        Ok(())
    }
}

impl PlanSprache {
    /// Sprache einer GCC-Kette; `None` bei Rust und bei einem Kommando.
    pub fn sprache(&self) -> Option<Sprache> {
        match self {
            PlanSprache::C => Some(Sprache::C),
            PlanSprache::Cxx => Some(Sprache::Cxx),
            PlanSprache::Rust(_) | PlanSprache::Kommando(_) => None,
        }
    }

    pub fn kommando(&self) -> Option<&Kommandorezept> {
        match self {
            PlanSprache::Kommando(k) => Some(k),
            _ => None,
        }
    }

    pub fn rust(&self) -> Option<&RustRezept> {
        match self {
            PlanSprache::Rust(r) => Some(r),
            _ => None,
        }
    }

    /// Endungen der Dateien, die übersetzt werden.
    fn endungen(&self) -> &'static [&'static str] {
        self.sprache().map_or(&[".rs"], Sprache::endungen)
    }
}

/// Ziel eines Rezepts: `{"objekte": true}` oder `{"programm": "name.exe"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanZiel {
    /// Nur `true` ist gültig.
    Objekte(bool),
    Programm(String),
}

/// Ein Rezept: welche Dateien in die Kette gehen, welche davon übersetzt werden, mit welchen
/// Optionen und mit welchem Ziel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rezept {
    pub name: String,
    pub sprache: PlanSprache,
    /// Muster der Dateien der Kette (Quellen und Header), relativ zum Arbeitsordner.
    pub dateien: Vec<String>,
    /// Muster der zu übersetzenden Quellen; jedes ist durch ein Muster in `dateien` gedeckt.
    pub quellen: Vec<String>,
    #[serde(default)]
    pub optionen: Vec<String>,
    #[serde(default)]
    pub link_optionen: Vec<String>,
    pub ziel: PlanZiel,
    /// Abgebildete Ordner (ab Version 3); leer bleibt die kanonische Form wie bisher.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abbildung: Vec<Abbildung>,
    /// Einzelne Dateien des Arbeitsordners, die keine Quellen sind (nur Version 4); leer bleibt die
    /// kanonische Form wie bisher.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub einzeldateien: Vec<Einzeldatei>,
    /// Feste Dateien des Plans (ab Version 3); leer bleibt die kanonische Form wie bisher.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beigaben: Vec<Beigabe>,
    /// Eigene Testprogramme je Datei (nur Version 5); fehlt das Feld, bleibt die kanonische Form wie
    /// bisher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testprogramme: Option<Testprogramme>,
    /// Testschritt (ab Version 2, nur mit Ziel `programm`). Fehlt er, bleibt die kanonische Form
    /// wie in Version 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<Testschritt>,
}

/// Ein Ordner des Arbeitsordners unter einem kurzen Namen in der Kette (AP 4.K-a): Namen in der
/// Kette haben höchstens 4 Ebenen, die Ordner eines Projekts oft mehr.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Abbildung {
    /// Ordner relativ zum Arbeitsordner, 1 bis [`MAX_ABBILDUNG_EBENEN`] Ebenen.
    pub von: String,
    /// Erster Ordner des Namens in der Kette: `[A-Za-z0-9_-]`, höchstens
    /// [`MAX_ABBILDUNG_NACH`] Zeichen.
    pub nach: String,
}

/// Eine einzelne Datei des Arbeitsordners, die keine Quelle ist, unter einem Namen, den der Broker als
/// Eingabe annimmt (AP 4.K-d, V4). Beispiel: `libs/core/library.json` heißt im Bau
/// `daten/library.inc`, und ein Prüfprogramm aus dem Plan liest sie beim Übersetzen mit `#embed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Einzeldatei {
    /// Datei relativ zum Arbeitsordner, 1 bis [`MAX_ABBILDUNG_EBENEN`] Ebenen, keine Quelle und kein
    /// Header (die nennt `dateien`).
    pub von: String,
    /// Name in der Kette mit der Endung [`ENDUNG_EINZELDATEI`]; er steht wörtlich in `dateien`.
    pub nach: String,
}

/// Eine feste Textdatei, die im Plan steht und mit ihm freigegeben wird (AP 4.K-a). Eine Datei
/// gleichen Namens im Arbeitsordner wird weder gelesen noch gebaut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Beigabe {
    /// Name in der Kette; steht wörtlich in `dateien`.
    pub name: String,
    pub inhalt: String,
}

/// Eigene Testprogramme (MA-03): Jede Datei nach `muster` hat ein eigenes `main`. Im Plan des
/// Projekts wären es einzelne Programme; hier laufen sie nacheinander in einem Prüfprogramm, damit ein
/// Lauf eine Ziehung bleibt. Zur Datei Nummer `n` (nach Namen sortiert, ab 1) erzeugt der Kern die
/// Quelle `prog_<n>` mit `#define PROGRAMM_NR <n>`, `#define PROGRAMM_DATEI "<datei>"` und
/// `#include "<huelle>"`, dazu [`TESTPROGRAMM_LISTE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Testprogramme {
    /// Muster (Namen in der Kette) der Dateien mit eigenem `main`; durch `dateien` gedeckt und nie
    /// selbst in `quellen`.
    pub muster: Vec<String>,
    /// Beigabe, die jede erzeugte Quelle einbindet; keine Quelle.
    pub huelle: String,
    /// Quellen eines Laufs mit nur einem Testprogramm: Einträge aus `quellen`.
    pub einzeln: Vec<String>,
}

/// Name der erzeugten Quelle zum Testprogramm `nr`.
fn programmquelle(sprache: &PlanSprache, nr: usize) -> String {
    format!("prog_{nr}{}", sprache.endungen()[0])
}

/// Wie weit ein Rezept eine Datei des Arbeitsordners prüft ([`Rezept::abdeckung`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Abdeckung {
    /// Das Rezept liest sie nicht.
    Nicht,
    /// Eine Quelle, die in die Kette kommt, die aber nichts übersetzt.
    NurGelesen,
    /// Übersetzt, oder keine Quelle (Header und einzelne Dateien wirken über die Quellen).
    Uebersetzt,
}

/// Testschritt eines Rezepts (AP 4.E-b): das gelinkte Programm läuft einmal im Container, mit
/// festen Argumenten, ohne Eingabe und ohne Umgebung vom Modell. Bestanden heißt Ende `NORMAL`
/// und Exit 0 (F-B3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Testschritt {
    /// Höchstens [`MAX_TEST_ARGUMENTE`], je 1 bis [`MAX_ARGUMENT_BYTES`] Zeichen aus
    /// `[A-Za-z0-9_.=:-]`, keine Pfade.
    #[serde(default)]
    pub argumente: Vec<String>,
    /// 1 bis [`MAX_TEST_WANDZEIT_S`]; die Broker-Konfiguration bleibt Obergrenze.
    pub wandzeit_s: u32,
}

/// Broker, für den der Plan freigegeben ist (W-8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerBindung {
    pub version: String,
    pub konfig_sha256: String,
}

impl From<&BrokerInfo> for BrokerBindung {
    fn from(b: &BrokerInfo) -> Self {
        Self {
            version: b.version.clone(),
            konfig_sha256: b.konfig_sha256.clone(),
        }
    }
}

/// Der freizugebende Prüfplan (Spezifikation 4.E-1, Abschnitt 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pruefplan {
    pub version: u32,
    pub projekt: String,
    pub arbeitsordner: String,
    pub rezepte: Vec<Rezept>,
    pub max_laeufe: u32,
    /// ADR-043: so viele Programmstarts (ein Lauf mit nur einem Testprogramm, das der Proxy erzeugt)
    /// zusätzlich zu den Prüfläufen; sie zählen getrennt. Fehlt es, kostet ein Start einen Prüflauf.
    /// Nur mit [`Rezept::testprogramme`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_starts: Option<u32>,
    pub gueltig_bis_ms: i64,
    pub broker: BrokerBindung,
    pub tabelle_version: u32,
}

/// Vorlage des Proxy je Projekt (F-E3): der Plan ohne Gültigkeit und Broker-Bindung.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanVorlage {
    pub version: u32,
    pub projekt: String,
    pub arbeitsordner: String,
    pub rezepte: Vec<Rezept>,
    /// Standard [`STANDARD_LAEUFE`].
    #[serde(default)]
    pub max_laeufe: Option<u32>,
    /// Standard 240 (4 Stunden), höchstens 1440.
    #[serde(default)]
    pub gueltigkeit_minuten: Option<u32>,
}

// ---------------------------------------------------------------------------------------------
// Muster

/// Ein Muster ist ein Name einer Eingabedatei ([`eingabename_gueltig`]) mit höchstens einem `*`
/// im letzten Segment. `*` steht für ein oder mehr Zeichen ohne `/`.
pub fn muster_gueltig(m: &str) -> bool {
    let sterne = m.matches('*').count();
    if sterne > 1 {
        return false;
    }
    if let Some(i) = m.find('*') {
        if m.rfind('/').is_some_and(|s| s > i) {
            return false;
        }
    }
    eingabename_gueltig(&m.replace('*', "x"))
}

/// `name` passt auf das Muster `m` (Groß-/Kleinschreibung zählt).
pub fn muster_passt(m: &str, name: &str) -> bool {
    match m.split_once('*') {
        None => m == name,
        Some((vor, nach)) => {
            let b = name.as_bytes();
            b.len() > vor.len() + nach.len()
                && b.starts_with(vor.as_bytes())
                && b.ends_with(nach.as_bytes())
                && !b[vor.len()..b.len() - nach.len()].contains(&b'/')
        }
    }
}

/// Jeder Name, der auf `q` passt, passt auch auf `d` (beide gültige Muster).
fn muster_deckt(d: &str, q: &str) -> bool {
    match d.split_once('*') {
        None => d == q,
        // `vor` und `nach` enthalten kein `*`; ein `*` in `q` liegt also in der Mitte, und jede
        // Mitte ohne `/` passt auf das `*` von `d`.
        Some((vor, nach)) => {
            q.len() > vor.len() + nach.len()
                && q.starts_with(vor)
                && q.ends_with(nach)
                && !q[vor.len()..q.len() - nach.len()].contains('/')
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Prüfung

fn rezeptname_gueltig(n: &str) -> bool {
    let b = n.as_bytes();
    (1..=32).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

fn projekt_gueltig(n: &str) -> bool {
    let b = n.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// Absoluter Ordner, rein lexikalisch: `X:\...` (auch mit `/`) oder `/...`; keine UNC- oder
/// Gerätepfade (`\\server`, `\\?\`), keine leeren Segmente, kein `.` oder `..`, keine
/// Steuerzeichen. Ob der Ordner existiert und keine Links enthält, prüft der Aufrufer.
pub fn arbeitsordner_gueltig(p: &str) -> bool {
    if p.is_empty() || p.len() > MAX_ORDNER_BYTES || p.chars().any(char::is_control) {
        return false;
    }
    let b = p.as_bytes();
    let rest = if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        if b[2] != b'\\' && b[2] != b'/' {
            return false;
        }
        &p[3..]
    } else if b[0] == b'/' {
        &p[1..]
    } else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    rest.split(['\\', '/'])
        .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(':'))
}

/// Argument eines Testschritts: 1 bis [`MAX_ARGUMENT_BYTES`] Zeichen aus `[A-Za-z0-9_.=:-]`, kein
/// `..`, kein Laufwerk (`X:`). Damit keine Pfade, kein Leerraum, keine Anführungs- oder
/// Steuerzeichen.
pub fn argument_gueltig(a: &str) -> bool {
    let b = a.as_bytes();
    (1..=MAX_ARGUMENT_BYTES).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'=' | b':' | b'-'))
        && !a.contains("..")
        && !(b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

impl Testschritt {
    fn pruefen(&self, rezept: &str) -> Result<(), String> {
        if self.argumente.len() > MAX_TEST_ARGUMENTE {
            return Err(format!(
                "Rezept {rezept}: hoechstens {MAX_TEST_ARGUMENTE} Argumente im Testschritt"
            ));
        }
        if let Some(a) = self.argumente.iter().find(|a| !argument_gueltig(a)) {
            return Err(format!(
                "Rezept {rezept}: Argument {a:?} ungueltig (1..{MAX_ARGUMENT_BYTES} Zeichen aus \
                 [A-Za-z0-9_.=:-], kein Pfad)"
            ));
        }
        if !(1..=MAX_TEST_WANDZEIT_S).contains(&self.wandzeit_s) {
            return Err(format!(
                "Rezept {rezept}: wandzeit_s muss 1..{MAX_TEST_WANDZEIT_S} sein"
            ));
        }
        Ok(())
    }
}

fn liste_pruefen(art: &str, rezept: &str, muster: &[String]) -> Result<(), String> {
    if muster.is_empty() || muster.len() > MAX_MUSTER {
        return Err(format!("Rezept {rezept}: 1..{MAX_MUSTER} Muster in {art}"));
    }
    let mut gesehen = BTreeSet::new();
    for m in muster {
        if !muster_gueltig(m) {
            return Err(format!(
                "Rezept {rezept}: Muster {m:?} in {art} ungueltig (relativ, ohne `..`, \
                 hoechstens ein `*` im letzten Segment, Endung einer Quelle oder eines Headers)"
            ));
        }
        if !gesehen.insert(m.as_str()) {
            return Err(format!("Rezept {rezept}: Muster {m:?} doppelt in {art}"));
        }
    }
    Ok(())
}

/// Erster Ordner eines Namens in der Kette; `None` für eine Datei ohne Ordner.
fn erster_ordner(name: &str) -> Option<&str> {
    name.split_once('/').map(|(o, _)| o)
}

/// Ordner einer Abbildung (`von`): relativ, jede Ebene ein Name wie in einer Kette (damit kein `..`,
/// kein Laufwerk, kein Gerätename, kein führender Punkt).
fn von_gueltig(von: &str) -> bool {
    let teile: Vec<&str> = von.split('/').collect();
    von.len() <= MAX_ORDNER_BYTES
        && teile.len() <= MAX_ABBILDUNG_EBENEN
        && teile.iter().all(|t| dateiname_gueltig(t, 1))
}

fn nach_gueltig(nach: &str) -> bool {
    nach.len() <= MAX_ABBILDUNG_NACH && dateiname_gueltig(nach, 1) && !nach.contains(['.', '+'])
}

/// Text einer Beigabe: nicht leer, höchstens [`MAX_BEIGABE_BYTES`], keine Steuerzeichen außer
/// Zeilenende und Tabulator und keine Zeichen, die die Anzeige umordnen oder unsichtbar sind (der
/// Mensch gibt frei, was er sieht).
fn beigabe_text_gueltig(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= MAX_BEIGABE_BYTES
        && !t.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        })
}

impl Rezept {
    /// Das Rezept benutzt Felder ab Planversion 3.
    pub fn erweitert(&self) -> bool {
        !self.abbildung.is_empty() || !self.beigaben.is_empty() || !self.einzeldateien.is_empty()
    }

    /// Hat der Kern diese Datei der Kette erzeugt ([`Testprogramme`])?
    pub fn ist_erzeugt(&self, name: &str) -> bool {
        self.testprogramme.is_some()
            && (name.eq_ignore_ascii_case(TESTPROGRAMM_LISTE)
                || (1..=MAX_QUELLEN)
                    .any(|n| name.eq_ignore_ascii_case(&programmquelle(&self.sprache, n))))
    }

    /// Ist `name` (Name in der Kette) ein eigenes Testprogramm?
    fn ist_testprogramm(&self, name: &str) -> bool {
        self.testprogramme
            .as_ref()
            .is_some_and(|t| t.muster.iter().any(|m| muster_passt(m, name)))
    }

    /// Die Testprogramme unter `vorhanden` (Namen in der Kette, sortiert).
    pub fn testprogramme_in<'a>(&self, vorhanden: &'a [(String, Vec<u8>)]) -> Vec<&'a str> {
        let mut v: Vec<&str> = vorhanden
            .iter()
            .map(|(n, _)| n.as_str())
            .filter(|n| self.ist_testprogramm(n))
            .collect();
        v.sort_unstable();
        v
    }

    /// Das Testprogramm, das `wunsch` meint: der Name ohne Ordner und Endung (`test_status`), der
    /// Dateiname, der Name in der Kette oder der im Arbeitsordner. `Err`: keines oder mehrere, mit
    /// den Namen, die eindeutig sind.
    pub fn testprogramm_finden(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        wunsch: &str,
    ) -> Result<String, Vec<String>> {
        let alle = self.testprogramme_in(vorhanden);
        let datei = |n: &str| n.rsplit('/').next().unwrap_or(n).to_owned();
        let treffer: Vec<&str> = alle
            .iter()
            .copied()
            .filter(|n| {
                stamm(n) == wunsch
                    || datei(n) == wunsch
                    || *n == wunsch
                    || self.echter_name(n) == wunsch
            })
            .collect();
        match treffer[..] {
            [n] => Ok(n.to_owned()),
            _ => Err(alle
                .iter()
                .map(|n| {
                    if alle.iter().filter(|m| stamm(m) == stamm(n)).count() == 1 {
                        stamm(n).to_owned()
                    } else {
                        self.echter_name(n)
                    }
                })
                .collect()),
        }
    }

    /// Name eines Laufs: das Rezept, bei nur einem Testprogramm `<rezept>:<datei>`. Ein Rezeptname
    /// enthält nie einen Doppelpunkt; ein solcher Lauf belegt das Rezept darum nicht.
    pub fn laufname(&self, einzeln: Option<&str>) -> String {
        match einzeln {
            None => self.name.clone(),
            Some(p) => format!("{}:{p}", self.name),
        }
    }

    /// Die einzelne Datei mit diesem Namen in der Kette (Groß-/Kleinschreibung egal, Windows).
    pub fn einzeldatei(&self, name: &str) -> Option<&Einzeldatei> {
        self.einzeldateien
            .iter()
            .find(|e| e.nach.eq_ignore_ascii_case(name))
    }

    /// Ist `name` (Name in der Kette) eine Beigabe? Groß-/Kleinschreibung egal (Windows).
    pub fn ist_beigabe(&self, name: &str) -> bool {
        self.beigaben
            .iter()
            .any(|b| b.name.eq_ignore_ascii_case(name))
    }

    /// Name im Arbeitsordner zu einem Namen in der Kette (Datei oder Ordner): der erste Ordner wird
    /// nach `abbildung` ersetzt, eine einzelne Datei nach `einzeldateien`, sonst bleibt der Name.
    pub fn echter_name(&self, name: &str) -> String {
        if let Some(e) = self.einzeldatei(name) {
            return e.von.clone();
        }
        let (erster, rest) = name
            .split_once('/')
            .map_or((name, None), |(o, r)| (o, Some(r)));
        match (self.abbildung.iter().find(|a| a.nach == erster), rest) {
            (Some(a), Some(r)) => format!("{}/{r}", a.von),
            (Some(a), None) => a.von.clone(),
            (None, _) => name.to_owned(),
        }
    }

    /// Liest das Rezept diese Datei? `pfad` ist der Name im Arbeitsordner (mit `/`). Eine Beigabe
    /// zählt nicht: Eine Datei gleichen Namens im Arbeitsordner wird nicht gelesen (und kein
    /// anderes Muster darf sie treffen, siehe Prüfung des Plans). `gross_klein_egal`: für Windows,
    /// dort ist `Src/a.c` dieselbe Datei wie `src/a.c`. Ob der Bau sie auch übersetzt, sagt
    /// [`Rezept::abdeckung`].
    pub fn deckt_pfad(&self, pfad: &str, gross_klein_egal: bool) -> bool {
        if let Some(r) = self.sprache.rust() {
            return r.liest(pfad, gross_klein_egal);
        }
        if self.sprache.kommando().is_some() {
            return true;
        }
        self.muster_zu(&self.dateien, pfad, gross_klein_egal)
    }

    /// Liest das Rezept die Datei nur, oder übersetzt es sie auch (MA-03)? Übersetzt heißt: eine
    /// Quelle des Rezepts, ein Testprogramm oder in einer Beigabe eingebunden (`"<name>"`). Bei Rust sagt
    /// erst der Lauf, welche Quellen `rustc` gelesen hat ([`crate::rustkette::RustStand`]).
    pub fn abdeckung(&self, pfad: &str, gross_klein_egal: bool) -> Abdeckung {
        if !self.deckt_pfad(pfad, gross_klein_egal) {
            return Abdeckung::Nicht;
        }
        let klein = pfad.to_ascii_lowercase();
        // Ein Kommando bekommt alle Projektdateien; was es damit tut, weiß nur sein Bauplan
        if self.sprache.sprache().is_none() {
            return Abdeckung::Uebersetzt;
        }
        let quelle = self.sprache.endungen().iter().any(|e| klein.ends_with(e));
        let programme = self.testprogramme.iter().flat_map(|t| &t.muster);
        let eingebunden = || {
            self.kettenname(pfad, gross_klein_egal).is_some_and(|n| {
                let name = format!("\"{n}\"");
                self.beigaben.iter().any(|b| b.inhalt.contains(&name))
            })
        };
        if !quelle
            || self.muster_zu(self.quellen.iter().chain(programme), pfad, gross_klein_egal)
            || eingebunden()
        {
            Abdeckung::Uebersetzt
        } else {
            Abdeckung::NurGelesen
        }
    }

    /// Name in der Kette zu einem Namen im Arbeitsordner (Umkehrung von [`Rezept::echter_name`]).
    fn kettenname(&self, pfad: &str, gross_klein_egal: bool) -> Option<String> {
        self.abbildung
            .iter()
            .find_map(|a| {
                let ordner = pfad.get(..a.von.len())?;
                let gleich = if gross_klein_egal {
                    ordner.eq_ignore_ascii_case(&a.von)
                } else {
                    ordner == a.von
                };
                let rest = pfad[a.von.len()..].strip_prefix('/')?;
                gleich.then(|| format!("{}/{rest}", a.nach))
            })
            .or_else(|| {
                let neu = erster_ordner(pfad);
                (!self.abbildung.iter().any(|a| Some(a.nach.as_str()) == neu))
                    .then(|| pfad.to_owned())
            })
    }

    /// Trifft eines der `muster` (Namen in der Kette) die Datei `pfad` des Arbeitsordners?
    fn muster_zu<'a>(
        &self,
        muster: impl IntoIterator<Item = &'a String>,
        pfad: &str,
        gross_klein_egal: bool,
    ) -> bool {
        let gleich = |t: &str| {
            if gross_klein_egal {
                t.to_ascii_lowercase()
            } else {
                t.to_owned()
            }
        };
        let pfad = gleich(pfad);
        muster
            .into_iter()
            .filter(|m| !self.ist_beigabe(m))
            .any(|m| muster_passt(&gleich(&self.echter_name(m)), &pfad))
    }

    /// Text für das Modell: Namen von Dateien der Kette (`dateien`) durch die Namen im Arbeitsordner
    /// ersetzt, Beigaben mit [`BEIGABE_ZUSATZ`]. Ersetzt werden nur ganze Namen, die in der Kette
    /// waren, und die einzelnen Dateien des Plans (auch wenn eine fehlt und GCC das meldet); ohne
    /// Abbildung, einzelne Dateien und Beigaben bleibt der Text, wie er ist.
    pub fn echte_pfade(&self, text: &str, dateien: &[(String, Vec<u8>)]) -> String {
        if !self.erweitert() {
            return text.to_owned();
        }
        let namen: BTreeMap<&str, String> = dateien
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(self.einzeldateien.iter().map(|e| e.nach.as_str()))
            .filter_map(|n| {
                let e = if self.ist_beigabe(n) || self.ist_erzeugt(n) {
                    format!("{n} {BEIGABE_ZUSATZ}")
                } else {
                    self.echter_name(n)
                };
                (e != n).then_some((n, e))
            })
            .collect();
        let im_namen =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-' | '/' | '\\');
        let mut aus = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(anfang) = rest.find(im_namen) {
            aus.push_str(&rest[..anfang]);
            rest = &rest[anfang..];
            let ende = rest.find(|c| !im_namen(c)).unwrap_or(rest.len());
            let (wort, danach) = rest.split_at(ende);
            // ein Punkt am Satzende gehört nicht zum Namen
            let kern = wort.trim_end_matches('.');
            match namen.get(kern) {
                Some(e) => {
                    aus.push_str(e);
                    aus.push_str(&wort[kern.len()..]);
                }
                None => aus.push_str(wort),
            }
            rest = danach;
        }
        aus.push_str(rest);
        aus
    }

    /// Regeln für `abbildung` und `beigaben` (Version 3).
    fn erweiterung_pruefen(&self) -> Result<(), String> {
        let n = &self.name;
        if self.abbildung.len() > MAX_ABBILDUNGEN {
            return Err(format!(
                "Rezept {n}: hoechstens {MAX_ABBILDUNGEN} Abbildungen"
            ));
        }
        let (mut von, mut nach) = (BTreeSet::new(), BTreeSet::new());
        for a in &self.abbildung {
            if !von_gueltig(&a.von) {
                return Err(format!(
                    "Rezept {n}: Ordner {:?} in abbildung ungueltig (relativ, 1..\
                     {MAX_ABBILDUNG_EBENEN} Ebenen, ohne `..`)",
                    a.von
                ));
            }
            if !nach_gueltig(&a.nach) {
                return Err(format!(
                    "Rezept {n}: Name {:?} in abbildung ungueltig (ein Ordner aus [A-Za-z0-9_-], \
                     1..{MAX_ABBILDUNG_NACH} Zeichen)",
                    a.nach
                ));
            }
            if !von.insert(a.von.to_ascii_lowercase()) || !nach.insert(a.nach.to_ascii_lowercase())
            {
                return Err(format!(
                    "Rezept {n}: Abbildung {} -> {} doppelt",
                    a.von, a.nach
                ));
            }
        }
        // `Inc/x.h` neben `inc` waere unter Windows derselbe Ordner der Kette
        for m in self.dateien.iter().chain(&self.quellen) {
            if let Some(o) = erster_ordner(m) {
                if nach.contains(&o.to_ascii_lowercase())
                    && !self.abbildung.iter().any(|a| a.nach == o)
                {
                    return Err(format!(
                        "Rezept {n}: Muster {m:?} unterscheidet sich nur in der Schreibweise von \
                         einer Abbildung"
                    ));
                }
            }
        }
        if self.beigaben.len() > MAX_BEIGABEN {
            return Err(format!("Rezept {n}: hoechstens {MAX_BEIGABEN} Beigaben"));
        }
        let mut namen = BTreeSet::new();
        self.einzeldateien_pruefen(&nach, &mut namen)?;
        for b in &self.beigaben {
            if !eingabename_gueltig(&b.name) {
                return Err(format!(
                    "Rezept {n}: Name der Beigabe {:?} ungueltig (nur Quellen und Header)",
                    b.name
                ));
            }
            if !beigabe_text_gueltig(&b.inhalt) {
                return Err(format!(
                    "Rezept {n}: Beigabe {} ist leer, groesser als {MAX_BEIGABE_BYTES} Bytes oder \
                     enthaelt Steuerzeichen",
                    b.name
                ));
            }
            let klein = b.name.to_ascii_lowercase();
            if erster_ordner(&klein).is_some_and(|o| nach.contains(o)) {
                return Err(format!(
                    "Rezept {n}: Beigabe {} liegt in einem abgebildeten Ordner",
                    b.name
                ));
            }
            if !self.dateien.contains(&b.name) {
                return Err(format!(
                    "Rezept {n}: Beigabe {} steht nicht woertlich in dateien",
                    b.name
                ));
            }
            if self.mehrere_muster(&klein) {
                return Err(format!(
                    "Rezept {n}: ein weiteres Muster in dateien trifft die Beigabe {}",
                    b.name
                ));
            }
            if !namen.insert(klein) {
                return Err(format!("Rezept {n}: Beigabe {} doppelt", b.name));
            }
        }
        Ok(())
    }

    /// Mehr als ein Muster in `dateien` trifft diesen Namen (klein geschrieben): dann wäre unklar,
    /// welche Datei gemeint ist.
    fn mehrere_muster(&self, klein: &str) -> bool {
        self.dateien
            .iter()
            .filter(|m| muster_passt(&m.to_ascii_lowercase(), klein))
            .count()
            > 1
    }

    /// Regeln für `einzeldateien` (Version 4). `ordner`: Namen der abgebildeten Ordner in der Kette;
    /// `namen`: sammelt die festen Namen, eine Beigabe darf keinen davon tragen.
    fn einzeldateien_pruefen(
        &self,
        ordner: &BTreeSet<String>,
        namen: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        let n = &self.name;
        if self.einzeldateien.len() > MAX_EINZELDATEIEN {
            return Err(format!(
                "Rezept {n}: hoechstens {MAX_EINZELDATEIEN} einzelne Dateien"
            ));
        }
        let mut von = BTreeSet::new();
        for e in &self.einzeldateien {
            if !von_gueltig(&e.von) {
                return Err(format!(
                    "Rezept {n}: Datei {:?} in einzeldateien ungueltig (relativ, 1..\
                     {MAX_ABBILDUNG_EBENEN} Ebenen, ohne `..`)",
                    e.von
                ));
            }
            if eingabename_gueltig(e.von.rsplit('/').next().unwrap_or_default()) {
                return Err(format!(
                    "Rezept {n}: {} ist eine Quelle oder ein Header und gehoert in dateien",
                    e.von
                ));
            }
            let klein = e.nach.to_ascii_lowercase();
            if !eingabename_gueltig(&e.nach) || !klein.ends_with(ENDUNG_EINZELDATEI) {
                return Err(format!(
                    "Rezept {n}: Name {:?} in einzeldateien ungueltig (Name in der Kette mit der \
                     Endung {ENDUNG_EINZELDATEI})",
                    e.nach
                ));
            }
            if erster_ordner(&klein).is_some_and(|o| ordner.contains(o)) {
                return Err(format!(
                    "Rezept {n}: einzelne Datei {} liegt in einem abgebildeten Ordner",
                    e.nach
                ));
            }
            if !self.dateien.contains(&e.nach) {
                return Err(format!(
                    "Rezept {n}: einzelne Datei {} steht nicht woertlich in dateien",
                    e.nach
                ));
            }
            if self.mehrere_muster(&klein) {
                return Err(format!(
                    "Rezept {n}: ein weiteres Muster in dateien trifft die einzelne Datei {}",
                    e.nach
                ));
            }
            if !von.insert(e.von.to_ascii_lowercase()) || !namen.insert(klein) {
                return Err(format!(
                    "Rezept {n}: einzelne Datei {} -> {} doppelt",
                    e.von, e.nach
                ));
            }
        }
        Ok(())
    }

    /// Regeln für `testprogramme` (Version 5).
    fn testprogramme_pruefen(&self) -> Result<(), String> {
        let n = &self.name;
        let Some(t) = &self.testprogramme else {
            return Ok(());
        };
        if self.test.is_none() {
            return Err(format!(
                "Rezept {n}: testprogramme brauchen einen Testschritt"
            ));
        }
        liste_pruefen("testprogramme.muster", n, &t.muster)?;
        let endungen = self.sprache.endungen();
        for m in &t.muster {
            if !endungen.iter().any(|e| m.ends_with(e)) {
                return Err(format!(
                    "Rezept {n}: Testprogramm {m:?} passt nicht zur Sprache ({})",
                    endungen.join(" ")
                ));
            }
            if !self.dateien.iter().any(|d| muster_deckt(d, m)) {
                return Err(format!(
                    "Rezept {n}: Testprogramm {m:?} ist durch kein Muster in dateien gedeckt"
                ));
            }
            // Sonst entstuende dieselbe Datei zweimal, einmal davon mit einem zweiten `main`
            if self
                .quellen
                .iter()
                .any(|q| muster_deckt(q, m) || muster_deckt(m, q))
            {
                return Err(format!(
                    "Rezept {n}: Testprogramm {m:?} steht auch in quellen"
                ));
            }
            if self.beigaben.iter().any(|b| muster_passt(m, &b.name)) {
                return Err(format!(
                    "Rezept {n}: Testprogramm {m:?} trifft eine Beigabe"
                ));
            }
        }
        if !self.beigaben.iter().any(|b| b.name == t.huelle)
            || endungen.iter().any(|e| t.huelle.ends_with(e))
        {
            return Err(format!(
                "Rezept {n}: huelle {:?} ist keine Beigabe oder selbst eine Quelle",
                t.huelle
            ));
        }
        if t.einzeln.is_empty() || !t.einzeln.iter().all(|e| self.quellen.contains(e)) {
            return Err(format!(
                "Rezept {n}: testprogramme.einzeln nennt Eintraege aus quellen, mindestens einen"
            ));
        }
        let erzeugt = (1..=MAX_QUELLEN)
            .map(|i| programmquelle(&self.sprache, i))
            .chain([TESTPROGRAMM_LISTE.to_owned()]);
        for e in erzeugt {
            if let Some(m) = self
                .dateien
                .iter()
                .find(|m| muster_passt(&m.to_ascii_lowercase(), &e))
            {
                return Err(format!(
                    "Rezept {n}: Muster {m:?} in dateien trifft {e}; diesen Namen vergibt der Kern"
                ));
            }
        }
        Ok(())
    }

    /// Felder, die nur zu einer GCC-Kette gehören, bleiben bei Rust und bei einem Kommando leer.
    fn ohne_kette_pruefen(&self) -> Result<(), String> {
        if !self.dateien.is_empty() || !self.quellen.is_empty() {
            return Err("dateien und quellen bleiben bei Rust und bei einem Kommando leer".into());
        }
        if self.erweitert()
            || self.testprogramme.is_some()
            || self.test.is_some()
            || !self.link_optionen.is_empty()
            || self.ziel != PlanZiel::Objekte(true)
        {
            return Err(
                "nur Ziel {\"objekte\": true}, ohne Abbildung, einzelne Dateien, \
                        Beigaben, Testprogramme, Testschritt und Link-Optionen"
                    .into(),
            );
        }
        Ok(())
    }

    /// Ein Rust-Rezept (Version 6) nennt nur Ordner, Hinweise des Compilers und das Rust-Paket.
    fn rust_pruefen(&self, r: &RustRezept) -> Result<(), String> {
        self.ohne_kette_pruefen()?;
        r.pruefen()?;
        crate::rustprojekt::optionen_pruefen(&self.optionen)
    }

    /// Ein Kommando (Version 7) nennt nur sich selbst und seine Wandzeit.
    fn kommando_pruefen(&self, k: &Kommandorezept) -> Result<(), String> {
        self.ohne_kette_pruefen()?;
        if !self.optionen.is_empty() {
            return Err("optionen bleiben bei einem Kommando leer".into());
        }
        k.pruefen()
    }

    /// Prüft das Rezept ohne Dateisystem.
    pub fn pruefen(&self) -> Result<(), String> {
        let n = &self.name;
        if !rezeptname_gueltig(n) {
            return Err(format!("Rezeptname {n:?} ungueltig ([a-z0-9_-], 1..32)"));
        }
        if let Some(r) = self.sprache.rust() {
            return self.rust_pruefen(r).map_err(|e| format!("Rezept {n}: {e}"));
        }
        if let Some(k) = self.sprache.kommando() {
            return self
                .kommando_pruefen(k)
                .map_err(|e| format!("Rezept {n}: {e}"));
        }
        liste_pruefen("dateien", n, &self.dateien)?;
        liste_pruefen("quellen", n, &self.quellen)?;
        let endungen = self.sprache.endungen();
        for q in &self.quellen {
            if !endungen.iter().any(|e| q.ends_with(e)) {
                return Err(format!(
                    "Rezept {n}: Quelle {q:?} passt nicht zur Sprache ({})",
                    endungen.join(" ")
                ));
            }
            if !self.dateien.iter().any(|d| muster_deckt(d, q)) {
                return Err(format!(
                    "Rezept {n}: Quelle {q:?} ist durch kein Muster in dateien gedeckt"
                ));
            }
        }
        self.erweiterung_pruefen()?;
        self.testprogramme_pruefen()?;
        optionen_pruefen(&self.optionen).map_err(|e| format!("Rezept {n}: {e}"))?;
        link_optionen_pruefen(&self.link_optionen).map_err(|e| format!("Rezept {n}: {e}"))?;
        match &self.ziel {
            PlanZiel::Objekte(true) => {
                if !self.link_optionen.is_empty() {
                    return Err(format!("Rezept {n}: Link-Optionen nur fuer ein Programm"));
                }
            }
            PlanZiel::Objekte(false) => {
                return Err(format!(
                    "Rezept {n}: ziel {{\"objekte\": false}} ist ungueltig"
                ))
            }
            PlanZiel::Programm(p) => {
                let l = p.to_ascii_lowercase();
                if !dateiname_gueltig(p, 1) || !l.ends_with(".exe") || l.len() <= 4 {
                    return Err(format!("Rezept {n}: Programmname {p:?} ungueltig"));
                }
            }
        }
        if let Some(t) = &self.test {
            if !matches!(self.ziel, PlanZiel::Programm(_)) {
                return Err(format!(
                    "Rezept {n}: ein Testschritt braucht das Ziel programm"
                ));
            }
            t.pruefen(n)?;
        }
        Ok(())
    }

    /// Wählt aus den gefundenen Dateien (Name in der Kette mit `/`, ohne Abbildung der Name relativ
    /// zum Arbeitsordner, und Inhalt) die Dateien und Quellen des Rezepts aus, beide nach Namen
    /// sortiert. Beigaben kommen aus dem Plan, erzeugte Dateien ([`Testprogramme`]) vom Kern, nie aus
    /// `vorhanden`. Mindestens eine Quelle des Projekts ist nötig (Beigaben allein belegen nichts).
    #[allow(clippy::type_complexity)]
    pub fn auswahl(
        &self,
        vorhanden: &[(String, Vec<u8>)],
    ) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
        self.auswahl_fuer(vorhanden, None)
    }

    /// Wie [`Rezept::auswahl`]; `einzeln`: nur dieses Testprogramm (Name in der Kette).
    #[allow(clippy::type_complexity)]
    pub fn auswahl_fuer(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        einzeln: Option<&str>,
    ) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
        if let Some(r) = self.sprache.rust() {
            return self.rust_auswahl(r, vorhanden, einzeln);
        }
        if self.sprache.kommando().is_some() {
            return self.kommando_auswahl(vorhanden, einzeln);
        }
        let mut namen = BTreeSet::new();
        let mut dateien: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, inhalt) in vorhanden {
            if !namen.insert(name.as_str()) {
                return Err(format!("Datei {name} doppelt"));
            }
            if !self.ist_beigabe(name)
                && !self.ist_erzeugt(name)
                && self.dateien.iter().any(|m| muster_passt(m, name))
            {
                dateien.push((name.clone(), inhalt.clone()));
            }
        }
        let (muster, programme) = match (&self.testprogramme, einzeln) {
            (Some(t), Some(p)) => {
                if !self.testprogramme_in(&dateien).contains(&p) {
                    return Err(format!("Rezept {}: kein Testprogramm {p}", self.name));
                }
                (&t.einzeln, vec![p.to_owned()])
            }
            (Some(_), None) => {
                let p = self.testprogramme_in(&dateien);
                (&self.quellen, p.into_iter().map(str::to_owned).collect())
            }
            (None, Some(_)) => return Err(format!("Rezept {} hat keine Testprogramme", self.name)),
            (None, None) => (&self.quellen, Vec::new()),
        };
        dateien.extend(
            self.beigaben
                .iter()
                .map(|b| (b.name.clone(), b.inhalt.clone().into_bytes())),
        );
        let mut quellen: Vec<String> = dateien
            .iter()
            .filter(|(name, _)| muster.iter().any(|m| muster_passt(m, name)))
            .map(|(name, _)| name.clone())
            .collect();
        if quellen.iter().all(|q| self.ist_beigabe(q)) {
            return Err(format!(
                "Rezept {}: keine Quelle gefunden ({})",
                self.name,
                muster.join(" ")
            ));
        }
        if let Some(t) = &self.testprogramme {
            if let Some(d) = programme.iter().find(|p| quellen.contains(p)) {
                return Err(format!(
                    "Rezept {}: Testprogramm {d} ist auch eine Quelle",
                    self.name
                ));
            }
            let mut liste = String::from("/* test programs of this run */\n");
            if einzeln.is_some() {
                liste.push_str("#define PROGRAMM_EINZELN 1\n");
            }
            for (i, datei) in programme.iter().enumerate() {
                let nr = i + 1;
                liste.push_str(&format!(
                    "PROGRAMM({nr}, \"{}\", \"{datei}\")\n",
                    stamm(datei)
                ));
                let quelle = programmquelle(&self.sprache, nr);
                dateien.push((
                    quelle.clone(),
                    format!(
                        "#define PROGRAMM_NR {nr}\n#define PROGRAMM_DATEI \"{datei}\"\n#include \"{}\"\n",
                        t.huelle
                    )
                    .into_bytes(),
                ));
                quellen.push(quelle);
            }
            dateien.push((TESTPROGRAMM_LISTE.to_owned(), liste.into_bytes()));
            if quellen.len() > MAX_QUELLEN {
                return Err(format!(
                    "Rezept {}: {} Quellen, davon {} Testprogramme; hoechstens {MAX_QUELLEN} je \
                     Lauf",
                    self.name,
                    quellen.len(),
                    programme.len()
                ));
            }
        }
        dateien.sort_by(|a, b| a.0.cmp(&b.0));
        quellen.sort_unstable();
        Ok((dateien, quellen))
    }

    /// Ein Kommando bekommt jede Projektdatei; Quellen im Sinn einer Kette gibt es nicht.
    #[allow(clippy::type_complexity)]
    fn kommando_auswahl(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        einzeln: Option<&str>,
    ) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
        if einzeln.is_some() {
            return Err(format!("Rezept {} hat keine Testprogramme", self.name));
        }
        let mut dateien = vorhanden.to_vec();
        dateien.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(w) = dateien.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(format!("Datei {} doppelt", w[0].0));
        }
        if dateien.is_empty() {
            return Err(format!("Rezept {}: das Projekt ist leer", self.name));
        }
        Ok((dateien, Vec::new()))
    }

    /// Der Auftrag ist ein Lauf dieses Rezepts ([`Rezept::lauf_zu`]).
    pub fn deckt(&self, a: &GccAuftrag) -> bool {
        self.lauf_zu(a).is_some()
    }

    /// Name des Laufs ([`Rezept::laufname`]), wenn der Auftrag genau der ist, den dieses Rezept aus
    /// den Projektdateien des Auftrags erzeugt: gleiche Sprache, Optionen und Ziel, jede Datei passt
    /// auf ein Muster in `dateien`, die Quellen sind genau die des Rezepts, Beigaben und erzeugte
    /// Dateien haben genau ihren Inhalt, und mindestens eine Quelle stammt aus dem Projekt.
    pub fn lauf_zu(&self, a: &GccAuftrag) -> Option<String> {
        let ziel = match (&self.ziel, &a.ziel) {
            (PlanZiel::Objekte(true), Ziel::Objekte) => true,
            (PlanZiel::Programm(p), Ziel::Programm(q)) => p == q,
            _ => false,
        };
        if !ziel
            || self.sprache.sprache() != Some(a.sprache)
            || self.optionen != a.optionen
            || self.link_optionen != a.link_optionen
        {
            return None;
        }
        let projekt: Vec<(String, Vec<u8>)> = a
            .dateien
            .iter()
            .filter(|(n, _)| !self.ist_beigabe(n) && !self.ist_erzeugt(n))
            .cloned()
            .collect();
        let mut dateien = a.dateien.clone();
        dateien.sort_by(|x, y| x.0.cmp(&y.0));
        let mut quellen = a.quellen.clone();
        quellen.sort_unstable();
        let passt = |einzeln: Option<&str>| {
            self.auswahl_fuer(&projekt, einzeln)
                .is_ok_and(|(d, q)| d == dateien && q == quellen)
        };
        std::iter::once(None)
            .chain(self.testprogramme_in(&projekt).into_iter().map(Some))
            .find(|e| passt(*e))
            .map(|e| self.laufname(e))
    }

    /// Bauauftrag für eine Kette aus den gefundenen Dateien ([`Rezept::auswahl`]). Grenzen je
    /// Schritt: Obergrenzen des Brokers; GCC-Version wird nur festgehalten.
    pub fn auftrag(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        max_dauer_schritt: Duration,
        max_dauer_kette: Option<Duration>,
    ) -> Result<GccAuftrag, String> {
        self.auftrag_einzeln(vorhanden, None, max_dauer_schritt, max_dauer_kette)
    }

    /// Wie [`Rezept::auftrag`]; `einzeln`: nur dieses Testprogramm (Name in der Kette, siehe
    /// [`Rezept::testprogramm_finden`]).
    pub fn auftrag_einzeln(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        einzeln: Option<&str>,
        max_dauer_schritt: Duration,
        max_dauer_kette: Option<Duration>,
    ) -> Result<GccAuftrag, String> {
        self.pruefen()?;
        let sprache = self
            .sprache
            .sprache()
            .ok_or_else(|| format!("Rezept {} ist kein Rezept fuer GCC", self.name))?;
        let (dateien, quellen) = self.auswahl_fuer(vorhanden, einzeln)?;
        Ok(GccAuftrag {
            sprache,
            dateien,
            quellen,
            optionen: self.optionen.clone(),
            link_optionen: self.link_optionen.clone(),
            ziel: match &self.ziel {
                PlanZiel::Objekte(_) => Ziel::Objekte,
                PlanZiel::Programm(p) => Ziel::Programm(p.clone()),
            },
            grenzen: None,
            max_dauer_schritt,
            max_dauer_kette,
            gcc_version: None,
        })
    }

    /// Dateien und Quellen eines Rust-Rezepts unter `vorhanden` (Namen im Arbeitsordner), beide nach
    /// Namen sortiert.
    #[allow(clippy::type_complexity)]
    fn rust_auswahl(
        &self,
        r: &RustRezept,
        vorhanden: &[(String, Vec<u8>)],
        einzeln: Option<&str>,
    ) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
        if einzeln.is_some() {
            return Err(format!("Rezept {} hat keine Testprogramme", self.name));
        }
        let mut namen = BTreeSet::new();
        let mut dateien = Vec::new();
        for (name, inhalt) in vorhanden {
            if !namen.insert(name.as_str()) {
                return Err(format!("Datei {name} doppelt"));
            }
            if r.liest(name, false) {
                dateien.push((name.clone(), inhalt.clone()));
            }
        }
        dateien.sort_by(|a, b| a.0.cmp(&b.0));
        let quellen: Vec<String> = dateien
            .iter()
            .filter(|(n, _)| n.ends_with(".rs"))
            .map(|(n, _)| n.clone())
            .collect();
        if quellen.is_empty() {
            return Err(format!(
                "Rezept {}: keine Quelle gefunden ({})",
                self.name,
                r.pakete.join(" ")
            ));
        }
        Ok((dateien, quellen))
    }

    /// Auftrag für eine Rust-Kette aus den gefundenen Dateien; `ort`: Ordner der Rust-Werkzeuge.
    pub fn rust_auftrag(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        ort: &RustOrt,
        max_dauer_schritt: Duration,
        max_dauer_kette: Option<Duration>,
    ) -> Result<RustAuftrag, String> {
        self.pruefen()?;
        let r = self
            .sprache
            .rust()
            .ok_or_else(|| format!("Rezept {} ist kein Rezept fuer Rust", self.name))?;
        Ok(RustAuftrag {
            rezept: r.clone(),
            optionen: self.optionen.clone(),
            dateien: self.rust_auswahl(r, vorhanden, None)?.0,
            ort: ort.clone(),
            grenzen: None,
            max_dauer_schritt,
            max_dauer_kette,
        })
    }

    /// Ist der Auftrag genau der, den dieses Rezept aus seinen Dateien erzeugt?
    pub fn deckt_rust(&self, a: &RustAuftrag) -> bool {
        self.sprache.rust() == Some(&a.rezept)
            && self.optionen == a.optionen
            && self
                .rust_auswahl(&a.rezept, &a.dateien, None)
                .is_ok_and(|(d, _)| d == a.dateien)
    }
}

fn kopf_pruefen(
    version: u32,
    projekt: &str,
    ordner: &str,
    rezepte: &[Rezept],
) -> Result<(), String> {
    let tests = rezepte.iter().filter(|r| r.test.is_some()).count();
    let erweitert = rezepte.iter().any(Rezept::erweitert);
    let einzeln = rezepte.iter().any(|r| !r.einzeldateien.is_empty());
    let programme = rezepte.iter().any(|r| r.testprogramme.is_some());
    let rust = rezepte.iter().any(|r| r.sprache.rust().is_some());
    let kommando = rezepte.iter().any(|r| r.sprache.kommando().is_some());
    match version {
        PLAN_VERSION..=PLAN_VERSION_RUST if kommando => {
            return Err(format!(
                "Pruefkommandos erst ab Planversion {PLAN_VERSION_KOMMANDO}"
            ))
        }
        PLAN_VERSION_KOMMANDO if !kommando => {
            return Err(format!(
                "Planversion {PLAN_VERSION_KOMMANDO} braucht mindestens ein Pruefkommando"
            ))
        }
        PLAN_VERSION..=PLAN_VERSION_TESTPROGRAMME if rust => {
            return Err(format!(
                "Rezepte fuer Rust erst ab Planversion {PLAN_VERSION_RUST}"
            ))
        }
        PLAN_VERSION_RUST if !rust => {
            return Err(format!(
                "Planversion {PLAN_VERSION_RUST} ist ohne Rezept fuer Rust unbekannt (erwartet \
                 {PLAN_VERSION} bis {PLAN_VERSION_TESTPROGRAMME})"
            ))
        }
        PLAN_VERSION..=PLAN_VERSION_EINZELDATEI if programme => {
            return Err(format!(
                "testprogramme erst ab Planversion {PLAN_VERSION_TESTPROGRAMME}"
            ))
        }
        PLAN_VERSION_TESTPROGRAMME if !programme => {
            return Err(format!(
                "Planversion {PLAN_VERSION_TESTPROGRAMME} braucht mindestens ein Rezept mit \
                 testprogrammen (sonst Version {PLAN_VERSION} bis {PLAN_VERSION_EINZELDATEI})"
            ))
        }
        PLAN_VERSION | PLAN_VERSION_TEST | PLAN_VERSION_ABBILDUNG if einzeln => {
            return Err(format!(
                "einzeldateien erst ab Planversion {PLAN_VERSION_EINZELDATEI}"
            ))
        }
        PLAN_VERSION_EINZELDATEI if !einzeln => {
            return Err(format!(
                "Planversion {PLAN_VERSION_EINZELDATEI} braucht mindestens eine einzelne Datei \
                 (sonst Version {PLAN_VERSION} bis {PLAN_VERSION_ABBILDUNG})"
            ))
        }
        PLAN_VERSION | PLAN_VERSION_TEST if erweitert => {
            return Err(format!(
                "abbildung und beigaben erst ab Planversion {PLAN_VERSION_ABBILDUNG}"
            ))
        }
        PLAN_VERSION_ABBILDUNG if !erweitert => {
            return Err(format!(
                "Planversion {PLAN_VERSION_ABBILDUNG} braucht mindestens eine Abbildung oder \
                 Beigabe (sonst Version {PLAN_VERSION} oder {PLAN_VERSION_TEST})"
            ))
        }
        PLAN_VERSION if tests > 0 => {
            return Err(format!(
                "Testschritte erst ab Planversion {PLAN_VERSION_TEST}"
            ))
        }
        PLAN_VERSION_TEST if tests == 0 => {
            return Err(format!(
                "Planversion {PLAN_VERSION_TEST} braucht mindestens einen Testschritt \
                 (sonst Version {PLAN_VERSION})"
            ))
        }
        PLAN_VERSION..=PLAN_VERSION_KOMMANDO => {}
        _ => {
            return Err(format!(
                "Planversion {version} unbekannt (erwartet {PLAN_VERSION} bis \
                 {PLAN_VERSION_KOMMANDO})"
            ))
        }
    }
    if !projekt_gueltig(projekt) {
        return Err(format!("Projektname {projekt:?} ungueltig"));
    }
    if !arbeitsordner_gueltig(ordner) {
        return Err(format!(
            "Arbeitsordner {ordner:?} ungueltig (absolut, ohne `..`, kein Netzwerkpfad)"
        ));
    }
    if rezepte.is_empty() || rezepte.len() > MAX_REZEPTE {
        return Err(format!("1..{MAX_REZEPTE} Rezepte erlaubt"));
    }
    let mut namen = BTreeSet::new();
    for r in rezepte {
        r.pruefen()?;
        if !namen.insert(r.name.as_str()) {
            return Err(format!("Rezept {} doppelt", r.name));
        }
    }
    Ok(())
}

fn versionstext_gueltig(v: &str) -> bool {
    (1..=32).contains(&v.len())
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'-'))
}

impl Pruefplan {
    /// Liest einen Plan (strikt: unbekannte Felder und falsche Typen werden abgelehnt). Geprüft
    /// wird er erst mit [`Pruefplan::pruefen`].
    pub fn aus_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PLAN_BYTES {
            return Err(format!("Plan groesser als {MAX_PLAN_BYTES} Bytes"));
        }
        serde_json::from_str(text).map_err(|e| format!("Plan ungueltig: {e}"))
    }

    /// Prüft den Plan (Spezifikation 4.E-1, Abschnitt 3); `angefordert_ms`: Zeitpunkt, zu dem die
    /// Freigabe angefordert wird.
    pub fn pruefen(&self, angefordert_ms: i64) -> Result<(), String> {
        kopf_pruefen(
            self.version,
            &self.projekt,
            &self.arbeitsordner,
            &self.rezepte,
        )?;
        if !(1..=MAX_LAEUFE).contains(&self.max_laeufe) {
            return Err(format!("max_laeufe muss 1..{MAX_LAEUFE} sein"));
        }
        if let Some(n) = self.max_starts {
            if !(1..=MAX_LAEUFE).contains(&n)
                || self.rezepte.iter().all(|r| r.testprogramme.is_none())
            {
                return Err(format!(
                    "max_starts muss 1..{MAX_LAEUFE} sein und braucht ein Rezept mit testprogrammen"
                ));
            }
        }
        let rest = self.gueltig_bis_ms.checked_sub(angefordert_ms);
        if !rest.is_some_and(|r| r > 0 && r <= MAX_GUELTIGKEIT_MS) {
            return Err(
                "gueltig_bis_ms muss in der Zukunft und hoechstens 24 Stunden nach der \
                        Anforderung liegen"
                    .into(),
            );
        }
        if !versionstext_gueltig(&self.broker.version) {
            return Err(format!(
                "Broker-Version {:?} ungueltig",
                self.broker.version
            ));
        }
        if Sha256Hex::neu(&self.broker.konfig_sha256).is_err() {
            return Err("broker.konfig_sha256 ist kein SHA-256 in Hex (klein)".into());
        }
        if self.tabelle_version == 0 {
            return Err("tabelle_version 0: Garantietabelle kennt den Broker nicht".into());
        }
        Ok(())
    }

    /// Kanonische Form: JSON mit sortierten Schlüsseln, ohne Leerraum.
    pub fn kanonisch(&self) -> String {
        // ausdruecklich sortiert, auch im Bridge-Build mit `preserve_order` (ADR-019, Befund)
        proxy_store::canonical_json(
            &serde_json::to_value(self).expect("Pruefplan ist serialisierbar"),
        )
    }

    /// SHA-256 der kanonischen Form.
    pub fn sha256(&self) -> Sha256Hex {
        Sha256Hex::von_bytes(self.kanonisch().as_bytes())
    }

    /// Gegenstand der Freigabe: `pruefplan:<sha256>`.
    pub fn gegenstand(&self) -> String {
        format!("{GEGENSTAND_PRAEFIX}{}", self.sha256().as_str())
    }

    pub fn rezept(&self, name: &str) -> Option<&Rezept> {
        self.rezepte.iter().find(|r| r.name == name)
    }

    /// Der Plan führt gebaute Programme im Container aus (mindestens ein Testschritt).
    pub fn fuehrt_programme_aus(&self) -> bool {
        self.rezepte.iter().any(|r| r.test.is_some())
    }

    /// B-12: Ein Plan mit Testschritt braucht [`PRUEFLING`] in der Allowlist des Brokers (Liste
    /// aus dem `hello`). Ein Plan mit einem Rezept für Rust braucht `rustc` und einen Broker mit
    /// Rust-Kette. Andere Pläne brauchen nichts.
    pub fn programme_pruefen(&self, programme: &[Programmname]) -> Result<(), String> {
        if self.fuehrt_programme_aus() && !programme.iter().any(|p| p.as_str() == PRUEFLING) {
            return Err(format!(
                "der Broker hat kein Programm {PRUEFLING} in der Allowlist; ein Pruefplan mit \
                 Testschritt ist so nicht ausfuehrbar"
            ));
        }
        if self.rezepte.iter().any(|r| r.sprache.rust().is_some()) {
            crate::rustkette::programm_pruefen(programme, &self.broker.version)?;
        }
        Ok(())
    }

    /// Zusammenfassung für den Menschen, der den Plan freigibt. Mit Testschritt steht ausdrücklich
    /// darin, dass gebaute Programme im Container laufen; jede Abbildung und jede Beigabe (mit
    /// Größe und SHA-256, der Text steht in der kanonischen Form) ist genannt.
    pub fn zusammenfassung(&self) -> String {
        let mut t = format!(
            "Pruefplan {} fuer {} ({}): hoechstens {} Laeufe{}, Broker {}",
            self.sha256().as_str(),
            self.projekt,
            self.arbeitsordner,
            self.max_laeufe,
            self.max_starts
                .map(|n| format!(" und dazu {n} Programmstarts"))
                .unwrap_or_default(),
            self.broker.version
        );
        for r in &self.rezepte {
            if let Some(x) = r.sprache.rust() {
                t.push_str(&format!(
                    "\n- Rezept {}: uebersetzt die Rust-Pakete in {} (nur Uebersetzen: kein Programm, \
                     Tests und Clippy laufen nicht){}\n  fremde Pakete: {}",
                    r.name,
                    x.pakete.join(" "),
                    if r.optionen.is_empty() {
                        String::new()
                    } else {
                        format!(", Optionen {}", r.optionen.join(" "))
                    },
                    x.rust_paket.as_deref().map_or_else(
                        || "keine (Pakete, die welche brauchen, werden nicht geprueft)".to_owned(),
                        |h| format!("nur aus dem Rust-Paket mit SHA-256 {h}"),
                    )
                ));
                continue;
            }
            if let Some(k) = r.sprache.kommando() {
                t.push_str(&format!(
                    "\n- Rezept {}: FUEHRT IN DER PROJEKT-SHELL AUS, in einer frischen Kopie des Projekts \
                     (hoechstens {} s): {}",
                    r.name, k.wandzeit_s, k.text
                ));
                continue;
            }
            let ziel = match &r.ziel {
                PlanZiel::Objekte(_) => "Objektdateien".to_owned(),
                PlanZiel::Programm(p) => format!("Programm {p}"),
            };
            t.push_str(&format!(
                "\n- Rezept {}: baut {} aus {}",
                r.name,
                ziel,
                r.quellen.join(" ")
            ));
            if let Some(x) = &r.test {
                t.push_str(&format!(
                    "; FUEHRT DAS GEBAUTE PROGRAMM IM CONTAINER AUS (Argumente [{}], hoechstens \
                     {} s)",
                    x.argumente.join(" "),
                    x.wandzeit_s
                ));
            }
            if let Some(p) = &r.testprogramme {
                t.push_str(&format!(
                    "\n  jede Datei {} ist ein eigenes Testprogramm, auch neue vom Modell (Huelle {}); \
                     ein Lauf darf auch nur eines davon bauen, er belegt das Rezept nicht",
                    p.muster
                        .iter()
                        .map(|m| r.echter_name(m))
                        .collect::<Vec<_>>()
                        .join(", "),
                    p.huelle
                ));
            }
            for a in &r.abbildung {
                t.push_str(&format!("\n  Ordner {} heisst im Bau {}", a.von, a.nach));
            }
            for e in &r.einzeldateien {
                t.push_str(&format!(
                    "\n  einzelne Datei {} kommt als Daten in den Bau und heisst dort {}",
                    e.von, e.nach
                ));
            }
            for b in &r.beigaben {
                t.push_str(&format!(
                    "\n  feste Datei aus dem Plan: {} ({} Bytes, SHA-256 {})",
                    b.name,
                    b.inhalt.len(),
                    Sha256Hex::von_bytes(b.inhalt.as_bytes()).as_str()
                ));
            }
        }
        t
    }

    /// W-8: Broker und Garantietabelle beim Lauf wie im Plan.
    pub fn broker_pruefen(&self, broker: &BrokerInfo, tabelle_version: u32) -> Result<(), String> {
        if broker.version != self.broker.version {
            return Err(format!(
                "Broker-Version {} statt {} wie im Pruefplan",
                broker.version, self.broker.version
            ));
        }
        if broker.konfig_sha256 != self.broker.konfig_sha256 {
            return Err("Broker-Konfiguration seit der Freigabe geaendert".into());
        }
        if tabelle_version != self.tabelle_version {
            return Err(format!(
                "Garantietabelle Version {tabelle_version} statt {} wie im Pruefplan",
                self.tabelle_version
            ));
        }
        Ok(())
    }
}

/// Hash aus einem Gegenstand `pruefplan:<sha256>`; `None` für jeden anderen Gegenstand.
pub fn gegenstand_hash(gegenstand: &str) -> Option<Sha256Hex> {
    gegenstand
        .strip_prefix(GEGENSTAND_PRAEFIX)
        .and_then(|h| Sha256Hex::neu(h).ok())
}

impl PlanVorlage {
    pub fn aus_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PLAN_BYTES {
            return Err(format!("Vorlage groesser als {MAX_PLAN_BYTES} Bytes"));
        }
        serde_json::from_str(text).map_err(|e| format!("Vorlage ungueltig: {e}"))
    }

    /// Plan zur Vorlage beim Anfordern der Freigabe (`jetzt_ms`): Standard 8 Läufe
    /// (`proxy-goose plan vorlegen` setzt vorher 8 je Schritt ein, AP 4.K-d V5) und 4 Stunden,
    /// gebunden an den verbundenen Broker und die Version der Garantietabelle. Der Plan ist geprüft,
    /// auch gegen die Allowlist `programme` aus dem `hello` des Brokers (B-12).
    pub fn plan(
        &self,
        jetzt_ms: i64,
        broker: &BrokerInfo,
        tabelle_version: u32,
        programme: &[Programmname],
    ) -> Result<Pruefplan, String> {
        let minuten = self.gueltigkeit_minuten.unwrap_or(240);
        if !(1..=1440).contains(&minuten) {
            return Err("gueltigkeit_minuten muss 1..1440 sein".into());
        }
        let gueltig_bis_ms = jetzt_ms
            .checked_add(i64::from(minuten) * 60 * 1000)
            .ok_or("Zeitpunkt ausserhalb des Bereichs")?;
        let plan = Pruefplan {
            version: self.version,
            projekt: self.projekt.clone(),
            arbeitsordner: self.arbeitsordner.clone(),
            rezepte: self.rezepte.clone(),
            max_laeufe: self.max_laeufe.unwrap_or(STANDARD_LAEUFE),
            max_starts: None,
            gueltig_bis_ms,
            broker: BrokerBindung::from(broker),
            tabelle_version,
        };
        plan.pruefen(jetzt_ms)?;
        plan.programme_pruefen(programme)?;
        Ok(plan)
    }
}

// ---------------------------------------------------------------------------------------------
// Prüflauf aus einer Ziehung (W-3 zur Laufzeit, W-8)

/// Prüft einen Lauf aus der Ziehung `z` vor der Kette: der zuletzt vorgelegte Plan des Haupt-Task
/// ist der gezogene (Hash nachgerechnet), Broker und Garantietabelle wie im Plan (W-8), und der
/// Auftrag ist ein Lauf eines Rezepts. Ergebnis: Name des Laufs ([`Rezept::laufname`]) und
/// Dateistand des Auftrags.
pub fn ziehung_pruefen(
    tm: &TaskManager,
    z: &CheckDraw,
    a: &GccAuftrag,
    broker: &BrokerInfo,
    tabelle_version: u32,
) -> Result<(String, Sha256Hex), String> {
    let plan = gezogener_plan(tm, z, broker, tabelle_version)?;
    let lauf = plan
        .rezepte
        .iter()
        .find_map(|r| r.lauf_zu(a))
        .ok_or(KEIN_LAUF)?;
    // ADR-043: die Zählung der Programmstarts trägt keinen Lauf eines ganzen Rezepts
    if z.start && !lauf.contains(':') {
        return Err("Ziehung eines Programmstarts fuer ein ganzes Rezept".into());
    }
    Ok((lauf, dateistand(&a.dateien)))
}

/// Wie [`ziehung_pruefen`] für eine Rust-Kette (T-1b): Der Auftrag ist ein Lauf eines Rezepts für Rust.
pub fn ziehung_pruefen_rust(
    tm: &TaskManager,
    z: &CheckDraw,
    a: &RustAuftrag,
    broker: &BrokerInfo,
    tabelle_version: u32,
) -> Result<(String, Sha256Hex), String> {
    let plan = gezogener_plan(tm, z, broker, tabelle_version)?;
    let r = plan
        .rezepte
        .iter()
        .find(|r| r.deckt_rust(a))
        .ok_or(KEIN_LAUF)?;
    if z.start {
        return Err("Ziehung eines Programmstarts fuer ein ganzes Rezept".into());
    }
    Ok((r.name.clone(), dateistand(&a.dateien)))
}

/// Wie [`ziehung_pruefen`] für ein Prüfkommando (ADR-049): Das Rezept `name` des gezogenen Plans.
pub fn ziehung_pruefen_kommando(
    tm: &TaskManager,
    z: &CheckDraw,
    name: &str,
    broker: &BrokerInfo,
    tabelle_version: u32,
) -> Result<Kommandorezept, String> {
    let plan = gezogener_plan(tm, z, broker, tabelle_version)?;
    let k = plan
        .rezept(name)
        .and_then(|r| r.sprache.kommando())
        .ok_or(KEIN_LAUF)?;
    if z.start {
        return Err("Ziehung eines Programmstarts fuer ein ganzes Rezept".into());
    }
    Ok(k.clone())
}

const KEIN_LAUF: &str = "Auftrag ist kein Lauf eines Rezepts des Pruefplans";

/// Der Plan zur Ziehung `z`: der zuletzt vorgelegte des Haupt-Task, mit dem gezogenen Hash, für
/// diesen Broker und diese Garantietabelle.
fn gezogener_plan(
    tm: &TaskManager,
    z: &CheckDraw,
    broker: &BrokerInfo,
    tabelle_version: u32,
) -> Result<Pruefplan, String> {
    let vorgelegt = tm
        .check_plan(&z.parent_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("kein Pruefplan fuer {} vorgelegt", z.parent_id))?;
    if vorgelegt.sha256 != z.plan_sha256 {
        return Err("Pruefplan seit der Ziehung geaendert".into());
    }
    let plan: Pruefplan = serde_json::from_value(vorgelegt.plan)
        .map_err(|e| format!("vorgelegter Pruefplan ungueltig: {e}"))?;
    if plan.sha256().as_str() != z.plan_sha256 {
        return Err("vorgelegter Pruefplan passt nicht zu seinem Hash".into());
    }
    plan.broker_pruefen(broker, tabelle_version)?;
    Ok(plan)
}

// ---------------------------------------------------------------------------------------------
// Dateistand (A-11)

/// SHA-256 je Datei, nach Namen sortiert.
pub fn dateihashes(dateien: &[(String, Vec<u8>)]) -> Vec<(String, Sha256Hex)> {
    let mut v: Vec<(String, Sha256Hex)> = dateien
        .iter()
        .map(|(n, d)| (n.clone(), Sha256Hex::von_bytes(d)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Ein Hash über Namen und Inhalt aller Dateien (unabhängig von der Reihenfolge): JSON-Liste
/// `[[name, sha256], ...]` nach Namen sortiert.
pub fn dateistand(dateien: &[(String, Vec<u8>)]) -> Sha256Hex {
    let hashes = dateihashes(dateien);
    let liste: Vec<[&str; 2]> = hashes
        .iter()
        .map(|(n, h)| [n.as_str(), h.as_str()])
        .collect();
    Sha256Hex::von_bytes(
        serde_json::to_string(&liste)
            .expect("Liste ist serialisierbar")
            .as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KONFIG: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const JETZT: i64 = 1_765_400_000_000;

    fn s(x: &str) -> String {
        x.to_owned()
    }

    fn beispiel_json() -> String {
        format!(
            r#"{{
  "version": 1,
  "projekt": "clib",
  "arbeitsordner": "E:\\work\\clib",
  "rezepte": [
    {{
      "name": "lib",
      "sprache": "c",
      "dateien": ["src/*.c", "src/*.h", "include/*.h"],
      "quellen": ["src/*.c"],
      "optionen": ["-std=c11", "-Wall", "-Iinclude"],
      "link_optionen": [],
      "ziel": {{ "objekte": true }}
    }}
  ],
  "max_laeufe": 8,
  "gueltig_bis_ms": {},
  "broker": {{ "version": "0.5.0", "konfig_sha256": "{KONFIG}" }},
  "tabelle_version": 1
}}"#,
            JETZT + STANDARD_GUELTIGKEIT_MS
        )
    }

    fn beispiel() -> Pruefplan {
        Pruefplan::aus_json(&beispiel_json()).expect("Beispiel lesbar")
    }

    fn broker() -> BrokerInfo {
        BrokerInfo {
            version: s("0.5.0"),
            konfig_sha256: s(KONFIG),
        }
    }

    #[test]
    fn beispiel_der_spezifikation_ist_gueltig() {
        let p = beispiel();
        p.pruefen(JETZT).expect("gueltig");
        assert_eq!(p.rezepte[0].sprache, PlanSprache::C);
        assert_eq!(p.rezepte[0].ziel, PlanZiel::Objekte(true));
        p.broker_pruefen(&broker(), 1).expect("Broker passt");
    }

    #[test]
    fn kanonische_form_ist_sortiert_und_unabhaengig_von_der_schreibweise() {
        let p = beispiel();
        let k = p.kanonisch();
        assert!(!k.contains(' '));
        assert!(!k.contains('\n'));
        // Schlüssel sortiert: arbeitsordner < broker < gueltig_bis_ms < max_laeufe < ...
        let a = k.find("\"arbeitsordner\"").expect("a");
        let b = k.find("\"broker\"").expect("b");
        let t = k.find("\"tabelle_version\"").expect("t");
        let v = k.find("\"version\":1").expect("v");
        assert!(a < b && b < t && t < v, "{k}");
        // Andere Reihenfolge und anderer Leerraum ergeben denselben Hash
        let umgestellt = Pruefplan::aus_json(&k).expect("kanonisch lesbar");
        assert_eq!(umgestellt.sha256(), p.sha256());
        let mut wert: serde_json::Value = serde_json::from_str(&k).expect("json");
        let o = wert.as_object_mut().expect("Objekt");
        let pretty = serde_json::to_string_pretty(o).expect("pretty");
        assert_eq!(
            Pruefplan::aus_json(&pretty).expect("pretty").sha256(),
            p.sha256()
        );
        assert_eq!(p.gegenstand(), format!("pruefplan:{}", p.sha256().as_str()));
        assert_eq!(gegenstand_hash(&p.gegenstand()), Some(p.sha256()));
    }

    /// Fester Hash des Beispielplans; derselbe Wert steht im Test des Bridge-Builds
    /// (`goose-bridge/crates/proxy-goose-bridge/tests/kanonisch.rs`), Befund kanonisches JSON.
    pub(crate) const BEISPIEL_SHA256: &str =
        "5efd085f86a4b251cccaf9cc1cdba61656b1b836463054de9548d88ce034ca4e";

    #[test]
    fn hash_des_beispiels_ist_fest() {
        assert_eq!(beispiel().sha256().as_str(), BEISPIEL_SHA256);
    }

    #[test]
    fn jede_aenderung_aendert_den_hash() {
        let p = beispiel();
        let h = p.sha256();
        let mut q = p.clone();
        q.rezepte[0].optionen.push(s("-O2"));
        assert_ne!(q.sha256(), h);
        let mut q = p.clone();
        q.max_laeufe = 7;
        assert_ne!(q.sha256(), h);
        let mut q = p.clone();
        q.gueltig_bis_ms += 1;
        assert_ne!(q.sha256(), h);
        let mut q = p.clone();
        q.broker.konfig_sha256 = KONFIG.replace('0', "1");
        assert_ne!(q.sha256(), h);
        let mut q = p.clone();
        q.rezepte[0].dateien.push(s("src/x/*.h"));
        assert_ne!(q.sha256(), h);
    }

    #[test]
    fn gegenstand_fremder_art_hat_keinen_hash() {
        assert_eq!(gegenstand_hash("lauf:abc"), None);
        assert_eq!(gegenstand_hash("pruefplan:xyz"), None);
        assert_eq!(
            gegenstand_hash(&format!("pruefplan:{}", KONFIG.to_uppercase())),
            None
        );
        assert!(gegenstand_hash(&format!("pruefplan:{KONFIG}")).is_some());
    }

    #[test]
    fn strenges_lesen() {
        let j = beispiel_json();
        // unbekanntes Feld oben und im Rezept
        let x = j.replacen("\"version\": 1,", "\"version\": 1, \"extra\": 1,", 1);
        assert!(Pruefplan::aus_json(&x).is_err());
        let x = j.replace("\"name\": \"lib\",", "\"name\": \"lib\", \"shell\": \"x\",");
        assert!(Pruefplan::aus_json(&x).is_err());
        // unbekannte Sprache, Ziel mit zwei Schlüsseln, unbekanntes Ziel
        assert!(
            Pruefplan::aus_json(&j.replace("\"sprache\": \"c\"", "\"sprache\": \"rust\"")).is_err()
        );
        let x = j.replace(
            "{ \"objekte\": true }",
            "{ \"objekte\": true, \"programm\": \"a.exe\" }",
        );
        assert!(Pruefplan::aus_json(&x).is_err());
        assert!(Pruefplan::aus_json(
            &j.replace("{ \"objekte\": true }", "{ \"bibliothek\": true }")
        )
        .is_err());
        // falscher Typ
        assert!(
            Pruefplan::aus_json(&j.replace("\"max_laeufe\": 8", "\"max_laeufe\": \"8\"")).is_err()
        );
        // zu gross
        let gross = format!("{}{}", j, " ".repeat(MAX_PLAN_BYTES));
        assert!(Pruefplan::aus_json(&gross).is_err());
    }

    #[test]
    fn ziel_objekte_false_und_link_optionen_ohne_programm() {
        let mut p = beispiel();
        p.rezepte[0].ziel = PlanZiel::Objekte(false);
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.rezepte[0].link_optionen = vec![s("-lm")];
        assert!(p.pruefen(JETZT).is_err());
        p.rezepte[0].ziel = PlanZiel::Programm(s("app.exe"));
        p.pruefen(JETZT).expect("Programm mit -lm");
        for falsch in [
            "app",
            ".exe",
            "bin/app.exe",
            "app.exe/",
            "con.exe",
            "a\\b.exe",
        ] {
            p.rezepte[0].ziel = PlanZiel::Programm(s(falsch));
            assert!(p.pruefen(JETZT).is_err(), "{falsch}");
        }
    }

    /// A-12: Plan mit `..`, absolutem Muster, verbotener Option -> ungültig.
    #[test]
    fn a12_ungueltige_plaene() {
        let muster_falsch = [
            "../src/*.c",
            "src/../a.c",
            "/src/*.c",
            "C:/src/a.c",
            "C:a.c",
            "src\\*.c",
            "*/a.c",
            "src/*/a.c",
            "src/*_*.c",
            "src/*",
            "src/*.dll",
            "src/a.exe",
            "",
            "./a.c",
            "a/b/c/d/e.c",
            "src/.*.c",
        ];
        for m in muster_falsch {
            assert!(!muster_gueltig(m), "{m:?}");
            let mut p = beispiel();
            p.rezepte[0].dateien = vec![s(m)];
            assert!(p.pruefen(JETZT).is_err(), "dateien {m:?}");
            let mut p = beispiel();
            p.rezepte[0].quellen = vec![s(m)];
            assert!(p.pruefen(JETZT).is_err(), "quellen {m:?}");
        }
        for o in [
            "-fplugin=x.dll",
            "-Wl,--wrap",
            "-B.",
            "@opts",
            "-specs=x",
            "-I../x",
            "-I/usr",
        ] {
            let mut p = beispiel();
            p.rezepte[0].optionen.push(s(o));
            assert!(p.pruefen(JETZT).is_err(), "{o}");
        }
        for o in ["-Lx", "-Wl,-rpath", "-lm;rm"] {
            let mut p = beispiel();
            p.rezepte[0].ziel = PlanZiel::Programm(s("a.exe"));
            p.rezepte[0].link_optionen = vec![s(o)];
            assert!(p.pruefen(JETZT).is_err(), "{o}");
        }
        for ordner in [
            "work\\clib",
            "\\\\server\\share\\clib",
            "\\\\?\\C:\\clib",
            "E:clib",
            "E:\\work\\..\\clib",
            "E:\\work\\.\\clib",
            "/home/x/../y",
            "E:\\",
            "/",
            "E:\\a\\\\b",
            "E:\\a\nb",
            "E:\\a\\b:c",
        ] {
            let mut p = beispiel();
            p.arbeitsordner = s(ordner);
            assert!(p.pruefen(JETZT).is_err(), "{ordner:?}");
        }
        for ok in ["E:\\work\\clib", "E:/work/clib", "/home/u/clib", "c:\\x"] {
            assert!(arbeitsordner_gueltig(ok), "{ok}");
        }
    }

    #[test]
    fn grenzen_fuer_laeufe_und_gueltigkeit() {
        // AP 4.K-d, V5: mehr als 8 nur mit einem Arbeitsplan (8 je Schritt), das prüft proxy-tasks beim
        // Vorlegen; hier gilt die Obergrenze von 32
        for (n, ok) in [(0, false), (1, true), (8, true), (32, true), (33, false)] {
            let mut p = beispiel();
            p.max_laeufe = n;
            assert_eq!(p.pruefen(JETZT).is_ok(), ok, "max_laeufe {n}");
        }
        let mut p = beispiel();
        p.gueltig_bis_ms = JETZT + MAX_GUELTIGKEIT_MS;
        p.pruefen(JETZT).expect("genau 24 Stunden");
        p.gueltig_bis_ms += 1;
        assert!(p.pruefen(JETZT).is_err(), "mehr als 24 Stunden");
        p.gueltig_bis_ms = JETZT;
        assert!(p.pruefen(JETZT).is_err(), "nicht in der Zukunft");
        p.gueltig_bis_ms = i64::MIN;
        assert!(p.pruefen(i64::MAX).is_err(), "kein Ueberlauf");
    }

    #[test]
    fn kopf_broker_und_tabelle() {
        let mut p = beispiel();
        p.version = 2;
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.projekt = s("../x");
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.broker.konfig_sha256 = KONFIG.to_uppercase();
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.broker.version = s("0.5.0; x");
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.tabelle_version = 0;
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        p.rezepte.clear();
        assert!(p.pruefen(JETZT).is_err());
        let mut p = beispiel();
        let r = p.rezepte[0].clone();
        p.rezepte.push(r);
        assert!(p.pruefen(JETZT).is_err(), "Rezept doppelt");
        let mut p = beispiel();
        p.rezepte[0].name = s("Lib");
        assert!(p.pruefen(JETZT).is_err());
    }

    /// A-13 (Teil Plan): W-8 erkennt einen geänderten Broker.
    #[test]
    fn w8_broker_und_tabelle_wie_im_plan() {
        let p = beispiel();
        let mut b = broker();
        b.konfig_sha256 = KONFIG.replace('f', "e");
        assert!(p.broker_pruefen(&b, 1).is_err());
        let mut b = broker();
        b.version = s("0.6.0");
        assert!(p.broker_pruefen(&b, 1).is_err());
        assert!(p.broker_pruefen(&broker(), 2).is_err());
    }

    #[test]
    fn muster() {
        for ok in [
            "src/*.c",
            "*.h",
            "test_*.c",
            "src/main.c",
            "a/b/c/*.hpp",
            "x*.inc",
        ] {
            assert!(muster_gueltig(ok), "{ok}");
        }
        assert!(muster_passt("src/*.c", "src/a.c"));
        assert!(muster_passt("src/*.c", "src/lang_name.c"));
        assert!(!muster_passt("src/*.c", "src/.c"));
        assert!(!muster_passt("src/*.c", "src/x/a.c"));
        assert!(!muster_passt("src/*.c", "src/a.C"));
        assert!(!muster_passt("src/*.c", "include/a.c"));
        assert!(muster_passt("*.h", "a.h"));
        assert!(!muster_passt("*.h", "src/a.h"));
        assert!(muster_passt("src/main.c", "src/main.c"));
        assert!(!muster_passt("src/main.c", "src/main.cc"));
        assert!(muster_passt("test_*.c", "test_a.c"));
        assert!(!muster_passt("test_*.c", "test_.c"));
        assert!(!muster_passt("src/*.c", "src/ä.c/x.c"));
        // Deckung der Quellen durch die Dateien
        assert!(muster_deckt("src/*.c", "src/*.c"));
        assert!(muster_deckt("src/*.c", "src/main.c"));
        assert!(muster_deckt("src/*.c", "src/*_test.c"));
        assert!(muster_deckt("*.c", "*.c"));
        assert!(!muster_deckt("src/a*.c", "src/*.c"));
        assert!(!muster_deckt("src/*c.c", "src/*.c"));
        assert!(!muster_deckt("src/*.c", "src/x/a.c"));
        assert!(!muster_deckt("src/main.c", "src/*.c"));
        assert!(!muster_deckt("*.c", "src/a.c"));
    }

    #[test]
    fn quellen_ohne_deckung_oder_falscher_sprache() {
        let mut p = beispiel();
        p.rezepte[0].quellen = vec![s("lib/*.c")];
        assert!(p.pruefen(JETZT).is_err(), "nicht gedeckt");
        let mut p = beispiel();
        p.rezepte[0].quellen = vec![s("src/*.h")];
        assert!(p.pruefen(JETZT).is_err(), "Header als Quelle");
        let mut p = beispiel();
        p.rezepte[0].sprache = PlanSprache::Cxx;
        assert!(p.pruefen(JETZT).is_err(), ".c bei C++");
        p.rezepte[0].dateien = vec![s("src/*.cpp"), s("src/*.hpp")];
        p.rezepte[0].quellen = vec![s("src/*.cpp")];
        p.pruefen(JETZT).expect("C++");
        let mut p = beispiel();
        p.rezepte[0].dateien.push(s("src/*.c"));
        assert!(p.pruefen(JETZT).is_err(), "Muster doppelt");
    }

    #[test]
    fn auswahl_und_auftrag() {
        let p = beispiel();
        let r = &p.rezepte[0];
        let vorhanden = vec![
            (s("src/b.c"), b"int b;".to_vec()),
            (s("src/a.c"), b"int a;".to_vec()),
            (s("src/a.h"), b"int a(void);".to_vec()),
            (s("include/x.h"), b"#define X 1".to_vec()),
            (s("tests/t.c"), b"int t;".to_vec()),
            (s("README.md"), b"x".to_vec()),
        ];
        let a = r
            .auftrag(&vorhanden, Duration::from_secs(60), None)
            .expect("Auftrag");
        let namen: Vec<&str> = a.dateien.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(namen, ["include/x.h", "src/a.c", "src/a.h", "src/b.c"]);
        assert_eq!(a.quellen, ["src/a.c", "src/b.c"]);
        assert_eq!(a.sprache, Sprache::C);
        assert_eq!(a.ziel, Ziel::Objekte);
        assert_eq!(a.optionen, r.optionen);
        // ohne Quelle
        let nur_header = vec![(s("src/a.h"), b"x".to_vec())];
        assert!(r.auswahl(&nur_header).is_err());
        // doppelter Name
        let doppelt = vec![(s("src/a.c"), b"1".to_vec()), (s("src/a.c"), b"2".to_vec())];
        assert!(r.auswahl(&doppelt).is_err());
        // Programm
        let mut r2 = r.clone();
        r2.ziel = PlanZiel::Programm(s("app.exe"));
        r2.link_optionen = vec![s("-lm")];
        let a = r2
            .auftrag(
                &vorhanden,
                Duration::from_secs(60),
                Some(Duration::from_secs(600)),
            )
            .expect("Programm");
        assert_eq!(a.ziel, Ziel::Programm(s("app.exe")));
        assert_eq!(a.link_optionen, ["-lm"]);
        // der gebaute Auftrag ist ein Lauf des Rezepts; Abweichungen nicht
        assert!(r2.deckt(&a));
        assert!(!r.deckt(&a), "anderes Ziel");
        let mut b = a.clone();
        b.optionen.push(s("-O3"));
        assert!(!r2.deckt(&b), "andere Optionen");
        let mut b = a.clone();
        b.dateien.push((s("tests/t.c"), b"x".to_vec()));
        assert!(!r2.deckt(&b), "Datei ausserhalb der Muster");
        let mut b = a.clone();
        b.quellen.pop();
        assert!(!r2.deckt(&b), "Quelle fehlt");
        let mut b = a.clone();
        b.quellen.push(s("src/a.h"));
        assert!(!r2.deckt(&b), "Header als Quelle");
        let mut b = a.clone();
        b.sprache = Sprache::Cxx;
        assert!(!r2.deckt(&b), "andere Sprache");
        let mut b = a.clone();
        b.link_optionen.clear();
        assert!(!r2.deckt(&b), "andere Link-Optionen");
        // ungültiges Rezept baut keinen Auftrag
        let mut r3 = r.clone();
        r3.optionen.push(s("-fplugin=x"));
        assert!(r3
            .auftrag(&vorhanden, Duration::from_secs(60), None)
            .is_err());
    }

    #[test]
    fn vorlage_mit_standardwerten() {
        let v = PlanVorlage::aus_json(
            r#"{"version":1,"projekt":"clib","arbeitsordner":"E:\\work\\clib",
                "rezepte":[{"name":"lib","sprache":"c","dateien":["src/*.c","src/*.h"],
                            "quellen":["src/*.c"],"ziel":{"objekte":true}}]}"#,
        )
        .expect("Vorlage");
        let p = v.plan(JETZT, &broker(), 1, &[]).expect("Plan");
        assert_eq!(p.max_laeufe, STANDARD_LAEUFE);
        assert_eq!(p.gueltig_bis_ms, JETZT + STANDARD_GUELTIGKEIT_MS);
        assert_eq!(p.broker.konfig_sha256, KONFIG);
        assert_eq!(p.tabelle_version, 1);
        assert!(p.rezepte[0].optionen.is_empty());
        let mut v2 = v.clone();
        v2.gueltigkeit_minuten = Some(1440);
        v2.max_laeufe = Some(3);
        let p2 = v2.plan(JETZT, &broker(), 1, &[]).expect("24 h");
        assert_eq!(p2.gueltig_bis_ms, JETZT + MAX_GUELTIGKEIT_MS);
        assert_eq!(p2.max_laeufe, 3);
        v2.gueltigkeit_minuten = Some(1441);
        assert!(v2.plan(JETZT, &broker(), 1, &[]).is_err());
        v2.gueltigkeit_minuten = Some(0);
        assert!(v2.plan(JETZT, &broker(), 1, &[]).is_err());
        let mut v3 = v.clone();
        v3.max_laeufe = Some(33);
        assert!(v3.plan(JETZT, &broker(), 1, &[]).is_err());
        assert!(
            v.plan(JETZT, &broker(), 0, &[]).is_err(),
            "Tabelle unbekannt"
        );
        assert!(v.plan(i64::MAX, &broker(), 1, &[]).is_err(), "Ueberlauf");
        // Vorlage mit Feldern des Plans ist keine Vorlage
        assert!(PlanVorlage::aus_json(&beispiel_json()).is_err());
    }

    // --- AP 4.E-b: Version 2 mit Testschritt ------------------------------------------------

    fn beispiel_v2_json() -> String {
        format!(
            r#"{{
  "version": 2,
  "projekt": "clib",
  "arbeitsordner": "E:\\work\\clib",
  "rezepte": [
    {{
      "name": "tests",
      "sprache": "c",
      "dateien": ["src/*.c", "src/*.h", "include/*.h", "tests/*.c"],
      "quellen": ["src/*.c", "tests/*.c"],
      "optionen": ["-std=c11", "-Wall", "-Iinclude"],
      "link_optionen": [],
      "ziel": {{ "programm": "tests.exe" }},
      "test": {{ "argumente": [], "wandzeit_s": 60 }}
    }}
  ],
  "max_laeufe": 8,
  "gueltig_bis_ms": {},
  "broker": {{ "version": "0.5.0", "konfig_sha256": "{KONFIG}" }},
  "tabelle_version": 1
}}"#,
            JETZT + STANDARD_GUELTIGKEIT_MS
        )
    }

    fn beispiel_v2() -> Pruefplan {
        Pruefplan::aus_json(&beispiel_v2_json()).expect("Beispiel v2 lesbar")
    }

    fn programme(namen: &[&str]) -> Vec<Programmname> {
        namen
            .iter()
            .map(|n| Programmname::neu(n).expect("Name"))
            .collect()
    }

    #[test]
    fn beispiel_v2_der_spezifikation_ist_gueltig_und_sagt_dass_es_ausfuehrt() {
        let p = beispiel_v2();
        p.pruefen(JETZT).expect("gueltig");
        assert!(p.fuehrt_programme_aus());
        assert_eq!(
            p.rezepte[0].test,
            Some(Testschritt {
                argumente: Vec::new(),
                wandzeit_s: 60
            })
        );
        let z = p.zusammenfassung();
        assert!(z.contains(p.sha256().as_str()), "{z}");
        assert!(
            z.contains("Rezept tests: baut Programm tests.exe")
                && z.contains("FUEHRT DAS GEBAUTE PROGRAMM IM CONTAINER AUS")
                && z.contains("hoechstens 60 s"),
            "{z}"
        );
        // Version 1 führt nichts aus und sagt das auch nicht
        let v1 = beispiel();
        assert!(!v1.fuehrt_programme_aus());
        assert!(!v1.zusammenfassung().contains("FUEHRT"));
        // Version 1 behält ihre Form: kein Feld `test` in der kanonischen Form
        assert!(!v1.kanonisch().contains("\"test\""));
        assert_eq!(v1.sha256().as_str(), BEISPIEL_SHA256);
    }

    #[test]
    fn version_und_testschritt_passen_zusammen() {
        // Testschritt in Version 1
        let mut p = beispiel_v2();
        p.version = PLAN_VERSION;
        assert!(p
            .pruefen(JETZT)
            .expect_err("abgelehnt")
            .contains("ab Planversion 2"));
        // Version 2 ohne Testschritt
        let mut p = beispiel();
        p.version = PLAN_VERSION_TEST;
        assert!(p
            .pruefen(JETZT)
            .expect_err("abgelehnt")
            .contains("mindestens einen Testschritt"));
        // unbekannte Version
        let mut p = beispiel_v2();
        p.version = PLAN_VERSION_TESTPROGRAMME + 1;
        assert!(p
            .pruefen(JETZT)
            .expect_err("abgelehnt")
            .contains("unbekannt"));
        // Testschritt nur mit Ziel `programm`
        let mut p = beispiel_v2();
        p.rezepte[0].ziel = PlanZiel::Objekte(true);
        assert!(p
            .pruefen(JETZT)
            .expect_err("abgelehnt")
            .contains("Ziel programm"));
        // unbekanntes Feld im Testschritt (z. B. eine Umgebung) wird beim Lesen abgelehnt
        let j = beispiel_v2_json().replace(
            r#""wandzeit_s": 60"#,
            r#""wandzeit_s": 60, "umgebung": {"PATH": "C:\\x"}"#,
        );
        assert!(Pruefplan::aus_json(&j).is_err());
        // ohne wandzeit_s ungueltig, ohne argumente gueltig (leer)
        let j = beispiel_v2_json().replace(r#", "wandzeit_s": 60"#, "");
        assert!(Pruefplan::aus_json(&j).is_err());
        let j = beispiel_v2_json().replace(r#""argumente": [], "#, "");
        assert_eq!(
            Pruefplan::aus_json(&j).expect("ohne argumente"),
            beispiel_v2()
        );
    }

    /// B-11: Argumente mit Pfad, Leerraum, Anführungs- oder Steuerzeichen und Grenzen.
    #[test]
    fn b11_argumente_und_wandzeit_des_testschritts() {
        for gut in [
            "-v",
            "--filter=lib",
            "case:1",
            "x.y",
            "A_b-9",
            &"a".repeat(64),
        ] {
            assert!(argument_gueltig(gut), "{gut:?}");
        }
        for schlecht in [
            "",
            "a/b",
            "a\\b",
            "\"x\"",
            "'x'",
            "a b",
            "x\u{1}",
            "..",
            "a..b",
            "C:x",
            "c:",
            "%PATH%",
            "a&b",
            "a|b",
            "ä",
            &"a".repeat(65),
        ] {
            assert!(!argument_gueltig(schlecht), "{schlecht:?}");
            let mut p = beispiel_v2();
            p.rezepte[0].test.as_mut().expect("test").argumente = vec![s(schlecht)];
            assert!(p.pruefen(JETZT).is_err(), "{schlecht:?}");
        }
        let mut p = beispiel_v2();
        let t = p.rezepte[0].test.as_mut().expect("test");
        t.argumente = vec![s("-v"); MAX_TEST_ARGUMENTE];
        p.pruefen(JETZT).expect("8 Argumente");
        p.rezepte[0].test.as_mut().expect("test").argumente = vec![s("-v"); MAX_TEST_ARGUMENTE + 1];
        assert!(p
            .pruefen(JETZT)
            .expect_err("abgelehnt")
            .contains("hoechstens 8 Argumente"));
        for (w, ok) in [
            (0, false),
            (1, true),
            (MAX_TEST_WANDZEIT_S, true),
            (301, false),
        ] {
            let mut p = beispiel_v2();
            p.rezepte[0].test.as_mut().expect("test").wandzeit_s = w;
            assert_eq!(p.pruefen(JETZT).is_ok(), ok, "wandzeit_s {w}");
        }
    }

    /// B-12: Ein Plan mit Testschritt braucht `pruefling` in der Allowlist des Brokers.
    #[test]
    fn b12_plan_mit_testschritt_braucht_den_pruefling() {
        let p = beispiel_v2();
        assert!(p
            .programme_pruefen(&programme(&["gcc", "cc1", "as", "ld"]))
            .expect_err("abgelehnt")
            .contains("kein Programm pruefling"));
        assert!(p.programme_pruefen(&[]).is_err());
        p.programme_pruefen(&programme(&["gcc", PRUEFLING]))
            .expect("mit pruefling");
        // Version 1 braucht ihn nicht
        beispiel().programme_pruefen(&[]).expect("ohne Testschritt");
        // über die Vorlage: ohne pruefling kein Plan
        let v = PlanVorlage::aus_json(
            r#"{"version":2,"projekt":"clib","arbeitsordner":"E:\\work\\clib",
                "rezepte":[{"name":"tests","sprache":"c","dateien":["src/*.c","tests/*.c"],
                            "quellen":["src/*.c","tests/*.c"],"ziel":{"programm":"t.exe"},
                            "test":{"wandzeit_s":30}}]}"#,
        )
        .expect("Vorlage v2");
        assert!(v.plan(JETZT, &broker(), 1, &programme(&["gcc"])).is_err());
        let p = v
            .plan(JETZT, &broker(), 1, &programme(&["gcc", PRUEFLING]))
            .expect("Plan v2");
        assert!(p.fuehrt_programme_aus());
    }

    #[test]
    fn jede_aenderung_am_testschritt_aendert_den_hash() {
        let p = beispiel_v2();
        let h = p.sha256();
        let mut a = p.clone();
        a.rezepte[0].test.as_mut().expect("test").argumente = vec![s("-v")];
        assert_ne!(a.sha256(), h);
        let mut b = p.clone();
        b.rezepte[0].test.as_mut().expect("test").wandzeit_s = 61;
        assert_ne!(b.sha256(), h);
        let mut c = p.clone();
        c.rezepte[0].test = None;
        c.version = PLAN_VERSION;
        assert_ne!(c.sha256(), h);
        // die Schreibweise ändert ihn nicht
        assert_eq!(
            Pruefplan::aus_json(&p.kanonisch())
                .expect("kanonisch")
                .sha256(),
            h
        );
    }

    #[test]
    fn dateistand_haengt_an_namen_und_inhalt() {
        let a = vec![(s("src/a.c"), b"1".to_vec()), (s("src/b.c"), b"2".to_vec())];
        let b = vec![(s("src/b.c"), b"2".to_vec()), (s("src/a.c"), b"1".to_vec())];
        assert_eq!(dateistand(&a), dateistand(&b));
        let c = vec![(s("src/a.c"), b"1".to_vec()), (s("src/b.c"), b"3".to_vec())];
        assert_ne!(dateistand(&a), dateistand(&c));
        let d = vec![(s("src/a.c"), b"1".to_vec()), (s("src/c.c"), b"2".to_vec())];
        assert_ne!(dateistand(&a), dateistand(&d));
        let e = vec![(s("src/a.c"), b"1".to_vec())];
        assert_ne!(dateistand(&a), dateistand(&e));
        let h = dateihashes(&b);
        assert_eq!(h[0].0, "src/a.c");
        assert_eq!(h[0].1, Sha256Hex::von_bytes(b"1"));
    }

    // --- AP 4.K-a: Version 3 mit Abbildung und Beigaben --------------------------------------

    fn beispiel_v3_json() -> String {
        format!(
            r##"{{
  "version": 3,
  "projekt": "clib",
  "arbeitsordner": "E:\\work\\clib",
  "rezepte": [
    {{
      "name": "core",
      "sprache": "c",
      "abbildung": [
        {{ "von": "libs/core/include", "nach": "inc" }},
        {{ "von": "libs/core/src", "nach": "src" }},
        {{ "von": "libs/core/tests/unit", "nach": "unit" }}
      ],
      "beigaben": [
        {{ "name": "gen/clib/core_version.h",
           "inhalt": "#define CLIB_CORE_VERSION \"0.1.0\"\n" }},
        {{ "name": "alle.c", "inhalt": "#include \"unit/test_a.c\"\n" }}
      ],
      "dateien": ["inc/clib/core/*.h", "src/*.c", "unit/*.c",
                  "gen/clib/core_version.h", "alle.c"],
      "quellen": ["src/*.c", "alle.c"],
      "optionen": ["-std=c11", "-Iinc", "-Igen"],
      "link_optionen": [],
      "ziel": {{ "programm": "core.exe" }},
      "test": {{ "argumente": [], "wandzeit_s": 60 }}
    }}
  ],
  "max_laeufe": 8,
  "gueltig_bis_ms": {},
  "broker": {{ "version": "0.5.0", "konfig_sha256": "{KONFIG}" }},
  "tabelle_version": 1
}}"##,
            JETZT + STANDARD_GUELTIGKEIT_MS
        )
    }

    fn beispiel_v3() -> Pruefplan {
        Pruefplan::aus_json(&beispiel_v3_json()).expect("Beispiel v3 lesbar")
    }

    fn v3_mit(aendern: impl FnOnce(&mut Rezept)) -> Result<(), String> {
        let mut p = beispiel_v3();
        aendern(&mut p.rezepte[0]);
        p.pruefen(JETZT)
    }

    fn abgelehnt(teil: &str, aendern: impl FnOnce(&mut Rezept)) {
        let g = v3_mit(aendern).expect_err(teil);
        assert!(g.contains(teil), "{teil:?} fehlt in {g:?}");
    }

    /// KK-2.2: Die Hashes der älteren Versionen bleiben fest (alle Werte unabhängig vom Code
    /// berechnet).
    #[test]
    fn kk_2_2_feste_hashes_je_version() {
        assert_eq!(beispiel().sha256().as_str(), BEISPIEL_SHA256);
        assert_eq!(
            beispiel_v2().sha256().as_str(),
            "68300ff4bd9620c17e7a254beb2d7c3db1c52dc50cce2ac396be1c966dfc3080"
        );
        let p = beispiel_v3();
        p.pruefen(JETZT).expect("gueltig");
        assert_eq!(
            p.sha256().as_str(),
            "dfd5a1f4b552b838d81cb7155479eab2971cbe76d89e319c9ec8d0a87f79b16a"
        );
        assert_eq!(
            beispiel_v4().sha256().as_str(),
            "73349cc6af4eca3fe84a7561a72197e7841bd8f8c2109e784a1c18da51401896"
        );
        assert_eq!(
            beispiel_v5().sha256().as_str(),
            "b7d50bd83ac7c73d32f7c93579abd44afa58eeaa74fd9b7c95e77361024b9eb0"
        );
        for alt in [beispiel(), beispiel_v2()] {
            let k = alt.kanonisch();
            assert!(!k.contains("abbildung") && !k.contains("beigaben"), "{k}");
        }
    }

    /// AK-7: Version und Felder passen zusammen; unbekannte Felder werden abgelehnt.
    #[test]
    fn ak_7_version_und_neue_felder_passen_zusammen() {
        for v in [PLAN_VERSION, PLAN_VERSION_TEST] {
            let mut p = beispiel_v3();
            p.version = v;
            let g = p.pruefen(JETZT).expect_err("alte Version");
            assert!(g.contains("erst ab Planversion 3"), "{g}");
        }
        for mut p in [beispiel(), beispiel_v2()] {
            p.version = PLAN_VERSION_ABBILDUNG;
            let g = p.pruefen(JETZT).expect_err("ohne neue Felder");
            assert!(g.contains("mindestens eine Abbildung"), "{g}");
        }
        // je eines der Felder genügt, auch ohne Testschritt
        v3_mit(|r| {
            r.abbildung.clear();
            r.test = None;
        })
        .expect("nur Beigaben");
        v3_mit(|r| {
            r.beigaben.clear();
            r.dateien.truncate(3);
            r.quellen.truncate(1);
        })
        .expect("nur Abbildung");
        let j = beispiel_v3_json().replace(r#""nach": "inc" }"#, r#""nach": "inc", "auch": "x" }"#);
        assert!(Pruefplan::aus_json(&j).is_err());
        let j = beispiel_v3_json().replace(r#""name": "alle.c","#, r#""name": "alle.c", "x": 1,"#);
        assert!(Pruefplan::aus_json(&j).is_err());
    }

    /// AK-3: Ordner außerhalb des Arbeitsordners und ungültige Namen.
    #[test]
    fn ak_3_abbildung_bleibt_im_arbeitsordner() {
        for von in [
            "",
            "..",
            "../x",
            "a/../b",
            "a//b",
            "/a",
            "a/",
            "C:/x",
            "c:",
            "\\\\srv\\x",
            "a\\b",
            ".git",
            "a/.git",
            "nul",
            "a/com1",
            "a b",
            "a.",
            "ä",
            "a/b/c/d/e/f/g/h/i",
        ] {
            abgelehnt("in abbildung ungueltig", |r| r.abbildung[0].von = s(von));
        }
        let lang = vec!["x".repeat(60); 5].join("/");
        abgelehnt("in abbildung ungueltig", |r| r.abbildung[0].von = lang);
        for nach in [
            "",
            "a/b",
            "..",
            "a.b",
            "a+b",
            "nul",
            "-x",
            "ä",
            &"x".repeat(33),
        ] {
            abgelehnt("in abbildung ungueltig", |r| r.abbildung[0].nach = s(nach));
        }
        v3_mit(|r| r.abbildung[0].von = s("a/b/c/d/e/f/g/h")).expect("8 Ebenen");
        v3_mit(|r| {
            r.abbildung = (0..MAX_ABBILDUNGEN)
                .map(|i| Abbildung {
                    von: format!("v{i}"),
                    nach: format!("n{i}"),
                })
                .collect();
        })
        .expect("8 Abbildungen");
        abgelehnt("hoechstens 8 Abbildungen", |r| {
            r.abbildung = (0..=MAX_ABBILDUNGEN)
                .map(|i| Abbildung {
                    von: format!("v{i}"),
                    nach: format!("n{i}"),
                })
                .collect();
        });
    }

    /// AK-4: Jede Datei der Kette hat genau eine Herkunft.
    #[test]
    fn ak_4_eindeutige_ziele_und_beigaben() {
        abgelehnt("doppelt", |r| r.abbildung[1].nach = s("INC"));
        abgelehnt("doppelt", |r| r.abbildung[1].von = s("Libs/core/include"));
        abgelehnt("nur in der Schreibweise", |r| {
            r.dateien.push(s("Inc/clib/core/x.h"))
        });
        abgelehnt("abgebildeten Ordner", |r| {
            r.beigaben[0].name = s("SRC/x.h");
            r.dateien[3] = s("SRC/x.h");
            r.abbildung[1].nach = s("SRC");
            r.dateien[1] = s("SRC/*.c");
            r.quellen[0] = s("SRC/*.c");
        });
        abgelehnt("nicht woertlich in dateien", |r| {
            r.beigaben[1].name = s("andere.c")
        });
        for muster in ["gen/clib/*.h", "gen/CLIB/*.h", "gen/clib/CORE_version.h"] {
            abgelehnt("weiteres Muster in dateien trifft", |r| {
                r.dateien.push(s(muster))
            });
        }
        abgelehnt("Beigabe gen/clib/core_version.h doppelt", |r| {
            let b = r.beigaben[0].clone();
            r.beigaben.push(b);
        });
        abgelehnt("hoechstens 16 Beigaben", |r| {
            for i in 0..MAX_BEIGABEN {
                let name = format!("b{i}.h");
                r.dateien.push(name.clone());
                r.beigaben.push(Beigabe {
                    name,
                    inhalt: s("x"),
                });
            }
        });
        for name in ["x.dll", "../x.h", "a/b/c/d/x.h", "x"] {
            assert!(v3_mit(|r| {
                r.beigaben[0].name = s(name);
                r.dateien[3] = s(name);
            })
            .is_err());
        }
    }

    /// Der Mensch gibt frei, was er sieht: keine leeren, zu großen oder unsichtbaren Texte.
    #[test]
    fn beigaben_text_hat_grenzen() {
        for text in [
            String::new(),
            "x".repeat(MAX_BEIGABE_BYTES + 1),
            s("int a;\0"),
            s("int a;\u{1b}[8m"),
            s("/* \u{202e} */"),
            s("a\u{200b}b"),
            s("\u{feff}int a;"),
        ] {
            abgelehnt("Steuerzeichen", |r| r.beigaben[1].inhalt = text);
        }
        v3_mit(|r| r.beigaben[1].inhalt = "x".repeat(MAX_BEIGABE_BYTES)).expect("16 KiB");
        v3_mit(|r| r.beigaben[1].inhalt = s("/* größer */\r\n\tint a;\n")).expect("Text");
    }

    fn dateien_v3() -> Vec<(String, Vec<u8>)> {
        vec![
            (s("src/a.c"), b"int a;".to_vec()),
            (s("inc/clib/core/a.h"), b"int a;".to_vec()),
            (s("unit/test_a.c"), b"int t;".to_vec()),
        ]
    }

    /// AK-1, AK-5: Beigaben kommen immer aus dem Plan, und der Kern verlangt genau ihren Inhalt.
    #[test]
    fn ak_1_ak_5_beigaben_kommen_aus_dem_plan() {
        let p = beispiel_v3();
        let r = &p.rezepte[0];
        let mut vorhanden = dateien_v3();
        // eine Datei gleichen Namens (auch anders geschrieben) aus dem Projekt zählt nie
        vorhanden.push((s("alle.c"), b"int main(void){return 0;}".to_vec()));
        vorhanden.push((s("gen/clib/Core_Version.h"), b"#error".to_vec()));
        let a = r
            .auftrag(&vorhanden, Duration::from_secs(60), None)
            .expect("Auftrag");
        let namen: Vec<&str> = a.dateien.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            namen,
            [
                "alle.c",
                "gen/clib/core_version.h",
                "inc/clib/core/a.h",
                "src/a.c",
                "unit/test_a.c"
            ]
        );
        assert_eq!(a.dateien[0].1, b"#include \"unit/test_a.c\"\n");
        assert_eq!(a.quellen, ["alle.c", "src/a.c"]);
        assert!(r.deckt(&a));
        let mut b = a.clone();
        b.dateien[0].1 = b"int main(void){return 0;}".to_vec();
        assert!(!r.deckt(&b), "anderer Inhalt");
        let mut b = a.clone();
        b.dateien.remove(1);
        assert!(!r.deckt(&b), "Beigabe fehlt");
        // Beigaben allein belegen nichts: ohne Quelle des Projekts kein Lauf
        let ohne: Vec<_> = dateien_v3().split_off(1);
        let g = r
            .auftrag(&ohne, Duration::from_secs(60), None)
            .expect_err("nur Beigaben");
        assert!(g.contains("keine Quelle gefunden"), "{g}");
        let mut b = a.clone();
        b.dateien.retain(|(n, _)| n != "src/a.c");
        b.quellen.retain(|q| q != "src/a.c");
        assert!(!r.deckt(&b), "nur Beigaben als Quellen");
    }

    /// AK-2: Jede Änderung an Abbildung oder Beigabe ergibt einen anderen Hash.
    #[test]
    fn ak_2_jede_aenderung_aendert_den_hash() {
        let h = beispiel_v3().sha256();
        let aendern: [fn(&mut Rezept); 4] = [
            |r| r.abbildung[0].von.push('2'),
            |r| r.abbildung.swap(0, 1),
            |r| r.beigaben[1].inhalt.push(' '),
            |r| r.beigaben[1].name = "alle2.c".into(),
        ];
        for f in aendern {
            let mut p = beispiel_v3();
            f(&mut p.rezepte[0]);
            assert_ne!(p.sha256(), h);
        }
    }

    #[test]
    fn zusammenfassung_nennt_abbildungen_und_beigaben() {
        let z = beispiel_v3().zusammenfassung();
        let sha = Sha256Hex::von_bytes(b"#include \"unit/test_a.c\"\n");
        for teil in [
            "Ordner libs/core/include heisst im Bau inc",
            "FUEHRT DAS GEBAUTE PROGRAMM IM CONTAINER AUS",
            &format!(
                "feste Datei aus dem Plan: alle.c (25 Bytes, SHA-256 {})",
                sha.as_str()
            ),
        ] {
            assert!(z.contains(teil), "{teil:?} fehlt in {z}");
        }
        assert!(!beispiel_v2().zusammenfassung().contains("feste Datei"));
    }

    // --- AP 4.K-d, V4: Version 4 mit einzelnen Dateien ---------------------------------------

    /// Das Beispiel der Version 3, dazu `libs/core/library.json` als `daten/library.inc`.
    fn beispiel_v4() -> Pruefplan {
        let mut p = beispiel_v3();
        p.version = PLAN_VERSION_EINZELDATEI;
        let r = &mut p.rezepte[0];
        r.dateien.push(s("daten/library.inc"));
        r.einzeldateien = vec![Einzeldatei {
            von: s("libs/core/library.json"),
            nach: s("daten/library.inc"),
        }];
        p
    }

    /// Version und Feld passen zusammen; die Hashes der älteren Versionen bleiben (siehe
    /// `kk_2_2_feste_hashes_je_version`), auch ihre kanonische Form nennt das Feld nicht.
    #[test]
    fn v4_version_und_einzeldateien_passen_zusammen() {
        let p = beispiel_v4();
        p.pruefen(JETZT).expect("gueltig");
        let k = p.kanonisch();
        assert!(
            k.contains(
                r#""einzeldateien":[{"nach":"daten/library.inc","von":"libs/core/library.json"}]"#
            ),
            "{k}"
        );
        assert_eq!(Pruefplan::aus_json(&k).expect("lesbar"), p);
        for v in [PLAN_VERSION, PLAN_VERSION_TEST, PLAN_VERSION_ABBILDUNG] {
            let mut alt = p.clone();
            alt.version = v;
            let g = alt.pruefen(JETZT).expect_err("alte Version");
            assert!(g.contains("einzeldateien erst ab Planversion 4"), "{g}");
        }
        for mut alt in [beispiel(), beispiel_v2(), beispiel_v3()] {
            assert!(!alt.kanonisch().contains("einzeldateien"));
            alt.version = PLAN_VERSION_EINZELDATEI;
            let g = alt.pruefen(JETZT).expect_err("ohne einzelne Datei");
            assert!(g.contains("mindestens eine einzelne Datei"), "{g}");
        }
        let mut neu = p.clone();
        neu.version = PLAN_VERSION_TESTPROGRAMME + 1;
        assert!(neu
            .pruefen(JETZT)
            .expect_err("unbekannt")
            .contains("Planversion 6"));
        // der Mensch sieht jede einzelne Datei, und jede Änderung ergibt einen anderen Hash
        let z = p.zusammenfassung();
        assert!(
            z.contains(
                "einzelne Datei libs/core/library.json kommt als Daten in den Bau und heisst dort \
                 daten/library.inc"
            ),
            "{z}"
        );
        let mut anders = p.clone();
        anders.rezepte[0].einzeldateien[0].von = s("libs/core/andere.json");
        assert_ne!(anders.sha256().as_str(), p.sha256().as_str());
    }

    /// Nichts außerhalb des Arbeitsordners, kein Name, der übersetzt würde oder den der Broker
    /// ablehnt, und nie unklar, welche Datei gemeint ist.
    #[test]
    fn v4_einzeldateien_bleiben_im_arbeitsordner_und_sind_daten() {
        fn abgelehnt(teil: &str, aendern: impl FnOnce(&mut Rezept)) {
            let mut p = beispiel_v4();
            aendern(&mut p.rezepte[0]);
            let g = p.pruefen(JETZT).expect_err(teil);
            assert!(g.contains(teil), "{teil:?} fehlt in {g:?}");
        }
        for von in [
            "",
            "/etc/passwd",
            "../library.json",
            "libs/../../x.json",
            "libs//x.json",
            "libs\\x.json",
            "C:/x.json",
            ".env",
            "libs/.git/config",
            "nul.json",
            "a/b/c/d/e/f/g/h/i.json",
        ] {
            abgelehnt("in einzeldateien ungueltig", |r| {
                r.einzeldateien[0].von = s(von)
            });
        }
        for von in ["libs/core/src/a.c", "include/clib/core.h", "x.INC"] {
            abgelehnt("ist eine Quelle oder ein Header", |r| {
                r.einzeldateien[0].von = s(von)
            });
        }
        for nach in [
            "",
            "daten/library.json",
            "daten/library.c",
            "daten/library.h",
            "daten/library.dll",
            "library.inc.exe",
            "../library.inc",
            "a.b/library.inc",
            "a/b/c/d/library.inc",
        ] {
            abgelehnt("Name", |r| {
                r.dateien.pop();
                r.dateien.push(s("fest.h"));
                r.einzeldateien[0].nach = s(nach);
            });
        }
        abgelehnt("steht nicht woertlich in dateien", |r| {
            r.dateien.pop();
        });
        abgelehnt("ein weiteres Muster in dateien", |r| {
            r.dateien.push(s("daten/*.inc"))
        });
        abgelehnt("in einem abgebildeten Ordner", |r| {
            r.dateien.push(s("src/library.inc"));
            r.einzeldateien[0].nach = s("src/library.inc");
        });
        let zweite = |von: &str, nach: &str| Einzeldatei {
            von: s(von),
            nach: s(nach),
        };
        abgelehnt("doppelt", |r| {
            r.dateien.push(s("daten/zwei.inc"));
            r.einzeldateien
                .push(zweite("Libs/core/library.json", "daten/zwei.inc"));
        });
        abgelehnt("doppelt", |r| {
            r.einzeldateien
                .push(zweite("libs/core/zwei.json", "daten/library.inc"))
        });
        // derselbe Name wie eine Beigabe
        abgelehnt("doppelt", |r| {
            r.beigaben.push(Beigabe {
                name: s("daten/library.inc"),
                inhalt: s("1"),
            })
        });
        abgelehnt("hoechstens 4 einzelne Dateien", |r| {
            for i in 0..MAX_EINZELDATEIEN {
                r.dateien.push(format!("daten/x{i}.inc"));
                r.einzeldateien
                    .push(zweite(&format!("x{i}.json"), &format!("daten/x{i}.inc")));
            }
        });
        abgelehnt("passt nicht zur Sprache", |r| {
            r.quellen.push(s("daten/library.inc"))
        });
    }

    /// Namen in beide Richtungen, auch in den Meldungen an das Modell und wenn die Datei fehlt; der
    /// Kern nimmt den Auftrag nur mit den Dateien des Plans an.
    #[test]
    fn v4_einzeldatei_im_auftrag_und_in_den_meldungen() {
        let p = beispiel_v4();
        let r = &p.rezepte[0];
        assert_eq!(r.echter_name("daten/library.inc"), "libs/core/library.json");
        assert!(r.deckt_pfad("libs/core/library.json", false));
        assert!(r.deckt_pfad("libs/core/Library.json", true));
        assert!(!r.deckt_pfad("libs/core/anderes.json", true));
        assert!(!r.deckt_pfad("daten/library.inc", true));
        let vorhanden = |mit: bool| {
            let mut d = vec![(s("src/a.c"), b"int a;".to_vec())];
            if mit {
                d.push((s("daten/library.inc"), b"{}".to_vec()));
            }
            d
        };
        for mit in [true, false] {
            assert_eq!(
                r.echte_pfade("alle.c:3: daten/library.inc: No such file", &vorhanden(mit)),
                "alle.c:3: libs/core/library.json: No such file"
            );
        }
        let a = r
            .auftrag(&vorhanden(true), Duration::from_secs(1), None)
            .expect("auftrag");
        assert!(a
            .dateien
            .iter()
            .any(|(n, d)| n == "daten/library.inc" && d == b"{}"));
        assert!(!a.quellen.contains(&s("daten/library.inc")));
        assert!(r.deckt(&a));
        let mut fremd = a.clone();
        fremd.dateien.push((s("daten/fremd.inc"), b"{}".to_vec()));
        assert!(!r.deckt(&fremd));
    }

    /// AP 4.K-d, V3: Welche Dateien des Arbeitsordners ein Rezept liest: über die Abbildung, ohne
    /// Beigaben; unter Windows ohne Unterschied zwischen Groß- und Kleinschreibung.
    #[test]
    fn deckt_pfad_ueber_die_abbildung() {
        let p = beispiel_v3();
        let r = &p.rezepte[0];
        assert!(r.deckt_pfad("libs/core/src/a.c", false));
        for pfad in [
            // Name in der Kette, nicht im Arbeitsordner
            "src/a.c",
            "libs/core/src/tief/a.c",
            "libs/core/src/a.txt",
            "libs/core/library.json",
            // Beigabe: eine Datei gleichen Namens wird nicht gelesen
            "alle.c",
            "Libs/core/src/a.c",
            "",
        ] {
            assert!(!r.deckt_pfad(pfad, false), "{pfad}");
        }
        assert!(r.deckt_pfad("Libs/Core/SRC/A.c", true));
        assert!(!r.deckt_pfad("libs/core/library.json", true));
        // ohne Abbildung: die Muster selbst
        let p = beispiel_v2();
        let r = &p.rezepte[0];
        for m in r.dateien.iter().map(|m| m.replace('*', "x")) {
            assert!(r.deckt_pfad(&m, false), "{m}");
        }
    }

    /// KK-2.3, AK-6: Ersetzt werden nur ganze Namen, die wirklich in der Kette waren.
    #[test]
    fn kk_2_3_echte_pfade_nur_fuer_dateien_der_kette() {
        let p = beispiel_v3();
        let r = &p.rezepte[0];
        assert_eq!(r.echter_name("src/a.c"), "libs/core/src/a.c");
        assert_eq!(r.echter_name("src"), "libs/core/src");
        assert_eq!(r.echter_name("srcx/a.c"), "srcx/a.c");
        assert_eq!(r.echter_name("a.c"), "a.c");
        let (d, _) = r.auswahl(&dateien_v3()).expect("auswahl");
        for (ein, aus) in [
            (
                "src/a.c:3:5: error: x\n",
                "libs/core/src/a.c:3:5: error: x\n",
            ),
            (
                "In file included from alle.c:1:\n    FEHLER unit/test_a.c:7: a == b",
                "In file included from alle.c (check plan file):1:\n    FEHLER \
                 libs/core/tests/unit/test_a.c:7: a == b",
            ),
            (
                "a.o:src/a.c:(.text+0xe): 'src/a.c'.",
                "a.o:libs/core/src/a.c:(.text+0xe): 'libs/core/src/a.c'.",
            ),
            ("siehe src/a.c.", "siehe libs/core/src/a.c."),
            // nicht in der Kette, Teil eines anderen Namens, schon ein echter Pfad: unverändert
            ("src/b.c:1: x", "src/b.c:1: x"),
            ("x/src/a.c:1: x", "x/src/a.c:1: x"),
            ("libs/core/src/a.c", "libs/core/src/a.c"),
            ("C:\\t\\src/a.c", "C:\\t\\src/a.c"),
            ("größe src/a.cc ä", "größe src/a.cc ä"),
            ("", ""),
        ] {
            assert_eq!(r.echte_pfade(ein, &d), aus);
        }
        // ohne neue Felder bleibt jeder Text, wie er ist
        let alt = &beispiel().rezepte[0];
        assert_eq!(alt.echte_pfade("src/a.c:1: x", &d), "src/a.c:1: x");
    }

    // --- Paket 1, MA-03: Version 5 mit eigenen Testprogrammen ------------------------------------

    /// Das Beispiel der Version 4; jede Datei `unit/test_*.c` ist ein eigenes Testprogramm.
    fn beispiel_v5() -> Pruefplan {
        let mut p = beispiel_v4();
        p.version = PLAN_VERSION_TESTPROGRAMME;
        let r = &mut p.rezepte[0];
        r.dateien.push(s("huelle.h"));
        r.beigaben.push(Beigabe {
            name: s("huelle.h"),
            inhalt: s("#include PROGRAMM_DATEI\n"),
        });
        r.beigaben[1].inhalt = s("#include \"programme.inc\"\n");
        r.testprogramme = Some(Testprogramme {
            muster: vec![s("unit/test_*.c")],
            huelle: s("huelle.h"),
            einzeln: vec![s("src/*.c")],
        });
        p
    }

    /// Dateien in der Kette: eine Quelle, ein Header, zwei Testprogramme, eine Hilfsdatei.
    fn projekt_v5() -> Vec<(String, Vec<u8>)> {
        [
            ("unit/test_b.c", "int main(void) { return 0; }\n"),
            ("src/a.c", "int a(void) { return 1; }\n"),
            ("unit/hilfe.c", "/* nicht uebersetzt */\n"),
            ("inc/clib/core/a.h", "int a(void);\n"),
            ("unit/test_a.c", "int main(void) { return 0; }\n"),
        ]
        .map(|(n, i)| (s(n), i.as_bytes().to_vec()))
        .to_vec()
    }

    fn inhalt(d: &[(String, Vec<u8>)], name: &str) -> String {
        let (_, b) = d.iter().find(|(n, _)| n == name).expect(name);
        String::from_utf8(b.clone()).expect("Text")
    }

    /// Version und Feld passen zusammen; ältere Pläne behalten Form und Hash (feste Werte: siehe
    /// `kk_2_2_feste_hashes_je_version`).
    #[test]
    fn v5_version_und_testprogramme_passen_zusammen() {
        let p = beispiel_v5();
        p.pruefen(JETZT).expect("gueltig");
        let k = p.kanonisch();
        assert!(
            k.contains(
                r#""testprogramme":{"einzeln":["src/*.c"],"huelle":"huelle.h","muster":["unit/test_*.c"]}"#
            ),
            "{k}"
        );
        assert_eq!(Pruefplan::aus_json(&k).expect("lesbar"), p);
        for v in PLAN_VERSION..=PLAN_VERSION_EINZELDATEI {
            let mut alt = p.clone();
            alt.version = v;
            let g = alt.pruefen(JETZT).expect_err("alte Version");
            assert!(g.contains("testprogramme erst ab Planversion 5"), "{g}");
        }
        for mut alt in [beispiel(), beispiel_v2(), beispiel_v3(), beispiel_v4()] {
            assert!(!alt.kanonisch().contains("testprogramme"));
            alt.version = PLAN_VERSION_TESTPROGRAMME;
            let g = alt.pruefen(JETZT).expect_err("ohne Testprogramme");
            assert!(
                g.contains("mindestens ein Rezept mit testprogrammen"),
                "{g}"
            );
        }
        let z = p.zusammenfassung();
        assert!(
            z.contains(
                "jede Datei libs/core/tests/unit/test_*.c ist ein eigenes Testprogramm, auch neue \
                 vom Modell (Huelle huelle.h)"
            ),
            "{z}"
        );
        let mut anders = p.clone();
        let t = anders.rezepte[0].testprogramme.as_mut().expect("t");
        t.muster[0] = s("unit/test_a*.c");
        assert_ne!(anders.sha256(), p.sha256());
    }

    /// ADR-043: `max_starts` steht nur dann in der kanonischen Form, wenn der Plan es nennt (die
    /// Hashes ohne das Feld stehen in `kk_2_2_feste_hashes_je_version`), und braucht Testprogramme.
    #[test]
    fn max_starts_nur_mit_testprogrammen() {
        let ohne = beispiel_v5();
        assert!(!ohne.kanonisch().contains("max_starts"));
        assert!(!ohne.zusammenfassung().contains("Programmstarts"));
        let mut mit = ohne.clone();
        mit.max_starts = Some(8);
        mit.pruefen(JETZT).expect("gueltig");
        assert_ne!(mit.sha256(), ohne.sha256());
        let k = mit.kanonisch();
        assert!(k.contains(r#""max_starts":8"#), "{k}");
        assert_eq!(Pruefplan::aus_json(&k).expect("lesbar"), mit);
        assert!(mit
            .zusammenfassung()
            .contains("Laeufe und dazu 8 Programmstarts, Broker"));
        for n in [0, MAX_LAEUFE + 1] {
            mit.max_starts = Some(n);
            assert!(mit.pruefen(JETZT).is_err(), "{n}");
        }
        for mut p in [beispiel(), beispiel_v2(), beispiel_v3(), beispiel_v4()] {
            p.max_starts = Some(1);
            let g = p.pruefen(JETZT).expect_err("ohne Testprogramme");
            assert!(g.contains("braucht ein Rezept mit testprogrammen"), "{g}");
        }
    }

    #[test]
    fn v5_ungueltige_testprogramme() {
        fn abgelehnt(teil: &str, aendern: impl FnOnce(&mut Rezept)) {
            let mut p = beispiel_v5();
            aendern(&mut p.rezepte[0]);
            let g = p.pruefen(JETZT).expect_err(teil);
            assert!(g.contains(teil), "{teil:?} fehlt in {g:?}");
        }
        fn t(r: &mut Rezept) -> &mut Testprogramme {
            r.testprogramme.as_mut().expect("t")
        }
        abgelehnt("brauchen einen Testschritt", |r| r.test = None);
        abgelehnt("1..32 Muster", |r| t(r).muster.clear());
        for m in ["../test_*.c", "/test_*.c", "unit/*/a.c", "unit/test_*"] {
            abgelehnt("ungueltig", |r| t(r).muster[0] = s(m));
        }
        abgelehnt("passt nicht zur Sprache", |r| {
            t(r).muster[0] = s("inc/clib/core/*.h")
        });
        abgelehnt("durch kein Muster in dateien gedeckt", |r| {
            t(r).muster[0] = s("fremd/test_*.c")
        });
        abgelehnt("steht auch in quellen", |r| {
            t(r).muster[0] = s("src/test_*.c")
        });
        abgelehnt("steht auch in quellen", |r| {
            r.quellen.push(s("unit/test_a.c"))
        });
        for h in ["fehlt.h", "alle.c", "inc/clib/core/a.h"] {
            abgelehnt("ist keine Beigabe oder selbst eine Quelle", |r| {
                t(r).huelle = s(h)
            });
        }
        abgelehnt("nennt Eintraege aus quellen", |r| t(r).einzeln.clear());
        abgelehnt("nennt Eintraege aus quellen", |r| {
            t(r).einzeln.push(s("unit/hilfe.c"))
        });
        // Namen, die der Kern vergibt
        for d in [
            "prog_1.c",
            "prog*.c",
            "Prog_32.c",
            "programme.inc",
            "p*.inc",
        ] {
            abgelehnt("diesen Namen vergibt der Kern", |r| r.dateien.push(s(d)));
        }
    }

    /// Ganzer Lauf: jede passende Datei wird Testprogramm, auch eine, die es bei der Freigabe noch
    /// nicht gab. Der Wortlaut der erzeugten Dateien ist fest (bench/k2/vorlagen_pruefen.sh bildet
    /// ihn nach).
    #[test]
    fn v5_ganzer_lauf_baut_jede_testdatei() {
        let p = beispiel_v5();
        let r = &p.rezepte[0];
        let (d, q) = r.auswahl(&projekt_v5()).expect("auswahl");
        assert_eq!(q, ["alle.c", "prog_1.c", "prog_2.c", "src/a.c"]);
        assert_eq!(
            inhalt(&d, TESTPROGRAMM_LISTE),
            "/* test programs of this run */\n\
             PROGRAMM(1, \"test_a\", \"unit/test_a.c\")\n\
             PROGRAMM(2, \"test_b\", \"unit/test_b.c\")\n"
        );
        assert_eq!(
            inhalt(&d, "prog_2.c"),
            "#define PROGRAMM_NR 2\n#define PROGRAMM_DATEI \"unit/test_b.c\"\n#include \"huelle.h\"\n"
        );
        let namen: Vec<&str> = d.iter().map(|(n, _)| n.as_str()).collect();
        assert!(namen.is_sorted(), "{namen:?}");
        let stand = dateistand(&d);

        let mut neu = projekt_v5();
        neu.push((s("unit/test_neu.c"), b"int main(void);\n".to_vec()));
        let (d, q) = r.auswahl(&neu).expect("auswahl");
        assert!(q.contains(&s("prog_3.c")), "{q:?}");
        assert!(inhalt(&d, "prog_3.c").contains("unit/test_neu.c"));
        assert_ne!(dateistand(&d), stand);

        // Dateien mit Namen des Kerns kommen nie aus dem Projekt
        let mut falsch = projekt_v5();
        falsch.push((s("prog_1.c"), b"boese".to_vec()));
        falsch.push((s("PROGRAMME.INC"), b"boese".to_vec()));
        assert_eq!(
            r.auswahl(&falsch).expect("auswahl"),
            r.auswahl(&projekt_v5()).expect("auswahl")
        );
        // Ohne Testprogramme bleibt die Liste leer; der Treiber des Plans entscheidet
        let ohne = &projekt_v5()[1..4];
        let (d, q) = r.auswahl(ohne).expect("auswahl");
        assert_eq!(q, ["alle.c", "src/a.c"]);
        assert_eq!(
            inhalt(&d, TESTPROGRAMM_LISTE),
            "/* test programs of this run */\n"
        );
        // Zu viele Quellen: Fehler vor der Ziehung, mit der Zahl der Testprogramme
        let mut viele = projekt_v5();
        viele.extend((0..30).map(|i| (format!("unit/test_v{i}.c"), b"x".to_vec())));
        let g = r.auswahl(&viele).expect_err("zu viele");
        assert!(g.contains("34 Quellen, davon 32 Testprogramme"), "{g}");
    }

    /// Lauf mit einem Testprogramm: nur dieses und die Quellen aus `einzeln`, eigener Name, eigener
    /// Dateistand.
    #[test]
    fn v5_einzelnes_testprogramm() {
        let p = beispiel_v5();
        let r = &p.rezepte[0];
        let d = projekt_v5();
        assert_eq!(r.testprogramme_in(&d), ["unit/test_a.c", "unit/test_b.c"]);
        for w in [
            "test_b",
            "test_b.c",
            "unit/test_b.c",
            "libs/core/tests/unit/test_b.c",
        ] {
            assert_eq!(r.testprogramm_finden(&d, w).as_deref(), Ok("unit/test_b.c"));
        }
        for w in [
            "",
            "test_c",
            "b",
            "test_*",
            "hilfe",
            "../unit/test_b.c",
            "a",
        ] {
            assert_eq!(
                r.testprogramm_finden(&d, w),
                Err(vec![s("test_a"), s("test_b")]),
                "{w}"
            );
        }
        let (dateien, q) = r.auswahl_fuer(&d, Some("unit/test_b.c")).expect("auswahl");
        assert_eq!(q, ["prog_1.c", "src/a.c"]);
        assert_eq!(
            inhalt(&dateien, TESTPROGRAMM_LISTE),
            "/* test programs of this run */\n#define PROGRAMM_EINZELN 1\n\
             PROGRAMM(1, \"test_b\", \"unit/test_b.c\")\n"
        );
        assert!(!dateien.iter().any(|(n, _)| n == "prog_2.c"));
        assert_ne!(
            dateistand(&dateien),
            dateistand(&r.auswahl(&d).expect("auswahl").0)
        );
        for f in ["unit/hilfe.c", "src/a.c", "unit/test_c.c"] {
            assert!(r.auswahl_fuer(&d, Some(f)).is_err(), "{f}");
        }
        assert!(beispiel_v4().rezepte[0]
            .auswahl_fuer(&d, Some("unit/test_b.c"))
            .is_err());
        // Gleiche Namen in zwei Ordnern: nur der ganze Pfad ist eindeutig
        let mut p = beispiel_v5();
        let r = &mut p.rezepte[0];
        r.dateien.push(s("mehr/*.c"));
        let t = r.testprogramme.as_mut().expect("t");
        t.muster.push(s("mehr/*.c"));
        p.pruefen(JETZT).expect("gueltig");
        let mut d = d;
        d.push((s("mehr/test_b.c"), b"x".to_vec()));
        let r = &p.rezepte[0];
        assert_eq!(
            r.testprogramm_finden(&d, "test_b"),
            Err(vec![
                s("mehr/test_b.c"),
                s("test_a"),
                s("libs/core/tests/unit/test_b.c")
            ])
        );
        assert_eq!(
            r.testprogramm_finden(&d, "mehr/test_b.c").as_deref(),
            Ok("mehr/test_b.c")
        );
    }

    /// Der Kern erkennt am Auftrag, ob es der ganze Lauf oder der eines Testprogramms ist, und lehnt
    /// jede Abweichung ab.
    #[test]
    fn v5_nur_genau_diese_auftraege() {
        let p = beispiel_v5();
        let r = &p.rezepte[0];
        let frist = Duration::from_secs(60);
        let d = projekt_v5();
        let ganz = r.auftrag(&d, frist, None).expect("auftrag");
        assert_eq!(r.lauf_zu(&ganz).as_deref(), Some("core"));
        let einzeln = r
            .auftrag_einzeln(&d, Some("unit/test_b.c"), frist, None)
            .expect("auftrag");
        assert_eq!(r.lauf_zu(&einzeln).as_deref(), Some("core:unit/test_b.c"));
        crate::gcc::auftrag_pruefen(
            &ganz,
            &["gcc", "cc1", "as", "ld"].map(|p| Programmname::neu(p).expect("name")),
        )
        .expect("zulaessig");

        let setzen = |a: &GccAuftrag, name: &str, text: &str| {
            let mut a = a.clone();
            let (_, b) = a.dateien.iter_mut().find(|(n, _)| n == name).expect(name);
            *b = text.as_bytes().to_vec();
            a
        };
        for a in [
            // Liste oder Quelle des Kerns geändert, auch zu etwas, das es für ein anderes Programm gibt
            setzen(
                &ganz,
                TESTPROGRAMM_LISTE,
                "/* test programs of this run */\n",
            ),
            setzen(&ganz, "prog_1.c", "int main(void) { return 0; }\n"),
            setzen(&einzeln, "prog_1.c", &inhalt(&ganz.dateien, "prog_1.c")),
            setzen(
                &einzeln,
                TESTPROGRAMM_LISTE,
                &inhalt(&ganz.dateien, TESTPROGRAMM_LISTE),
            ),
        ] {
            assert_eq!(r.lauf_zu(&a), None);
        }
        let mut ohne = ganz.clone();
        ohne.quellen.retain(|q| q != "prog_2.c");
        assert_eq!(r.lauf_zu(&ohne), None, "Testprogramm nicht uebersetzt");
        ohne.dateien.retain(|(n, _)| n != "prog_2.c");
        assert_eq!(r.lauf_zu(&ohne), None, "Testprogramm fehlt");
        let mut mehr = einzeln.clone();
        mehr.quellen.push(s("alle.c"));
        assert_eq!(r.lauf_zu(&mehr), None, "Quelle ausserhalb von einzeln");
    }

    /// MA-03: „gelesen“ ist nicht „übersetzt“.
    #[test]
    fn abdeckung_unterscheidet_gelesen_und_uebersetzt() {
        let p = beispiel_v5();
        let r = &p.rezepte[0];
        for (pfad, soll) in [
            ("libs/core/src/a.c", Abdeckung::Uebersetzt),
            ("libs/core/tests/unit/test_neu.c", Abdeckung::Uebersetzt),
            ("libs/core/include/clib/core/a.h", Abdeckung::Uebersetzt),
            ("libs/core/library.json", Abdeckung::Uebersetzt),
            ("libs/core/tests/unit/hilfe.c", Abdeckung::NurGelesen),
            ("libs/core/README.md", Abdeckung::Nicht),
            ("unit/test_neu.c", Abdeckung::Nicht),
            ("alle.c", Abdeckung::Nicht),
        ] {
            assert_eq!(r.abdeckung(pfad, false), soll, "{pfad}");
        }
        assert_eq!(
            r.abdeckung("Libs/Core/tests/unit/HILFE.c", true),
            Abdeckung::NurGelesen
        );
        // Ein älterer Plan: übersetzt ist, was eine Beigabe einbindet, eine neue Testdatei nicht
        let p = beispiel_v4();
        let r = &p.rezepte[0];
        assert_eq!(
            r.abdeckung("libs/core/tests/unit/test_a.c", false),
            Abdeckung::Uebersetzt
        );
        assert_eq!(
            r.abdeckung("libs/core/tests/unit/test_neu.c", false),
            Abdeckung::NurGelesen
        );
        assert!(Abdeckung::Nicht < Abdeckung::NurGelesen);
        assert!(Abdeckung::NurGelesen < Abdeckung::Uebersetzt);
    }

    /// Erzeugte Dateien heißen für das Modell wie Beigaben, Testdateien wie im Arbeitsordner.
    #[test]
    fn v5_echte_pfade_kennzeichnen_erzeugte_dateien() {
        let p = beispiel_v5();
        let r = &p.rezepte[0];
        let (d, _) = r.auswahl(&projekt_v5()).expect("auswahl");
        assert_eq!(
            r.echte_pfade(
                "In file included from huelle.h:1,\n from prog_1.c:3:\nunit/test_a.c:9:6: error: x\n\
                 FAILED: unit/test_b.c",
                &d
            ),
            "In file included from huelle.h (check plan file):1,\n from prog_1.c (check plan \
             file):3:\nlibs/core/tests/unit/test_a.c:9:6: error: x\n\
             FAILED: libs/core/tests/unit/test_b.c"
        );
    }

    // -----------------------------------------------------------------------------------------
    // Version 6 (T-1b, ADR-047)

    fn beispiel_v6_json() -> String {
        format!(
            r#"{{
  "version": 6,
  "projekt": "proxy",
  "arbeitsordner": "E:\\work\\proxy",
  "rezepte": [
    {{
      "name": "rust",
      "sprache": {{ "rust": {{ "pakete": ["crates/*"], "rust_paket": "{KONFIG}" }} }},
      "dateien": [],
      "quellen": [],
      "optionen": ["-Dunsafe_code"],
      "link_optionen": [],
      "ziel": {{ "objekte": true }}
    }}
  ],
  "max_laeufe": 8,
  "gueltig_bis_ms": {},
  "broker": {{ "version": "0.6.0", "konfig_sha256": "{KONFIG}" }},
  "tabelle_version": 1
}}"#,
            JETZT + STANDARD_GUELTIGKEIT_MS
        )
    }

    fn beispiel_v6() -> Pruefplan {
        Pruefplan::aus_json(&beispiel_v6_json()).expect("Beispiel lesbar")
    }

    fn rust_teil(p: &mut Pruefplan) -> &mut RustRezept {
        match &mut p.rezepte[0].sprache {
            PlanSprache::Rust(r) => r,
            _ => panic!("Rezept fuer Rust erwartet"),
        }
    }

    /// Der Hash ist unabhängig vom Code berechnet (`python3`, `json.dumps(sort_keys=True,
    /// separators=(",", ":"))`).
    #[test]
    fn v6_beispiel_ist_gueltig_und_hat_einen_festen_hash() {
        let p = beispiel_v6();
        p.pruefen(JETZT).expect("gueltig");
        assert_eq!(
            p.sha256().as_str(),
            "a3fe958fb53d4603706f51b7b31dd4f0c162de102e85b549ba6b566c38f2e2ee"
        );
        let wieder = Pruefplan::aus_json(&serde_json::to_string(&p).expect("json"));
        assert_eq!(wieder, Ok(p.clone()));
        let t = p.zusammenfassung();
        for teil in [
            "crates/*",
            "Tests und Clippy laufen nicht",
            KONFIG,
            "-Dunsafe_code",
        ] {
            assert!(t.contains(teil), "{teil} fehlt in {t}");
        }
        assert!(p.programme_pruefen(&programme(&["cc1", "rustc"])).is_ok());
        assert!(p.programme_pruefen(&programme(&["cc1"])).is_err());
        let mut alt = p.clone();
        alt.broker.version = s("0.5.0");
        assert!(alt.programme_pruefen(&programme(&["rustc"])).is_err());
    }

    #[test]
    fn v6_genau_dann_mit_einem_rezept_fuer_rust() {
        for v in PLAN_VERSION..=PLAN_VERSION_TESTPROGRAMME {
            let mut p = beispiel_v6();
            p.version = v;
            let g = p.pruefen(JETZT).expect_err("alte Version");
            assert!(g.contains("erst ab Planversion 6"), "{g}");
        }
        for mut p in [
            beispiel(),
            beispiel_v2(),
            beispiel_v3(),
            beispiel_v4(),
            beispiel_v5(),
        ] {
            p.version = PLAN_VERSION_RUST;
            assert!(p.pruefen(JETZT).is_err());
        }
        let mut p = beispiel_v6();
        p.version = PLAN_VERSION_KOMMANDO + 1;
        let g = p.pruefen(JETZT).expect_err("unbekannt");
        assert!(g.contains("unbekannt"), "{g}");
        // Ein Rezept für C mit allem aus Version 5 darf daneben stehen
        let mut p = beispiel_v6();
        p.rezepte.push(beispiel_v5().rezepte.remove(0));
        p.pruefen(JETZT).expect("C neben Rust");
    }

    /// Ein Mensch gibt einen Hash frei; jede Änderung daran ist ein anderer Plan.
    #[test]
    fn v6_jede_aenderung_aendert_den_hash() {
        let alt = beispiel_v6().sha256();
        let aenderungen: [fn(&mut Pruefplan); 5] = [
            |p| rust_teil(p).rust_paket = None,
            |p| rust_teil(p).rust_paket = Some("a".repeat(64)),
            |p| rust_teil(p).pakete.push(s("mehr/*")),
            |p| rust_teil(p).pakete[0] = s("crates/a*"),
            |p| p.rezepte[0].optionen.clear(),
        ];
        for (i, f) in aenderungen.into_iter().enumerate() {
            let mut p = beispiel_v6();
            f(&mut p);
            p.pruefen(JETZT).expect("gueltig");
            assert_ne!(p.sha256(), alt, "{i}");
        }
    }

    /// Ein Rezept für Rust kann nichts ausführen und keine Schalter nennen, die etwas laden.
    #[test]
    fn angriff_v6_verbotene_felder() {
        type Aenderung = fn(&mut Pruefplan);
        let aenderungen: [(&str, Aenderung); 9] = [
            ("dateien und quellen", |p| {
                p.rezepte[0].dateien = vec![s("src/*.rs")]
            }),
            ("dateien und quellen", |p| {
                p.rezepte[0].quellen = vec![s("src/*.rs")]
            }),
            ("nur Ziel", |p| {
                p.rezepte[0].ziel = PlanZiel::Programm(s("x.exe"))
            }),
            ("nur Ziel", |p| {
                p.rezepte[0].test = Some(Testschritt {
                    argumente: Vec::new(),
                    wandzeit_s: 1,
                })
            }),
            ("nur Ziel", |p| p.rezepte[0].link_optionen = vec![s("-s")]),
            ("nur Ziel", |p| {
                p.rezepte[0].beigaben = vec![Beigabe {
                    name: s("a.rs"),
                    inhalt: s("x"),
                }]
            }),
            ("nicht erlaubt", |p| {
                p.rezepte[0].optionen = vec![s("-Clinker=x")]
            }),
            ("rust.pakete", |p| rust_teil(p).pakete = vec![s("../x")]),
            ("rust.rust_paket", |p| {
                rust_teil(p).rust_paket = Some(s("x"))
            }),
        ];
        for (teil, f) in aenderungen {
            let mut p = beispiel_v6();
            f(&mut p);
            let g = p.pruefen(JETZT).expect_err(teil);
            assert!(g.contains(teil), "{teil:?} fehlt in {g:?}");
        }
        for (alt, neu) in [
            ("\"pakete\"", "\"programm\": \"cargo\", \"pakete\""),
            ("{ \"rust\": ", "{ \"python\": "),
        ] {
            let j = beispiel_v6_json().replace(alt, neu);
            assert_ne!(j, beispiel_v6_json());
            assert!(Pruefplan::aus_json(&j).is_err(), "{neu}");
        }
    }

    #[test]
    fn v6_auswahl_folgt_den_ordnern() {
        let p = beispiel_v6();
        let r = &p.rezepte[0];
        let d = |n: &str| (s(n), n.as_bytes().to_vec());
        let vorhanden = [
            d("crates/b/src/lib.rs"),
            d("crates/a/Cargo.toml"),
            d("Cargo.toml"),
            d("Cargo.lock"),
            d("crates/a/src/daten.json"),
        ];
        let (dateien, quellen) = r.auswahl(&vorhanden).expect("auswahl");
        let namen: Vec<&str> = dateien.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            namen,
            [
                "Cargo.lock",
                "Cargo.toml",
                "crates/a/Cargo.toml",
                "crates/b/src/lib.rs"
            ]
        );
        assert_eq!(quellen, ["crates/b/src/lib.rs"]);
        assert!(r.auswahl(&vorhanden[1..]).is_err(), "ohne Quelle");
        assert!(r
            .auswahl(&[vorhanden[0].clone(), vorhanden[0].clone()])
            .is_err());
        assert!(r.auswahl_fuer(&vorhanden, Some("test_a")).is_err());
        // Der Weg für GCC nimmt es nicht an, und umgekehrt
        assert!(r.auftrag(&vorhanden, Duration::ZERO, None).is_err());
        let ort = RustOrt::aus_rustc("/r/bin/rustc").expect("ort");
        assert!(beispiel().rezepte[0]
            .rust_auftrag(&vorhanden, &ort, Duration::ZERO, None)
            .is_err());
        let mut a = r
            .rust_auftrag(&vorhanden, &ort, Duration::ZERO, None)
            .expect("auftrag");
        assert!(r.deckt_rust(&a));
        a.optionen.clear();
        assert!(!r.deckt_rust(&a));
        assert_eq!(
            r.abdeckung("crates/a/src/x.rs", false),
            Abdeckung::Uebersetzt
        );
        assert_eq!(r.abdeckung("crates/a/src/x.json", false), Abdeckung::Nicht);
    }

    /// ADR-049: Pruefkommandos nur in Version 7, eine Zeile, ohne Felder einer Kette.
    #[test]
    fn pruefkommando_nur_in_version_7() {
        let gut: Rezept = serde_json::from_value(serde_json::json!({
            "name": "tests",
            "sprache": { "kommando": { "text": "cargo test --offline", "wandzeit_s": 600 } },
            "dateien": [], "quellen": [], "optionen": [],
            "ziel": { "objekte": true },
        }))
        .expect("Rezept");
        let r = |v, r: &Rezept| {
            kopf_pruefen(v, "p", "/w", std::slice::from_ref(r)).and_then(|()| r.pruefen())
        };
        r(PLAN_VERSION_KOMMANDO, &gut).expect("gueltig");
        r(PLAN_VERSION_RUST, &gut).expect_err("Version 6");
        assert_eq!(gut.sprache.rust(), None);
        let (dateien, quellen) = gut
            .auswahl_fuer(&[("b".into(), vec![1]), ("a.txt".into(), vec![2])], None)
            .expect("auswahl");
        assert_eq!((dateien[0].0.as_str(), quellen.len()), ("a.txt", 0));
        let anders = |f: &dyn Fn(&mut Rezept)| {
            let mut x = gut.clone();
            f(&mut x);
            r(PLAN_VERSION_KOMMANDO, &x).expect_err("ungueltig")
        };
        for text in ["", " a", "a\nb", "a\0"] {
            anders(&|x| {
                x.sprache = PlanSprache::Kommando(Kommandorezept {
                    text: text.into(),
                    wandzeit_s: 1,
                })
            });
        }
        anders(&|x| {
            x.sprache = PlanSprache::Kommando(Kommandorezept {
                text: "a".into(),
                wandzeit_s: 0,
            })
        });
        anders(&|x| x.dateien = vec!["*.c".into()]);
        anders(&|x| x.optionen = vec!["-Wall".into()]);
    }
}
