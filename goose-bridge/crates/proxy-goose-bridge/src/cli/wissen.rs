//! AP 4.J-b, J-V7 (Spezifikation Abschnitt 3.4, ADR-027): Befehle `wissen` für den Menschen (Logik in
//! [`crate::gedaechtnis`]).
//!
//! - `wissen anlegen`: Eintrag eines Menschen mit `--von`, gebunden an Dateien (`--dateien`, den
//!   SHA-256 rechnet der Befehl) oder ausdrücklich an keine (`--ohne-dateien`, F-M3). Der Text kommt
//!   aus einer Datei, gelesen wie ein Auftrag (kein Link, nur für den eigenen Benutzer beschreibbar).
//! - `wissen zeigen`: alle Einträge eines Arbeitsordners mit ihrer Lage, mit `--id` einer mit Text
//!   (nur lesen).
//! - `wissen zurueckziehen`: endgültig, mit `--von`; der Eintrag bleibt im Event Store nachvollziehbar.
//!
//! `anlegen` und `zurueckziehen` brauchen die Sperre des Event Store (R-2): Während eines Zuges ändert
//! sich der Bestand nicht. Das Modell erreicht die Befehlszeile nicht.

use std::io::Write;

use proxy_knowledge::gedaechtnis as format;
use serde_json::{json, Value};

use super::aufgaben::{ablage_oeffnen, datei_lesen, von_pflicht};
use super::{ausgeben, lesend, noetig, optionen, vorhandene_db, wert};
use crate::arbeitsplan::{text_lesen, MAX_GRUND};
use crate::gedaechtnis::{self, Angaben, Lage};

/// Schalter ohne Wert.
const OHNE_DATEIEN: &str = "--ohne-dateien";

fn arbeitsordner<'a>(o: &[(&str, &'a str)]) -> Result<&'a str, String> {
    let a = noetig(o, "arbeitsordner")?;
    let p = std::path::Path::new(a);
    if !p.is_absolute() || !p.is_dir() {
        return Err(format!(
            "--arbeitsordner {a:?} must be an existing absolute directory"
        ));
    }
    Ok(a)
}

fn nummer(o: &[(&str, &str)]) -> Result<u32, String> {
    let id = noetig(o, "id")?;
    format::nummer(id).ok_or_else(|| format!("--id {id:?}: an entry id like w7 is expected"))
}

/// `wissen anlegen --db --arbeitsordner --von --titel --datei (--dateien | --ohne-dateien)
/// [--projekt]`
pub(super) fn anlegen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let ohne = args.iter().any(|a| a == OHNE_DATEIEN);
    let rest: Vec<String> = args
        .iter()
        .filter(|a| *a != OHNE_DATEIEN)
        .cloned()
        .collect();
    let o = optionen(
        &rest,
        &[
            "db",
            "arbeitsordner",
            "von",
            "titel",
            "datei",
            "dateien",
            "projekt",
        ],
    )?;
    let db = vorhandene_db(&o)?;
    let ordner = arbeitsordner(&o)?;
    let von = von_pflicht(&o)?;
    let titel = noetig(&o, "titel")?;
    let dateien: Vec<String> = match (wert(&o, "dateien"), ohne) {
        (Some(l), false) => l.split(',').map(|d| d.trim().to_owned()).collect(),
        (None, true) => Vec::new(),
        (Some(_), true) => {
            return Err("--dateien and --ohne-dateien exclude each other".into());
        }
        (None, false) => {
            return Err(
                "--dateien <a,b> is required (the entry holds while these files are unchanged); \
                 for a rule that depends on no file use --ohne-dateien"
                    .into(),
            );
        }
    };
    // vier Bytes je Zeichen, dazu Byte-Order-Mark und Zeilenenden von Windows
    let roh = datei_lesen(noetig(&o, "datei")?, 8 * format::MAX_TEXT, "datei")?;
    let text = text_lesen(&roh, format::MAX_TEXT, "--datei")?;
    let mut ablage = ablage_oeffnen(&db)?;
    let e = gedaechtnis::anlegen(
        &mut ablage,
        &Angaben {
            titel: titel.to_owned(),
            text: text.clone(),
            von,
            arbeitsordner: ordner.to_owned(),
            projekt: wert(&o, "projekt").map(str::to_owned),
            dateien,
        },
    )?;
    let ablageordner = ablage.ordner().to_path_buf();
    let (lage, _) = gedaechtnis::lage_fuer_menschen(ablage.tm(), &ablageordner, &e, ordner)?;
    ausgeben(out, &gedaechtnis::als_json(&e, &lage, Some(&text)))?;
    Ok(0)
}

/// `wissen zeigen --db --arbeitsordner [--id]` (nur lesen)
pub(super) fn zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "arbeitsordner", "id"])?;
    let db = vorhandene_db(&o)?;
    let ordner = arbeitsordner(&o)?;
    let tm = lesend(&db)?;
    let ablageordner = match db.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    if wert(&o, "id").is_some() {
        let e = gedaechtnis::suchen(&tm, nummer(&o)?)?;
        let (lage, text) = gedaechtnis::lage_fuer_menschen(&tm, &ablageordner, &e, ordner)?;
        ausgeben(out, &gedaechtnis::als_json(&e, &lage, text.as_deref()))?;
        return Ok(0);
    }
    let mut eintraege: Vec<Value> = Vec::new();
    let mut fremde = 0usize;
    for e in gedaechtnis::bestand(&tm)? {
        let (lage, _) = gedaechtnis::lage_fuer_menschen(&tm, &ablageordner, &e, ordner)?;
        if lage == Lage::Fremd {
            fremde += 1;
        } else {
            eintraege.push(gedaechtnis::als_json(&e, &lage, None));
        }
    }
    ausgeben(
        out,
        &json!({
            "arbeitsordner": ordner,
            "eintraege": eintraege,
            "in_anderen_arbeitsordnern": fremde,
        }),
    )?;
    Ok(0)
}

/// `wissen zurueckziehen --db --id --von [--grund]`
pub(super) fn zurueckziehen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "id", "von", "grund"])?;
    let db = vorhandene_db(&o)?;
    let nr = nummer(&o)?;
    let von = von_pflicht(&o)?;
    let grund = match wert(&o, "grund") {
        None => String::new(),
        Some(g) => text_lesen(g, MAX_GRUND, "--grund")?,
    };
    let mut ablage = ablage_oeffnen(&db)?;
    let e = gedaechtnis::zurueckziehen(ablage.tm(), nr, &von, &grund)?;
    ausgeben(out, &gedaechtnis::als_json(&e, &Lage::Zurueckgezogen, None))?;
    Ok(0)
}
