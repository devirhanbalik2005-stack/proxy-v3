//! AP 4, Schritt 6b (Teil B, ADR-038): `proxy-goose bereiche` und `zugriff`.
//!
//! `bereiche` zeigt einem Menschen, was das Modell mit den jetzigen Einstellungen lesen und ändern
//! darf ([`crate::bereiche`]); es ändert nichts. `zugriff zeigen` nennt die Anfragen eines Auftrags,
//! `zugriff freigeben` und `zugriff ablehnen` entscheiden genau eine davon, benannt mit ihrem ganzen
//! SHA-256. Der Hash bindet Auftrag, Ordner oder Datei und die Aktion.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::{ApprovalStatus, Principal, WriteAccessRequest};
use serde_json::{json, Value};

use super::{ausgeben, lesend, mensch, noetig, optionen, vorhandene_db, wert};
use crate::bereiche::{Bereiche, Eigentum, Sperrart};
use crate::einstellungen::{self, Einstellungen, Zugriffsart};
use crate::projekt::zeige;

/// Größte Konfiguration des Brokers, die [`ermitteln`] liest.
const MAX_BROKER_KONFIG: u64 = 64 * 1024;

/// Die Bereiche zu den Einstellungen `e` aus der Datei `datei`; `None`: Das Modell bleibt in seinem
/// Projekt. Dem Proxy gehören alle Dateien, die die Einstellungen nennen, und jeder vollständige Pfad
/// in der Konfiguration des Brokers (Compiler, Arbeitsordner und Zustand der Sandbox).
pub(super) fn ermitteln(e: &Einstellungen, datei: &Path) -> Result<Option<Bereiche>, String> {
    let arbeitsordner = match (&e.zugriff, &e.arbeitsordner) {
        (Zugriffsart::Laufwerk, Some(a)) => a,
        _ => return Ok(None),
    };
    let programm = std::env::current_exe().map_err(|e| format!("Programmdatei: {e}"))?;
    let mut eigentum = Eigentum {
        dateien: vec![
            datei.to_path_buf(),
            e.event_store.clone(),
            e.modellprofil.clone(),
            e.broker.clone(),
            e.broker_konfig.clone(),
            e.pruefling.clone(),
        ],
        ordner: Vec::new(),
        gesperrt: e.gesperrt.clone(),
    };
    // Der Ordner für Einstellungen, auch wenn dieser Aufruf eine andere Datei nennt
    eigentum.dateien.extend(einstellungen::standardpfad());
    let mut konfig = String::new();
    std::fs::File::open(&e.broker_konfig)
        .and_then(|f| f.take(MAX_BROKER_KONFIG).read_to_string(&mut konfig))
        .map_err(|f| {
            format!(
                "Die Konfiguration des Brokers {} ist nicht lesbar ({f}). Ohne sie ist unklar, \
                 welche Ordner zur Sandbox gehören.",
                zeige(&e.broker_konfig)
            )
        })?;
    for p in pfade_der_konfiguration(&konfig) {
        if p.is_file() {
            eigentum.dateien.push(p);
        } else {
            eigentum.ordner.push(p);
        }
    }
    Bereiche::ermitteln(&programm, arbeitsordner, &eigentum).map(Some)
}

/// Jeder vollständige Pfad in den Werten von `text` (`name = wert`).
fn pfade_der_konfiguration(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter(|z| !z.trim_start().starts_with('#'))
        .filter_map(|z| z.split_once('='))
        .map(|(_, w)| PathBuf::from(w.trim().trim_matches('"')))
        .filter(|p| p.is_absolute())
        .collect()
}

