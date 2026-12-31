//! ADR-049: Arbeitskopie eines Auftrags mit Projekt-Shell: was hineinkommt, was sich darin geändert hat
//! und was davon ins Projekt übernommen wird.
//!
//! Es gibt **eine Kopie je Auftrag** (nicht je Schritt, anders als [`crate::strang`]), unter
//! `shell.kopie_basis` der Broker-Konfiguration. Jede Schritt-Sitzung arbeitet in ihrem Ordner `quelle`;
//! die Richtlinie entscheidet über den Pfad im Projekt ([`Strangpfade`]). Dort läuft auch jedes Kommando
//! der Shell, darum gilt für die Kopie: **Was darin liegt, ist nicht vertrauenswürdig.** Jeder Durchlauf
//! ([`aufnehmen`]) prüft jeden Eintrag neu.
//!
//! **Was aus der Kopie nie ins Projekt kommt:** Daten einer Versionsverwaltung und versteckte
//! Repositorys, Programme und Bauergebnisse (nach Endung und nach Inhalt), Ordner mit `CACHEDIR.TAG`
//! oder `CMakeCache.txt`. Lag ein Programm schon im Projekt, bleibt dessen Fassung.
//!
//! **Was die Prüfung anhält:** Links, Abzweigungen, harte Verweise, unzulässige Namen und Namen, die sich
//! nur in der Groß- und Kleinschreibung unterscheiden ([`Aufnahme::hindernisse`]).
//!
//! **Übernahme** ([`uebernehmen`]): erst die Liste, dann die Prüfung genau dieser Dateien in einer
//! frischen Kopie, dann (nur bei Baudateien, Skripten und Löschungen) die Zustimmung des Menschen zu genau
//! dieser Liste, dann genau diese Dateien. Alles hängt an SHA-256. Hat sich das Projekt inzwischen geändert,
//! wird die Kopie aufgefrischt und neu geprüft, oder es ist ein Konflikt; dann wird nichts geschrieben.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proxy_policy::fs::{is_link, FsCheck};
use proxy_policy::path::{canonicalize, PathFlavor};
use proxy_sandbox::projektkopie::Projektkopie;
use proxy_sandbox::protokoll::JobId;
use proxy_sandbox::shelllauf::ShellOrt;
use proxy_tasks::{ApprovalStatus, Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::strang::{
    self, basis_ablegen, basis_lesen, doppelte_namen, fehler, hash_unter, lesen, lesen_erlaubt,
    name_pruefen, schreiben, sha, text, Basis, Strangpfade, EREIGNIS_UEBERNAHME,
    MAX_AUFFRISCHUNGEN, MAX_BYTES, MAX_DATEIEN, VERSIONSVERWALTUNG, WERKZEUG_UEBERNAHME,
};
use crate::Bridge;

/// Ereignis am Auftrag: Kopie `angelegt`, `auffrischung` oder `entfernt` (`art`).
pub const EREIGNIS_KOPIE: &str = "goose.shellkopie";
/// Dateien, die einen Ordner als Bauausgabe ausweisen.
const BAUAUSGABE: [&str; 2] = ["CACHEDIR.TAG", "CMakeCache.txt"];
/// Endungen von Programmen und Bauergebnissen.
const PROGRAMME: &[&str] = &[
    "exe", "dll", "com", "scr", "pif", "cpl", "ocx", "sys", "drv", "msi", "so", "dylib", "o",
    "obj", "a", "lib", "rlib", "rmeta", "pdb", "ilk", "exp", "pch", "gch",
];
/// Dateien, die zusätzlich zu [`crate::startwirkung`] erst nach einer Zustimmung ins Projekt kommen: Sie
/// können ein fremdes Programm als Compiler nennen.
const WEITERE_BAUDATEIEN: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];

const GRUND_GIT: &str = "version control data";
const GRUND_PROGRAMM: &str = "program or build result";

// ---------------------------------------------------------------------------------------------
// Durchlauf

/// Was in der Kopie liegt, aus der Sicht des Projekts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aufnahme {
    /// Dateien, die das Projekt nach der Übernahme hätte (Name mit `/` → SHA-256).
    pub dateien: Basis,
    /// Was nie übernommen wird, mit Grund.
    pub ausgelassen: BTreeMap<String, String>,
    /// Was die Prüfung und die Übernahme anhält.
    pub hindernisse: Vec<String>,
}

struct Gang<'a> {
    /// `None`: Durchlauf des Projekts.
    basis: Option<&'a Basis>,
    dateien: Vec<strang::Eintrag>,
    ausgelassen: BTreeMap<String, String>,
    hindernisse: Vec<String>,
}

fn unter<'a>(basis: &'a Basis, ordner: &str) -> Option<&'a String> {
    let anfang = format!("{ordner}/");
    basis
        .range(anfang.clone()..)
        .next()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with(&anfang))
}

