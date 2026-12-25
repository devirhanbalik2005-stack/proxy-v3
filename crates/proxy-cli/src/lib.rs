//! Command line of the Proxy agent harness.
//!
//! ```text
//! proxy status --db <file>
//! proxy policy check --rules <file> --action <file|-> [--flavor windows|posix]
//! proxy bench pruefen --paket <dir>
//! proxy bench einfrieren --paket <dir>
//! proxy bench auswerten --paket <dir> --protokolle <dir>
//! proxy bench ablauf --paket <dir> --id <ID>
//! proxy bench auftrag --paket <dir> --id <ID>
//! proxy bench ausgabe --datei <file>
//! proxy bench antwort --paket <dir> --id <ID> --datei <file>
//! proxy bench satz --paket <dir> --konfiguration <K> --aufgabe <ID> --wiederholung <n> --ergebnis <E> [Messwerte]
//! proxy diagnose auswerten --db <file> --aus <dir> [--task <id>] [--spur <dir>] [--serverlog <file>]
//!                          [--ressourcen <file>[,<file>…]] [--schwellen <file>] [--inhalte ja]
//! proxy --version | --help
//! ```
//!
//! Exit codes: 0 success / allow, 1 usage or runtime error, 2 require
//! approval, 3 deny (`bench antwort`: answer wrong), 4 store inconsistent, 5 benchmark package or
//! protocols invalid.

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
  proxy bench auftrag --paket <dir> --id <ID>
  proxy bench ausgabe --datei <file>
  proxy bench antwort --paket <dir> --id <ID> --datei <file>
  proxy bench satz --paket <dir> --konfiguration <K> --aufgabe <ID> --wiederholung <n>
                   --ergebnis PASS|FAIL|ABGEBROCHEN|NOT_EXECUTED [--regression true|false]
                   [--wanduhr-s <s>] [--modellzeit-s <s>] [--tokens-ein <n>] [--tokens-aus <n>]
                   [--ram-spitze-mb <mb>] [--vram-spitze-mb <mb>[,<mb>…]]
                   [--modellaufrufe <n>] [--doppelte-schritte <n>] [--bemerkung <text>]
  proxy diagnose auswerten --db <file> --aus <dir> [--task <id>] [--spur <dir>]
                   [--serverlog <file>] [--ressourcen <file>[,<file>...]]
                   [--schwellen <file>] [--inhalte ja]
  proxy --version | --help

exit codes: 0 ok/allow, 1 error, 2 require approval, 3 deny (bench antwort: wrong),
            4 store inconsistent, 5 benchmark package or protocols invalid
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
        ["bench", "auftrag", ..] => bench_auftrag(&args[2..], out),
        ["bench", "ausgabe", ..] => bench_ausgabe(&args[2..], out),
        ["bench", "antwort", ..] => bench_antwort(&args[2..], out),
        ["bench", "satz", ..] => bench_satz(&args[2..], out),
        ["diagnose", "auswerten", ..] => diagnose_auswerten(&args[2..], out),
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

/// Lädt ein fehlerfreies Paket; sonst Bericht ausgeben und `Err(5)`.
fn gueltiges_paket(
    wurzel: &str,
    out: &mut dyn Write,
) -> Result<Result<(proxy_bench::paket::Paket, proxy_bench::paket::Pruefbericht), i32>, String> {
    let (paket, bericht) =
        proxy_bench::paket::pruefen(Path::new(wurzel)).map_err(|e| e.to_string())?;
    if !bericht.gueltig() {
        json_aus(
            out,
            &serde_json::to_value(&bericht).map_err(|e| e.to_string())?,
        )?;
        return Ok(Err(5));
    }
    Ok(Ok((paket, bericht)))
}

/// Der sichtbare Auftrag einer Aufgabe, unverändert.
fn bench_auftrag(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["paket", "id"])?;
    let (paket, _) = match gueltiges_paket(need(&opts, "paket")?, out)? {
        Ok(p) => p,
        Err(code) => return Ok(code),
    };
    match proxy_bench::lauf::auftrag(&paket, need(&opts, "id")?) {
        Some(t) => {
            write!(out, "{t}").map_err(|e| e.to_string())?;
            Ok(0)
        }
        None => Ok(5),
    }
}

fn lauf_ausgabe(datei: &str) -> Result<proxy_bench::lauf::LaufAusgabe, String> {
    let text = std::fs::read_to_string(datei).map_err(|e| format!("{datei}: {e}"))?;
    Ok(proxy_bench::lauf::ausgabe_lesen(&text))
}

