//! AP 4.I, I-V9: Arbeitsplan End-to-End mit echtem Broker und GCC (Plan `ap4/AP4_4I_PLAN.md`,
//! ADR-024). Die Befehle laufen wie im Programm `proxy-goose` (`cli::run_mit`); `schritt` startet
//! den Broker über `src/broker_start.rs` (Launcher: Job Object, Zufalls-Token, Pipe) und baut im
//! AppContainer mit GCC 15.2.0. Modell = Skript-Server (**kein Modell**, die Antworten stehen im
//! Skript; keine Aussage über Leistung). Menschliche Entscheidungen über die Befehlszeile mit
//! `--von`, wie ein Mensch sie trifft.
//!
//! - **E2E-1:** Auftrag → PLAN-Zug (zwei Schritte) → Freigabe → Schritt 1 mit Bau-FAIL und
//!   Korrektur → PASS → Schritt 2 → Workflow `COMPLETED`; Hash-Kette und Projektion geprüft.
//! - **E2E-2:** Schreibversuch im PLAN-Zug, obwohl die Regeln `write` erlauben: `write` wird im
//!   PLAN-Zug nicht angeboten (D-I5), Goose weist den Aufruf ab, bevor er ausgeführt wird; keine
//!   erlaubende Entscheidung, die Datei bleibt unverändert. Die Phasen-Invariante des Inspector
//!   als zweite Linie zeigt `tests/planung.rs` (KI-4.4).
//! - **E2E-3:** Planänderung nach Schritt 1: Version 2 ist vorgelegt, aber nicht freigegeben; kein
//!   Zug, keine Ziehung, kein Broker. Erst nach der Freigabe geht es mit Schritt 2 weiter.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_arbeitsplan -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_PLAN_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld` und eigenem,
//!   leerem `zustand_basis` (frisches Journal, nie ein produktives)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt `PSB_GCC_BROKER` oder `PSB_PLAN_KONFIG`, meldet der Test "NICHT AUSGEFUEHRT"; die CI
//! prüft die Kennungen bis `PLAN-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::path::{Path, PathBuf};
use std::time::Duration;

use broker_start::LauncherQuelle;
use gemeinsam::pruefaufbau::{mensch, real, schreiben};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::goose_ordner_setzen;
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, plan_freigeben, profiltext, regeln_text, rufen,
    rufen_mit, schreibaufruf, sitzung_starten, skript, text, ALIAS,
};
use proxy_goose_bridge::planung::WERKZEUG_VOLL;
use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_sandbox::prueflauf;
use proxy_tasks::{TaskManager, TaskState, PLAN_DRAWN};
use serde_json::{json, Value};

const AUFTRAG: &str = "Add the function c() to the library.";
/// Schritt 1 kommt vor dem Header aus Schritt 2: die Quelle braucht ihn nicht.
const KAPUTT: &str = "int c(void) { FEHLER }\n";
const RICHTIG: &str = "int c(void){return 3;}\n";
const KOPF: &str = "int c(void);\n";

struct Umgebung {
    exe: PathBuf,
    konfig: PathBuf,
    erhoeht: bool,
}

fn umgebung() -> Option<Umgebung> {
    Some(Umgebung {
        exe: PathBuf::from(std::env::var_os("PSB_GCC_BROKER")?),
        konfig: PathBuf::from(std::env::var_os("PSB_PLAN_KONFIG")?),
        erhoeht: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
    })
}

fn tm<T>(db: &Path, f: impl FnOnce(&mut TaskManager) -> T) -> T {
    let mut ablage = proxy_sandbox::ablage::oeffnen(db).expect("ablage");
    f(ablage.tm())
}

fn ereignisse(db: &Path, art: &str) -> Vec<Value> {
    tm(db, |tm| {
        tm.store()
            .events()
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == art)
            .map(|e| e.payload_value().expect("payload"))
            .collect()
    })
}

fn zustand(db: &Path, task: &str) -> TaskState {
    tm(db, |tm| tm.get(task).expect("task").state)
}