impl Gang<'_> {
    fn laufen(&mut self, wurzel: &Path) -> Result<(), String> {
        let md = std::fs::symlink_metadata(wurzel).map_err(|e| format!("{wurzel:?}: {e}"))?;
        if is_link(&md) || !md.is_dir() {
            return Err(format!("{wurzel:?} is a link or not a directory"));
        }
        let mut offen = vec![(String::new(), wurzel.to_path_buf())];
        let mut gesehen = 0usize;
        while let Some((rel_ordner, ordner)) = offen.pop() {
            let mut namen = Vec::new();
            for e in std::fs::read_dir(&ordner).map_err(|e| format!("{rel_ordner:?}: {e}"))? {
                match e.map_err(fehler)?.file_name().into_string() {
                    Ok(n) => namen.push(n),
                    Err(n) => self
                        .hindernisse
                        .push(format!("{rel_ordner}/{n:?}: name is not valid Unicode")),
                }
            }
            namen.sort();
            if self.auslassen(&rel_ordner, &namen) {
                continue;
            }
            if let Some((a, b)) = doppelte_namen(&namen, self.basis.is_some() || strang::FALTUNG) {
                self.hindernisse.push(format!(
                    "{a:?} and {b:?} in {rel_ordner:?} differ only in upper/lower case"
                ));
            }
            for name in namen {
                gesehen += 1;
                if gesehen > 4 * MAX_DATEIEN {
                    return Err(format!("more than {} entries", 4 * MAX_DATEIEN));
                }
                let rel = if rel_ordner.is_empty() {
                    name.clone()
                } else {
                    format!("{rel_ordner}/{name}")
                };
                let pfad = ordner.join(&name);
                let md = match std::fs::symlink_metadata(&pfad) {
                    Ok(md) => md,
                    Err(e) => {
                        self.hindernisse.push(format!("{rel}: {e}"));
                        continue;
                    }
                };
                if is_link(&md) {
                    self.hindernisse
                        .push(format!("{rel} is a link or junction"));
                } else if VERSIONSVERWALTUNG
                    .contains(&crate::startwirkung::schluessel(&name).as_str())
                {
                    if self.basis.is_some() {
                        self.ausgelassen.insert(rel, GRUND_GIT.to_owned());
                    }
                } else if let Err(g) = name_pruefen(&name) {
                    self.hindernisse.push(format!("{rel}: {g}"));
                } else if md.is_dir() {
                    offen.push((rel, pfad));
                } else if md.is_file() {
                    self.dateien.push(strang::Eintrag { rel, pfad });
                    if self.dateien.len() > MAX_DATEIEN {
                        return Err(format!("more than {MAX_DATEIEN} files"));
                    }
                } else {
                    self.hindernisse
                        .push(format!("{rel} is not a regular file"));
                }
            }
        }
        self.dateien.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(())
    }

    /// Ordner, die als Ganzes keine Projektdateien enthalten. Liegt darunter eine Datei des Projekts, gilt
    /// das nicht: Eine Marke darin darf sie nicht verschwinden lassen.
    fn auslassen(&mut self, rel: &str, namen: &[String]) -> bool {
        if rel.is_empty() {
            return false;
        }
        let hat = |n: &str| namen.iter().any(|x| x.eq_ignore_ascii_case(n));
        let git = hat("HEAD") && hat("objects") && hat("refs");
        if !git && !BAUAUSGABE.iter().any(|n| hat(n)) {
            return false;
        }
        if let Some(d) = self.basis.and_then(|b| unter(b, rel)) {
            if git {
                self.hindernisse.push(format!(
                    "{rel} looks like a Git repository but contains {d}"
                ));
            }
            return false;
        }
        if git && self.basis.is_some() {
            self.ausgelassen
                .insert(rel.to_owned(), GRUND_GIT.to_owned());
        }
        true
    }
}

/// Programm oder Bauergebnis, nach Endung oder nach Inhalt.
fn ist_programm(rel: &str, inhalt: &[u8]) -> bool {
    let name = crate::startwirkung::schluessel(rel.rsplit('/').next().unwrap_or(rel));
    let kopf = &inhalt[..inhalt.len().min(1024)];
    name.rsplit_once('.')
        .is_some_and(|(_, e)| PROGRAMME.contains(&e))
        || inhalt.starts_with(b"\x7fELF")
        || (inhalt.starts_with(b"MZ") && kopf.contains(&0))
}

/// Prüft jeden Eintrag unter `quelle` gegen die Basis der Kopie (siehe Modul). `Err`: nicht lesbar oder zu
/// groß.
pub fn aufnehmen(quelle: &Path, basis: &Basis) -> Result<Aufnahme, String> {
    aufnehmen_mit(quelle, basis, |_, _| {})
}

