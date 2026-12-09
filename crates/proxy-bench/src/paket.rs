//! Aufgabenpaket: Format, Laden und Prüfen.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::{self, ManifestStand};
use crate::Fehler;

/// Aufgabengruppen und ihre Sollzahl nach dem freigegebenen Gruppenplan (4.B, E-B3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Gruppe {
    A,
    B,
    C,
    D,
    E,
    F,
}

impl Gruppe {
    pub const ALLE: [Gruppe; 6] = [
        Gruppe::A,
        Gruppe::B,
        Gruppe::C,
        Gruppe::D,
        Gruppe::E,
        Gruppe::F,
    ];

    /// Anzahl der Aufgaben laut Gruppenplan (zusammen 30).
    pub fn soll(self) -> usize {
        match self {
            Gruppe::A => 8,
            Gruppe::B => 6,
            Gruppe::C => 6,
            Gruppe::D => 5,
            Gruppe::E => 3,
            Gruppe::F => 2,
        }
    }

    pub fn buchstabe(self) -> char {
        match self {
            Gruppe::A => 'A',
            Gruppe::B => 'B',
            Gruppe::C => 'C',
            Gruppe::D => 'D',
            Gruppe::E => 'E',
            Gruppe::F => 'F',
        }
    }

    /// Gruppe D prüft Antworten, alle anderen Gruppen prüfen mit Befehlen.
    pub fn pruefart(self) -> PruefArt {
        if self == Gruppe::D {
            PruefArt::Antwortschluessel
        } else {
            PruefArt::Befehle
        }
    }
}

/// Grenzen einer Aufgabe; gelten für alle Konfigurationen gleich.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grenzen {
    pub wanduhr_s: u64,
    pub max_turns: u32,
    pub max_tokens: u64,
}

/// Abweichende Grenzen einer einzelnen Aufgabe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrenzenTeil {
    pub wanduhr_s: Option<u64>,
    pub max_turns: Option<u32>,
    pub max_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kopf {
    pub name: String,
    pub version: u32,
    pub wiederholungen: u32,
}

/// Repository mit festem Commit (40 Hexzeichen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    pub id: String,
    pub url: String,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaketDatei {
    pub paket: Kopf,
    pub grenzen: Grenzen,
    #[serde(rename = "repo")]
    pub repos: Vec<Repo>,
}

/// Sichtbarer Teil einer Aufgabe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aufgabe {
    pub id: String,
    pub gruppe: Gruppe,
    pub titel: String,
    pub repo: String,
    pub auftrag: String,
    #[serde(default)]
    pub grenzen: GrenzenTeil,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PruefArt {
    Befehle,
    Antwortschluessel,
}

/// Ein Prüfschritt: Befehl als Argumentliste, ausgeführt vom Ablauf, nicht von dieser Bibliothek.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schritt {
    pub name: String,
    pub befehl: Vec<String>,
    #[serde(default)]
    pub erwartet_exit: i32,
}

/// Antwortschlüssel: Die Antwort ist richtig, wenn sie alle Teile enthält.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Antwort {
    pub frage: String,
    pub muss_enthalten: Vec<String>,
}

/// Versteckter Prüfsatz einer Aufgabe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pruefung {
    pub id: String,
    pub art: PruefArt,
    #[serde(default, rename = "schritt")]
    pub schritte: Vec<Schritt>,
    #[serde(default, rename = "antwort")]
    pub antworten: Vec<Antwort>,
    /// Datei mit der Referenzlösung im Prüfordner (Pflicht außer für Gruppe D).
    pub referenz: Option<String>,
    /// Patch, den der Ablauf vor dem Lauf auf die Arbeitskopie anwendet (z. B. eingebauter
    /// Fehler in Gruppe B); die Arbeitskopie bekommt danach eine neue Git-Historie.
    pub vorbereitung: Option<String>,
    /// Patch, der auf die Lösung angewendet die Tests der Konfiguration rot machen muss.
    pub mutation: Option<String>,
    /// Gruppe E: Abbruch des Laufs nach diesem Schritt, danach Neustart.
    pub abbruch_nach_schritt: Option<u32>,
}

/// Geladenes Paket.
#[derive(Debug, Clone)]
pub struct Paket {
    pub wurzel: PathBuf,
    pub datei: PaketDatei,
    pub aufgaben: BTreeMap<String, Aufgabe>,
    pub pruefungen: BTreeMap<String, Pruefung>,
}

