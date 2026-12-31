//! AP 4.I-b, I-V11 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, Abschnitt 4; ADR-025):
//! Workspace Manager. Ein **Strang** ist ein Schritt-Task mit eigener Goose-Sitzung und eigener
//! Arbeitskopie im Ordner des Event Store (`straenge/<schritt-task>/`, F-P2), nicht im
//! Hauptordner: Prüfläufe, Index und Werkzeuge anderer Stränge sehen die Kopie nicht.
//!
//! - **Anlegen** ([`anlegen`], Wächter SW-1 bis SW-8): nur das System, nur für einen gezogenen
//!   Schritt-Task in `RUNNING`; jede Quelle eine reguläre Datei ohne Link, Abzweigung, zweiten
//!   harten Verweis, `:`-Datenstrom oder reservierten Namen (Namen nach den Windows-Regeln von
//!   ADR-005 auf allen Plattformen), unter Windows und macOS keine zwei Namen, die sich nur in der
//!   Groß-/Kleinschreibung unterscheiden; Leseentscheidung der Richtlinie je Datei (festgehalten,
//!   Werkzeug [`WERKZEUG`]); Dateien ohne Leseerlaubnis und Ordner der Versionsverwaltung werden
//!   nicht kopiert; SHA-256 jeder Kopie gleich dem der Quelle; Grenzen [`MAX_DATEIEN`],
//!   [`MAX_BYTES`], [`MAX_KOPIEN`]. Die Basis (Name und SHA-256 je Datei) liegt als Artefakt im
//!   Ordner des Event Store; das Ereignis [`EREIGNIS_STRANG`] steht in derselben Transaktion wie
//!   die Verknüpfung der Sitzung ([`crate::Bridge::strang_anmelden`]).
//! - **Abbildung** ([`Strangpfade`], S-A, F-P3): Die Goose-Sitzung eines Strangs arbeitet in der
//!   Kopie (physisch); die Richtlinie entscheidet über den abgebildeten Pfad im Hauptordner
//!   (logisch). Ein Pfad außerhalb der eigenen Kopie wird ohne Regelprüfung abgelehnt
//!   ([`AUSSERHALB`]); der physische Pfad wird zusätzlich geprüft (kein Link, keine Abzweigung,
//!   Schreibweise wie auf der Platte, kein zweiter harter Verweis).
//! - **Übernahme** ([`uebernehmen`], UW-1 bis UW-9, S-B, F-P4): nach dem bestandenen Stop-Gate des
//!   Strangs, unter der Sperre des Event Store. Nur als schneller Vorlauf (der Hauptordner hat noch
//!   den Stand der Basis); sonst Auffrischen der Kopie (höchstens [`MAX_AUFFRISCHUNGEN`]) und ein
//!   neuer Prüflauf; überschneiden sich Änderungen, ist das ein Konflikt: nichts wird geschrieben,
//!   Schritt und Workflow gehen nach `BLOCKED`, die Kopie bleibt zur Ansicht. Geschrieben wird je
//!   Datei nach einer Schreibentscheidung der Richtlinie (Werkzeug [`WERKZEUG_UEBERNAHME`]) über
//!   eine Hilfsdatei und Umbenennen; Ereignisse [`EREIGNIS_UEBERNAHME`] `beginn` und `ende`. Nach
//!   einem Abbruch dazwischen setzt der nächste Aufruf fort oder meldet einen Konflikt (UW-8).
//! - **Entfernen** ([`entfernen`]): nach dem Abschluss des Schritts, nur innerhalb
//!   `straenge/<schritt-task>`, ohne Links zu folgen.
//!
//! Der Workspace Manager führt nichts aus, startet keine Prozesse, ändert keine Richtlinie, legt
//! keine Links an, löscht nichts im Hauptordner und übernimmt nie ohne bestandenen Prüflauf
//! (Abschnitt 4.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use proxy_policy::fs::{is_link, open_regular_file, FsCheck, RealFs};
use proxy_policy::path::{canonicalize, PathFlavor};
use proxy_policy::{Action, Category, Decision, Effect};
use proxy_sandbox::ablage::Ablage;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::Bridge;

/// Ordner der Arbeitskopien im Ordner des Event Store.
pub const ORDNER: &str = "straenge";
/// Ereignis am Schritt-Task: Strang angelegt, aufgefrischt oder entfernt (`art`).
pub const EREIGNIS_STRANG: &str = "goose.strang";
/// Ereignis am Schritt-Task: Übernahme `beginn`, `ende` oder `konflikt` (`art`).
pub const EREIGNIS_UEBERNAHME: &str = "goose.uebernahme";
/// Werkzeug der Leseentscheidungen beim Kopieren und Auffrischen.
pub const WERKZEUG: &str = "proxy_strang";
/// Werkzeug der Schreibentscheidungen der Übernahme.
pub const WERKZEUG_UEBERNAHME: &str = "proxy_uebernahme";
/// Höchstens so viele Dateien je Kopie (SW-8, F-P8, Annahme der Spezifikation).
pub const MAX_DATEIEN: usize = 20_000;
/// Höchstens so viele Bytes je Kopie (SW-8).
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Höchstens so viele Kopien gleichzeitig im Ordner [`ORDNER`] (SW-8).
pub const MAX_KOPIEN: usize = 4;
/// Höchstens so viele Auffrischungen je Strang, dann Konflikt (UW-5, Annahme der Spezifikation).
pub const MAX_AUFFRISCHUNGEN: u32 = 3;
/// Ablehnung eines Pfades außerhalb der eigenen Kopie (ohne Regelprüfung).
pub const AUSSERHALB: &str = "invariant: a strand works only inside its own working copy";
/// Anfang der Begründung, mit der die Richtlinie eine Invariante (nicht eine Regel) durchsetzt.
const INVARIANTE: &str = "invariant:";

/// Ordner der Versionsverwaltung: werden nicht kopiert (Abschnitt 4.1).
pub(crate) const VERSIONSVERWALTUNG: [&str; 3] = [".git", ".svn", ".hg"];
/// Groß-/Kleinschreibung zählt nicht (SW-4): Windows und macOS.
pub(crate) const FALTUNG: bool = cfg!(any(windows, target_os = "macos"));

pub(crate) fn fehler(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn sha(b: &[u8]) -> String {
    Sha256Hex::von_bytes(b).as_str().to_owned()
}

pub(crate) fn text(p: &Path) -> Result<&str, String> {
    p.to_str()
        .ok_or_else(|| format!("{p:?} is not valid Unicode"))
}

// ---------------------------------------------------------------------------------------------
// Abbildung (4.3)

/// Physischer Ordner (Kopie, Arbeitsverzeichnis der Goose-Sitzung) und logischer Ordner
/// (Hauptordner, wie im Prüfplan) eines Strangs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Strangpfade {
    pub kopie: PathBuf,
    pub logisch: PathBuf,
    /// ADR-049: Arbeitskopie der Projekt-Shell ([`crate::shellkopie`]), kein Strang.
    pub shell: bool,
}

/// `pfad` unter `von` → derselbe Rest unter `nach` (lexikalisch, ADR-005); sonst [`AUSSERHALB`].
fn umhaengen(pfad: &str, von: &Path, nach: &Path, flavor: PathFlavor) -> Result<String, String> {
    let p = canonicalize(pfad, flavor).map_err(|e| format!("path rejected: {e}"))?;
    let w = canonicalize(text(von)?, flavor).map_err(|e| format!("path rejected: {e}"))?;
    if !p.starts_with(&w) {
        return Err(AUSSERHALB.to_owned());
    }
    let mut ziel = nach.to_path_buf();
    for c in &p.components()[w.components().len()..] {
        ziel.push(c);
    }
    Ok(text(&ziel)?.to_owned())
}