fn aufnehmen_mit(
    quelle: &Path,
    basis: &Basis,
    mut nehmen: impl FnMut(&str, Vec<u8>),
) -> Result<Aufnahme, String> {
    let mut g = Gang {
        basis: Some(basis),
        dateien: Vec::new(),
        ausgelassen: BTreeMap::new(),
        hindernisse: Vec::new(),
    };
    g.laufen(quelle)?;
    let mut dateien = Basis::new();
    let mut summe = 0u64;
    for e in g.dateien {
        let vorher = basis.get(&e.rel);
        let endung = ist_programm(&e.rel, &[]);
        if endung && vorher.is_none() {
            // Nicht einmal lesen: Bauergebnisse können groß sein
            g.ausgelassen.insert(e.rel, GRUND_PROGRAMM.to_owned());
            continue;
        }
        let inhalt = match lesen(&e.pfad, &e.rel, MAX_BYTES) {
            Ok(b) => b,
            Err(x) => {
                g.hindernisse.push(x);
                continue;
            }
        };
        let h = sha(&inhalt);
        if vorher != Some(&h) && ist_programm(&e.rel, &inhalt) {
            g.ausgelassen.insert(e.rel, GRUND_PROGRAMM.to_owned());
            continue;
        }
        summe += inhalt.len() as u64;
        if summe > MAX_BYTES {
            return Err(format!(
                "the files are larger than {} MiB",
                MAX_BYTES / (1024 * 1024)
            ));
        }
        nehmen(&e.rel, inhalt);
        dateien.insert(e.rel, h);
    }
    // Ein Programm des Projekts bleibt, wie es dort ist
    for (rel, h) in basis {
        if !dateien.contains_key(rel) && ist_programm(rel, &[]) {
            dateien.insert(rel.clone(), h.clone());
        }
    }
    Ok(Aufnahme {
        dateien,
        ausgelassen: g.ausgelassen,
        hindernisse: g.hindernisse,
    })
}

// ---------------------------------------------------------------------------------------------
// Liste der Änderungen

/// Eine Änderung am Projekt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aenderung {
    pub pfad: String,
    /// `None`: neu.
    pub vorher: Option<String>,
    /// `None`: gelöscht.
    pub nachher: Option<String>,
    /// Nur mit Zustimmung des Menschen: `startwirkung`, `skript` oder `geloescht`.
    pub frage: Option<&'static str>,
}

impl Aenderung {
    pub fn art(&self) -> &'static str {
        match (&self.vorher, &self.nachher) {
            (None, _) => "neu",
            (_, None) => "geloescht",
            _ => "geaendert",
        }
    }

    pub(crate) fn als_json(&self) -> Value {
        json!({ "pfad": self.pfad, "art": self.art(), "vorher": self.vorher,
                "nachher": self.nachher, "frage": self.frage })
    }
}

fn im(ordner: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(ordner.to_path_buf(), |p, t| p.join(t))
}

/// Unterschied zwischen Projekt (`basis`) und Kopie, nach Namen sortiert, Löschungen zuerst (damit eine
/// geänderte Schreibweise nicht die neue Datei löscht).
pub fn aenderungen(quelle: &Path, projekt: &Path, basis: &Basis, a: &Aufnahme) -> Vec<Aenderung> {
    let startwirkung = |rel: &str| {
        let name = crate::startwirkung::schluessel(rel.rsplit('/').next().unwrap_or(rel));
        WEITERE_BAUDATEIEN.contains(&name.as_str())
            || canonicalize(
                &format!("C:\\{}", rel.replace('/', "\\")),
                PathFlavor::Windows,
            )
            .map_or(true, |p| {
                crate::startwirkung::name_gesperrt(&p, false).is_some()
            })
    };
    let skript = |rel: &str| {
        [quelle, projekt]
            .iter()
            .any(|o| crate::startwirkung::vorhandenes_skript(&im(o, rel)))
    };
    let mut aus: Vec<Aenderung> = basis
        .iter()
        .filter(|(r, _)| !a.dateien.contains_key(*r))
        .map(|(r, h)| Aenderung {
            pfad: r.clone(),
            vorher: Some(h.clone()),
            nachher: None,
            frage: Some("geloescht"),
        })
        .collect();
    for (rel, h) in &a.dateien {
        let vorher = basis.get(rel);
        if vorher == Some(h) {
            continue;
        }
        aus.push(Aenderung {
            pfad: rel.clone(),
            vorher: vorher.cloned(),
            nachher: Some(h.clone()),
            frage: if startwirkung(rel) {
                Some("startwirkung")
            } else if skript(rel) {
                Some("skript")
            } else {
                None
            },
        });
    }
    aus
}

// ---------------------------------------------------------------------------------------------
// Stand aus dem Event Store

/// Die Kopie eines Auftrags, nur aus seinen Ereignissen gelesen.
#[derive(Debug, Clone, PartialEq)]
pub struct Stand {
    pub kopie: Projektkopie,
    pub logisch: PathBuf,
    pub basis_sha: String,
    pub auffrischungen: u32,
    pub entfernt: bool,
    /// Letzte Übernahme, wie bei [`strang::Strangstand`].
    pub beginn: Option<Value>,
    pub ende: Option<Value>,
}

