//! AP 4.J-a (Plan `ap4/AP4_4J_PLAN.md`, ADR-026): Wiederaufnahme End-to-End mit echtem Broker und
//! GCC. Die Befehle laufen wie im Programm `proxy-goose` (`cli::run_mit`, `cli::run_mit_eingabe`);
//! der Broker startet über `src/broker_start.rs` (Launcher) und baut im AppContainer mit GCC.
//! Modell = Skript-Server (**kein Modell**, die Antworten stehen im Skript; keine Aussage über
//! Leistung). Menschliche Entscheidungen über die Befehlszeile mit `--von`.
//!
//! KJ-4.5 (J-V4): Ein Schritt schreibt eine Quelle, die GCC lange übersetzt, und verlangt einen
//! Bau. Während `cc1` im Container läuft, wird der Prozess mit dem Aufruf `schritt` hart beendet
//! (externer Killer, ADR-014: ein Kindprozess dieses Tests, beendet von außen; mit ihm endet der
//! Broker über das Job Object). Dann:
//!
//! - `broker zeigen`: Lage `recovery` mit dem Auftrag von `cc1`, Prüf-Task `RECOVERY_REQUIRED`.
//! - `broker recover --von alice`: der Mensch bestätigt den Befund auf der Standardeingabe; Broker
//!   bereit, Prüf-Task `FAILED`, der Auftrag wurde nie wiederholt.
//! - `schritt`: derselbe Schritt in seiner Sitzung (Hinweis „interrupted“), neuer Prüflauf, PASS,
//!   Workflow `COMPLETED`; Hash-Kette und Projektion gültig.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_wiederaufnahme -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_WA_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld` und eigenem,
//!   leerem `zustand_basis` (frisches Journal, nie ein produktives)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt `PSB_GCC_BROKER` oder `PSB_WA_KONFIG`, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft
//! die Kennungen bis `WA-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use broker_start::LauncherQuelle;
use gemeinsam::bestaetigung::{bestaetigen, rufen_mit_mensch};
use gemeinsam::e2ehilfe::{journal_mit_freigabe, projekt, tm, umgebung, zustand};
use gemeinsam::pruefaufbau::real;
use gemeinsam::skriptserver::{props_json, Props, Skriptserver};
use gemeinsam::strangdateien::{lies, relativ};
use gemeinsam::zugaufbau::goose_ordner_setzen;
use gemeinsam::zughilfe::{
    bauaufruf, json_von, laufzeit, pfad, plan_freigeben_mit, profiltext, regeln_text, rufen,
    rufen_mit, skript, text, ALIAS, KONTEXT, MODELL,
};
use proxy_goose_bridge::planung::WERKZEUG_VOLL;
use proxy_goose_bridge::wiederaufnahme::{recovery_grund, HINWEIS_PRAEFIX};
use proxy_store::Store;
use proxy_tasks::TaskState;
use serde_json::{json, Value};

const AUFTRAG: &str = "Add the function c() to the library.";
const C_C: &str = "int c(int x){return x + 3;}\n";
/// Umgebungsvariable mit den Argumenten für den Kindprozess (`kind_schritt`).
const KIND: &str = "PSB_WA_KIND";

/// Eine Quelle, die `cc1` lange übersetzt (2^16 Anweisungen aus Makros, keine tiefe Rekursion;
/// gemessen unter Linux mit GCC 13: etwa 1,1 s und 235 MB, die Assemblerdatei etwa 2,8 MB; die
/// Grenzen der CI-Konfiguration erlauben 2048 MB je Prozess).
fn langsam() -> String {
    let mut z = vec!["#define S0 y += x;".to_owned()];
    for i in 1..=16 {
        z.push(format!("#define S{i} S{} S{}", i - 1, i - 1));
    }
    z.push("int c(int x){int y = 0; S16 return y;}".to_owned());
    z.join("\n") + "\n"
}