/// Einmalig, mit der Freigabe eines Menschen: Journal des Brokers anlegen (Genesis) und mit dem
/// Event Store abgleichen (wie `e2e_zug.rs`). Danach endet der Broker; `schritt` startet ihn
/// selbst. Liefert, woran der Prüfplan gebunden wird.
fn journal_mit_freigabe(db: &Path, u: &Umgebung) -> (BrokerInfo, u32) {
    let broker = Broker::starten(&BrokerStart {
        exe: u.exe.clone(),
        konfig: u.konfig.clone(),
        erhoeht_erlaubt_ci: u.erhoeht,
        start_frist: Duration::from_secs(20),
    })
    .expect("Broker startet");
    let (info, tabelle) = tm(db, |tm| {
        let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
        let Lage::OhneJournal {
            befund,
            befund_sha256,
        } = verbinden(tm, &mut c0, broker.token()).expect("Abgleich")
        else {
            panic!("frisches Journal erwartet");
        };
        let f = freigabe_anfordern(
            tm,
            &befund,
            &befund_sha256,
            FreigabeArt::JournalGenesis,
            Duration::from_secs(600),
        )
        .expect("anfordern");
        tm.decide(f.id, true, &mensch()).expect("erteilen");
        assert_eq!(
            journal_anlegen(tm, &mut c0, f.id).expect("Genesis"),
            Lage::Bereit
        );
        drop(c0);
        let anker = anker_lesen(tm).expect("anker").expect("Anker");
        let (client, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
        (
            BrokerInfo {
                version: hello.broker.clone(),
                konfig_sha256: hello.konfig_sha256.as_str().to_owned(),
            },
            client.garantien().tabelle_version,
        )
    });
    broker
        .beenden(Duration::from_secs(10))
        .expect("Broker endet");
    (info, tabelle)
}

fn schritt_json(id: &str, titel: &str, beschreibung: &str, datei: &str, dep: &[&str]) -> Value {
    json!({ "id": id, "titel": titel, "beschreibung": beschreibung, "abhaengig_von": dep,
            "dateien": [datei], "kriterien": ["the library builds"], "rolle": "coder" })
}

fn s1() -> Value {
    schritt_json(
        "s1",
        "Implement c",
        "Write src/c.c with c() returning 3.",
        "src/c.c",
        &[],
    )
}

fn arbeitsplan(s2_beschreibung: &str) -> Value {
    json!({
        "format": 1,
        "task": "wf",
        "ziel": "Add c",
        "schritte": [
            s1(),
            schritt_json("s2", "Declare c", s2_beschreibung, "include/c.h", &["s1"]),
        ]
    })
}

fn einreichen(p: Value) -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({ "plan": p }))),
        ..Chat::default()
    }
}

fn aufruf(name: &str, argumente: Value) -> Chat {
    Chat {
        werkzeug: Some((name.to_owned(), argumente)),
        ..Chat::default()
    }
}

