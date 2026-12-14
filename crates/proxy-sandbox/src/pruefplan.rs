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
//! Das Einlesen der Dateien aus dem Arbeitsordner (Links, Grenzen beim Lesen) gehört nicht hierher:
//! der Aufrufer übergibt die gefundenen Dateien, [`Rezept::auftrag`] wählt nach den Mustern aus, und
//! [`crate::gcc::auftrag_pruefen`] prüft den Auftrag vor jeder Kette wie bisher.

use std::collections::BTreeSet;
use std::time::Duration;

use proxy_tasks::{CheckDraw, TaskManager};
use serde::{Deserialize, Serialize};

use crate::gcc::{link_optionen_pruefen, optionen_pruefen, GccAuftrag, Sprache, Ziel};
use crate::harness::BrokerInfo;
use crate::protokoll::{dateiname_gueltig, eingabename_gueltig, Programmname, Sha256Hex};

pub use proxy_tasks::{
    CHECK_PLAN_SUBJECT_PREFIX as GEGENSTAND_PRAEFIX,
    MAX_CHECK_PLAN_VALIDITY_MS as MAX_GUELTIGKEIT_MS, MAX_CHECK_RUNS as MAX_LAEUFE,
};

/// Version des Planformats ohne Testschritt (nur Bauen).
pub const PLAN_VERSION: u32 = 1;
/// Version des Planformats mit Testschritt (AP 4.E-b).
pub const PLAN_VERSION_TEST: u32 = 2;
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

/// Sprache eines Rezepts (`"c"` oder `"c++"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanSprache {
    #[serde(rename = "c")]
    C,
    #[serde(rename = "c++")]
    Cxx,
}

