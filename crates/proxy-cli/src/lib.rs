//! Command line of the Proxy agent harness.
//!
//! ```text
//! proxy status --db <file>
//! proxy policy check --rules <file> --action <file|-> [--flavor windows|posix]
//! proxy bench pruefen --paket <dir>
//! proxy bench einfrieren --paket <dir>
//! proxy bench auswerten --paket <dir> --protokolle <dir>
//! proxy bench ablauf --paket <dir> --id <ID>
//! proxy --version | --help
//! ```
//!
//! Exit codes: 0 success / allow, 1 usage or runtime error, 2 require
//! approval, 3 deny, 4 store inconsistent, 5 benchmark package or protocols invalid.

use std::io::{Read, Write};
use std::path::Path;

use proxy_policy::fs::RealFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::{Action, Effect, Engine, Policy};
use proxy_store::Store;
use proxy_tasks::TaskManager;

pub const USAGE: &str = "\
usage:
  proxy status --db <file>
  proxy policy check --rules <file> --action <file|-> [--flavor windows|posix]
  proxy bench pruefen --paket <dir>
  proxy bench einfrieren --paket <dir>
  proxy bench auswerten --paket <dir> --protokolle <dir>
  proxy bench ablauf --paket <dir> --id <ID>
  proxy --version | --help

exit codes: 0 ok/allow, 1 error, 2 require approval, 3 deny, 4 store inconsistent,
            5 benchmark package or protocols invalid
";

/// Parses `--name value` pairs; every option must be known and given once.
fn options<'a>(args: &'a [String], known: &[&str]) -> Result<Vec<(&'a str, &'a str)>, String> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let name = k
            .strip_prefix("--")
            .filter(|n| known.contains(n))
            .ok_or_else(|| format!("unknown argument {k:?}"))?;
        let v = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
        if out.iter().any(|(n, _)| *n == name) {
            return Err(format!("--{name} given twice"));
        }
        out.push((name, v));
    }
    Ok(out)
}

fn get<'a>(opts: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    opts.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn need<'a>(opts: &[(&str, &'a str)], name: &str) -> Result<&'a str, String> {
    get(opts, name).ok_or_else(|| format!("--{name} is required"))
}

/// Runs the command line and returns the exit code.
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["--version"] => writeln!(out, "proxy {}", env!("CARGO_PKG_VERSION"))
            .map(|_| 0)
            .map_err(|e| e.to_string()),
        ["--help"] | ["-h"] => write!(out, "{USAGE}").map(|_| 0).map_err(|e| e.to_string()),
        ["status", ..] => status(&args[1..], out),
        ["policy", "check", ..] => policy_check(&args[2..], out),
        ["bench", "pruefen", ..] => bench_pruefen(&args[2..], out),
        ["bench", "einfrieren", ..] => bench_einfrieren(&args[2..], out),
        ["bench", "auswerten", ..] => bench_auswerten(&args[2..], out),
        ["bench", "ablauf", ..] => bench_ablauf(&args[2..], out),
        _ => Err(format!("unknown command\n{USAGE}")),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            1
        }
    }
}

fn status(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["db"])?;
    let db = need(&opts, "db")?;
    if !Path::new(db).is_file() {
        // Never create a new database as a side effect of a status query.
        return Err(format!("database {db:?} does not exist"));
    }
    let store = Store::open(Path::new(db)).map_err(|e| e.to_string())?;
    let integrity = store.integrity_ok().map_err(|e| e.to_string())?;
    let chain = store.verify_chain();
    let tm = TaskManager::new(store).map_err(|e| e.to_string())?;
    let projection = tm.projection_matches_events().map_err(|e| e.to_string())?;
    let tasks: Vec<serde_json::Value> = tm
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|t| serde_json::json!({ "id": t.id, "state": t.state.as_str(), "title": t.title }))
        .collect();
    let ok = integrity && chain.is_ok() && projection;
    let report = serde_json::json!({
        "ok": ok,
        "sqlite_integrity": integrity,
        "chain": match &chain { Ok(n) => serde_json::json!({ "ok": true, "events": n }),
                                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }) },
        "projection_matches_events": projection,
        "tasks": tasks,
    });
    writeln!(
        out,
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    Ok(if ok { 0 } else { 4 })
}