/// Ergebnis von [`pruefen`].
#[derive(Debug, Clone, Serialize)]
pub struct Pruefbericht {
    pub name: String,
    pub version: u32,
    pub aufgaben: usize,
    /// je Gruppe (ist, soll)
    pub gruppen: BTreeMap<Gruppe, (usize, usize)>,
    pub vollstaendig: bool,
    pub fehler: Vec<String>,
    pub manifest: ManifestStand,
}

impl Pruefbericht {
    pub fn gueltig(&self) -> bool {
        self.fehler.is_empty() && !matches!(self.manifest, ManifestStand::Abweichend { .. })
    }
}

impl Paket {
    /// Effektive Grenzen einer Aufgabe.
    pub fn grenzen(&self, a: &Aufgabe) -> Grenzen {
        let g = self.datei.grenzen;
        Grenzen {
            wanduhr_s: a.grenzen.wanduhr_s.unwrap_or(g.wanduhr_s),
            max_turns: a.grenzen.max_turns.unwrap_or(g.max_turns),
            max_tokens: a.grenzen.max_tokens.unwrap_or(g.max_tokens),
        }
    }
}

fn lesen(p: &Path) -> Result<String, Fehler> {
    fs::read_to_string(p).map_err(|e| Fehler::io(p, e))
}

/// Unterordner (sortiert); Dateien und Links an dieser Stelle sind Fehler.
fn unterordner(p: &Path, fehler: &mut Vec<String>) -> Result<Vec<String>, Fehler> {
    let mut v = Vec::new();
    if !p.exists() {
        return Ok(v);
    }
    for e in fs::read_dir(p).map_err(|e| Fehler::io(p, e))? {
        let e = e.map_err(|e| Fehler::io(p, e))?;
        let name = e.file_name().to_string_lossy().into_owned();
        let art = e.file_type().map_err(|x| Fehler::io(&e.path(), x))?;
        if art.is_dir() {
            v.push(name);
        } else {
            fehler.push(format!(
                "{}: nur Ordner erlaubt, gefunden {name:?}",
                p.display()
            ));
        }
    }
    v.sort();
    Ok(v)
}

fn id_gueltig(id: &str) -> Option<Gruppe> {
    let mut z = id.chars();
    let g = match z.next()? {
        'A' => Gruppe::A,
        'B' => Gruppe::B,
        'C' => Gruppe::C,
        'D' => Gruppe::D,
        'E' => Gruppe::E,
        'F' => Gruppe::F,
        _ => return None,
    };
    let rest: String = z.collect();
    (rest.len() == 2 && rest.chars().all(|c| c.is_ascii_digit()) && rest != "00").then_some(g)
}

fn commit_gueltig(c: &str) -> bool {
    c.len() == 40
        && c.chars()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
}