/// `bereiche [--einstellungen <Datei>]`: nur lesen.
pub(super) fn bereiche(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["einstellungen"])?;
    let datei = einstellungen::ort(wert(&o, "einstellungen").map(Path::new))?;
    let e = einstellungen::lesen(Some(&datei))?;
    let t = match ermitteln(&e, &datei)? {
        Some(b) => bereiche_text(&b, e.arbeitsordner.as_deref()),
        None => format!(
            "Das Modell liest und ändert nur im Projekt des Auftrags{}.\nMehr erlaubt die Zeile \
             zugriff = laufwerk in {}.\n",
            match &e.arbeitsordner {
                Some(a) => format!(" (Projekte unter {})", zeige(a)),
                None => ", und dort nur in app, src und tests".to_owned(),
            },
            zeige(&datei)
        ),
    };
    write!(out, "{t}").map_err(|e| e.to_string())?;
    Ok(0)
}

fn bereiche_text(b: &Bereiche, arbeitsordner: Option<&Path>) -> String {
    let mut t = String::from("Das darf das Modell in einem Auftrag:\n");
    let mut zeile = |was: &str, wo: &str| t.push_str(&format!("  {was}: {wo}\n"));
    zeile(
        "lesen und ändern",
        &format!(
            "im Projekt des Auftrags{}",
            arbeitsordner.map_or_else(String::new, |a| format!(" (unter {})", zeige(a)))
        ),
    );
    zeile(
        "lesen, ändern nach Rückfrage",
        &format!("{}, je Ordner einmal", b.nach_rueckfrage()),
    );
    let weitere = b.nur_lesen();
    if !weitere.is_empty() {
        zeile("nur lesen", &weitere.join(", "));
    }
    t.push_str(
        "Eine Datei, die Programme starten kann (Skript, Makefile), fragt der Proxy überall einzeln \
         an.\nImmer gesperrt sind Netzlaufwerke, Zugangsdaten (Schlüssel, Passwörter, \
         Browserprofile), .git und diese Ordner:\n",
    );
    let alle = b.gesperrte();
    for art in [Sperrart::Proxy, Sperrart::System, Sperrart::Eigen] {
        let l: Vec<&str> = alle
            .iter()
            .filter(|(_, a)| *a == art)
            .map(|(p, _)| p.as_str())
            .collect();
        if !l.is_empty() {
            t.push_str(&format!("  {}:\n", art.name()));
            for p in l {
                t.push_str(&format!("    {p}\n"));
            }
        }
    }
    t
}

fn als_json(r: &WriteAccessRequest) -> Value {
    json!({
        "pfad": r.access.path,
        "art": if r.access.folder { "ordner" } else { "datei" },
        "datei": r.occasion.file,
        "schritt_task": r.occasion.step,
        "sha256": r.sha256,
        "status": r.status.as_str(),
    })
}

/// `zugriff zeigen --db --task`: alle Anfragen des Auftrags, älteste zuerst; nur lesen.
pub(super) fn zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let l = tm
        .write_access(noetig(&o, "task")?)
        .map_err(|e| e.to_string())?;
    ausgeben(out, &Value::Array(l.iter().map(als_json).collect()))?;
    Ok(0)
}

/// `zugriff freigeben|ablehnen --db --task --sha256 [--von]`: Entscheidung eines Menschen, nur einmal
/// und nur über eine offene Anfrage dieses Auftrags.
pub(super) fn entscheiden(args: &[String], frei: bool, out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let db = vorhandene_db(&o)?;
    let task = noetig(&o, "task")?;
    let sha = noetig(&o, "sha256")?;
    Sha256Hex::neu(sha).map_err(|_| format!("--sha256 {sha:?}: 64 lowercase hex digits"))?;
    let von = mensch(wert(&o, "von"))?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let tm = ablage.tm();
    let suchen = |tm: &proxy_tasks::TaskManager| {
        tm.write_access(task)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.sha256 == sha)
            .ok_or_else(|| format!("{task} hat keine Anfrage mit dem SHA-256 {sha}."))
    };
    let r = suchen(tm)?;
    if r.status != ApprovalStatus::Pending {
        return Err(format!(
            "Über diese Anfrage ist schon entschieden ({}).",
            r.status.as_str()
        ));
    }
    tm.decide(r.approval_id, frei, &Principal::User(von))
        .map_err(|e| e.to_string())?;
    ausgeben(out, &als_json(&suchen(tm)?))?;
    Ok(0)
}