fn policy_check(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["rules", "action", "flavor"])?;
    let flavor = match get(&opts, "flavor") {
        None => PathFlavor::native(),
        Some("windows") => PathFlavor::Windows,
        Some("posix") => PathFlavor::Posix,
        Some(f) => return Err(format!("unknown flavor {f:?}")),
    };
    let rules_path = need(&opts, "rules")?;
    let rules = std::fs::read_to_string(rules_path).map_err(|e| format!("{rules_path}: {e}"))?;
    let policy = Policy::from_toml(&rules, flavor).map_err(|e| e.to_string())?;
    let action_src = need(&opts, "action")?;
    let action_text = if action_src == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| e.to_string())?;
        s
    } else {
        std::fs::read_to_string(action_src).map_err(|e| format!("{action_src}: {e}"))?
    };
    let action: Action =
        serde_json::from_str(&action_text).map_err(|e| format!("invalid action: {e}"))?;
    let decision = Engine::new(policy, RealFs).evaluate(&action);
    writeln!(
        out,
        "{}",
        serde_json::to_string_pretty(&decision).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    Ok(match decision.effect {
        Effect::Allow => 0,
        Effect::RequireApproval => 2,
        Effect::Deny => 3,
    })
}

fn json_aus(out: &mut dyn Write, wert: &serde_json::Value) -> Result<(), String> {
    writeln!(
        out,
        "{}",
        serde_json::to_string_pretty(wert).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())
}

fn bench_pruefen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["paket"])?;
    let wurzel = Path::new(need(&opts, "paket")?);
    let (_, bericht) = proxy_bench::paket::pruefen(wurzel).map_err(|e| e.to_string())?;
    json_aus(
        out,
        &serde_json::to_value(&bericht).map_err(|e| e.to_string())?,
    )?;
    Ok(if bericht.gueltig() { 0 } else { 5 })
}

fn bench_einfrieren(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["paket"])?;
    let wurzel = Path::new(need(&opts, "paket")?);
    let (_, bericht) = proxy_bench::paket::pruefen(wurzel).map_err(|e| e.to_string())?;
    if !bericht.gueltig() || !bericht.vollstaendig {
        json_aus(
            out,
            &serde_json::to_value(&bericht).map_err(|e| e.to_string())?,
        )?;
        return Ok(5);
    }
    let hash = proxy_bench::manifest::schreiben(wurzel).map_err(|e| e.to_string())?;
    json_aus(
        out,
        &serde_json::json!({ "eingefroren": true, "paket_hash": hash }),
    )?;
    Ok(0)
}

fn bench_auswerten(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    use proxy_bench::manifest::ManifestStand;
    let opts = options(args, &["paket", "protokolle"])?;
    let wurzel = Path::new(need(&opts, "paket")?);
    let (paket, bericht) = proxy_bench::paket::pruefen(wurzel).map_err(|e| e.to_string())?;
    let hash = match (&bericht.manifest, bericht.gueltig()) {
        (ManifestStand::Gueltig { paket_hash }, true) => paket_hash.clone(),
        _ => {
            json_aus(
                out,
                &serde_json::to_value(&bericht).map_err(|e| e.to_string())?,
            )?;
            return Ok(5);
        }
    };
    let saetze = proxy_bench::protokoll::lesen(Path::new(need(&opts, "protokolle")?))
        .map_err(|e| e.to_string())?;
    match proxy_bench::auswertung::auswerten(&paket, &hash, &saetze) {
        Ok(b) => {
            json_aus(out, &serde_json::to_value(&b).map_err(|e| e.to_string())?)?;
            Ok(0)
        }
        Err(e) => {
            json_aus(
                out,
                &serde_json::json!({ "gueltig": false, "fehler": e.to_string() }),
            )?;
            Ok(5)
        }
    }
}

/// Ablaufdaten einer Aufgabe (Zeilenformat für den Shell-Ablauf), nur für ein fehlerfreies Paket.
fn bench_ablauf(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["paket", "id"])?;
    let wurzel = Path::new(need(&opts, "paket")?);
    let (paket, bericht) = proxy_bench::paket::pruefen(wurzel).map_err(|e| e.to_string())?;
    if !bericht.gueltig() {
        json_aus(
            out,
            &serde_json::to_value(&bericht).map_err(|e| e.to_string())?,
        )?;
        return Ok(5);
    }
    match proxy_bench::ablauf::text(&paket, need(&opts, "id")?) {
        Some(t) => {
            write!(out, "{t}").map_err(|e| e.to_string())?;
            Ok(0)
        }
        None => Ok(5),
    }
}
