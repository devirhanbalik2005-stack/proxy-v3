//! Befehlszeile `proxy-goose` (G-5): Goose-Sitzungen eines Task anlegen,
//! anzeigen und abmelden.
//!
//! ```text
//! proxy-goose starten --db <datei> --task <id> --rolle <name> --arbeitsordner <ordner>
//!                     [--projekt <name>] [--kontext <tokens>]
//! proxy-goose sitzungen --db <datei>
//! proxy-goose abmelden --db <datei> --session <id>
//! proxy-goose pruefen --db <datei>
//! proxy-goose umgebung --db <datei> [--kontext <tokens>]
//! proxy-goose --version | --help
//! ```
//!
//! `starten` öffnet den Event Store über `proxy_sandbox::ablage::oeffnen`
//! (R-2), legt im Goose-Ordner neben dem Event Store eine Goose-Sitzung an
//! (`GooseMode::Auto`: entschieden wird nur über die Proxy-Richtlinie, der
//! Inspector beantwortet „Freigabe nötig“ mit Ablehnung) und verknüpft sie mit
//! dem Task (G-3). Lesende Befehle brauchen keine Sperre und legen nichts an.
//!
//! Ein Zug mit einem Modell läuft hier noch nicht: Modell und Kontextgröße
//! kommen aus den Profilen (4.G).
//!
//! Exit-Codes: 0 in Ordnung, 1 Fehler, 4 Event Store oder Verknüpfung inkonsistent.

use std::io::Write;
use std::path::{Path, PathBuf};

use goose::config::GooseMode;
use goose::session::session_manager::SessionType;
use goose::session::SessionManager;
use proxy_store::Store;
use proxy_tasks::TaskManager;
use serde_json::{json, Value};

use crate::abbildung::Sitzung;
use crate::umgebung::{self, Umgebung};
use crate::verknuepfung::{self, Verknuepfung};

pub const USAGE: &str = "\
usage:
  proxy-goose starten --db <file> --task <id> --rolle <name> --arbeitsordner <dir>
                      [--projekt <name>] [--kontext <tokens>]
  proxy-goose sitzungen --db <file>
  proxy-goose abmelden --db <file> --session <id>
  proxy-goose pruefen --db <file>
  proxy-goose umgebung --db <file> [--kontext <tokens>]
  proxy-goose --version | --help

exit codes: 0 ok, 1 error, 4 store or links inconsistent
";

type Optionen<'a> = Vec<(&'a str, &'a str)>;

const STARTEN: &[&str] = &["db", "task", "rolle", "arbeitsordner", "projekt", "kontext"];

/// `--name wert`; jede Option muss bekannt sein und darf nur einmal vorkommen.
fn optionen<'a>(args: &'a [String], bekannt: &[&str]) -> Result<Optionen<'a>, String> {
    let mut aus: Optionen<'a> = Vec::new();
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let name = k
            .strip_prefix("--")
            .filter(|n| bekannt.contains(n))
            .ok_or_else(|| format!("unknown argument {k:?}"))?;
        let v = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
        if aus.iter().any(|(n, _)| *n == name) {
            return Err(format!("--{name} given twice"));
        }
        aus.push((name, v));
    }
    Ok(aus)
}