/// Kennzahlen aus der Ausgabe eines Agentenlaufs als Zeilen `schluessel=wert` (leer = fehlt).
fn bench_ausgabe(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    use proxy_bench::lauf::meldungen;
    let opts = options(args, &["datei"])?;
    let a = lauf_ausgabe(need(&opts, "datei")?)?;
    let zahl = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_default();
    let liste = |v: Vec<u32>| v.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    // Erste Fehlermeldung, einzeilig und gekürzt (für die Bemerkung im Protokollsatz).
    let fehler: String = a
        .fehler
        .first()
        .map(|f| f.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    write!(
        out,
        "status={}\ntokens_ein={}\ntokens_aus={}\nantworten={}\nschritte={}\nteilaufgaben={}\nfehler={}\n",
        a.status.clone().unwrap_or_default(),
        zahl(a.tokens_ein),
        zahl(a.tokens_aus),
        a.antworten,
        liste(meldungen(&a.texte, "SCHRITT")),
        liste(meldungen(&a.texte, "TEILAUFGABE")),
        fehler,
    )
    .map_err(|e| e.to_string())?;
    Ok(0)
}

/// Prüft die letzte Modellantwort gegen den Antwortschlüssel: Exit 0 richtig, 3 falsch.
fn bench_antwort(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let opts = options(args, &["paket", "id", "datei"])?;
    let (paket, _) = match gueltiges_paket(need(&opts, "paket")?, out)? {
        Ok(p) => p,
        Err(code) => return Ok(code),
    };
    let id = need(&opts, "id")?;
    let a = lauf_ausgabe(need(&opts, "datei")?)?;
    let antwort = a.letzte_antwort().unwrap_or_default();
    match proxy_bench::lauf::antwort_pruefen(&paket, id, antwort) {
        None => Err(format!("{id} has no answer key")),
        Some(fehlend) => {
            json_aus(
                out,
                &serde_json::json!({ "richtig": fehlend.is_empty(), "fehlend": fehlend }),
            )?;
            Ok(if fehlend.is_empty() { 0 } else { 3 })
        }
    }
}

/// AP 4.L: Bericht je Aufgabe aus Event Store (nur lesend), Spur, Serverlog und Messreihen. Ohne
/// `--task` alle Aufgaben, an denen ein Modell gearbeitet hat.
fn diagnose_auswerten(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    use proxy_diagnostics::{auswertung, befunde::Schwellen, bericht, bestand, lesen, ressourcen};

    let opts = options(
        args,
        &[
            "db",
            "aus",
            "task",
            "spur",
            "serverlog",
            "ressourcen",
            "schwellen",
            "inhalte",
        ],
    )?;
    let text = |name: &str| -> Result<Option<String>, String> {
        get(&opts, name)
            .map(|p| {
                std::fs::read(p)
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .map_err(|e| format!("--{name} {p}: {e}"))
            })
            .transpose()
    };
    let mit_inhalten = match get(&opts, "inhalte") {
        None => false,
        Some("ja") => true,
        Some(w) => return Err(format!("invalid --inhalte {w:?} (only ja)")),
    };
    let ziel = Path::new(need(&opts, "aus")?);
    let store = Store::open_read_only(Path::new(need(&opts, "db")?)).map_err(|e| e.to_string())?;
    let bestand = bestand::Bestand::lesen(&store)?;
    let schwellen = match text("schwellen")? {
        Some(t) => Schwellen::mit(&t)?,
        None => Schwellen::vorgabe()?,
    };
    let spurordner = get(&opts, "spur").map(Path::new);
    let spur = spurordner
        .map(lesen::ordner)
        .transpose()?
        .unwrap_or_default();
    let server = text("serverlog")?
        .map(|t| auswertung::Serverdaten::neu(&bestand, &t))
        .transpose()?;
    let reihen = get(&opts, "ressourcen")
        .into_iter()
        .flat_map(|l| l.split(','))
        .map(|p| ressourcen::datei(Path::new(p)))
        .collect::<Result<Vec<_>, _>>()?;
    let quellen = auswertung::Quellen {
        bestand: &bestand,
        spur: &spur,
        server: server.as_ref(),
        ressourcen: &reihen,
        schwellen: &schwellen,
    };
    let tasks = match get(&opts, "task") {
        Some(t) => vec![t.to_owned()],
        None => bestand.haupttasks_mit_zuegen(),
    };
    let mut berichte = Vec::new();
    for t in &tasks {
        let (ordner, a) = bericht::erstellen(&quellen, t, ziel, spurordner, mit_inhalten)?;
        berichte.push(serde_json::json!({
            "task": a.task,
            "trace": a.trace,
            "ausgang": a.ergebnis.ausgang,
            "zustand": a.ergebnis.zustand,
            "modellaufrufe": a.modellaufrufe,
            "pruefungen": a.pruefungen,
            "zeiten": a.zeiten,
            "befunde": a.befunde.len(),
            "luecken": a.luecken.len(),
            "ereignisse": a.vorgaenge.len(),
            "ordner": ordner.display().to_string(),
        }));
    }
    json_aus(
        out,
        &serde_json::json!({
            "berichte": berichte,
            "serverlog": server.as_ref().map(|s| serde_json::json!({
                "anfragen": s.anfragen(), "zugeordnet": s.zugeordnet(),
            })),
        }),
    )?;
    Ok(0)
}

fn zahl_arg<T: std::str::FromStr>(opts: &[(&str, &str)], name: &str) -> Result<Option<T>, String> {
    get(opts, name)
        .map(|v| {
            v.parse::<T>()
                .map_err(|_| format!("invalid --{name} {v:?}"))
        })
        .transpose()
}

/// Ein Protokollsatz als eine JSON-Zeile, gebunden an den Hash des eingefrorenen Pakets.
fn bench_satz(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    use proxy_bench::manifest::ManifestStand;
    use proxy_bench::protokoll::Ergebnis;
    let opts = options(
        args,
        &[
            "paket",
            "konfiguration",
            "aufgabe",
            "wiederholung",
            "ergebnis",
            "regression",
            "wanduhr-s",
            "modellzeit-s",
            "tokens-ein",
            "tokens-aus",
            "ram-spitze-mb",
            "vram-spitze-mb",
            "modellaufrufe",
            "doppelte-schritte",
            "bemerkung",
        ],
    )?;
    let (paket, bericht) = match gueltiges_paket(need(&opts, "paket")?, out)? {
        Ok(p) => p,
        Err(code) => return Ok(code),
    };
    let ManifestStand::Gueltig { paket_hash } = &bericht.manifest else {
        return Err("package is not frozen".into());
    };
    let konfiguration = need(&opts, "konfiguration")?;
    if konfiguration.trim().is_empty() {
        return Err("--konfiguration must not be empty".into());
    }
    let aufgabe = need(&opts, "aufgabe")?;
    if !paket.aufgaben.contains_key(aufgabe) {
        return Err(format!("unknown task {aufgabe:?}"));
    }
    let wiederholung: u32 = zahl_arg(&opts, "wiederholung")?.ok_or("--wiederholung is required")?;
    if wiederholung == 0 || wiederholung > paket.datei.paket.wiederholungen {
        return Err(format!(
            "--wiederholung must be 1..={}",
            paket.datei.paket.wiederholungen
        ));
    }
    let ergebnis = match need(&opts, "ergebnis")? {
        "PASS" => Ergebnis::Pass,
        "FAIL" => Ergebnis::Fail,
        "ABGEBROCHEN" => Ergebnis::Abgebrochen,
        "NOT_EXECUTED" => Ergebnis::NotExecuted,
        e => return Err(format!("unknown result {e:?}")),
    };
    let mut s = proxy_bench::lauf::satz(paket_hash, konfiguration, aufgabe, wiederholung, ergebnis);
    s.regression = match get(&opts, "regression") {
        None => None,
        Some("true") => Some(true),
        Some("false") => Some(false),
        Some(v) => return Err(format!("invalid --regression {v:?}")),
    };
    s.wanduhr_s = zahl_arg(&opts, "wanduhr-s")?;
    s.modellzeit_s = zahl_arg(&opts, "modellzeit-s")?;
    s.tokens_ein = zahl_arg(&opts, "tokens-ein")?;
    s.tokens_aus = zahl_arg(&opts, "tokens-aus")?;
    s.ram_spitze_mb = zahl_arg(&opts, "ram-spitze-mb")?;
    if let Some(liste) = get(&opts, "vram-spitze-mb") {
        s.vram_spitze_mb = liste
            .split(',')
            .map(|v| {
                v.trim()
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --vram-spitze-mb {liste:?}"))
            })
            .collect::<Result<_, _>>()?;
    }
    s.modellaufrufe = zahl_arg(&opts, "modellaufrufe")?;
    s.doppelte_schritte = zahl_arg(&opts, "doppelte-schritte")?;
    s.bemerkung = get(&opts, "bemerkung").map(str::to_owned);
    let ungueltig = |w: f64| !w.is_finite() || w < 0.0;
    if s.wanduhr_s.is_some_and(ungueltig)
        || s.modellzeit_s.is_some_and(ungueltig)
        || s.ram_spitze_mb.is_some_and(ungueltig)
        || s.vram_spitze_mb.iter().copied().any(ungueltig)
    {
        return Err("measurements must be finite and not negative".into());
    }
    writeln!(
        out,
        "{}",
        serde_json::to_string(&s).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    Ok(0)
}