fn arbeitsplan() -> Value {
    json!({
        "format": 1,
        "task": "wf",
        "ziel": "Add c",
        "schritte": [{
            "id": "s1", "titel": "Implement c", "beschreibung": "Write src/c.c.",
            "abhaengig_von": [], "dateien": ["src/c.c"], "kriterien": ["the library builds"],
            "rolle": "coder"
        }]
    })
}

/// Ereignisse ohne Sperre lesen (der Kindprozess hält `harness.lock`).
fn ereignisse_ohne_sperre(db: &Path) -> Vec<(String, Value)> {
    let Ok(store) = Store::open(db) else {
        return Vec::new();
    };
    store
        .events()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| Some((e.kind.clone(), e.payload_value().ok()?)))
        .collect()
}

/// Ein Argument nennt die Datei `c.c` (letzter Teil eines Pfads mit `/` oder `\\`).
fn nennt_c_c(argv: &Value) -> bool {
    argv.as_array().is_some_and(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .any(|x| x.rsplit(['/', '\\']).next() == Some("c.c"))
    })
}

/// Der Auftrag von `cc1` für `src/c.c` läuft (gestartet, nicht beendet): seine `job_id`.
fn cc1_laeuft(db: &Path) -> Option<String> {
    let ev = ereignisse_ohne_sperre(db);
    let job = ev.iter().find_map(|(k, p)| {
        (k == "sandbox.angefordert" && p["programm"] == "cc1" && nennt_c_c(&p["argv"]))
            .then(|| p["job_id"].as_str().map(str::to_owned))
            .flatten()
    })?;
    let ist = |art: &str| {
        ev.iter()
            .any(|(k, p)| k == art && p["job_id"] == job.as_str())
    };
    (ist("sandbox.gestartet") && !ist("sandbox.beendet")).then_some(job)
}