fn wert<'a>(o: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    o.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn noetig<'a>(o: &[(&str, &'a str)], name: &str) -> Result<&'a str, String> {
    wert(o, name).ok_or_else(|| format!("--{name} is required"))
}

fn kontext(o: &[(&str, &str)]) -> Result<u32, String> {
    match wert(o, "kontext") {
        None => Ok(umgebung::STANDARD_KONTEXT),
        Some(k) => k
            .parse::<u32>()
            .ok()
            .filter(|k| *k >= 1_024)
            .ok_or_else(|| format!("--kontext {k:?}: whole number of tokens, at least 1024")),
    }
}

/// Umgebung zum Event Store `--db` (für `main`, vor dem Start des Laufzeitsystems).
pub fn umgebung_fuer(args: &[String]) -> Result<Option<Umgebung>, String> {
    if args.first().map(String::as_str) != Some("starten") {
        return Ok(None);
    }
    let o = optionen(&args[1..], STARTEN)?;
    Ok(Some(Umgebung {
        goose_wurzel: umgebung::goose_wurzel(Path::new(noetig(&o, "db")?))?,
        kontext_tokens: kontext(&o)?,
    }))
}

fn ausgeben(out: &mut dyn Write, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    writeln!(out, "{text}").map_err(|e| e.to_string())
}

/// Führt die Befehlszeile aus und gibt den Exit-Code zurück.
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let woerter: Vec<&str> = args.iter().map(String::as_str).collect();
    let ergebnis = match woerter.as_slice() {
        ["--version"] => writeln!(out, "proxy-goose {}", env!("CARGO_PKG_VERSION"))
            .map(|_| 0)
            .map_err(|e| e.to_string()),
        ["--help"] | ["-h"] => write!(out, "{USAGE}").map(|_| 0).map_err(|e| e.to_string()),
        ["starten", ..] => starten(&args[1..], out),
        ["sitzungen", ..] => sitzungen(&args[1..], out),
        ["abmelden", ..] => abmelden(&args[1..], out),
        ["pruefen", ..] => pruefen(&args[1..], out),
        ["umgebung", ..] => umgebung_zeigen(&args[1..], out),
        _ => Err(format!("unknown command\n{USAGE}")),
    };
    match ergebnis {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            1
        }
    }
}

/// Der Event Store muss existieren: kein Befehl legt nebenbei einen neuen an.
fn vorhandene_db(o: &[(&str, &str)]) -> Result<PathBuf, String> {
    let db = PathBuf::from(noetig(o, "db")?);
    if !db.is_file() {
        return Err(format!("database {db:?} does not exist"));
    }
    Ok(db)
}

/// Nur lesen: ohne Sperre, wie `proxy status`.
fn lesend(db: &Path) -> Result<TaskManager, String> {
    let store = Store::open(db).map_err(|e| e.to_string())?;
    TaskManager::new(store).map_err(|e| e.to_string())
}

fn als_json(v: &Verknuepfung) -> Value {
    json!({
        "session_id": v.session_id,
        "task_id": v.sitzung.task_id,
        "rolle": v.sitzung.rolle,
        "projekt": v.sitzung.projekt,
        "arbeitsordner": v.sitzung.arbeitsordner.to_string_lossy(),
        "aktiv": v.aktiv,
    })
}

fn starten(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, STARTEN)?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let rolle = noetig(&o, "rolle")?;
    let arbeitsordner = PathBuf::from(noetig(&o, "arbeitsordner")?);
    if !arbeitsordner.is_absolute() || !arbeitsordner.is_dir() {
        return Err(format!(
            "--arbeitsordner {arbeitsordner:?} must be an existing absolute directory"
        ));
    }
    let u = Umgebung {
        goose_wurzel: umgebung::goose_wurzel(&db)?,
        kontext_tokens: kontext(&o)?,
    };
    let sitzung = Sitzung {
        task_id: task_id.to_owned(),
        rolle: rolle.to_owned(),
        projekt: wert(&o, "projekt").map(str::to_owned),
        arbeitsordner: arbeitsordner.clone(),
    };

    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let task = ablage.tm().get(task_id).map_err(|e| e.to_string())?;
    if task.state.is_final() {
        return Err(format!(
            "task {task_id} is {}; no new Goose session",
            task.state.as_str()
        ));
    }
    verknuepfung::einrichten(ablage.tm()).map_err(|e| e.to_string())?;
    u.ordner_anlegen()?;

    let laufzeit = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let goose = SessionManager::new(u.goose_wurzel.join("data"));
    let session = laufzeit
        .block_on(goose.create_session(
            arbeitsordner,
            format!("proxy:{task_id}"),
            SessionType::User,
            GooseMode::Auto,
        ))
        .map_err(|e| format!("Goose session not created: {e}"))?;
    verknuepfung::anmelden(ablage.tm(), &session.id, &sitzung).map_err(|e| {
        format!(
            "Goose session {} created but not linked (all its tool calls are denied): {e}",
            session.id
        )
    })?;

    ausgeben(
        out,
        &json!({
            "session_id": session.id,
            "task_id": task_id,
            "rolle": rolle,
            "projekt": sitzung.projekt,
            "arbeitsordner": sitzung.arbeitsordner.to_string_lossy(),
            "goose_wurzel": u.goose_wurzel.to_string_lossy(),
            "goose_mode": "auto",
        }),
    )?;
    Ok(0)
}

fn sitzungen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let liste = verknuepfung::lesen(&tm, None).map_err(|e| e.to_string())?;
    ausgeben(out, &Value::Array(liste.iter().map(als_json).collect()))?;
    Ok(0)
}

fn abmelden(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "session"])?;
    let db = vorhandene_db(&o)?;
    let session = noetig(&o, "session")?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    verknuepfung::einrichten(ablage.tm()).map_err(|e| e.to_string())?;
    verknuepfung::abmelden(ablage.tm(), session).map_err(|e| e.to_string())?;
    let v = verknuepfung::lesen(ablage.tm(), Some(session)).map_err(|e| e.to_string())?;
    ausgeben(out, &Value::Array(v.iter().map(als_json).collect()))?;
    Ok(0)
}

fn pruefen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let kette = tm.store().verify_chain();
    let projektion = tm.projection_matches_events().map_err(|e| e.to_string())?;
    let verknuepfung = verknuepfung::pruefen(&tm).map_err(|e| e.to_string())?;
    let ok = kette.is_ok() && projektion && verknuepfung;
    ausgeben(
        out,
        &json!({
            "ok": ok,
            "chain": match &kette {
                Ok(n) => json!({ "ok": true, "events": n }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            "projection_matches_events": projektion,
            "goose_links_match_events": verknuepfung,
        }),
    )?;
    Ok(if ok { 0 } else { 4 })
}

fn umgebung_zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "kontext"])?;
    let u = Umgebung {
        goose_wurzel: umgebung::goose_wurzel(Path::new(noetig(&o, "db")?))?,
        kontext_tokens: kontext(&o)?,
    };
    let namen: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .collect();
    let setzen: serde_json::Map<String, Value> = u
        .variablen()?
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v)))
        .collect();
    ausgeben(
        out,
        &json!({
            "kontext_tokens": u.kontext_tokens,
            "setzen": setzen,
            "entfernen": u.zu_entfernen(namen.iter().map(String::as_str)),
        }),
    )?;
    Ok(0)
}