/// Prüft einen physischen Pfad wie die Richtlinie ihre Pfade (ohne Regeln): kein Link und keine
/// Abzweigung auf dem Weg, Schreibweise wie auf der Platte, kein zweiter harter Verweis.
pub fn physisch_pruefen(physisch: &str, flavor: PathFlavor) -> Result<(), String> {
    let p = canonicalize(physisch, flavor).map_err(|e| format!("path rejected: {e}"))?;
    let info = RealFs
        .inspect(&p.prefixes())
        .map_err(|e| format!("file system check failed: {e}"))?;
    if let Some(l) = info.link_component {
        return Err(format!(
            "invariant: path goes through a link or reparse point at {l}"
        ));
    }
    if let Some(c) = info.misspelled_component {
        return Err(format!(
            "invariant: {c} is spelled differently on disk (upper/lower case or Unicode form)"
        ));
    }
    if info.hard_links.is_some_and(|n| n > 1) {
        return Err("invariant: file has more than one hard link".into());
    }
    Ok(())
}

impl Strangpfade {
    /// Physischer Pfad in der Kopie → logischer Pfad im Hauptordner; der physische Pfad wird
    /// zusätzlich geprüft ([`physisch_pruefen`]).
    pub fn abbilden(&self, physisch: &str, flavor: PathFlavor) -> Result<String, String> {
        let logisch = umhaengen(physisch, &self.kopie, &self.logisch, flavor)?;
        physisch_pruefen(physisch, flavor)?;
        Ok(logisch)
    }

    /// Logischer Pfad (etwa einer festgehaltenen Entscheidung) → physischer Pfad in der Kopie.
    pub fn physisch(&self, logisch: &str, flavor: PathFlavor) -> Result<String, String> {
        umhaengen(logisch, &self.logisch, &self.kopie, flavor)
    }