/// Der Kindprozess: `schritt` im Prozess mit dem Launcher (nur mit gesetzter Variable [`KIND`]).
#[test]
#[ignore = "nur als Kindprozess von wiederaufnahme_e2e_mit_echtem_broker"]
fn kind_schritt() {
    let Ok(roh) = std::env::var(KIND) else {
        return;
    };
    let v: Value = serde_json::from_str(&roh).expect("argumente");
    let db = v["db"].as_str().expect("db");
    goose_ordner_setzen(Path::new(db));
    let args: Vec<String> = v["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|a| a.as_str().expect("arg").to_owned())
        .collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: v["erhoeht"] == true,
    };
    let (code, out, err) = rufen_mit(&a, &quelle);
    println!("KIND-ENDE {code}\n{out}\n{err}");
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_WA_KONFIG)"]
fn wiederaufnahme_e2e_mit_echtem_broker() {
    let Some(u) = umgebung("PSB_WA_KONFIG") else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER oder PSB_WA_KONFIG nicht gesetzt");
        return;
    };
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 1)));

    // WA-00: Event Store, Journal (Genesis mit Freigabe), Auftrag, Regeln, Profile
    let ordner = tempfile::tempdir().expect("tempdir");
    let wurzel = real(ordner.path());
    let proj = projekt(&wurzel);
    let db = wurzel.join("events.db");
    let db_text = pfad(&db);
    let (info, tabelle) = journal_mit_freigabe(&db, &u);
    println!(
        "WA-00 ok: Journal angelegt, Broker {} beendet, Garantietabelle {tabelle}",
        info.version
    );
    goose_ordner_setzen(&db);
    let ok = |args: &[&str]| -> Value {
        let (code, out, err) = rufen(args);
        assert_eq!(code, 0, "{args:?}: {err}\n{out}");
        json_von(&out)
    };
    let auftrag = wurzel.join("auftrag.txt");
    std::fs::write(&auftrag, AUFTRAG).expect("auftrag");
    ok(&[
        "aufgabe",
        "anlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--titel",
        "Add c",
        "--auftrag-datei",
        &pfad(&auftrag),
        "--von",
        "alice",
    ]);
    let regeln = wurzel.join("regeln.toml");
    std::fs::write(
        &regeln,
        format!(
            "{}\n[[rule]]\nid = \"werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"write\", \"tree\", \"{WERKZEUG_VOLL}\", \"proxy_plan__request_replan\"]\n",
            regeln_text(&proj)
        ),
    )
    .expect("regeln");
    let profile = wurzel.join("profile.toml");
    std::fs::write(&profile, profiltext(server.port, 1, true)).expect("profile");
    let plan = wurzel.join("arbeitsplan.json");
    std::fs::write(&plan, arbeitsplan().to_string()).expect("plan");
    let (regeln, profile, proj_text) = (pfad(&regeln), pfad(&profile), pfad(&proj));
    let v = ok(&[
        "arbeitsplan",
        "vorlegen",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--datei",
        &pfad(&plan),
        "--profile",
        &profile,
        "--von",
        "alice",
    ]);
    let sha = v["sha256"].as_str().expect("sha").to_owned();
    ok(&[
        "arbeitsplan",
        "freigeben",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--sha256",
        &sha,
        "--von",
        "alice",
    ]);
    let jetzt = tm(&db, |tm| tm.store().now_ms());
    plan_freigeben_mit(
        &db_text,
        &wurzel,
        "wf",
        &proj,
        (&info, tabelle),
        8,
        jetzt + 3_600_000,
    );
    println!("WA-01 ok: Arbeitsplan ({sha}) und Prüfplan von einem Menschen freigegeben");

    let (exe, konfig) = (pfad(&u.exe), pfad(&u.konfig));
    let schritt_args: Vec<String> = [
        "schritt",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--arbeitsordner",
        &proj_text,
        "--regeln",
        &regeln,
        "--profile",
        &profile,
        "--projekt",
        "clib",
        "--max-schritte",
        "10",
        "--broker",
        &exe,
        "--broker-konfig",
        &konfig,
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let broker_args = ["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()];
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };

    // WA-02: der Kindprozess schreibt die langsame Quelle und baut; Abbruch während cc1 läuft
    server.aendern(|sk| sk.folge = vec![relativ("src/c.c", &langsam()), bauaufruf()].into());
    // Ausgaben in Dateien (eine volle Pipe hielte den Kindprozess an)
    let kind_aus = wurzel.join("kind.out");
    let kind_err = wurzel.join("kind.err");
    let kind_text = || {
        format!(
            "{}\n{}",
            std::fs::read_to_string(&kind_aus).unwrap_or_default(),
            std::fs::read_to_string(&kind_err).unwrap_or_default()
        )
    };
    let mut kind = Command::new(std::env::current_exe().expect("test-programm"))
        .args([
            "kind_schritt",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(
            KIND,
            json!({ "db": db_text, "args": schritt_args, "erhoeht": u.erhoeht }).to_string(),
        )
        .stdin(Stdio::null())
        .stdout(File::create(&kind_aus).expect("kind.out"))
        .stderr(File::create(&kind_err).expect("kind.err"))
        .spawn()
        .expect("Kindprozess starten");
    let bis = Instant::now() + Duration::from_secs(240);
    let job = loop {
        if let Some(j) = cc1_laeuft(&db) {
            break j;
        }
        if let Some(st) = kind.try_wait().expect("try_wait") {
            panic!("schritt endete vor dem Abbruch ({st}): {}", kind_text());
        }
        if Instant::now() >= bis {
            let _ = kind.kill();
            panic!("cc1 für src/c.c nicht gestartet: {}", kind_text());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    kind.kill().expect("kill");
    let st = kind.wait().expect("wait");
    assert!(!st.success(), "hart beendet");
    assert_eq!(zustand(&db, "wf.schritt-s1"), TaskState::Running);
    println!("WA-02 ok: Abbruch während cc1 (Auftrag {job}) im Container lief");

    // WA-03: broker zeigen (der alte Broker endet mit dem Job Object; Start wiederholen, bis das
    // Journal frei ist)
    let zeigen_args: Vec<&str> = ["broker", "zeigen", "--db", db_text.as_str()]
        .into_iter()
        .chain(broker_args)
        .collect();
    let bis = Instant::now() + Duration::from_secs(60);
    let z = loop {
        let (code, out, err) = rufen_mit(&zeigen_args, &quelle);
        if code == 0 {
            break json_von(&out);
        }
        assert!(Instant::now() < bis, "broker zeigen: {err}");
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(z["lage"], "recovery", "{z}");
    assert_eq!(z["job_id"], job.as_str(), "{z}");
    let pruef = z["pruefauftrag"]["pruef_task"]
        .as_str()
        .expect("pruef_task")
        .to_owned();
    assert_eq!(z["pruefauftrag"]["zustand"], "RECOVERY_REQUIRED", "{z}");
    assert_eq!(
        z["pruefauftrag"]["schritte_laufend"],
        json!(["wf.schritt-s1"]),
        "{z}"
    );
    println!("WA-03 ok: broker zeigen: recovery, Auftrag {job}, Prüf-Task {pruef}");

    // WA-04: broker recover mit Bestätigung des Menschen
    let recover_args: Vec<String> = [
        "broker",
        "recover",
        "--db",
        db_text.as_str(),
        "--von",
        "alice",
        "--grund",
        "proxy-goose was stopped during a check run (KJ-4.5)",
    ]
    .into_iter()
    .chain(broker_args)
    .map(str::to_owned)
    .collect();
    let (code, out, err) = rufen_mit_mensch(&recover_args, &quelle, bestaetigen);
    assert_eq!(code, 0, "{err}\n{out}");
    let r = json_von(&out);
    assert_eq!(r["lage"], "bereit", "{r}");
    assert_eq!(r["pruefauftrag"]["zustand"], "FAILED", "{r}");
    let id = r["approval_id"].as_i64().expect("id");
    let grund = tm(&db, |tm| {
        tm.store()
            .task_events(&pruef)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "task.transition")
            .map(|e| e.payload_value().expect("payload"))
            .next_back()
            .expect("transition")
    });
    assert_eq!(grund["input"]["reason"], recovery_grund(id), "{grund}");
    let angefordert = ereignisse_ohne_sperre(&db)
        .into_iter()
        .filter(|(k, p)| k == "sandbox.angefordert" && p["job_id"] == job.as_str())
        .count();
    assert_eq!(angefordert, 1, "der Auftrag wurde nie wiederholt");
    println!("WA-04 ok: broker recover mit Bestätigung von alice, Prüf-Task FAILED, Broker bereit");

    // WA-05: der Schritt läuft in seiner Sitzung weiter, neuer Prüflauf, Workflow fertig
    let n = server.empfangen().len();
    server.aendern(|sk| sk.folge = vec![relativ("src/c.c", C_C), text("Done.")].into());
    let a: Vec<&str> = schritt_args.iter().map(String::as_str).collect();
    let (code, out, err) = rufen_mit(&a, &quelle);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    let s = &e["schritt"];
    assert_eq!(s["sitzung_neu"], false, "{e}");
    assert_eq!(s["gezogen"], false, "{e}");
    assert_eq!(s["wiederaufnahme"]["unterbrochen"], true, "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    let hinweis = server.empfangen()[n..]
        .iter()
        .any(|a| a.json().to_string().contains(HINWEIS_PRAEFIX));
    assert!(hinweis, "der fortgesetzte Zug bekam den Hinweis");
    assert_eq!(lies(&proj, "src/c.c").as_deref(), Some(C_C));
    tm(&db, |tm| {
        tm.store().verify_chain().expect("Hash-Kette");
        assert!(tm.projection_matches_events().expect("projektion"));
    });
    println!("WA-05 ok: Schritt in seiner Sitzung fortgesetzt, PASS, Workflow COMPLETED");
    println!("WA-ENDE ok");
}