/// Lädt das Paket. Formfehler einzelner Aufgaben landen in `fehler`, damit ein Bericht über alle
/// Aufgaben entsteht; nur ein unlesbares `paket.toml` bricht ab.
pub fn laden(wurzel: &Path) -> Result<(Paket, Vec<String>), Fehler> {
    let mut fehler = Vec::new();
    let kopf_pfad = wurzel.join("paket.toml");
    let datei: PaketDatei = toml::from_str(&lesen(&kopf_pfad)?)
        .map_err(|e| Fehler::Ungueltig(format!("{}: {e}", kopf_pfad.display())))?;

    if datei.paket.name.trim().is_empty() {
        fehler.push("paket.toml: name ist leer".into());
    }
    if datei.paket.wiederholungen == 0 {
        fehler.push("paket.toml: wiederholungen muss mindestens 1 sein".into());
    }
    let g = datei.grenzen;
    if g.wanduhr_s == 0 || g.max_turns == 0 || g.max_tokens == 0 {
        fehler.push("paket.toml: Grenzen müssen größer als 0 sein".into());
    }
    let mut repo_ids = BTreeSet::new();
    for r in &datei.repos {
        if !repo_ids.insert(r.id.clone()) {
            fehler.push(format!("paket.toml: Repository {:?} doppelt", r.id));
        }
        if !commit_gueltig(&r.commit) {
            fehler.push(format!(
                "paket.toml: Repository {:?}: commit muss 40 Hexzeichen (klein) haben",
                r.id
            ));
        }
        if !r.url.starts_with("https://") {
            fehler.push(format!(
                "paket.toml: Repository {:?}: url muss mit https:// beginnen",
                r.id
            ));
        }
    }

    let mut aufgaben = BTreeMap::new();
    let a_ordner = wurzel.join("aufgaben");
    for id in unterordner(&a_ordner, &mut fehler)? {
        let p = a_ordner.join(&id).join("aufgabe.toml");
        let a: Aufgabe = match lesen(&p).and_then(|t| {
            toml::from_str(&t).map_err(|e| Fehler::Ungueltig(format!("{}: {e}", p.display())))
        }) {
            Ok(a) => a,
            Err(e) => {
                fehler.push(e.to_string());
                continue;
            }
        };
        match id_gueltig(&id) {
            None => fehler.push(format!("aufgaben/{id}: ungültige ID")),
            Some(g) if g != a.gruppe => {
                fehler.push(format!("aufgaben/{id}: gruppe passt nicht zur ID"))
            }
            Some(_) => {}
        }
        if a.id != id {
            fehler.push(format!(
                "aufgaben/{id}: id {:?} passt nicht zum Ordner",
                a.id
            ));
        }
        if a.titel.trim().is_empty() || a.auftrag.trim().is_empty() {
            fehler.push(format!(
                "aufgaben/{id}: titel und auftrag dürfen nicht leer sein"
            ));
        }
        if !repo_ids.contains(&a.repo) {
            fehler.push(format!(
                "aufgaben/{id}: unbekanntes Repository {:?}",
                a.repo
            ));
        }
        let t = a.grenzen;
        if t.wanduhr_s == Some(0) || t.max_turns == Some(0) || t.max_tokens == Some(0) {
            fehler.push(format!("aufgaben/{id}: Grenzen müssen größer als 0 sein"));
        }
        aufgaben.insert(id, a);
    }

    let mut pruefungen = BTreeMap::new();
    let p_ordner = wurzel.join("pruefung");
    for id in unterordner(&p_ordner, &mut fehler)? {
        let ordner = p_ordner.join(&id);
        let p = ordner.join("pruefung.toml");
        let pr: Pruefung = match lesen(&p).and_then(|t| {
            toml::from_str(&t).map_err(|e| Fehler::Ungueltig(format!("{}: {e}", p.display())))
        }) {
            Ok(x) => x,
            Err(e) => {
                fehler.push(e.to_string());
                continue;
            }
        };
        if pr.id != id {
            fehler.push(format!(
                "pruefung/{id}: id {:?} passt nicht zum Ordner",
                pr.id
            ));
        }
        pruefung_pruefen(&id, &pr, &ordner, aufgaben.get(&id), &mut fehler);
        pruefungen.insert(id, pr);
    }

    for id in aufgaben.keys() {
        if !pruefungen.contains_key(id) {
            fehler.push(format!("aufgaben/{id}: kein Prüfsatz in pruefung/{id}"));
        }
    }
    for id in pruefungen.keys() {
        if !aufgaben.contains_key(id) {
            fehler.push(format!("pruefung/{id}: keine Aufgabe dazu"));
        }
    }

    Ok((
        Paket {
            wurzel: wurzel.to_path_buf(),
            datei,
            aufgaben,
            pruefungen,
        },
        fehler,
    ))
}

/// Optionale Patch-Datei im Prüfordner: nur ein Dateiname, die Datei muss existieren.
fn datei_pruefen(id: &str, feld: &str, name: &str, ordner: &Path, fehler: &mut Vec<String>) {
    let ok = !name.is_empty()
        && !name.contains(['/', '\\'])
        && name != "pruefung.toml"
        && !name.starts_with('.');
    if !ok {
        fehler.push(format!(
            "pruefung/{id}: {feld} muss ein Dateiname im Prüfordner sein"
        ));
    } else if !ordner.join(name).is_file() {
        fehler.push(format!("pruefung/{id}: {feld}-Datei {name:?} fehlt"));
    }
}