    /// Bildet die Pfade der Aktionen eines Werkzeugaufrufs ab (S-A): je Aktion die Aktion mit dem
    /// logischen Pfad und der physische Pfad (`None` ohne Pfad). Ein Pfad außerhalb der Kopie
    /// oder ein physischer Befund: `Err`, der Aufruf wird ohne Regelprüfung abgelehnt.
    pub fn aktionen(
        &self,
        aktionen: Vec<Action>,
        flavor: PathFlavor,
    ) -> Result<Vec<(Action, Option<String>)>, String> {
        aktionen
            .into_iter()
            .map(|mut a| match a.path.take() {
                None => Ok((a, None)),
                Some(p) => {
                    let l = self.abbilden(&p, flavor)?;
                    a.path = Some(l);
                    Ok((a, Some(p)))
                }
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Namen und Ordner (SW-2 bis SW-4)

/// Ordner der Kopie von `task_id`: `<event store>/straenge/<task_id>`.
pub fn ordner(event_store_ordner: &Path, task_id: &str) -> Result<PathBuf, String> {
    name_pruefen(task_id).map_err(|g| format!("task id {task_id:?}: {g}"))?;
    Ok(event_store_ordner.join(ORDNER).join(task_id))
}

/// Ein Name (ein Teil eines Pfades) nach den Windows-Regeln von ADR-005, auf allen Plattformen:
/// kein `:` (Datenstrom), kein reservierter Name, kein Punkt oder Leerzeichen am Ende, kein
/// Kurzname, keine ungültigen Zeichen.
pub(crate) fn name_pruefen(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return Err(format!("{name:?} is not a single name"));
    }
    match canonicalize(&format!("C:\\{name}"), PathFlavor::Windows) {
        Ok(p) if p.components().len() == 1 => Ok(()),
        Ok(_) => Err(format!("{name:?} is not a single name")),
        Err(e) => Err(e.to_string()),
    }
}

/// SW-4: zwei Namen eines Ordners, die sich nur in der Groß-/Kleinschreibung unterscheiden
/// (nur mit `faltung`).
pub(crate) fn doppelte_namen(namen: &[String], faltung: bool) -> Option<(String, String)> {
    if !faltung {
        return None;
    }
    let mut gesehen: BTreeMap<String, &String> = BTreeMap::new();
    for n in namen {
        if let Some(a) = gesehen.insert(n.to_lowercase(), n) {
            return Some((a.clone(), n.clone()));
        }
    }
    None
}

/// Eine reguläre Datei unter einer Wurzel.
#[derive(Debug, Clone)]
pub(crate) struct Eintrag {
    /// Relativ, mit `/`.
    pub(crate) rel: String,
    pub(crate) pfad: PathBuf,
}

/// Alle regulären Dateien unter `wurzel` (SW-3, SW-4), ohne Ordner der Versionsverwaltung, nach
/// Namen sortiert. Ein Link, eine Abzweigung, ein unzulässiger Name oder etwas anderes als Datei
/// und Ordner: `Err`.
fn begehen(wurzel: &Path, faltung: bool) -> Result<Vec<Eintrag>, String> {
    let md = std::fs::symlink_metadata(wurzel).map_err(|e| format!("{wurzel:?}: {e}"))?;
    if is_link(&md) || !md.is_dir() {
        return Err(format!("{wurzel:?} is a link or not a directory"));
    }
    let mut aus = Vec::new();
    let mut offen: Vec<(String, PathBuf)> = vec![(String::new(), wurzel.to_path_buf())];
    while let Some((rel_ordner, ordner)) = offen.pop() {
        let mut namen = Vec::new();
        for e in std::fs::read_dir(&ordner).map_err(|e| format!("{rel_ordner:?}: {e}"))? {
            let e = e.map_err(|e| format!("{rel_ordner:?}: {e}"))?;
            let name = e
                .file_name()
                .into_string()
                .map_err(|n| format!("{n:?} in {rel_ordner:?} is not valid Unicode"))?;
            namen.push(name);
        }
        namen.sort();
        if let Some((a, b)) = doppelte_namen(&namen, faltung) {
            return Err(format!(
                "{a:?} and {b:?} in {rel_ordner:?} differ only in upper/lower case"
            ));
        }
        for name in namen {
            if VERSIONSVERWALTUNG
                .iter()
                .any(|v| v.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            let rel = if rel_ordner.is_empty() {
                name.clone()
            } else {
                format!("{rel_ordner}/{name}")
            };
            name_pruefen(&name).map_err(|g| format!("{rel}: {g}"))?;
            let pfad = ordner.join(&name);
            let md = std::fs::symlink_metadata(&pfad).map_err(|e| format!("{rel}: {e}"))?;
            if is_link(&md) {
                return Err(format!("{rel} is a link or junction"));
            }
            if md.is_dir() {
                offen.push((rel, pfad));
            } else if md.is_file() {
                aus.push(Eintrag { rel, pfad });
                if aus.len() > MAX_DATEIEN {
                    return Err(format!("more than {MAX_DATEIEN} files"));
                }
            } else {
                return Err(format!("{rel} is not a regular file"));
            }
        }
    }
    aus.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(aus)
}

/// Liest eine reguläre Datei ohne Link und mit genau einem harten Verweis, höchstens `grenze`
/// Bytes.
pub(crate) fn lesen(pfad: &Path, rel: &str, grenze: u64) -> Result<Vec<u8>, String> {
    let f = open_regular_file(text(pfad)?).map_err(|e| format!("{rel}: {e}"))?;
    let zu_gross = || {
        format!(
            "the files are larger than {} MiB",
            MAX_BYTES / (1024 * 1024)
        )
    };
    // Größe vorab (am offenen Handle), damit eine zu große Datei nicht erst gelesen wird
    if f.metadata().map_err(|e| format!("{rel}: {e}"))?.len() > grenze {
        return Err(zu_gross());
    }
    let mut v = Vec::new();
    f.take(grenze.saturating_add(1))
        .read_to_end(&mut v)
        .map_err(|e| format!("{rel}: {e}"))?;
    if v.len() as u64 > grenze {
        return Err(zu_gross());
    }
    Ok(v)
}

/// SHA-256 der Datei `rel` unter `wurzel`; `None`, wenn es sie nicht gibt.
pub(crate) fn hash_unter(wurzel: &Path, rel: &str) -> Result<Option<String>, String> {
    let p = rel.split('/').fold(wurzel.to_path_buf(), |p, t| p.join(t));
    match std::fs::symlink_metadata(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{rel}: {e}")),
        Ok(_) => lesen(&p, rel, MAX_BYTES).map(|b| Some(sha(&b))),
    }
}

/// Neuer Ordner (unter Unix nur für den eigenen Benutzer, wie die Artefaktablage).
fn ordner_anlegen(o: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(false);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(o)
}

/// Schreibt `inhalt` nach `rel` unter `wurzel` über eine Hilfsdatei im selben Ordner und
/// Umbenennen (UW-7); fehlende Ordner werden angelegt, jeder vorhandene Teil ist ein Ordner ohne
/// Link. Danach ist der SHA-256 der Datei `erwartet`. `haupt`: im Hauptordner (eine vorhandene
/// Hilfsdatei wird nur entfernt, wenn sie schon genau diesen Inhalt hat; die Rechte einer
/// ersetzten Datei bleiben).
pub(crate) fn schreiben(
    wurzel: &Path,
    rel: &str,
    inhalt: &[u8],
    erwartet: &str,
    haupt: bool,
) -> Result<(), String> {
    let teile: Vec<&str> = rel.split('/').collect();
    let (name, ordner_teile) = teile
        .split_last()
        .ok_or_else(|| format!("{rel:?}: empty path"))?;
    let mut ordner = wurzel.to_path_buf();
    for t in ordner_teile {
        ordner.push(t);
        match std::fs::symlink_metadata(&ordner) {
            Ok(md) if is_link(&md) || !md.is_dir() => {
                return Err(format!(
                    "{rel}: a part of the path is a link or not a directory"
                ))
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ordner_anlegen(&ordner).map_err(|e| format!("{rel}: {e}"))?
            }
            Err(e) => return Err(format!("{rel}: {e}")),
        }
    }
    let ziel = ordner.join(name);
    let rechte = match std::fs::symlink_metadata(&ziel) {
        Ok(md) if is_link(&md) || !md.is_file() => {
            return Err(format!("{rel} is a link or not a regular file"))
        }
        Ok(md) => Some(md.permissions()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{rel}: {e}")),
    };
    let hilf = ordner.join(format!(".{name}.proxy-neu"));
    match std::fs::symlink_metadata(&hilf) {
        Ok(md) if !is_link(&md) && md.is_file() => {
            let ok = !haupt || lesen(&hilf, rel, MAX_BYTES).is_ok_and(|b| sha(&b) == erwartet);
            if !ok {
                return Err(format!(
                    "{rel}: the helper file {:?} exists and is not ours",
                    hilf.file_name().unwrap_or_default()
                ));
            }
            std::fs::remove_file(&hilf).map_err(|e| format!("{rel}: {e}"))?;
        }
        Ok(_) => return Err(format!("{rel}: the helper file is a link or a directory")),
        Err(_) => {}
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&hilf)
        .map_err(|e| format!("{rel}: {e}"))?;
    let geschrieben = f.write_all(inhalt).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = geschrieben {
        let _ = std::fs::remove_file(&hilf);
        return Err(format!("{rel}: {e}"));
    }
    if let Some(r) = rechte {
        let _ = std::fs::set_permissions(&hilf, r);
    }
    if let Err(e) = std::fs::rename(&hilf, &ziel) {
        let _ = std::fs::remove_file(&hilf);
        return Err(format!("{rel}: {e}"));
    }
    let gelesen = lesen(&ziel, rel, MAX_BYTES)?;
    if sha(&gelesen) != erwartet {
        return Err(format!("{rel}: SHA-256 after writing differs"));
    }
    Ok(())
}

/// Entfernt `straenge/<name>` ohne Links zu folgen (`std::fs::remove_dir_all` entfernt Links,
/// statt ihnen zu folgen). Nur genau ein Ordner unter `straenge`.
fn ordner_entfernen(straenge: &Path, ziel: &Path) -> Result<(), String> {
    if ziel.parent() != Some(straenge) {
        return Err(format!("{ziel:?} is not a working copy"));
    }
    let md = std::fs::symlink_metadata(straenge).map_err(fehler)?;
    if is_link(&md) || !md.is_dir() {
        return Err(format!("{straenge:?} is a link or not a directory"));
    }
    let md = std::fs::symlink_metadata(ziel).map_err(fehler)?;
    if is_link(&md) || !md.is_dir() {
        return Err(format!(
            "{ziel:?} is a link or not a directory; not removed"
        ));
    }
    std::fs::remove_dir_all(ziel).map_err(|e| format!("{ziel:?} not removed: {e}"))
}

/// Ein absoluter Ordner des Event Store (lexikalisch, ohne Links aufzulösen).
pub(crate) fn absolut(o: &Path) -> Result<PathBuf, String> {
    std::path::absolute(o).map_err(|e| format!("event store directory: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Basis

/// Basis eines Strangs: Name (relativ, mit `/`) → SHA-256.
pub type Basis = BTreeMap<String, String>;

fn basis_json(b: &Basis) -> String {
    json!({ "format": 1, "dateien": b }).to_string()
}

pub(crate) fn basis_ablegen(
    store: &Path,
    tm: &mut TaskManager,
    task: &str,
    b: &Basis,
) -> Result<String, String> {
    crate::artefakte::ablegen(
        store,
        tm,
        task,
        &basis_json(b),
        &json!({ "werkzeug": WERKZEUG }),
        crate::artefakte::MAX_JE_TASK_BYTES,
    )
    .map(|a| a.sha256)
    .map_err(|g| format!("base of the working copy not stored: {g}"))
}

/// Die Basis `sha` aus der Artefaktablage (SHA-256 geprüft).
pub fn basis_lesen(event_store_ordner: &Path, basis_sha: &str) -> Result<Basis, String> {
    let roh =
        crate::artefakte::lesen_geprueft(&crate::artefakte::ordner(event_store_ordner), basis_sha)
            .map_err(|f| format!("base {basis_sha} not readable: {}", f.text()))?;
    let v: Value = serde_json::from_slice(&roh).map_err(fehler)?;
    serde_json::from_value(v["dateien"].clone()).map_err(fehler)
}

// ---------------------------------------------------------------------------------------------
// Stand aus dem Event Store

/// Stand eines Strangs, nur aus den Ereignissen seines Schritt-Task gelesen.
#[derive(Debug, Clone, Default)]
pub struct Strangstand {
    pub pfade: Strangpfade,
    pub session_id: String,
    pub basis_sha: String,
    pub auffrischungen: u32,
    /// Die Kopie wurde entfernt.
    pub entfernt: bool,
    /// Letzte Übernahme: Nutzlast von `beginn`, `ende` und `konflikt` (`ende` und `konflikt` nur
    /// nach dem letzten `beginn`).
    pub beginn: Option<Value>,
    pub ende: Option<Value>,
    pub konflikt: Option<Value>,
}

/// Der Strang des Task `task`, falls es einen gibt.
pub fn stand(tm: &TaskManager, task: &str) -> Result<Option<Strangstand>, String> {
    let mut s: Option<Strangstand> = None;
    for e in tm.store().task_events(task).map_err(fehler)? {
        if e.kind != EREIGNIS_STRANG && e.kind != EREIGNIS_UEBERNAHME {
            continue;
        }
        let p = e.payload_value().map_err(fehler)?;
        let art = p["art"].as_str().unwrap_or_default();
        if e.kind == EREIGNIS_STRANG && art == "anlegen" {
            s = Some(Strangstand {
                pfade: Strangpfade {
                    kopie: PathBuf::from(p["ordner"].as_str().unwrap_or_default()),
                    logisch: PathBuf::from(p["logisch"].as_str().unwrap_or_default()),
                    shell: false,
                },
                session_id: p["session_id"].as_str().unwrap_or_default().to_owned(),
                basis_sha: p["basis"].as_str().unwrap_or_default().to_owned(),
                ..Strangstand::default()
            });
            continue;
        }
        let Some(x) = s.as_mut() else { continue };
        match (e.kind.as_str(), art) {
            (EREIGNIS_STRANG, "auffrischung") => {
                x.basis_sha = p["basis"].as_str().unwrap_or_default().to_owned();
                x.auffrischungen += 1;
            }
            (EREIGNIS_STRANG, "entfernt") => x.entfernt = true,
            (EREIGNIS_UEBERNAHME, "beginn") => {
                x.beginn = Some(p);
                x.ende = None;
                x.konflikt = None;
            }
            (EREIGNIS_UEBERNAHME, "ende") => x.ende = Some(p),
            (EREIGNIS_UEBERNAHME, "konflikt") => x.konflikt = Some(p),
            _ => {}
        }
    }
    Ok(s)
}

/// Pfade der Stränge aktiver Sitzungen (für [`crate::Bridge::new`]): Task → Pfade, nur wenn die
/// Sitzung in der Kopie ihres Strangs arbeitet und die Kopie nicht entfernt ist.
pub(crate) fn laden(
    tm: &TaskManager,
    aktiv: &HashMap<String, Sitzung>,
) -> HashMap<String, Strangpfade> {
    let mut aus = HashMap::new();
    for (sid, s) in aktiv {
        if s.arbeitsordner
            .ends_with(proxy_sandbox::projektkopie::QUELLE)
        {
            if let Some(p) = crate::shellkopie::pfade_der_sitzung(tm, s) {
                aus.insert(s.task_id.clone(), p);
            }
        }
        let in_straenge = s
            .arbeitsordner
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == ORDNER);
        if !in_straenge {
            continue;
        }
        if let Ok(Some(st)) = stand(tm, &s.task_id) {
            if !st.entfernt && st.pfade.kopie == s.arbeitsordner && st.session_id == *sid {
                aus.insert(s.task_id.clone(), st.pfade);
            }
        }
    }
    aus
}

// ---------------------------------------------------------------------------------------------
// Entscheidungen

/// Leseentscheidung der Richtlinie für `vorlage` (Hauptordner) auf `pfad`, festgehalten. Eine
/// Ablehnung durch eine Regel lässt die Datei aus (SW-5); eine Ablehnung durch eine Invariante der
/// Richtlinie (Link oder Abzweigung auf dem Weg, mehrere harte Verweise, andere Schreibweise auf der
/// Platte) ist ein Fehler (SW-3): dann gibt es keinen Strang bzw. keine Übernahme.
pub(crate) fn lesen_erlaubt<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    vorlage: &Sitzung,
    goose: &Value,
    e: &Eintrag,
) -> Result<bool, String> {
    // Werkzeug der Aktion wie im Ereignis: `proxy_strang` beim Anlegen, `proxy_uebernahme` beim
    // Übernehmen
    let werkzeug = goose["werkzeug"].as_str().unwrap_or(WERKZEUG);
    bridge.innen.schutz_bestimmen(tm, &vorlage.task_id);
    let (aktion, d) = bridge.lesen_entscheiden(vorlage, "RUNNING", werkzeug, text(&e.pfad)?);
    crate::entscheidung_festhalten(tm, &vorlage.task_id, &aktion, &d, goose, &e.rel)?;
    if d.effect != Effect::Allow && d.reason.starts_with(INVARIANTE) {
        return Err(format!("{}: {}", e.rel, d.reason));
    }
    Ok(d.effect == Effect::Allow)
}

/// UW-7: Schreibentscheidung der Richtlinie für den Schritt-Task auf dem logischen Pfad,
/// festgehalten wie ein Werkzeugaufruf des Strangs.
///
/// `physisch`: Pfad derselben Datei in der Arbeitskopie der Projekt-Shell (ADR-049); dort hat der Mensch
/// Dateien mit Startwirkung schon zugestimmt.
pub(crate) fn schreiben_erlaubt<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    vorlage: &Sitzung,
    goose: &Value,
    rel: &str,
    physisch: Option<&str>,
) -> Result<(bool, String), String> {
    let pfad = rel
        .split('/')
        .fold(vorlage.arbeitsordner.clone(), |p, t| p.join(t));
    let aktion = Action {
        project: vorlage.projekt.clone(),
        task_id: Some(vorlage.task_id.clone()),
        task_state: Some("RUNNING".into()),
        path: Some(text(&pfad)?.to_owned()),
        tool: Some(WERKZEUG_UEBERNAHME.to_owned()),
        ..Action::new(Principal::Agent(vorlage.rolle.clone()), Category::Write)
    };
    bridge.innen.schutz_bestimmen(tm, &vorlage.task_id);
    let d: Decision = match physisch {
        Some(p) => bridge.innen.uebernahme_entscheiden(&aktion, p),
        None => bridge.innen.entscheiden(&aktion, None),
    };
    crate::entscheidung_festhalten(tm, &vorlage.task_id, &aktion, &d, goose, rel)?;
    Ok((d.effect == Effect::Allow, d.reason))
}

/// Lesbare Dateien des Hauptordners mit SHA-256 (SW-3 bis SW-5; jede Leseentscheidung
/// festgehalten).
fn hauptordner_stand<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    vorlage: &Sitzung,
    goose: &Value,
) -> Result<Basis, String> {
    let mut aus = Basis::new();
    let mut summe = 0u64;
    for e in begehen(&vorlage.arbeitsordner, FALTUNG)? {
        if !lesen_erlaubt(bridge, tm, vorlage, goose, &e)? {
            continue;
        }
        let b = lesen(&e.pfad, &e.rel, MAX_BYTES - summe)?;
        summe += b.len() as u64;
        aus.insert(e.rel, sha(&b));
    }
    Ok(aus)
}

/// Alle Dateien der Kopie mit SHA-256 (SW-3, SW-4; ohne Entscheidungen: die Kopie gehört dem
/// Strang).
fn kopie_stand(kopie: &Path) -> Result<Basis, String> {
    let mut aus = Basis::new();
    let mut summe = 0u64;
    for e in begehen(kopie, FALTUNG)? {
        let b = lesen(&e.pfad, &e.rel, MAX_BYTES - summe)?;
        summe += b.len() as u64;
        aus.insert(e.rel, sha(&b));
    }
    Ok(aus)
}

// ---------------------------------------------------------------------------------------------
// Anlegen (4.2)

/// Eine angelegte Kopie, noch ohne Sitzung ([`crate::Bridge::strang_anmelden`] hält sie fest).
#[derive(Debug, Clone)]
pub struct Anlage {
    pub task_id: String,
    pub pfade: Strangpfade,
    /// SHA-256 der Basis (Artefakt).
    pub basis_sha: String,
    pub dateien: usize,
    pub bytes: u64,
    /// Dateien ohne Leseerlaubnis (nicht kopiert).
    pub ausgelassen: usize,
}

impl Anlage {
    /// Nutzlast des Ereignisses [`EREIGNIS_STRANG`] (`art` `anlegen`, SW-7).
    pub fn ereignis(&self, session_id: &str) -> Result<Value, String> {
        Ok(json!({
            "art": "anlegen",
            "ordner": text(&self.pfade.kopie)?,
            "logisch": text(&self.pfade.logisch)?,
            "basis": self.basis_sha,
            "dateien": self.dateien,
            "bytes": self.bytes,
            "ausgelassen": self.ausgelassen,
            "session_id": session_id,
        }))
    }
}

/// Legt die Kopie für den Schritt-Task von `vorlage` an (SW-1 bis SW-6, SW-8; Basis als Artefakt).
/// `vorlage`: Rolle, Projekt und Task des Strangs mit dem Hauptordner als Arbeitsordner. Bei einem
/// Fehler bleibt keine Kopie zurück und nichts ist verknüpft.
pub fn anlegen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    vorlage: &Sitzung,
) -> Result<Anlage, String> {
    bridge
        .mit_ablage(|a| anlegen_in(bridge, a, vorlage))
        .ok_or("event store not available")?
}

fn anlegen_in<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    ablage: &mut Ablage,
    vorlage: &Sitzung,
) -> Result<Anlage, String> {
    let task = vorlage.task_id.as_str();
    let flavor = bridge.innen.engine.policy().flavor();
    let store = absolut(ablage.ordner())?;
    let tm = ablage.tm();
    // SW-1: nur ein gezogener Schritt-Task in RUNNING, nur einmal
    if tm.get(task).map_err(fehler)?.state != TaskState::Running {
        return Err(format!("step task {task} is not RUNNING"));
    }
    if !crate::pruefung::inhaber(tm, task)?.schritt() {
        return Err(format!("{task} is not a step task of a work plan"));
    }
    if stand(tm, task)?.is_some_and(|s| !s.entfernt) {
        return Err(format!("step task {task} already has a working copy"));
    }
    // SW-2: Ordner `straenge` im Ordner des Event Store, nicht im Hauptordner
    let straenge = store.join(ORDNER);
    let logisch = vorlage.arbeitsordner.clone();
    let c_straenge =
        canonicalize(text(&straenge)?, flavor).map_err(|e| format!("event store: {e}"))?;
    let c_logisch =
        canonicalize(text(&logisch)?, flavor).map_err(|e| format!("main folder: {e}"))?;
    if c_straenge.starts_with(&c_logisch) || c_logisch.starts_with(&c_straenge) {
        return Err(
            "the event store lies in the main folder: working copies would be visible there".into(),
        );
    }
    match std::fs::symlink_metadata(&straenge) {
        Ok(md) if is_link(&md) || !md.is_dir() => {
            return Err(format!("{straenge:?} is a link or not a directory"))
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            ordner_anlegen(&straenge).map_err(|e| format!("{straenge:?}: {e}"))?
        }
        Err(e) => return Err(format!("{straenge:?}: {e}")),
    }
    let ziel = ordner(&store, task)?;
    // SW-8: höchstens MAX_KOPIEN Kopien
    let mut andere = 0usize;
    for e in std::fs::read_dir(&straenge).map_err(fehler)? {
        let e = e.map_err(fehler)?;
        if e.path() != ziel {
            andere += 1;
        }
    }
    if andere >= MAX_KOPIEN {
        return Err(format!(
            "{andere} working copies exist already, at most {MAX_KOPIEN} at a time"
        ));
    }
    // Rest eines abgebrochenen Anlegens (kein Ereignis, also nie verknüpft): weg damit
    if std::fs::symlink_metadata(&ziel).is_ok() {
        ordner_entfernen(&straenge, &ziel)?;
    }
    ordner_anlegen(&ziel).map_err(|e| format!("{ziel:?}: {e}"))?;
    let ergebnis = (|| {
        physisch_pruefen(text(&ziel)?, flavor)?;
        let goose = json!({ "werkzeug": WERKZEUG });
        let mut basis = Basis::new();
        let mut summe = 0u64;
        let mut ausgelassen = 0usize;
        for e in begehen(&logisch, FALTUNG)? {
            // SW-5: Leseentscheidung je Datei
            if !lesen_erlaubt(bridge, tm, vorlage, &goose, &e)? {
                ausgelassen += 1;
                continue;
            }
            let inhalt = lesen(&e.pfad, &e.rel, MAX_BYTES - summe)?;
            summe += inhalt.len() as u64;
            let h = sha(&inhalt);
            // SW-6: SHA-256 der Kopie gleich dem der Quelle
            schreiben(&ziel, &e.rel, &inhalt, &h, false)?;
            basis.insert(e.rel, h);
        }
        let basis_sha = basis_ablegen(&store, tm, task, &basis)?;
        Ok::<_, String>((basis, basis_sha, summe, ausgelassen))
    })();
    match ergebnis {
        Ok((basis, basis_sha, bytes, ausgelassen)) => Ok(Anlage {
            task_id: task.to_owned(),
            pfade: Strangpfade {
                kopie: ziel,
                logisch,
                shell: false,
            },
            basis_sha,
            dateien: basis.len(),
            bytes,
            ausgelassen,
        }),
        Err(g) => {
            let _ = ordner_entfernen(&straenge, &ziel);
            Err(g)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Übernahme (4.4)

/// Ergebnis von [`uebernehmen`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uebernahme {
    /// Geschrieben (schneller Vorlauf) und `ende` festgehalten: Dateien und Nachweise für den
    /// Abschluss des Schritts (UW-9).
    Uebernommen {
        dateien: Vec<String>,
        nachweise: Vec<String>,
    },
    /// Die Kopie wurde aufgefrischt (UW-5); das Stop-Gate verlangt einen neuen Prüflauf.
    Aufgefrischt { nr: u32, dateien: Vec<String> },
    /// Konflikt (UW-6): nichts (weiter) geschrieben, Schritt und Workflow `BLOCKED`.
    Konflikt { dateien: Vec<String>, grund: String },
}

impl Uebernahme {
    pub fn als_json(&self) -> Value {
        match self {
            Uebernahme::Uebernommen { dateien, nachweise } => {
                json!({ "ergebnis": "uebernommen", "dateien": dateien, "nachweise": nachweise })
            }
            Uebernahme::Aufgefrischt { nr, dateien } => {
                json!({ "ergebnis": "aufgefrischt", "nr": nr, "dateien": dateien })
            }
            Uebernahme::Konflikt { dateien, grund } => {
                json!({ "ergebnis": "konflikt", "dateien": dateien, "grund": grund })
            }
        }
    }
}

fn eingabe(reason: String) -> TransitionInput {
    TransitionInput {
        reason,
        ..Default::default()
    }
}

/// UW-6: Konflikt festhalten, Schritt `RUNNING` → `BLOCKED`, Workflow `RUNNING` → `BLOCKED` (eine
/// Transaktion). Die Kopie bleibt.
fn konflikt(
    tm: &mut TaskManager,
    task: &str,
    session_id: &str,
    dateien: Vec<String>,
    grund: String,
) -> Result<Uebernahme, String> {
    let sys = Principal::System;
    let wf = tm.get(task).map_err(fehler)?.parent_id;
    tm.atomic(|t| {
        t.record_goose(
            task,
            EREIGNIS_UEBERNAHME,
            json!({ "art": "konflikt", "dateien": dateien, "grund": grund,
                    "session_id": session_id }),
            &sys,
        )?;
        if t.get(task)?.state == TaskState::Running {
            t.transition(
                task,
                TaskState::Blocked,
                eingabe(format!(
                    "proxy-goose schritt: the strand cannot be taken over ({grund}); a human \
                     decides"
                )),
                &sys,
            )?;
        }
        if let Some(wf) = &wf {
            if t.get(wf)?.state == TaskState::Running {
                t.transition(
                    wf,
                    TaskState::Blocked,
                    eingabe(format!(
                        "proxy-goose schritt: conflict in step task {task} ({grund}); a human \
                         decides"
                    )),
                    &sys,
                )?;
            }
        }
        Ok(())
    })
    .map_err(|e| format!("conflict of {task} not recorded: {e}"))?;
    Ok(Uebernahme::Konflikt { dateien, grund })
}

/// Übernimmt den Strang der Sitzung `session_id` nach dessen bestandenem Stop-Gate (siehe Modul).
/// `Err`: nichts geändert (etwa UW-1 oder UW-2 nicht erfüllt).
pub fn uebernehmen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    session_id: &str,
) -> Result<Uebernahme, String> {
    let sitzung = bridge
        .innen
        .sitzung(session_id)
        .ok_or("this session is not linked to a proxy task")?;
    bridge
        .mit_ablage(|a| uebernehmen_in(bridge, a, &sitzung, session_id))
        .ok_or("event store not available")?
}

fn uebernehmen_in<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    ablage: &mut Ablage,
    sitzung: &Sitzung,
    session_id: &str,
) -> Result<Uebernahme, String> {
    let task = sitzung.task_id.as_str();
    let store = absolut(ablage.ordner())?;
    let tm = ablage.tm();
    // UW-1: Schritt und Workflow RUNNING
    let t = tm.get(task).map_err(fehler)?;
    if t.state != TaskState::Running {
        return Err(format!("step task {task} is {}", t.state.as_str()));
    }
    let wf = t
        .parent_id
        .clone()
        .ok_or_else(|| format!("{task} has no workflow"))?;
    let w = tm.get(&wf).map_err(fehler)?.state;
    if w != TaskState::Running {
        return Err(format!("workflow {wf} is {}", w.as_str()));
    }
    let st = stand(tm, task)?
        .filter(|s| !s.entfernt)
        .ok_or_else(|| format!("step task {task} has no working copy"))?;
    if st.pfade.kopie != sitzung.arbeitsordner || st.session_id != session_id {
        return Err(format!(
            "session {session_id} does not work in the working copy of {task}"
        ));
    }
    let vorlage = Sitzung {
        arbeitsordner: st.pfade.logisch.clone(),
        ..sitzung.clone()
    };
    let goose = json!({ "session_id": session_id, "werkzeug": WERKZEUG_UEBERNAHME });
    // UW-8, UW-9: eine begonnene Übernahme fortsetzen, eine beendete nicht wiederholen
    if let Some(b) = st.beginn.clone() {
        if st.konflikt.is_some() {
            return Err(format!(
                "the takeover of {task} ended in a conflict; a human decides"
            ));
        }
        let nachweise: Vec<String> =
            serde_json::from_value(b["nachweise"].clone()).unwrap_or_default();
        let dateien: Vec<String> = b["dateien"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|d| d["pfad"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if st.ende.is_some() {
            return Ok(Uebernahme::Uebernommen { dateien, nachweise });
        }
        return fortsetzen(bridge, tm, &st, &vorlage, session_id, &goose, &b, nachweise);
    }
    // UW-2: bestandener Lauf dieses Strangs zum aktuellen Stand der Kopie, je Rezept
    let staende = crate::pruefung::staende(tm, task, &st.pfade.kopie)?;
    let nachweise = crate::pruefung::nachweise_fuer(tm, task, &staende)?.ok_or_else(|| {
        format!(
            "no passing check run of step task {task} for the current files of its working \
             copy (UW-2); nothing is taken over"
        )
    })?;
    // UW-3: geänderte Dateien der Kopie; Löschen übernimmt das System nicht
    let basis = basis_lesen(&store, &st.basis_sha)?;
    let kopie = match kopie_stand(&st.pfade.kopie) {
        Ok(k) => k,
        Err(g) => {
            return konflikt(
                tm,
                task,
                session_id,
                Vec::new(),
                format!("working copy: {g}"),
            )
        }
    };
    let geloescht: Vec<String> = basis
        .keys()
        .filter(|r| !kopie.contains_key(*r))
        .cloned()
        .collect();
    if !geloescht.is_empty() {
        return konflikt(
            tm,
            task,
            session_id,
            geloescht,
            "files of the base were deleted in the working copy; deleting is not taken over".into(),
        );
    }
    let haupt = match hauptordner_stand(bridge, tm, &vorlage, &goose) {
        Ok(h) => h,
        Err(g) => {
            return konflikt(
                tm,
                task,
                session_id,
                Vec::new(),
                format!("main folder: {g}"),
            )
        }
    };
    let gleich: BTreeSet<&String> = kopie
        .iter()
        .filter(|(r, h)| haupt.get(*r) == Some(*h))
        .map(|(r, _)| r)
        .collect();
    let strang: Vec<String> = kopie
        .iter()
        .filter(|(r, h)| basis.get(*r) != Some(*h) && !gleich.contains(r))
        .map(|(r, _)| r.clone())
        .collect();
    let mut im_haupt: BTreeSet<String> = haupt
        .iter()
        .filter(|(r, h)| basis.get(*r) != Some(*h))
        .map(|(r, _)| r.clone())
        .collect();
    im_haupt.extend(basis.keys().filter(|r| !haupt.contains_key(*r)).cloned());
    im_haupt.retain(|r| !gleich.contains(r));
    if im_haupt.is_empty() {
        // UW-4: schneller Vorlauf
        return vorlauf(
            bridge, tm, &st, &vorlage, session_id, &goose, &basis, &kopie, strang, nachweise,
            &staende,
        );
    }
    // UW-6: Überschneidung
    let ueberschnitten: Vec<String> = strang
        .iter()
        .filter(|r| im_haupt.contains(*r))
        .cloned()
        .collect();
    if !ueberschnitten.is_empty() {
        return konflikt(
            tm,
            task,
            session_id,
            ueberschnitten,
            "changed in the strand and in the main folder since the base".into(),
        );
    }
    let fehlen: Vec<String> = im_haupt
        .iter()
        .filter(|r| !haupt.contains_key(*r))
        .cloned()
        .collect();
    if !fehlen.is_empty() {
        return konflikt(
            tm,
            task,
            session_id,
            fehlen,
            "deleted or no longer readable in the main folder since the base".into(),
        );
    }
    if st.auffrischungen >= MAX_AUFFRISCHUNGEN {
        return konflikt(
            tm,
            task,
            session_id,
            im_haupt.into_iter().collect(),
            format!(
                "the main folder changed again after {MAX_AUFFRISCHUNGEN} refreshes of the \
                 working copy"
            ),
        );
    }
    // UW-5: Auffrischen (Prüfung wie SW-3 bis SW-6), Basis neu
    let dateien: Vec<String> = im_haupt.into_iter().collect();
    for rel in &dateien {
        let quelle = rel
            .split('/')
            .fold(vorlage.arbeitsordner.clone(), |p, t| p.join(t));
        let inhalt = lesen(&quelle, rel, MAX_BYTES)?;
        let h = sha(&inhalt);
        if haupt.get(rel) != Some(&h) {
            return Err(format!("{rel} changed in the main folder while refreshing"));
        }
        schreiben(&st.pfade.kopie, rel, &inhalt, &h, false)?;
    }
    let basis_sha = basis_ablegen(&store, tm, task, &haupt)?;
    let nr = st.auffrischungen + 1;
    tm.record_goose(
        task,
        EREIGNIS_STRANG,
        json!({ "art": "auffrischung", "basis": basis_sha, "nr": nr, "dateien": dateien,
                "session_id": session_id }),
        &Principal::System,
    )
    .map_err(fehler)?;
    Ok(Uebernahme::Aufgefrischt { nr, dateien })
}

/// UW-4, UW-7, UW-8: schneller Vorlauf. Zuerst alle Schreibentscheidungen (eine abgelehnte:
/// Konflikt, nichts geschrieben), dann `beginn`, dann je Datei schreiben, dann `ende`.
#[allow(clippy::too_many_arguments)]
fn vorlauf<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    st: &Strangstand,
    vorlage: &Sitzung,
    session_id: &str,
    goose: &Value,
    basis: &Basis,
    kopie: &Basis,
    dateien: Vec<String>,
    nachweise: Vec<String>,
    staende: &[(String, Sha256Hex)],
) -> Result<Uebernahme, String> {
    let task = vorlage.task_id.as_str();
    // UW-9 vorab: nach dem Schreiben muss der Hauptordner den geprüften Stand haben; sonst wird
    // nichts geschrieben (der Nachweis gälte nicht für den Hauptordner)
    let menge: BTreeSet<String> = dateien.iter().cloned().collect();
    let vorhersage =
        crate::pruefung::staende_nach(tm, task, &st.pfade.logisch, &st.pfade.kopie, &menge);
    if vorhersage.as_deref() != Ok(staende) {
        let grund = match vorhersage {
            Ok(_) => "after the takeover the main folder would not have the tested file state \
                      (a file of a recipe that the strand cannot read?)"
                .to_owned(),
            Err(g) => format!("main folder: {g}"),
        };
        return konflikt(tm, task, session_id, dateien, grund);
    }
    for rel in &dateien {
        let (ok, grund) = schreiben_erlaubt(bridge, tm, vorlage, goose, rel, None)?;
        if !ok {
            return konflikt(
                tm,
                task,
                session_id,
                vec![rel.clone()],
                format!("writing {rel} into the main folder is not allowed ({grund})"),
            );
        }
    }
    let eintraege: Vec<Value> = dateien
        .iter()
        .map(|r| json!({ "pfad": r, "vorher": basis.get(r), "nachher": kopie.get(r) }))
        .collect();
    let beginn = json!({ "art": "beginn", "dateien": eintraege, "nachweise": nachweise,
                         "basis": st.basis_sha, "session_id": session_id });
    tm.record_goose(task, EREIGNIS_UEBERNAHME, beginn, &Principal::System)
        .map_err(fehler)?;
    for rel in &dateien {
        let nachher = kopie.get(rel).ok_or("file missing in the working copy")?;
        schreiben_aus_kopie(&st.pfade, rel, nachher)?;
    }
    ende(tm, st, vorlage, session_id, dateien, nachweise, staende)
}

/// Eine Datei der Kopie in den Hauptordner (Inhalt muss `nachher` haben).
fn schreiben_aus_kopie(pfade: &Strangpfade, rel: &str, nachher: &str) -> Result<(), String> {
    let quelle = rel.split('/').fold(pfade.kopie.clone(), |p, t| p.join(t));
    let inhalt = lesen(&quelle, rel, MAX_BYTES)?;
    if sha(&inhalt) != nachher {
        return Err(format!(
            "{rel} changed in the working copy during the takeover"
        ));
    }
    schreiben(&pfade.logisch, rel, &inhalt, nachher, true)
}

/// UW-9: `ende` mit dem Dateistand des Hauptordners je Rezept; weicht er vom geprüften ab, ist das
/// ein Konflikt (der Nachweis gälte sonst nicht für den Hauptordner).
fn ende(
    tm: &mut TaskManager,
    st: &Strangstand,
    vorlage: &Sitzung,
    session_id: &str,
    dateien: Vec<String>,
    nachweise: Vec<String>,
    staende: &[(String, Sha256Hex)],
) -> Result<Uebernahme, String> {
    let task = vorlage.task_id.as_str();
    let haupt = crate::pruefung::staende(tm, task, &st.pfade.logisch)?;
    if haupt != staende {
        return konflikt(
            tm,
            task,
            session_id,
            dateien,
            "after writing, the main folder does not have the tested file state".into(),
        );
    }
    let liste: Vec<Value> = haupt
        .iter()
        .map(|(r, s)| json!({ "rezept": r, "dateistand": s.as_str() }))
        .collect();
    tm.record_goose(
        task,
        EREIGNIS_UEBERNAHME,
        json!({ "art": "ende", "dateien": dateien.len(), "dateistand": liste,
                "session_id": session_id }),
        &Principal::System,
    )
    .map_err(fehler)?;
    Ok(Uebernahme::Uebernommen { dateien, nachweise })
}

/// UW-8: nach einem Abbruch zwischen `beginn` und `ende`. Hat jede Datei im Hauptordner den Hash
/// „vorher“ oder „nachher“, werden die übrigen geschrieben (nach neuer Schreibentscheidung);
/// sonst Konflikt.
#[allow(clippy::too_many_arguments)]
fn fortsetzen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    st: &Strangstand,
    vorlage: &Sitzung,
    session_id: &str,
    goose: &Value,
    beginn: &Value,
    nachweise: Vec<String>,
) -> Result<Uebernahme, String> {
    let task = vorlage.task_id.as_str();
    let mut offen = Vec::new();
    let mut alle = Vec::new();
    let mut fremd = Vec::new();
    for d in beginn["dateien"].as_array().cloned().unwrap_or_default() {
        let rel = d["pfad"].as_str().unwrap_or_default().to_owned();
        let vorher = d["vorher"].as_str().map(str::to_owned);
        let nachher = d["nachher"].as_str().unwrap_or_default().to_owned();
        let jetzt = match hash_unter(&st.pfade.logisch, &rel) {
            Ok(h) => h,
            Err(_) => {
                fremd.push(rel.clone());
                alle.push(rel);
                continue;
            }
        };
        if jetzt.as_deref() != Some(nachher.as_str()) {
            if jetzt == vorher {
                offen.push((rel.clone(), nachher));
            } else {
                fremd.push(rel.clone());
            }
        }
        alle.push(rel);
    }
    if !fremd.is_empty() {
        return konflikt(
            tm,
            task,
            session_id,
            fremd,
            "after an interrupted takeover these files have neither the old nor the new content"
                .into(),
        );
    }
    for (rel, _) in &offen {
        let (ok, grund) = schreiben_erlaubt(bridge, tm, vorlage, goose, rel, None)?;
        if !ok {
            return konflikt(
                tm,
                task,
                session_id,
                vec![rel.clone()],
                format!("writing {rel} into the main folder is not allowed ({grund})"),
            );
        }
    }
    for (rel, nachher) in &offen {
        schreiben_aus_kopie(&st.pfade, rel, nachher)?;
    }
    let staende = crate::pruefung::staende(tm, task, &st.pfade.kopie)?;
    ende(tm, st, vorlage, session_id, alle, nachweise, &staende)
}

// ---------------------------------------------------------------------------------------------
// Entfernen

/// Entfernt die Kopie des Strangs von `task` (nur `straenge/<task>`, ohne Links zu folgen) und
/// hält das fest. `false`: es gab keine (mehr).
pub fn entfernen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    task: &str,
) -> Result<bool, String> {
    let r = bridge
        .mit_ablage(|a| -> Result<bool, String> {
            let store = absolut(a.ordner())?;
            let tm = a.tm();
            let Some(st) = stand(tm, task)?.filter(|s| !s.entfernt) else {
                return Ok(false);
            };
            let straenge = store.join(ORDNER);
            let ziel = ordner(&store, task)?;
            if st.pfade.kopie != ziel {
                return Err(format!("the working copy of {task} is not {ziel:?}"));
            }
            if std::fs::symlink_metadata(&ziel).is_ok() {
                ordner_entfernen(&straenge, &ziel)?;
            }
            tm.record_goose(
                task,
                EREIGNIS_STRANG,
                json!({ "art": "entfernt", "ordner": text(&ziel)? }),
                &Principal::System,
            )
            .map_err(fehler)?;
            Ok(true)
        })
        .ok_or("event store not available")??;
    if r {
        bridge.strang_vergessen(task);
    }
    Ok(r)
}

/// Entfernt die Kopien aller Schritte von `wf` (nach dem Abschluss des Workflow: Kopien nach
/// Konflikt, Abbruch oder Planänderung bleiben bis dahin liegen). Entfernte Tasks.
pub fn aufraeumen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    wf: &str,
) -> Result<Vec<String>, String> {
    let tasks = bridge
        .mit_ablage(|a| crate::arbeitsplan::schritt_tasks(a.tm(), wf))
        .ok_or("event store not available")??;
    let mut aus = Vec::new();
    for t in tasks.values() {
        if entfernen(bridge, &t.id)? {
            aus.push(t.id.clone());
        }
    }
    Ok(aus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namen_nach_windows_regeln() {
        for gut in ["a.c", "include", "wf.schritt-s1", ".hidden", "x_y-1.h"] {
            assert!(name_pruefen(gut).is_ok(), "{gut}");
        }
        for schlecht in [
            "a:b", "CON", "nul.txt", "com1", "a.", "a ", "PROGRA~1", "a/b", "a\\b", "", "..",
            "a<b", "a|b",
        ] {
            assert!(name_pruefen(schlecht).is_err(), "{schlecht}");
        }
    }

    #[test]
    fn doppelte_namen_nur_mit_faltung() {
        let n = vec!["Makefile".to_owned(), "makefile".to_owned()];
        assert_eq!(
            doppelte_namen(&n, true),
            Some(("Makefile".to_owned(), "makefile".to_owned()))
        );
        assert_eq!(doppelte_namen(&n, false), None);
        assert_eq!(doppelte_namen(&["a".into(), "b".into()], true), None);
    }

    #[test]
    fn abbildung_nur_innerhalb_der_kopie() {
        let (kopie, logisch, flavor) = if cfg!(windows) {
            (
                r"E:\s\straenge\wf.schritt-s1",
                r"E:\proj",
                PathFlavor::Windows,
            )
        } else {
            ("/s/straenge/wf.schritt-s1", "/proj", PathFlavor::Posix)
        };
        let sp = Strangpfade {
            kopie: PathBuf::from(kopie),
            logisch: PathBuf::from(logisch),
            shell: false,
        };
        let p = |rel: &str| {
            rel.split('/')
                .fold(PathBuf::from(kopie), |p, t| p.join(t))
                .to_string_lossy()
                .into_owned()
        };
        let l = |rel: &str| {
            rel.split('/')
                .fold(PathBuf::from(logisch), |p, t| p.join(t))
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(
            umhaengen(&p("src/a.c"), &sp.kopie, &sp.logisch, flavor),
            Ok(l("src/a.c"))
        );
        assert_eq!(
            umhaengen(kopie, &sp.kopie, &sp.logisch, flavor),
            Ok(logisch.to_owned())
        );
        assert_eq!(sp.physisch(&l("src/a.c"), flavor), Ok(p("src/a.c")));
        // außerhalb: Hauptordner, andere Kopie, `..`, Vorsilbe
        let andere = if cfg!(windows) {
            r"E:\s\straenge\wf.schritt-s2\src\a.c"
        } else {
            "/s/straenge/wf.schritt-s2/src/a.c"
        };
        let vorsilbe = format!("{kopie}x{}a.c", std::path::MAIN_SEPARATOR);
        for aussen in [l("src/a.c"), andere.to_owned(), vorsilbe] {
            assert_eq!(
                umhaengen(&aussen, &sp.kopie, &sp.logisch, flavor),
                Err(AUSSERHALB.to_owned()),
                "{aussen}"
            );
        }
        let hoch = format!(
            "{}{}..{}a.c",
            kopie,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR
        );
        assert!(umhaengen(&hoch, &sp.kopie, &sp.logisch, flavor).is_err());
    }

    /// UW-7: Schreiben über die Hilfsdatei und Umbenennen; danach muss die Datei den erwarteten
    /// SHA-256 haben, sonst ist das ein Fehler (Gegenprobe „Hash-Prüfung nach dem Schreiben
    /// entfernt“). Eine fremde Hilfsdatei im Hauptordner bleibt unangetastet.
    #[test]
    fn schreiben_prueft_den_hash_danach() {
        let d = tempfile::tempdir().expect("tempdir");
        let w = d.path();
        assert_eq!(
            schreiben(w, "src/a.c", b"neu\n", &sha(b"neu\n"), true),
            Ok(())
        );
        assert_eq!(
            std::fs::read(w.join("src").join("a.c")).expect("a.c"),
            b"neu\n"
        );
        // Inhalt passt nicht zum erwarteten Hash: Fehler nach dem Schreiben
        let g = schreiben(w, "src/b.c", b"anders\n", &sha(b"erwartet\n"), true)
            .expect_err("Hash danach");
        assert!(g.contains("SHA-256 after writing differs"), "{g}");
        // fremde Hilfsdatei im Hauptordner: nicht überschrieben, nicht entfernt
        let hilf = w.join("src").join(".c.c.proxy-neu");
        std::fs::write(&hilf, b"fremd").expect("hilf");
        let g = schreiben(w, "src/c.c", b"x", &sha(b"x"), true).expect_err("fremd");
        assert!(g.contains("is not ours"), "{g}");
        assert_eq!(std::fs::read(&hilf).expect("hilf"), b"fremd");
        assert!(!w.join("src").join("c.c").exists());
        // in der Kopie gehört die Hilfsdatei dem Strang
        assert_eq!(schreiben(w, "src/c.c", b"x", &sha(b"x"), false), Ok(()));
        assert!(!hilf.exists());
    }
}
