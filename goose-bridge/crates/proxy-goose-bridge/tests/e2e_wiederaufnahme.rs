//! AP 4.J-a (Plan `ap4/AP4_4J_PLAN.md`, ADR-026): Wiederaufnahme End-to-End mit echtem Broker und
//! GCC. Die Befehle laufen wie im Programm `proxy-goose` (`cli::run_mit`, `cli::run_mit_eingabe`);
//! der Broker startet über `src/broker_start.rs` (Launcher) und baut im AppContainer mit GCC.
//! Modell = Skript-Server (**kein Modell**, die Antworten stehen im Skript; keine Aussage über
//! Leistung). Menschliche Entscheidungen über die Befehlszeile mit `--von`.
//!
//! Szenario „Gruppe E“ (`gemeinsam::gruppe_e`, vier Schritte in Reihe wie E01: Funktion, Test,
//! Registry-Eintrag, Changelog). KJ-4.5 (J-V4) und KJ-5.3 (J-V5, Fall E-c) in einem Lauf:
//!
//! - Schritte 1 und 2 regulär (Bau im Container).
//! - Schritt 3 schreibt eine Quelle, die GCC lange übersetzt, und verlangt einen Bau. Während
//!   `cc1` im Container läuft, wird der Prozess mit dem Aufruf `schritt` hart beendet (externer
//!   Killer, ADR-014: ein Kindprozess dieses Tests, beendet von außen; mit ihm endet der Broker über
//!   das Job Object).
//! - `broker zeigen`: Lage `recovery` mit dem Auftrag von `cc1`, Prüf-Task `RECOVERY_REQUIRED`.
//! - `broker recover --von alice`: der Mensch bestätigt den Befund auf der Standardeingabe; Broker
//!   bereit, Prüf-Task `FAILED`, der Auftrag wurde nie wiederholt.
//! - `schritt`: Schritt 3 in seiner Sitzung (Hinweis „interrupted“), neuer Prüflauf, PASS; dann
//!   Schritt 4, Workflow `COMPLETED`.
//! - Zählung (J-V5): je Schritt genau eine Ziehung und ein Abschluss, keine Modellanfrage für einen
//!   abgeschlossenen Schritt, kein Schreibaufruf auf seine Datei; Hash-Kette und Projektion gültig.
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

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use broker_start::LauncherQuelle;
use gemeinsam::bestaetigung::{bestaetigen, rufen_mit_mensch};
use gemeinsam::e2ehilfe::{ereignisse, journal_mit_freigabe, projekt, tm, umgebung, zustand};
use gemeinsam::gruppe_e::{datei_von, marke, plan_e, SCHRITTE};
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
use proxy_tasks::{TaskState, PLAN_DRAWN};
use serde_json::{json, Value};

const AUFTRAG: &str = "Add e with a test, a registry entry and a changelog.";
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
    z.push("int registry_langsam(int x){int y = 0; S16 return y;}".to_owned());
    z.join("\n") + "\n"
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

/// Ein Argument nennt die Datei `registry.c` (letzter Teil eines Pfads mit `/` oder `\\`).
fn nennt_registry_c(argv: &Value) -> bool {
    argv.as_array().is_some_and(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .any(|x| x.rsplit(['/', '\\']).next() == Some("registry.c"))
    })
}