impl Stand {
    pub fn pfade(&self) -> Strangpfade {
        Strangpfade {
            kopie: self.kopie.quelle(),
            logisch: self.logisch.clone(),
            shell: true,
        }
    }
}

/// Die Kopie des Auftrags `wf`, falls es eine gibt oder gab.
pub fn stand(tm: &TaskManager, wf: &str) -> Result<Option<Stand>, String> {
    let mut s: Option<Stand> = None;
    for e in tm.store().task_events(wf).map_err(fehler)? {
        if e.kind != EREIGNIS_KOPIE && e.kind != EREIGNIS_UEBERNAHME {
            continue;
        }
        let p = e.payload_value().map_err(fehler)?;
        let feld = |n: &str| p[n].as_str().unwrap_or_default().to_owned();
        match (e.kind.as_str(), p["art"].as_str().unwrap_or_default()) {
            (EREIGNIS_KOPIE, "angelegt") => {
                s = Some(Stand {
                    kopie: Projektkopie {
                        id: JobId::neu(&feld("kopie_id")).map_err(fehler)?,
                        ordner: PathBuf::from(feld("ordner")),
                    },
                    logisch: PathBuf::from(feld("logisch")),
                    basis_sha: feld("basis"),
                    auffrischungen: 0,
                    entfernt: false,
                    beginn: None,
                    ende: None,
                })
            }
            (EREIGNIS_KOPIE, "auffrischung") => {
                if let Some(x) = s.as_mut() {
                    x.basis_sha = feld("basis");
                    x.auffrischungen += 1;
                }
            }
            (EREIGNIS_KOPIE, "entfernt") => {
                if let Some(x) = s.as_mut() {
                    x.entfernt = true;
                }
            }
            (_, "beginn") => {
                if let Some(x) = s.as_mut() {
                    x.beginn = Some(p);
                    x.ende = None;
                }
            }
            (_, "ende") => {
                if let Some(x) = s.as_mut() {
                    x.ende = Some(p);
                }
            }
            // Nach einem Konflikt beginnt die nächste Übernahme von vorn: Was schon im Projekt steht,
            // ist dann neue Basis
            (_, "konflikt") => {
                if let Some(x) = s.as_mut() {
                    x.beginn = None;
                }
            }
            _ => {}
        }
    }
    Ok(s)
}

/// Gehört der Auftrag `wf` zur Projekt-Shell (gleich, wie über sie entschieden wurde)?
pub fn mit_shell(tm: &TaskManager, wf: &str) -> Result<bool, String> {
    Ok(tm.shell_grant(wf).map_err(fehler)?.is_some())
}

/// Pfade für eine Sitzung, die in der Kopie ihres Auftrags arbeitet.
pub(crate) fn pfade_der_sitzung(tm: &TaskManager, s: &Sitzung) -> Option<Strangpfade> {
    let wf = crate::dateien::auftrag_von(tm, &s.task_id).ok()?;
    let st = stand(tm, &wf).ok()??;
    (!st.entfernt && st.kopie.quelle() == s.arbeitsordner).then(|| st.pfade())
}

// ---------------------------------------------------------------------------------------------
// Anlegen und Entfernen

/// Lesbare Dateien des Projekts (jede Leseentscheidung festgehalten), ohne Bauausgaben und Daten der
/// Versionsverwaltung; `nehmen` bekommt Name und Inhalt. Ergebnis: Stand und Zahl der gesperrten Dateien.
fn projektstand<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    tm: &mut TaskManager,
    vorlage: &Sitzung,
    goose: &Value,
    mut nehmen: impl FnMut(&str, Vec<u8>),
) -> Result<(Basis, usize), String> {
    let mut g = Gang {
        basis: None,
        dateien: Vec::new(),
        ausgelassen: BTreeMap::new(),
        hindernisse: Vec::new(),
    };
    g.laufen(&vorlage.arbeitsordner)?;
    if let Some(h) = g.hindernisse.first() {
        return Err(format!("the project cannot be copied: {h}"));
    }
    let (mut aus, mut summe, mut gesperrt) = (Basis::new(), 0u64, 0usize);
    for e in g.dateien {
        if !lesen_erlaubt(bridge, tm, vorlage, goose, &e)? {
            gesperrt += 1;
            continue;
        }
        let b = lesen(&e.pfad, &e.rel, MAX_BYTES - summe)?;
        summe += b.len() as u64;
        aus.insert(e.rel.clone(), sha(&b));
        nehmen(&e.rel, b);
    }
    Ok((aus, gesperrt))
}