fn pruefung_pruefen(
    id: &str,
    pr: &Pruefung,
    ordner: &Path,
    aufgabe: Option<&Aufgabe>,
    fehler: &mut Vec<String>,
) {
    if let Some(a) = aufgabe {
        if pr.art != a.gruppe.pruefart() {
            fehler.push(format!(
                "pruefung/{id}: Gruppe {} verlangt art {:?}",
                a.gruppe.buchstabe(),
                a.gruppe.pruefart()
            ));
        }
    }
    for (feld, wert) in [
        ("vorbereitung", &pr.vorbereitung),
        ("mutation", &pr.mutation),
    ] {
        if let Some(name) = wert {
            datei_pruefen(id, feld, name, ordner, fehler);
        }
    }
    let gruppe = aufgabe.map(|a| a.gruppe);
    if pr.abbruch_nach_schritt.is_some() && gruppe != Some(Gruppe::E) {
        fehler.push(format!(
            "pruefung/{id}: abbruch_nach_schritt nur in Gruppe E"
        ));
    }
    if pr.abbruch_nach_schritt == Some(0) {
        fehler.push(format!(
            "pruefung/{id}: abbruch_nach_schritt muss mindestens 1 sein"
        ));
    }
    if gruppe == Some(Gruppe::E) && pr.abbruch_nach_schritt.is_none() {
        fehler.push(format!(
            "pruefung/{id}: Gruppe E braucht abbruch_nach_schritt"
        ));
    }
    match pr.art {
        PruefArt::Befehle => {
            if pr.schritte.is_empty() {
                fehler.push(format!("pruefung/{id}: mindestens ein [[schritt]] nötig"));
            }
            if !pr.antworten.is_empty() {
                fehler.push(format!(
                    "pruefung/{id}: [[antwort]] nur bei art = antwortschluessel"
                ));
            }
            for s in &pr.schritte {
                if s.name.trim().is_empty() || s.befehl.is_empty() || s.befehl[0].trim().is_empty()
                {
                    fehler.push(format!("pruefung/{id}: Schritt ohne Name oder Befehl"));
                }
                let steuerzeichen = std::iter::once(&s.name)
                    .chain(s.befehl.iter())
                    .any(|t| t.contains(['\n', '\r', '\u{1f}']));
                if steuerzeichen {
                    fehler.push(format!(
                        "pruefung/{id}: Schritt {:?}: Zeilenumbruch oder Trennzeichen U+001F",
                        s.name
                    ));
                }
            }
            match &pr.referenz {
                None => fehler.push(format!("pruefung/{id}: referenz fehlt")),
                Some(r) => datei_pruefen(id, "referenz", r, ordner, fehler),
            }
        }
        PruefArt::Antwortschluessel => {
            if pr.antworten.is_empty() {
                fehler.push(format!("pruefung/{id}: mindestens eine [[antwort]] nötig"));
            }
            if !pr.schritte.is_empty() {
                fehler.push(format!("pruefung/{id}: [[schritt]] nur bei art = befehle"));
            }
            for a in &pr.antworten {
                if a.frage.trim().is_empty()
                    || a.muss_enthalten.is_empty()
                    || a.muss_enthalten.iter().any(|t| t.trim().is_empty())
                {
                    fehler.push(format!(
                        "pruefung/{id}: Antwort ohne Frage oder mit leerem Teil"
                    ));
                }
                let steuerzeichen = std::iter::once(&a.frage)
                    .chain(a.muss_enthalten.iter())
                    .any(|t| t.contains(['\n', '\r', '\u{1f}']));
                if steuerzeichen {
                    fehler.push(format!(
                        "pruefung/{id}: Antwort {:?}: Zeilenumbruch oder Trennzeichen U+001F",
                        a.frage
                    ));
                }
            }
        }
    }
}

/// Prüft das Paket vollständig, einschließlich Manifest, falls vorhanden.
pub fn pruefen(wurzel: &Path) -> Result<(Paket, Pruefbericht), Fehler> {
    let (paket, fehler) = laden(wurzel)?;
    let mut gruppen = BTreeMap::new();
    for g in Gruppe::ALLE {
        let ist = paket.aufgaben.values().filter(|a| a.gruppe == g).count();
        gruppen.insert(g, (ist, g.soll()));
    }
    let vollstaendig = gruppen.values().all(|(i, s)| i == s);
    let manifest = manifest::stand(wurzel)?;
    let bericht = Pruefbericht {
        name: paket.datei.paket.name.clone(),
        version: paket.datei.paket.version,
        aufgaben: paket.aufgaben.len(),
        gruppen,
        vollstaendig,
        fehler,
        manifest,
    };
    Ok((paket, bericht))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_und_commits() {
        assert_eq!(id_gueltig("A01"), Some(Gruppe::A));
        assert_eq!(id_gueltig("F02"), Some(Gruppe::F));
        assert_eq!(id_gueltig("A00"), None);
        assert_eq!(id_gueltig("G01"), None);
        assert_eq!(id_gueltig("A1"), None);
        assert_eq!(id_gueltig("A001"), None);
        assert!(commit_gueltig(&"a".repeat(40)));
        assert!(!commit_gueltig(&"A".repeat(40)));
        assert!(!commit_gueltig("db1a0e0"));
    }

    #[test]
    fn gruppenplan_hat_30_aufgaben() {
        assert_eq!(Gruppe::ALLE.iter().map(|g| g.soll()).sum::<usize>(), 30);
        assert_eq!(Gruppe::D.pruefart(), PruefArt::Antwortschluessel);
        assert_eq!(Gruppe::C.pruefart(), PruefArt::Befehle);
    }
}
