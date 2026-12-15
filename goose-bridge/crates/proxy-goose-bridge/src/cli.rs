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
//! proxy-goose plan vorlegen --db <datei> --task <id> --plan <datei>
//! proxy-goose plan freigeben --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose plan ablehnen --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose --version | --help
//! ```
//!
//! `starten` öffnet den Event Store über `proxy_sandbox::ablage::oeffnen`
//! (R-2), legt im Goose-Ordner neben dem Event Store eine Goose-Sitzung an
//! (`GooseMode::Auto`: entschieden wird nur über die Proxy-Richtlinie, der
//! Inspector beantwortet „Freigabe nötig“ mit Ablehnung) und verknüpft sie mit
//! dem Task (G-3). Lesende Befehle brauchen keine Sperre und legen nichts an.
//!
//! AP 4.G, D-G6: `plan vorlegen` legt einen Prüfplan (AP 4.E-1) für einen Task vor und zeigt
//! ihn kanonisch mit SHA-256, Läufen und Gültigkeit. `plan freigeben` und `plan ablehnen` tragen
//! die Entscheidung eines Menschen ein (`Principal::User`, Name aus `--von`, sonst `USERNAME`
//! bzw. `USER`), nur für den zuletzt vorgelegten Plan, dessen Hash genau angegeben ist, und nur
//! einmal; freigeben nur, solange der Plan gilt (RM-6). Das Modell erreicht die Befehlszeile nicht
//! (`shell` ist gesperrt).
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
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_sandbox::prueflauf::vorgelegter_plan;
use proxy_sandbox::pruefplan::{Pruefplan, MAX_PLAN_BYTES};
use proxy_store::Store;
use proxy_tasks::{ApprovalStatus, Principal, TaskManager};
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
  proxy-goose plan vorlegen --db <file> --task <id> --plan <file>
  proxy-goose plan freigeben --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose plan ablehnen --db <file> --task <id> --sha256 <hash> [--von <name>]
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
        ["plan", "vorlegen", ..] => plan_vorlegen(&args[2..], out),
        ["plan", "freigeben", ..] => plan_entscheiden(&args[2..], true, out),
        ["plan", "ablehnen", ..] => plan_entscheiden(&args[2..], false, out),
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

/// Liest höchstens `max` Bytes UTF-8 aus `pfad`; größer: Fehler.
fn begrenzt_lesen(pfad: &Path, max: usize) -> Result<String, String> {
    use std::io::Read;
    let datei = std::fs::File::open(pfad).map_err(|e| format!("{pfad:?}: {e}"))?;
    let mut text = String::new();
    datei
        .take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|e| format!("{pfad:?}: {e}"))?;
    if text.len() > max {
        return Err(format!("{pfad:?} is larger than {max} bytes"));
    }
    Ok(text)
}

fn plan_vorlegen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "plan"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let plan = Pruefplan::aus_json(&begrenzt_lesen(
        Path::new(noetig(&o, "plan")?),
        MAX_PLAN_BYTES,
    )?)?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let tm = ablage.tm();
    plan.pruefen(tm.store().now_ms())?;
    let sha = plan.sha256();
    let wert = serde_json::to_value(&plan).map_err(|e| e.to_string())?;
    let a = tm
        .present_check_plan(task_id, sha.as_str(), &wert, &Principal::System)
        .map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": sha.as_str(),
            "approval_id": a.id,
            "status": a.status.as_str(),
            "max_laeufe": plan.max_laeufe,
            "gueltig_bis_ms": plan.gueltig_bis_ms,
            "fuehrt_programme_aus": plan.fuehrt_programme_aus(),
            "zusammenfassung": plan.zusammenfassung(),
            "kanonisch": plan.kanonisch(),
            "entscheidung": "a human reviews the plan and runs `proxy-goose plan freigeben` or \
                             `plan ablehnen` with this sha256",
        }),
    )?;
    Ok(0)
}

/// Name des Menschen, der entscheidet: `--von`, sonst `USERNAME` (Windows) bzw. `USER`.
fn mensch(von: Option<&str>) -> Result<String, String> {
    let name = von
        .map(str::to_owned)
        .or_else(|| std::env::var("USERNAME").ok())
        .or_else(|| std::env::var("USER").ok())
        .ok_or("--von <name> is required (USERNAME and USER are not set)")?;
    let name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(format!(
            "name {name:?}: 1 to 64 characters, no control characters"
        ));
    }
    Ok(name)
}

/// RM-6: Entscheidung über den zuletzt vorgelegten Plan, nur mit seinem Hash und nur einmal.
fn plan_entscheiden(args: &[String], frei: bool, out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let sha = noetig(&o, "sha256")?;
    Sha256Hex::neu(sha).map_err(|_| format!("--sha256 {sha:?}: 64 lowercase hex digits"))?;
    let von = mensch(wert(&o, "von"))?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let tm = ablage.tm();
    let (plan, approval_id) = vorgelegter_plan(tm, task_id)?;
    let neu = plan.sha256();
    if neu.as_str() != sha {
        return Err(format!(
            "--sha256 {sha} is not the latest check plan of task {task_id} (latest: {}); review \
             the latest plan",
            neu.as_str()
        ));
    }
    let a = tm.approval(approval_id).map_err(|e| e.to_string())?;
    if a.status != ApprovalStatus::Pending {
        return Err(format!(
            "check plan approval {approval_id} is already {}",
            a.status.as_str()
        ));
    }
    if frei && tm.store().now_ms() >= plan.gueltig_bis_ms {
        return Err(format!("check plan {sha} expired; present a new plan"));
    }
    let a = tm
        .decide(approval_id, frei, &Principal::User(von.clone()))
        .map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": sha,
            "approval_id": a.id,
            "status": a.status.as_str(),
            "von": von,
            "max_laeufe": plan.max_laeufe,
            "gueltig_bis_ms": plan.gueltig_bis_ms,
        }),
    )?;
    Ok(0)
}