/// Die Kopie des Auftrags `wf`; legt sie beim ersten Schritt an. `vorlage`: Sitzung des Schritts mit dem
/// Projektordner als Arbeitsordner.
pub fn bereitstellen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    wf: &str,
    vorlage: &Sitzung,
    ort: &ShellOrt,
) -> Result<Strangpfade, String> {
    bridge
        .mit_ablage(|a| {
            let store = strang::absolut(a.ordner())?;
            let tm = a.tm();
            if let Some(st) = stand(tm, wf)?.filter(|s| !s.entfernt) {
                if st.logisch != vorlage.arbeitsordner {
                    return Err("the working copy belongs to another project folder".into());
                }
                if !st.kopie.quelle().is_dir() {
                    return Err(format!(
                        "the working copy {:?} of this task is gone; what was changed in it is lost",
                        st.kopie.ordner
                    ));
                }
                return Ok(st.pfade());
            }
            let goose = json!({ "werkzeug": strang::WERKZEUG });
            let mut dateien = Vec::new();
            let (basis, ausgelassen) = projektstand(bridge, tm, vorlage, &goose, |rel, b| {
                dateien.push((rel.to_owned(), b))
            })?;
            let kopie = Projektkopie::mit(&ort.kopie_basis, &dateien)?;
            let festgehalten = basis_ablegen(&store, tm, wf, &basis).and_then(|basis_sha| {
                tm.record_goose(
                    wf,
                    EREIGNIS_KOPIE,
                    json!({
                        "art": "angelegt",
                        "kopie_id": kopie.id.as_str(),
                        "ordner": text(&kopie.ordner)?,
                        "logisch": text(&vorlage.arbeitsordner)?,
                        "basis": basis_sha,
                        "dateien": basis.len(),
                        "ausgelassen": ausgelassen,
                    }),
                    &Principal::System,
                )
                .map_err(fehler)
            });
            if let Err(g) = festgehalten {
                let _ = kopie.entfernen();
                return Err(g);
            }
            Ok(Strangpfade {
                kopie: kopie.quelle(),
                logisch: vorlage.arbeitsordner.clone(),
                shell: true,
            })
        })
        .ok_or("event store not available")?
}

/// Entfernt die Kopie des Auftrags. Gelingt es nicht, steht der Grund im Ereignis und im Bericht.
pub fn aufraeumen(tm: &mut TaskManager, wf: &str) -> Result<(), String> {
    let Some(st) = stand(tm, wf)?.filter(|s| !s.entfernt) else {
        return Ok(());
    };
    let rest = st.kopie.entfernen().err();
    tm.record_goose(
        wf,
        EREIGNIS_KOPIE,
        json!({ "art": "entfernt", "ordner": text(&st.kopie.ordner)?, "rest": rest }),
        &Principal::System,
    )
    .map(|_| ())
    .map_err(fehler)
}

// ---------------------------------------------------------------------------------------------
// Prüfen

/// Dateien mit Namen und Inhalt.
pub(crate) type Dateien = Vec<(String, Vec<u8>)>;

/// Die Dateien, die das Projekt nach der Übernahme hätte, mit Inhalt: Sie prüft das Prüfkommando.
pub(crate) fn pruefdateien(store: &Path, st: &Stand) -> Result<(Dateien, Aufnahme), String> {
    let basis = basis_lesen(store, &st.basis_sha)?;
    let mut dateien = Vec::new();
    let a = aufnehmen_mit(&st.kopie.quelle(), &basis, |rel, b| {
        dateien.push((rel.to_owned(), b))
    })?;
    if !a.hindernisse.is_empty() {
        return Err(format!(
            "the working copy contains entries that cannot be used: {}. Remove or rename them",
            crate::pruefung::aufzaehlung(&a.hindernisse)
        ));
    }
    let da: BTreeSet<&String> = dateien.iter().map(|(r, _)| r).collect();
    let fehlen: Vec<String> = a
        .dateien
        .keys()
        .filter(|r| !da.contains(r))
        .cloned()
        .collect();
    drop(da);
    for rel in fehlen {
        let b = lesen(&im(&st.logisch, &rel), &rel, MAX_BYTES)?;
        if a.dateien.get(&rel) != Some(&sha(&b)) {
            return Err(format!("{rel} changed in the project"));
        }
        dateien.push((rel, b));
    }
    dateien.sort_by(|x, y| x.0.cmp(&y.0));
    Ok((dateien, a))
}

/// Dateien der Kopie mit SHA-256, so weit sie lesbar sind, für den Vergleich vor und nach einem Kommando.
pub(crate) fn schnappschuss(store: &Path, st: &Stand) -> Result<Aufnahme, String> {
    aufnehmen(&st.kopie.quelle(), &basis_lesen(store, &st.basis_sha)?)
}