/// Projekt mit zwei Quellen und einem Header (baut mit `-std=c11 -Wall -Iinclude`).
fn projekt(wurzel: &Path) -> PathBuf {
    let proj = wurzel.join("proj");
    schreiben(
        &proj,
        "src/a.c",
        "#include \"a.h\"\nint a(void){return 1;}\n",
    );
    schreiben(&proj, "src/b.c", "int b(void){return 2;}\n");
    schreiben(&proj, "include/a.h", "int a(void);\n");
    proj
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_PLAN_KONFIG)"]
fn arbeitsplan_e2e_mit_echtem_broker() {
    let Some(u) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER oder PSB_PLAN_KONFIG nicht gesetzt");
        return;
    };
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));

    // Event Store, Journal (Genesis mit Freigabe), Auftrag, Regeln, Profile
    let ordner = tempfile::tempdir().expect("tempdir");
    let wurzel = real(ordner.path());
    let proj = projekt(&wurzel);
    let db = wurzel.join("events.db");
    let db_text = pfad(&db);
    let (info, tabelle) = journal_mit_freigabe(&db, &u);
    println!(
        "PLAN-00 ok: Journal angelegt, Broker {} beendet, Garantietabelle {tabelle}",
        info.version
    );
    goose_ordner_setzen(&db);
    let auftrag = wurzel.join("auftrag.txt");
    std::fs::write(&auftrag, AUFTRAG).expect("auftrag");
    let ok = |args: &[&str]| -> Value {
        let (code, out, err) = rufen(args);
        assert_eq!(code, 0, "{args:?}: {err}\n{out}");
        json_von(&out)
    };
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
    // Die Regeln erlauben auch `write` und die Werkzeuge von `proxy_plan`; im PLAN-Zug sperrt die
    // Phasen-Invariante trotzdem alles außer Lesen und Einreichen.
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
    let (regeln, profile, proj_text) = (pfad(&regeln), pfad(&profile), pfad(&proj));
    let (exe, konfig) = (pfad(&u.exe), pfad(&u.konfig));
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    let sitzung = sitzung_starten(&db_text, "wf", &proj);
    let planen = || {
        rufen(&[
            "planen",
            "--db",
            &db_text,
            "--task",
            "wf",
            "--session",
            &sitzung,
            "--arbeitsordner",
            &proj_text,
            "--regeln",
            &regeln,
            "--profile",
            &profile,
            "--max-schritte",
            "10",
        ])
    };
    let schritt = || {
        rufen_mit(
            &[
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
            ],
            &quelle,
        )
    };
    let freigeben = |sha: &str| {
        ok(&[
            "arbeitsplan",
            "freigeben",
            "--db",
            &db_text,
            "--task",
            "wf",
            "--sha256",
            sha,
            "--von",
            "alice",
        ]);
    };

    // PLAN-01 (E2E-2, E2E-1): Schreibversuch im PLAN-Zug, dann Einreichung von Version 1
    let a_vorher = std::fs::read_to_string(proj.join("src").join("a.c")).expect("a.c");
    server.aendern(|sk| {
        sk.folge = vec![
            aufruf("write", json!({ "path": "src/a.c", "content": "kaputt" })),
            einreichen(arbeitsplan("Write include/c.h with the prototype of c().")),
            text("Plan submitted."),
        ]
        .into()
    });
    let (code, out, err) = planen();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["zustand"], "AWAITING_APPROVAL", "{e}");
    assert_eq!(e["arbeitsplan"]["version"], 1, "{e}");
    let sha1 = e["arbeitsplan"]["sha256"].as_str().expect("sha").to_owned();
    assert_eq!(
        std::fs::read_to_string(proj.join("src").join("a.c")).expect("a.c"),
        a_vorher,
        "im PLAN-Zug nichts geschrieben"
    );
    let erlaubt: Vec<Value> = ereignisse(&db, "policy.decision")
        .into_iter()
        .filter(|d| d["goose"]["werkzeug"] == "write" && d["decision"]["effect"] != "deny")
        .collect();
    assert!(erlaubt.is_empty(), "{erlaubt:?}");
    let zweite = chat_anfragen(&server)[1]["messages"].to_string();
    assert!(
        zweite.contains("Tool 'write' was not available in this request"),
        "{zweite}"
    );
    println!("PLAN-01 ok: PLAN-Zug, Version 1 vorgelegt ({sha1}); Schreibversuch abgewiesen");

    // PLAN-02: Freigabe durch einen Menschen, Prüfplan des Workflow
    freigeben(&sha1);
    let jetzt = tm(&db, |tm| tm.store().now_ms());
    plan_freigeben(&db_text, &wurzel, "wf", &proj, &info, tabelle, jetzt);
    println!("PLAN-02 ok: Arbeitsplan und Prüfplan von einem Menschen freigegeben");

    // PLAN-03 (E2E-1): Schritt 1 baut zuerst nicht (GCC im Container), das Modell korrigiert,
    // das Gate besteht, der Schritt schließt mit Nachweis ab
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(&proj.join("src").join("c.c"), KAPUTT, 42),
            text("Step 1 done."),
            schreibaufruf(&proj.join("src").join("c.c"), RICHTIG, 42),
            text("Step 1 fixed."),
        ]
        .into()
    });
    let (code, out, err) = schritt();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    let s = &e["schritt"];
    assert_eq!(s["id"], "s1", "{e}");
    assert_eq!(s["gezogen"], true, "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["zustand"], "RUNNING", "{e}");
    let laeufe = tm(&db, |tm| prueflauf::kettenlaeufe(tm, "wf").expect("laeufe"));
    assert_eq!(laeufe.len(), 2, "FAIL und PASS: {laeufe:?}");
    assert_ne!(laeufe[0].task.state, TaskState::Completed, "{laeufe:?}");
    assert_eq!(laeufe[1].task.state, TaskState::Completed, "{laeufe:?}");
    println!(
        "PLAN-03 ok: Schritt 1 mit Bau-FAIL ({}) und Korrektur, Gate PASS, COMPLETED",
        laeufe[0].task.state.as_str()
    );

    // PLAN-04 (E2E-3): Planänderung durch einen Menschen; Version 2 vorgelegt, nicht freigegeben:
    // kein Zug, keine Ziehung
    let e = ok(&[
        "arbeitsplan",
        "neu",
        "--db",
        &db_text,
        "--task",
        "wf",
        "--von",
        "alice",
        "--grund",
        "Say in step 2 that the header declares c().",
    ]);
    assert_eq!(e["zustand"], "PLANNING", "{e}");
    server.aendern(|sk| {
        sk.folge = vec![
            einreichen(arbeitsplan("Write include/c.h; it declares c().")),
            text("Plan submitted."),
        ]
        .into()
    });
    let (code, out, err) = planen();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["arbeitsplan"]["version"], 2, "{e}");
    let sha2 = e["arbeitsplan"]["sha256"].as_str().expect("sha").to_owned();
    let (z, c) = (
        ereignisse(&db, PLAN_DRAWN).len(),
        chat_anfragen(&server).len(),
    );
    let (code, out, err) = schritt();
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("waits for approval"), "{err}");
    assert_eq!(ereignisse(&db, PLAN_DRAWN).len(), z, "keine Ziehung");
    assert_eq!(chat_anfragen(&server).len(), c, "kein Zug");
    assert_eq!(zustand(&db, "wf"), TaskState::AwaitingApproval);
    println!("PLAN-04 ok: Version 2 ohne Freigabe: {}", err.trim());

    // PLAN-05 (E2E-1): nach der Freigabe von Version 2 Schritt 2, dann der Workflow
    freigeben(&sha2);
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(&proj.join("include").join("c.h"), KOPF, 42),
            text("Step 2 done."),
        ]
        .into()
    });
    let (code, out, err) = schritt();
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    let s = &e["schritt"];
    assert_eq!(s["id"], "s2", "{e}");
    assert_eq!(s["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    assert_eq!(
        e["workflow_gestartet"], true,
        "neue Ziehung 0 aus Version 2: {e}"
    );
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true, "{e}");
    let z = ereignisse(&db, PLAN_DRAWN);
    let je = |s: Option<&str>| z.iter().filter(|e| e["schritt"].as_str() == s).count();
    assert_eq!(
        (je(None), je(Some("s1")), je(Some("s2"))),
        (2, 1, 1),
        "{z:?}"
    );
    println!("PLAN-05 ok: Schritt 2 COMPLETED, Workflow COMPLETED");

    // PLAN-06: Hash-Kette und Projektion
    tm(&db, |tm| {
        let n = tm.store().verify_chain().expect("Hash-Kette");
        assert!(tm.projection_matches_events().expect("projektion"));
        println!(
            "PLAN-06 ok: Hash-Kette gültig ({n} Ereignisse), Projektion gleich den Ereignissen"
        );
    });
    println!("PLAN-ENDE ok");
}