impl PlanSprache {
    pub fn sprache(self) -> Sprache {
        match self {
            PlanSprache::C => Sprache::C,
            PlanSprache::Cxx => Sprache::Cxx,
        }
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
    /// Testschritt (nur Version 2, nur mit Ziel `programm`). Fehlt er, bleibt die kanonische Form
    /// wie in Version 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<Testschritt>,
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

impl Rezept {
    /// Prüft das Rezept ohne Dateisystem.
    pub fn pruefen(&self) -> Result<(), String> {
        let n = &self.name;
        if !rezeptname_gueltig(n) {
            return Err(format!("Rezeptname {n:?} ungueltig ([a-z0-9_-], 1..32)"));
        }
        liste_pruefen("dateien", n, &self.dateien)?;
        liste_pruefen("quellen", n, &self.quellen)?;
        let endungen = self.sprache.sprache().endungen();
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

    /// Wählt aus den gefundenen Dateien (Name relativ zum Arbeitsordner mit `/`, Inhalt) die Dateien
    /// und Quellen des Rezepts aus, beide nach Namen sortiert. Mindestens eine Quelle ist nötig.
    #[allow(clippy::type_complexity)]
    pub fn auswahl(
        &self,
        vorhanden: &[(String, Vec<u8>)],
    ) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
        let mut namen = BTreeSet::new();
        let mut dateien: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, inhalt) in vorhanden {
            if !namen.insert(name.as_str()) {
                return Err(format!("Datei {name} doppelt"));
            }
            if self.dateien.iter().any(|m| muster_passt(m, name)) {
                dateien.push((name.clone(), inhalt.clone()));
            }
        }
        dateien.sort_by(|a, b| a.0.cmp(&b.0));
        let quellen: Vec<String> = dateien
            .iter()
            .filter(|(name, _)| self.quellen.iter().any(|m| muster_passt(m, name)))
            .map(|(name, _)| name.clone())
            .collect();
        if quellen.is_empty() {
            return Err(format!(
                "Rezept {}: keine Quelle gefunden ({})",
                self.name,
                self.quellen.join(" ")
            ));
        }
        Ok((dateien, quellen))
    }

    /// Der Auftrag ist ein Lauf dieses Rezepts: gleiche Sprache, Optionen und Ziel, jede Datei
    /// passt auf ein Muster in `dateien`, die Quellen sind genau die Dateien, die auf ein Muster in
    /// `quellen` passen.
    pub fn deckt(&self, a: &GccAuftrag) -> bool {
        let ziel = match (&self.ziel, &a.ziel) {
            (PlanZiel::Objekte(true), Ziel::Objekte) => true,
            (PlanZiel::Programm(p), Ziel::Programm(q)) => p == q,
            _ => false,
        };
        let mut erwartet: Vec<&str> = a
            .dateien
            .iter()
            .map(|(n, _)| n.as_str())
            .filter(|n| self.quellen.iter().any(|m| muster_passt(m, n)))
            .collect();
        erwartet.sort_unstable();
        let mut quellen: Vec<&str> = a.quellen.iter().map(String::as_str).collect();
        quellen.sort_unstable();
        ziel && self.sprache.sprache() == a.sprache
            && self.optionen == a.optionen
            && self.link_optionen == a.link_optionen
            && !a.dateien.is_empty()
            && a.dateien
                .iter()
                .all(|(n, _)| self.dateien.iter().any(|m| muster_passt(m, n)))
            && !quellen.is_empty()
            && erwartet == quellen
    }

    /// Bauauftrag für eine Kette aus den gefundenen Dateien ([`Rezept::auswahl`]). Grenzen je
    /// Schritt: Obergrenzen des Brokers; GCC-Version wird nur festgehalten.
    pub fn auftrag(
        &self,
        vorhanden: &[(String, Vec<u8>)],
        max_dauer_schritt: Duration,
        max_dauer_kette: Option<Duration>,
    ) -> Result<GccAuftrag, String> {
        self.pruefen()?;
        let (dateien, quellen) = self.auswahl(vorhanden)?;
        Ok(GccAuftrag {
            sprache: self.sprache.sprache(),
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
}

fn kopf_pruefen(
    version: u32,
    projekt: &str,
    ordner: &str,
    rezepte: &[Rezept],
) -> Result<(), String> {
    let tests = rezepte.iter().filter(|r| r.test.is_some()).count();
    match version {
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
        PLAN_VERSION | PLAN_VERSION_TEST => {}
        _ => {
            return Err(format!(
                "Planversion {version} unbekannt (erwartet {PLAN_VERSION} oder \
                 {PLAN_VERSION_TEST})"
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

    /// Der Plan führt gebaute Programme im Container aus (Version 2, mindestens ein Testschritt).
    pub fn fuehrt_programme_aus(&self) -> bool {
        self.rezepte.iter().any(|r| r.test.is_some())
    }

    /// B-12: Ein Plan mit Testschritt braucht [`PRUEFLING`] in der Allowlist des Brokers (Liste
    /// aus dem `hello`). Pläne ohne Testschritt brauchen nichts.
    pub fn programme_pruefen(&self, programme: &[Programmname]) -> Result<(), String> {
        if self.fuehrt_programme_aus() && !programme.iter().any(|p| p.as_str() == PRUEFLING) {
            return Err(format!(
                "der Broker hat kein Programm {PRUEFLING} in der Allowlist; ein Pruefplan mit \
                 Testschritt ist so nicht ausfuehrbar"
            ));
        }
        Ok(())
    }

    /// Zusammenfassung für den Menschen, der den Plan freigibt. Bei Version 2 steht ausdrücklich
    /// darin, dass gebaute Programme im Container laufen.
    pub fn zusammenfassung(&self) -> String {
        let mut t = format!(
            "Pruefplan {} fuer {} ({}): hoechstens {} Laeufe, Broker {}",
            self.sha256().as_str(),
            self.projekt,
            self.arbeitsordner,
            self.max_laeufe,
            self.broker.version
        );
        for r in &self.rezepte {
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

    /// Plan zur Vorlage beim Anfordern der Freigabe (`jetzt_ms`): Standard 8 Läufe und 4 Stunden,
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
/// Auftrag ist ein Lauf eines Rezepts. Ergebnis: Rezeptname und Dateistand des Auftrags.
pub fn ziehung_pruefen(
    tm: &TaskManager,
    z: &CheckDraw,
    a: &GccAuftrag,
    broker: &BrokerInfo,
    tabelle_version: u32,
) -> Result<(String, Sha256Hex), String> {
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
    let rezept = plan
        .rezepte
        .iter()
        .find(|r| r.deckt(a))
        .ok_or("Auftrag ist kein Lauf eines Rezepts des Pruefplans")?;
    Ok((rezept.name.clone(), dateistand(&a.dateien)))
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
        for (n, ok) in [(0, false), (1, true), (8, true), (9, false)] {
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
        v3.max_laeufe = Some(9);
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
        p.version = 3;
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
}