/// Hält fest, welche Dateien ein Kommando der Shell geändert hat, wie bei `write` und `edit`.
pub(crate) fn aenderungen_festhalten(
    tm: &mut TaskManager,
    task: &str,
    st: &Stand,
    vorher: &Basis,
    nachher: &Basis,
    goose: &Value,
) -> Result<(), String> {
    let mut ereignisse: Vec<(&str, Value)> = Vec::new();
    for (rel, h) in nachher {
        if vorher.get(rel) != Some(h) {
            ereignisse.push((
                crate::aenderungen::EREIGNIS_GEAENDERT,
                json!({ "datei": rel, "werkzeug": goose["werkzeug"], "neu": !vorher.contains_key(rel),
                        "pfad": im(&st.logisch, rel), "sha256": h, "goose": goose }),
            ));
        }
    }
    for rel in vorher.keys().filter(|r| !nachher.contains_key(*r)) {
        ereignisse.push((
            crate::dateien::EREIGNIS_GELOESCHT,
            json!({ "datei": rel, "sha256": vorher[rel], "goose": goose }),
        ));
    }
    tm.atomic(|t| {
        for (art, p) in ereignisse {
            t.record_goose(task, art, p, &Principal::System)?;
        }
        Ok(())
    })
    .map_err(|e| format!("changed files not recorded: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Anzeige für den Menschen

/// Was an einer Datei der vorgelegten Liste neu ist, Zeile für Zeile. `Err`: Projekt oder Kopie haben nicht
/// mehr den Inhalt, den die Liste nennt; dann gibt es nichts zu entscheiden.
pub(crate) fn unterschied(st: &Stand, d: &Value) -> Result<Vec<String>, String> {
    let rel = d["pfad"].as_str().ok_or("the list names no file")?;
    let seite = |ordner: &Path, feld: &str| -> Result<Vec<u8>, String> {
        let Some(h) = d[feld].as_str() else {
            return Ok(Vec::new());
        };
        lesen(&im(ordner, rel), rel, MAX_BYTES)
            .ok()
            .filter(|b| sha(b) == h)
            .ok_or_else(|| format!("{rel} changed since the list was made"))
    };
    if d["vorher"].is_null() && im(&st.logisch, rel).symlink_metadata().is_ok() {
        return Err(format!("{rel} exists in the project by now"));
    }
    let alt = seite(&st.logisch, "vorher")?;
    let neu = seite(&st.kopie.quelle(), "nachher")?;
    Ok(
        match (std::str::from_utf8(&alt), std::str::from_utf8(&neu)) {
            (Ok(a), Ok(n)) if !a.contains('\0') && !n.contains('\0') => {
                crate::zeilen::unterschied(a, n)
            }
            _ => vec![format!(
                "kein Text: vorher {} Bytes, nachher {} Bytes",
                alt.len(),
                neu.len()
            )],
        },
    )
}

/// Was die Übernahme des Auftrags `wf` ins Projekt geschrieben hat; `None`: noch nichts, oder nicht
/// vollständig.
pub(crate) fn uebernommen(tm: &TaskManager, wf: &str) -> Result<Option<Value>, String> {
    Ok(stand(tm, wf)?.and_then(|s| s.ende.and(s.beginn)))
}

/// Grund des letzten Konflikts, wenn danach keine Übernahme mehr begann.
pub(crate) fn letzter_konflikt(tm: &TaskManager, wf: &str) -> Result<Option<String>, String> {
    for e in tm.store().task_events(wf).map_err(fehler)?.iter().rev() {
        if e.kind == EREIGNIS_UEBERNAHME {
            let p = e.payload_value().map_err(fehler)?;
            return Ok((p["art"] == "konflikt")
                .then(|| p["grund"].as_str().unwrap_or_default().to_owned()));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------------
// Übernahme

/// Ergebnis von [`uebernehmen`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uebernahme {
    /// Im Projekt; Nachweise `<prüf-task>:<dateistand>` je Rezept für genau diesen Stand.
    Uebernommen {
        dateien: Vec<String>,
        nachweise: Vec<String>,
    },
    /// Der Mensch muss der Liste zustimmen (oder hat sie abgelehnt); nichts wurde geschrieben.
    Frage { sha256: String, abgelehnt: bool },
    /// Nichts wurde geschrieben, der Auftrag ist `BLOCKED`.
    Konflikt { grund: String },
}

impl Uebernahme {
    pub fn als_json(&self) -> Value {
        match self {
            Uebernahme::Uebernommen { dateien, nachweise } => {
                json!({ "ergebnis": "uebernommen", "dateien": dateien, "nachweise": nachweise })
            }
            Uebernahme::Frage { sha256, abgelehnt } => json!({
                "ergebnis": if *abgelehnt { "abgelehnt" } else { "frage" }, "sha256": sha256 }),
            Uebernahme::Konflikt { grund } => json!({ "ergebnis": "konflikt", "grund": grund }),
        }
    }
}

fn konflikt(tm: &mut TaskManager, wf: &str, grund: String) -> Result<Uebernahme, String> {
    let sys = Principal::System;
    tm.atomic(|t| {
        t.record_goose(
            wf,
            EREIGNIS_UEBERNAHME,
            json!({ "art": "konflikt", "grund": grund }),
            &sys,
        )?;
        if t.get(wf)?.state == TaskState::Running {
            t.transition(
                wf,
                TaskState::Blocked,
                TransitionInput {
                    reason: format!(
                        "proxy-goose schritt: nothing was taken over from the working copy \
                         ({grund}); a human decides"
                    ),
                    ..Default::default()
                },
                &sys,
            )?;
        }
        Ok(())
    })
    .map_err(|e| format!("conflict of {wf} not recorded: {e}"))?;
    Ok(Uebernahme::Konflikt { grund })
}

/// Übernimmt die Änderungen des Auftrags `wf` ins Projekt (siehe Modul). `pruefen` liefert die Nachweise
/// für genau die übergebenen Dateien: vorhandene, oder es zieht einen Prüflauf; `Err`: nicht bestanden.
/// `vorlage`: Sitzung am Auftrag mit dem Projektordner als Arbeitsordner.
pub(crate) fn uebernehmen<F: FsCheck + Send + Sync + 'static>(
    bridge: &Bridge<F>,
    store: &Path,
    tm: &mut TaskManager,
    vorlage: &Sitzung,
    pruefen: impl FnOnce(&mut TaskManager, &Stand, &[(String, Vec<u8>)]) -> Result<Vec<String>, String>,
) -> Result<Uebernahme, String> {
    let wf = vorlage.task_id.as_str();
    let mut st = stand(tm, wf)?.ok_or("this task has no working copy")?;
    if let Some(b) = st.beginn.clone() {
        return fortsetzen(tm, wf, &st, &b);
    }
    if st.entfernt {
        return Err("the working copy of this task was removed".into());
    }
    let goose = json!({ "werkzeug": WERKZEUG_UEBERNAHME });
    let projekt = match projektstand(bridge, tm, vorlage, &goose, |_, _| {}) {
        Ok((p, _)) => p,
        Err(g) => return konflikt(tm, wf, g),
    };
    let mut basis = basis_lesen(store, &st.basis_sha)?;
    if projekt != basis {
        if let Err(g) = auffrischen(store, tm, wf, &st, &basis, &projekt) {
            return konflikt(tm, wf, g);
        }
        st = stand(tm, wf)?.ok_or("this task has no working copy")?;
        basis = projekt;
    }
    let (dateien, aufnahme) = match pruefdateien(store, &st) {
        Ok(x) => x,
        Err(g) => return konflikt(tm, wf, g),
    };
    let liste = aenderungen(&st.kopie.quelle(), &st.logisch, &basis, &aufnahme);
    let nachweise = match pruefen(tm, &st, &dateien) {
        Ok(n) => n,
        Err(g) => return konflikt(tm, wf, format!("the check of the files did not pass: {g}")),
    };
    let als_json = Value::Array(liste.iter().map(Aenderung::als_json).collect());
    if liste.iter().any(|a| a.frage.is_some()) {
        let a = tm
            .request_takeover(wf, &als_json, &Principal::System)
            .map_err(fehler)?;
        if a.status != ApprovalStatus::Granted {
            return Ok(Uebernahme::Frage {
                sha256: proxy_tasks::takeover_sha256(wf, &als_json),
                abgelehnt: a.status != ApprovalStatus::Pending,
            });
        }
    }
    for a in &liste {
        let physisch = im(&st.kopie.quelle(), &a.pfad);
        let (ok, grund) = strang::schreiben_erlaubt(
            bridge,
            tm,
            vorlage,
            &goose,
            &a.pfad,
            Some(text(&physisch)?),
        )?;
        if !ok {
            let g = format!(
                "writing {} into the project is not allowed ({grund})",
                a.pfad
            );
            return konflikt(tm, wf, g);
        }
    }
    // Alter Inhalt gelöschter Dateien, solange er noch da ist
    let mut kopien = serde_json::Map::new();
    for a in liste.iter().filter(|a| a.nachher.is_none()) {
        let alt = lesen(&im(&st.logisch, &a.pfad), &a.pfad, MAX_BYTES)?;
        let kopie = String::from_utf8(alt).ok().and_then(|t| {
            let max = crate::artefakte::MAX_JE_TASK_BYTES;
            crate::artefakte::ablegen(store, tm, wf, &t, &goose, max).ok()
        });
        kopien.insert(a.pfad.clone(), json!(kopie.map(|k| k.sha256)));
    }
    let beginn = json!({ "art": "beginn", "dateien": als_json, "nachweise": nachweise,
                         "basis": st.basis_sha, "kopien": kopien,
                         "ausgelassen": aufnahme.ausgelassen });
    tm.record_goose(wf, EREIGNIS_UEBERNAHME, beginn.clone(), &Principal::System)
        .map_err(fehler)?;
    fortsetzen(tm, wf, &st, &beginn)
}

/// Überträgt Änderungen des Projekts seit der Basis in die Kopie. `Err`: Beide Seiten änderten dieselbe
/// Datei, oder es geschah zu oft.
fn auffrischen(
    store: &Path,
    tm: &mut TaskManager,
    wf: &str,
    st: &Stand,
    basis: &Basis,
    projekt: &Basis,
) -> Result<(), String> {
    let kopie = aufnehmen(&st.kopie.quelle(), basis)?.dateien;
    let alle: BTreeSet<&String> = basis.keys().chain(projekt.keys()).collect();
    let neu: Vec<&String> = alle
        .into_iter()
        .filter(|r| basis.get(*r) != projekt.get(*r) && kopie.get(*r) != projekt.get(*r))
        .collect();
    let doppelt: Vec<&&String> = neu
        .iter()
        .filter(|r| kopie.get(**r) != basis.get(**r))
        .collect();
    if !doppelt.is_empty() {
        return Err(format!(
            "changed in the working copy and in the project: {}",
            crate::pruefung::aufzaehlung(&doppelt)
        ));
    }
    if st.auffrischungen >= MAX_AUFFRISCHUNGEN {
        return Err(format!(
            "the project changed again after {MAX_AUFFRISCHUNGEN} refreshes of the working copy"
        ));
    }
    for rel in &neu {
        let ziel = im(&st.kopie.quelle(), rel);
        match projekt.get(*rel) {
            Some(h) => {
                let inhalt = lesen(&im(&st.logisch, rel), rel, MAX_BYTES)?;
                if sha(&inhalt) != *h {
                    return Err(format!("{rel} is changing in the project right now"));
                }
                schreiben(&st.kopie.quelle(), rel, &inhalt, h, false)?;
            }
            None => std::fs::remove_file(&ziel).map_err(|e| format!("{rel}: {e}"))?,
        }
    }
    let basis_sha = basis_ablegen(store, tm, wf, projekt)?;
    tm.record_goose(
        wf,
        EREIGNIS_KOPIE,
        json!({ "art": "auffrischung", "basis": basis_sha, "dateien": neu }),
        &Principal::System,
    )
    .map(|_| ())
    .map_err(fehler)
}

/// Schreibt, was `beginn` nennt; auch nach einem Abbruch dazwischen. Jede Datei hat im Projekt noch den
/// alten oder schon den neuen Inhalt, sonst ist es ein Konflikt.
fn fortsetzen(
    tm: &mut TaskManager,
    wf: &str,
    st: &Stand,
    beginn: &Value,
) -> Result<Uebernahme, String> {
    let malformed = || format!("{EREIGNIS_UEBERNAHME} of {wf} is malformed");
    let nachweise: Vec<String> =
        serde_json::from_value(beginn["nachweise"].clone()).map_err(|_| malformed())?;
    let mut offen = Vec::new();
    let mut dateien = Vec::new();
    for d in beginn["dateien"].as_array().ok_or_else(malformed)? {
        let rel = d["pfad"].as_str().ok_or_else(malformed)?;
        let feld = |n: &str| d[n].as_str().map(str::to_owned);
        dateien.push(rel.to_owned());
        offen.push((rel.to_owned(), feld("vorher"), feld("nachher")));
    }
    if st.ende.is_some() {
        return Ok(Uebernahme::Uebernommen { dateien, nachweise });
    }
    // Erst alles prüfen und lesen, dann schreiben
    let mut plan = Vec::new();
    for (rel, vorher, nachher) in offen {
        let ist = match hash_unter(&st.logisch, &rel) {
            Ok(h) => h,
            Err(g) => return konflikt(tm, wf, g),
        };
        if ist == nachher {
            continue;
        }
        if ist != vorher {
            return konflikt(
                tm,
                wf,
                format!("{rel} changed in the project before the takeover"),
            );
        }
        let inhalt = match &nachher {
            None => None,
            Some(h) => match lesen(&im(&st.kopie.quelle(), &rel), &rel, MAX_BYTES) {
                Ok(b) if sha(&b) == *h => Some((b, h.clone())),
                Ok(_) => {
                    return konflikt(
                        tm,
                        wf,
                        format!("{rel} changed in the working copy after the check"),
                    )
                }
                Err(g) => return konflikt(tm, wf, g),
            },
        };
        plan.push((rel, inhalt));
    }
    for (rel, inhalt) in plan {
        match inhalt {
            Some((b, h)) => schreiben(&st.logisch, &rel, &b, &h, true)?,
            None => std::fs::remove_file(im(&st.logisch, &rel))
                .map_err(|e| format!("{rel} not deleted: {e}"))?,
        }
    }
    tm.record_goose(
        wf,
        EREIGNIS_UEBERNAHME,
        json!({ "art": "ende", "nachweise": nachweise }),
        &Principal::System,
    )
    .map_err(fehler)?;
    Ok(Uebernahme::Uebernommen { dateien, nachweise })
}