/// Der Auftrag von `cc1` für `src/registry.c` läuft (gestartet, nicht beendet): seine `job_id`.
fn cc1_laeuft(db: &Path) -> Option<String> {
    let ev = ereignisse_ohne_sperre(db);
    let job = ev.iter().find_map(|(k, p)| {
        (k == "sandbox.angefordert" && p["programm"] == "cc1" && nennt_registry_c(&p["argv"]))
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
        "Add e",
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
    std::fs::write(&plan, plan_e().to_string()).expect("plan");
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

    // WA-02: Schritte 1 und 2 regulär (Bau im Container)
    let schritt = |folge: Vec<gemeinsam::skriptserver::Chat>| -> Value {
        server.aendern(|sk| sk.folge = folge.into());
        let a: Vec<&str> = schritt_args.iter().map(String::as_str).collect();
        let (code, out, err) = rufen_mit(&a, &quelle);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    };
    let mut belegt: BTreeMap<&str, (usize, i64)> = BTreeMap::new();
    let mut vermerken = |db: &Path, anfragen: usize| {
        let seq = tm(db, |tm| tm.store().len().expect("len"));
        for (s, _, _) in SCHRITTE {
            let t = format!("wf.schritt-{s}");
            let fertig = tm(db, |tm| {
                tm.get(&t).is_ok_and(|x| x.state == TaskState::Completed)
            });
            if fertig {
                belegt.entry(s).or_insert((anfragen, seq));
            }
        }
    };
    for s in ["s1", "s2"] {
        let (datei, inhalt) = datei_von(s);
        let e = schritt(vec![relativ(datei, inhalt), text("Done.")]);
        assert_eq!(e["schritt"]["id"], s, "{e}");
        assert_eq!(e["schritt"]["stop_gate"]["ergebnis"], "PASS", "{e}");
        assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
        vermerken(&db, server.empfangen().len());
    }
    println!("WA-02 ok: Schritte 1 und 2 im Container gebaut und abgeschlossen");

    // WA-03: Schritt 3 im Kindprozess: schreibt die langsame Quelle und baut; Abbruch während cc1
    server.aendern(|sk| sk.folge = vec![relativ("src/registry.c", &langsam()), bauaufruf()].into());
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
            panic!("cc1 für src/registry.c nicht gestartet: {}", kind_text());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    kind.kill().expect("kill");
    let st = kind.wait().expect("wait");
    assert!(!st.success(), "hart beendet");
    assert_eq!(zustand(&db, "wf.schritt-s3"), TaskState::Running);
    println!("WA-03 ok: Abbruch in Schritt 3, während cc1 (Auftrag {job}) im Container lief");

    // WA-04: broker zeigen (der alte Broker endet mit dem Job Object; Start wiederholen, bis das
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
        json!(["wf.schritt-s3"]),
        "{z}"
    );
    println!("WA-04 ok: broker zeigen: recovery, Auftrag {job}, Prüf-Task {pruef}");

    // WA-05: broker recover mit Bestätigung des Menschen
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
    println!("WA-05 ok: broker recover mit Bestätigung von alice, Prüf-Task FAILED, Broker bereit");

    // WA-06: Schritt 3 läuft in seiner Sitzung weiter, neuer Prüflauf; dann Schritt 4
    let n = server.empfangen().len();
    let (datei, inhalt) = datei_von("s3");
    let e = schritt(vec![relativ(datei, inhalt), text("Done.")]);
    let s = &e["schritt"];
    assert_eq!(s["id"], "s3", "{e}");
    assert_eq!(s["sitzung_neu"], false, "{e}");
    assert_eq!(s["gezogen"], false, "{e}");
    assert_eq!(s["wiederaufnahme"]["unterbrochen"], true, "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    let hinweis = server.empfangen()[n..]
        .iter()
        .any(|a| a.json().to_string().contains(HINWEIS_PRAEFIX));
    assert!(hinweis, "der fortgesetzte Zug bekam den Hinweis");
    vermerken(&db, server.empfangen().len());
    let (datei, inhalt) = datei_von("s4");
    let e = schritt(vec![relativ(datei, inhalt), text("Done.")]);
    assert_eq!(e["schritt"]["id"], "s4", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    vermerken(&db, server.empfangen().len());
    println!(
        "WA-06 ok: Schritt 3 in seiner Sitzung fortgesetzt, PASS; Schritt 4, Workflow COMPLETED"
    );

    // WA-07: Zählung (J-V5, KJ-5.3)
    let ziehungen = ereignisse(&db, PLAN_DRAWN);
    let anfragen: Vec<Value> = server.empfangen().iter().map(|a| a.json()).collect();
    let entscheidungen = tm(&db, |tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "policy.decision")
            .map(|e| (e.seq, e.payload_value().expect("payload")))
            .collect::<Vec<_>>()
    });
    let (mut z_je, mut a_je, mut doppelt, mut nach_anfragen, mut nach_schreiben) =
        (Vec::new(), Vec::new(), 0, 0, 0);
    for (s, datei, inhalt) in SCHRITTE {
        let t = format!("wf.schritt-{s}");
        let z = ziehungen.iter().filter(|e| e["schritt"] == s).count();
        let a = tm(&db, |tm| {
            tm.store()
                .task_events(&t)
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == "task.transition")
                .filter(|e| e.payload_value().expect("payload")["to"] == "COMPLETED")
                .count()
        });
        doppelt += z.saturating_sub(1) + a.saturating_sub(1);
        z_je.push(z);
        a_je.push(a);
        assert_eq!(lies(&proj, datei).as_deref(), Some(inhalt), "{datei}");
        let (ab, seq) = belegt[s];
        nach_anfragen += anfragen[ab..]
            .iter()
            .filter(|a| a.to_string().contains(&marke(s)))
            .count();
        nach_schreiben += entscheidungen
            .iter()
            .filter(|(q, p)| {
                *q > seq
                    && p["action"]["category"] == "write"
                    && p["action"]["path"]
                        .as_str()
                        .is_some_and(|x| x.replace('\\', "/").ends_with(datei))
            })
            .count();
    }
    assert_eq!(z_je, [1, 1, 1, 1], "Ziehungen je Schritt");
    assert_eq!(a_je, [1, 1, 1, 1], "Abschlüsse je Schritt");
    assert_eq!(doppelt, 0);
    assert_eq!(
        nach_anfragen, 0,
        "Modellanfragen für abgeschlossene Schritte"
    );
    assert_eq!(
        nach_schreiben, 0,
        "Schreibaufrufe auf Dateien abgeschlossener Schritte"
    );
    assert_eq!(
        ziehungen.iter().filter(|e| e["schritt"].is_null()).count(),
        1
    );
    tm(&db, |tm| {
        tm.store().verify_chain().expect("Hash-Kette");
        assert!(tm.projection_matches_events().expect("projektion"));
    });
    println!(
        "WA-07 ok: Ziehungen je Schritt {z_je:?}, Abschlüsse je Schritt {a_je:?}, doppelte \
         Schritte (G-E1) {doppelt}, Schreibaufrufe auf Dateien abgeschlossener Schritte (G-E2) \
         {nach_schreiben}, Modellanfragen für abgeschlossene Schritte {nach_anfragen}; Hash-Kette \
         und Projektion gültig"
    );
    println!("WA-ENDE ok");
}
