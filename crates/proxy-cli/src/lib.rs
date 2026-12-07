//! Command line of the Proxy agent harness.
//!
//! ```text
//! proxy status --db <file>
//! proxy policy check --rules <file> --action <file|-> [--flavor windows|posix]
//! proxy --version | --help
//! ```
//!
//! Exit codes: 0 success / allow, 1 usage or runtime error, 2 require
//! approval, 3 deny, 4 store inconsistent.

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
  proxy --version | --help

exit codes: 0 ok/allow, 1 error, 2 require approval, 3 deny, 4 store inconsistent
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
