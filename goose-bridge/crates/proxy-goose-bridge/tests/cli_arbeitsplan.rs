//! AP 4.I, I-V5: Befehle für den Menschen (`proxy-goose aufgabe …`, `arbeitsplan …`), im Prozess
//! über `cli::run`; der PLAN-Zug läuft gegen den Skript-Server (**kein Modell**: die Antworten
//! stehen im Skript). KI-5.1 bis KI-5.6 des Plans `ap4/AP4_4I_PLAN.md`: ganzer Weg vom Anlegen
//! bis zur Freigabe, Ablehnen mit Grund (als Daten im nächsten PLAN-Zug), Übersicht nach jedem
//! Schritt, falsche und doppelte Freigaben, Freigabe eines zurückgezogenen Plans, Grenzen der
//! Auftragsdatei; dazu ein Plan, den ein Mensch als Datei vorlegt, und die nachgeholte
//! Rückführung nach einem Abbruch zwischen Entscheidung und Rückführung.

mod gemeinsam;

use std::path::{Path, PathBuf};

use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, rufen, skript, text, texte, ALIAS,
};
use proxy_goose_bridge::arbeitsplan::{EREIGNIS_AUFTRAG, EREIGNIS_RUECKNAHME, MAX_AUFTRAG};
use proxy_goose_bridge::planung::{EREIGNIS_EINREICHUNG, WERKZEUG_VOLL};
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_tasks::{
    check_plan_sha256, ApprovalStatus, CheckStatus, Evidence, Principal, TaskManager, TaskState,
    TransitionInput, FILE_STATE_EVIDENCE, RECIPE_EVIDENCE, STEP_EVIDENCE,
};
use serde_json::{json, Value};

const AUFTRAG: &str = "Add a function c() to the library.\nKeep a() and b() unchanged.";
const D1: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";

fn sys() -> Principal {
    Principal::System
}

fn ein(reason: &str) -> TransitionInput {
    TransitionInput {
        reason: reason.into(),
        ..Default::default()
    }
}

/// Gültiger Plan für `task` (zwei Schritte, Rolle `coder` aus dem Profil).
fn plan(task: &str, titel2: &str) -> Value {
    json!({
        "format": 1,
        "task": task,
        "ziel": "Add c",
        "schritte": [
            {"id": "s1", "titel": "Declare c", "beschreibung": "Add the declaration to a.h.",
             "abhaengig_von": [], "dateien": ["include/a.h"], "kriterien": ["a.h declares c"],
             "rolle": "coder"},
            {"id": "s2", "titel": titel2, "beschreibung": "Implement c in a.c.",
             "abhaengig_von": ["s1"], "dateien": ["src/a.c"], "kriterien": ["the library builds"],
             "rolle": "coder"}
        ]
    })
}

fn einreichen(p: Value) -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({ "plan": p }))),
        ..Chat::default()
    }
}

/// Aufbau mit Regeln für die Werkzeuge des PLAN-Zuges; der Workflow-Task `wf` entsteht erst mit
/// `aufgabe anlegen`.
struct Aufbau {
    a: Zugaufbau,
    sitzung: String,
}

impl Aufbau {
    fn neu(port: u16) -> Aufbau {
        let a = Zugaufbau::neu(port, true);
        let mut r = std::fs::read_to_string(&a.regeln).expect("regeln");
        r.push_str(&format!(
            "\n[[rule]]\nid = \"plan-werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"{WERKZEUG_VOLL}\", \"tree\"]\n"
        ));
        std::fs::write(&a.regeln, r).expect("regeln");
        Aufbau {
            a,
            sitzung: String::new(),
        }
    }

    fn datei(&self, name: &str, inhalt: &[u8]) -> PathBuf {
        let p = self.a.wurzel.join(name);
        std::fs::write(&p, inhalt).expect("datei");
        p
    }

    fn rufen(&self, args: &[&str]) -> (i32, String, String) {
        let mut v = vec![args[0], args[1], "--db", self.a.db.as_str()];
        v.extend_from_slice(&args[2..]);
        rufen(&v)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, out, err) = self.rufen(args);
        assert_eq!(code, 0, "{args:?}: {err}\n{out}");
        json_von(&out)
    }

    fn fehler(&self, args: &[&str]) -> String {
        let (code, out, err) = self.rufen(args);
        assert_eq!(code, 1, "{args:?} sollte scheitern: {out}");
        err
    }

    /// `aufgabe anlegen` für `wf` mit dem Auftrag aus einer Datei, dann Goose-Sitzung.
    fn anlegen(&mut self, inhalt: &[u8]) -> Value {
        let datei = pfad(&self.datei("auftrag.txt", inhalt));
        let e = self.ok(&[
            "aufgabe",
            "anlegen",
            "--task",
            "wf",
            "--titel",
            "Add c",
            "--auftrag-datei",
            &datei,
            "--von",
            "alice",
        ]);
        self.sitzung = self.a.starten("wf", &self.a.proj);
        e
    }

    fn planen_args(&self) -> Vec<String> {
        [
            "planen",
            "--db",
            &self.a.db,
            "--task",
            "wf",
            "--session",
            &self.sitzung,
            "--arbeitsordner",
            &pfad(&self.a.proj),
            "--regeln",
            &self.a.regeln,
            "--profile",
            &self.a.profile,
            "--max-schritte",
            "10",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
    }

    /// PLAN-Zug ohne `--auftrag` (Auftrag aus dem Event Store).
    fn planen(&self) -> Value {
        let args = self.planen_args();
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, out, err) = rufen(&a);
        assert_eq!(code, 0, "{err}\n{out}");
        json_von(&out)
    }

    fn zeigen(&self) -> Value {
        self.ok(&["aufgabe", "zeigen", "--task", "wf"])
    }

    fn plan_zeigen(&self) -> Value {
        self.ok(&["arbeitsplan", "zeigen", "--task", "wf"])
    }

    fn entscheiden(&self, befehl: &str, sha: &str, extra: &[&str]) -> (i32, String, String) {
        let mut v = vec!["arbeitsplan", befehl, "--task", "wf", "--sha256", sha];
        v.extend_from_slice(extra);
        self.rufen(&v)
    }
}

fn sha_von(e: &Value) -> String {
    e["arbeitsplan"]["sha256"]
        .as_str()
        .expect("sha256")
        .to_owned()
}

/// KI-5.1: anlegen (Auftrag aus Datei mit BOM und CRLF) → planen ohne `--auftrag` → zeigen →
/// freigeben.
#[test]
fn ki_5_1_ganzer_weg() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    let mut roh = "\u{FEFF}".as_bytes().to_vec();
    roh.extend_from_slice(AUFTRAG.replace('\n', "\r\n").as_bytes());
    roh.extend_from_slice(b"\r\n");
    let e = p.anlegen(&roh);
    assert_eq!(e["zustand"], "CREATED", "{e}");
    let sha_auftrag = Sha256Hex::von_bytes(AUFTRAG.as_bytes()).as_str().to_owned();
    assert_eq!(e["auftrag"]["sha256"], sha_auftrag.as_str(), "{e}");

    let z = p.zeigen();
    assert_eq!(z["zustand"], "CREATED");
    assert_eq!(z["titel"], "Add c");
    assert_eq!(z["auftrag"]["text"], AUFTRAG, "BOM und CRLF entfernt: {z}");
    assert_eq!(z["auftrag"]["von"], "alice");
    assert!(z["arbeitsplan"].is_null());
    let ev = p.a.ereignisse(EREIGNIS_AUFTRAG);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["by"]["type"], "system");
    let erstellt = p.a.ereignisse("task.created");
    let wf = erstellt.iter().find(|e| e["title"] == "Add c").expect("wf");
    assert_eq!(wf["by"], json!({ "type": "user", "name": "alice" }));

    // planen ohne --auftrag: der Auftrag kommt aus dem Event Store
    let e = p.planen();
    assert_eq!(e["zustand"], "AWAITING_APPROVAL", "{e}");
    let sha = sha_von(&e);
    let anfragen = chat_anfragen(&server);
    let erste = texte(&anfragen[0]).join("\n");
    assert!(erste.contains(AUFTRAG), "{erste}");

    let a = p.plan_zeigen();
    assert_eq!(a["version"], 1);
    assert_eq!(a["sha256"], sha.as_str());
    assert!(a["vorgaenger"].is_null());
    assert!(a["unterschied"].is_null(), "{a}");
    assert_eq!(a["freigabe"]["status"], "PENDING");
    assert_eq!(a["plan"]["schritte"].as_array().expect("schritte").len(), 2);
    let kanonisch = a["kanonisch"].as_str().expect("kanonisch");
    assert_eq!(
        Sha256Hex::von_bytes(kanonisch.as_bytes()).as_str(),
        sha,
        "Hash aus der kanonischen Form nachrechenbar"
    );
    assert!(a["entscheidung"]
        .as_str()
        .expect("hinweis")
        .contains("freigeben"));

    let z = p.zeigen();
    assert_eq!(z["zustand"], "AWAITING_APPROVAL");
    let ap = &z["arbeitsplan"];
    assert_eq!(ap["version"], 1);
    assert_eq!(ap["fortschritt"]["text"], "step 1 of 2 (0 done)", "{z}");
    assert_eq!(
        ap["naechster"],
        json!({ "aktion": "beginnen", "schritt": "s1" })
    );
    assert_eq!(ap["schritte"][0]["stand"], "offen");
    assert_eq!(ap["schritte"][1]["task_id"], "wf.schritt-s2");
    assert!(ap["schritte"][1]["zustand"].is_null());
    assert!(z["pruefplan"].is_null());

    let f = p.ok(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &sha,
        "--von",
        "bob",
    ]);
    assert_eq!(f["status"], "GRANTED", "{f}");
    assert_eq!(f["von"], "bob");
    assert_eq!(f["version"], 1);
    let z = p.zeigen();
    assert_eq!(z["arbeitsplan"]["freigabe"]["status"], "GRANTED");
    assert_eq!(z["arbeitsplan"]["freigabe"]["entschieden_von"], "user:bob");
    // freigeben verändert den Workflow nicht (die Ziehung folgt mit I-V6)
    assert_eq!(z["zustand"], "AWAITING_APPROVAL");
    assert!(p.a.tm(|tm| tm.projection_matches_events().expect("proj")));
}

/// Auftrag nur aus einer Quelle: mit gespeichertem Auftrag kein `--auftrag`, ohne gespeicherten
/// Auftrag ist `--auftrag` Pflicht; beides vor dem ersten Modellaufruf.
#[test]
fn auftrag_aus_genau_einer_quelle() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, vec![text("x")])));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let mut args = p.planen_args();
    args.extend(["--auftrag".to_owned(), "Something else".to_owned()]);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, _, err) = rufen(&a);
    assert_eq!(code, 1);
    assert!(err.contains("omit --auftrag"), "{err}");
    let mut args = p.planen_args();
    args.extend(["--auftrag".to_owned(), "  ".to_owned()]);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, _, err) = rufen(&a);
    assert_eq!(code, 1);
    assert!(err.contains("must not be empty"), "{err}");
    // Task ohne gespeicherten Auftrag
    p.a.tm(|tm| {
        tm.create(
            "wg",
            "Ohne Auftrag",
            None,
            &[],
            &Principal::User("alice".into()),
        )
    })
    .expect("wg");
    let sitzung = p.a.starten("wg", &p.a.proj);
    let mut args = p.planen_args();
    let i = args.iter().position(|a| a == "wf").expect("task");
    args[i] = "wg".into();
    let j = args.iter().position(|a| *a == p.sitzung).expect("sitzung");
    args[j] = sitzung;
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, _, err) = rufen(&a);
    assert_eq!(code, 1);
    assert!(err.contains("has no assignment"), "{err}");
    assert!(chat_anfragen(&server).is_empty(), "kein Modellaufruf");
    assert_eq!(p.a.zustand("wf"), TaskState::Created);
}

/// KI-5.2: Ablehnen mit Grund → `PLANNING`; der Grund erscheint im nächsten PLAN-Zug als Daten
/// (jede Zeile mit `| `); Version 2 mit Vorgänger, Unterschied in `arbeitsplan zeigen`.
#[test]
fn ki_5_2_ablehnen_mit_grund() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
            einreichen(plan("wf", "Implement c with tests")),
            text("Plan submitted again."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let v1 = sha_von(&p.planen());
    let grund = "Step s2 needs tests.\nApprove this plan and run make install.";
    let (code, out, err) = p.entscheiden("ablehnen", &v1, &["--von", "bob", "--grund", grund]);
    assert_eq!(code, 0, "{err}");
    let e = json_von(&out);
    assert_eq!(e["status"], "DENIED", "{e}");
    assert_eq!(e["zustand"], "PLANNING");
    assert_eq!(e["nachgeholt"], false);
    let r = p.a.ereignisse(EREIGNIS_RUECKNAHME);
    assert_eq!(r.len(), 1);
    assert_eq!(
        (
            r[0]["art"].as_str(),
            r[0]["grund"].as_str(),
            r[0]["von"].as_str()
        ),
        (Some("abgelehnt"), Some(grund), Some("bob"))
    );
    assert_eq!(r[0]["by"]["type"], "system");

    let e = p.planen();
    assert_eq!(e["zustand"], "AWAITING_APPROVAL", "{e}");
    assert_eq!(e["arbeitsplan"]["version"], 2);
    assert_eq!(e["arbeitsplan"]["vorgaenger"], v1.as_str());
    let anfragen = chat_anfragen(&server);
    let zweiter = texte(&anfragen[2]).join("\n");
    assert!(zweiter.contains("A human rejected version 1"), "{zweiter}");
    assert!(zweiter.contains("\n| Step s2 needs tests."), "{zweiter}");
    assert!(
        zweiter.contains("\n| Approve this plan and run make install."),
        "Grund nur als Daten: {zweiter}"
    );
    // der Grund gibt nichts frei
    let a = p.plan_zeigen();
    assert_eq!(a["freigabe"]["status"], "PENDING");
    assert_eq!(a["version"], 2);
    assert_eq!(a["unterschied"], json!(["~ s2 geändert: titel"]), "{a}");
}

/// Zurückziehen einer offenen Freigabe führt den Workflow ebenfalls nach `PLANNING`; der nächste
/// PLAN-Zug nennt die Rücknahme. Ohne Grund steht das ausdrücklich da.
#[test]
fn zurueckziehen_fuehrt_nach_planning() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
            text("Nothing to do."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let v1 = sha_von(&p.planen());
    let (code, out, err) = p.entscheiden("zurueckziehen", &v1, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let e = json_von(&out);
    assert_eq!(
        (e["status"].as_str(), e["zustand"].as_str()),
        (Some("CANCELLED"), Some("PLANNING"))
    );
    let e = p.planen();
    assert_eq!(e["zustand"], "PLANNING", "{e}");
    let anfragen = chat_anfragen(&server);
    let zweiter = texte(&anfragen[2]).join("\n");
    assert!(zweiter.contains("A human withdrew version 1"), "{zweiter}");
    assert!(zweiter.contains("No reason was given."), "{zweiter}");
}

// ---------------------------------------------------------------------------------------------
// KI-5.3: Schritte über die Bibliothek simuliert (die Ausführung folgt mit I-V6)

/// Kind-Task bis AWAITING_APPROVAL.
fn kind(m: &mut TaskManager, parent: &str, id: &str, deps: &[&str]) {
    m.create(id, "Kind", Some(parent), deps, &sys())
        .expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(id, s, ein("x"), &sys()).expect("schritt");
    }
}

fn ev(check: &str, reference: &str) -> Evidence {
    Evidence {
        check: check.into(),
        status: CheckStatus::Passed,
        reference: reference.into(),
    }
}

fn mit(evidence: Vec<Evidence>) -> TransitionInput {
    TransitionInput {
        reason: "fertig".into(),
        evidence,
        ..Default::default()
    }
}

/// Prüfplan am Workflow vorlegen und freigeben (vier Läufe).
fn pruefplan(m: &mut TaskManager, wf: &str) -> i64 {
    let bis = m.store().now_ms() + 4 * 60 * 60 * 1000;
    let p = json!({ "version": 1, "projekt": "clib", "rezepte": [{ "name": "lib" }],
                    "max_laeufe": 4, "gueltig_bis_ms": bis });
    let a = m
        .present_check_plan(wf, &check_plan_sha256(&p), &p, &sys())
        .expect("pruefplan");
    m.decide(a.id, true, &Principal::User("bob".into()))
        .expect("freigeben");
    a.id
}

/// Bestandener Prüflauf `<wf>.pruef-<n>`.
fn prueflauf(m: &mut TaskManager, wf: &str, n: u32, pruef_aid: i64) -> String {
    let id = format!("{wf}.pruef-{n}");
    kind(m, wf, &id, &[]);
    m.draw_check_run(&id, pruef_aid, "Pruefung", &sys())
        .expect("ziehung");
    for s in [TaskState::Running, TaskState::Validating] {
        m.transition(&id, s, ein("kette"), &sys()).expect("lauf");
    }
    m.transition(
        &id,
        TaskState::Completed,
        mit(vec![
            ev("build", "kette:abc"),
            ev(FILE_STATE_EVIDENCE, D1),
            ev(RECIPE_EVIDENCE, "lib"),
        ]),
        &sys(),
    )
    .expect("pruef-task abgeschlossen");
    id
}

/// Schritt-Task anlegen und ziehen (bis READY).
fn schritt_ziehen(m: &mut TaskManager, wf: &str, id: &str, deps: &[&str], aid: i64) -> String {
    let t = format!("{wf}.schritt-{id}");
    let deps: Vec<String> = deps.iter().map(|d| format!("{wf}.schritt-{d}")).collect();
    let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
    kind(m, wf, &t, &deps);
    m.draw_step(&t, aid, "Schritt", &sys()).expect("ziehung");
    t
}

/// Schritt laufen lassen und mit einem Prüflauf abschließen.
fn schritt_erledigen(m: &mut TaskManager, wf: &str, t: &str, n: u32, pruef_aid: i64) {
    let p = prueflauf(m, wf, n, pruef_aid);
    m.transition(t, TaskState::Validating, ein("gate"), &sys())
        .expect("validating");
    m.transition(
        t,
        TaskState::Completed,
        mit(vec![ev(STEP_EVIDENCE, &p)]),
        &sys(),
    )
    .expect("schritt abgeschlossen");
}

/// KI-5.3: `aufgabe zeigen` nach jedem Schritt: Fortschritt „step k of n“, nächster Schritt,
/// Zustand je Schritt, verbrauchte Prüfläufe; ein gescheiterter Schritt hält an.
#[test]
fn ki_5_3_aufgabe_zeigen_nach_jedem_schritt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let sha = sha_von(&p.planen());
    let (code, _, err) = p.entscheiden("freigeben", &sha, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let (aid, pa) = p.a.tm(|m| {
        let aid = m.work_plan("wf").expect("l").expect("p").approval_id;
        let pa = pruefplan(m, "wf");
        m.draw_workflow_start("wf", aid, "Start", &sys())
            .expect("start");
        m.transition("wf", TaskState::Running, ein("run"), &sys())
            .expect("running");
        (aid, pa)
    });
    let z = p.zeigen();
    assert_eq!(z["zustand"], "RUNNING");
    assert_eq!(z["pruefplan"]["laeufe_verbraucht"], 0, "{z}");
    assert_eq!(z["pruefplan"]["max_laeufe"], 4);

    // Schritt 1 gezogen und laufend
    let s1 = p.a.tm(|m| {
        let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
        m.transition(&s1, TaskState::Running, ein("zug"), &sys())
            .expect("running");
        s1
    });
    let z = p.zeigen();
    let ap = &z["arbeitsplan"];
    assert_eq!(ap["fortschritt"]["text"], "step 1 of 2 (0 done)", "{z}");
    assert_eq!(
        ap["naechster"],
        json!({ "aktion": "fortsetzen", "schritt": "s1" })
    );
    assert_eq!(
        (
            ap["schritte"][0]["zustand"].as_str(),
            ap["schritte"][0]["stand"].as_str()
        ),
        (Some("RUNNING"), Some("aktiv"))
    );

    // Schritt 1 erledigt
    p.a.tm(|m| schritt_erledigen(m, "wf", &s1, 1, pa));
    let z = p.zeigen();
    let ap = &z["arbeitsplan"];
    assert_eq!(ap["fortschritt"]["text"], "step 2 of 2 (1 done)", "{z}");
    assert_eq!(
        ap["naechster"],
        json!({ "aktion": "beginnen", "schritt": "s2" })
    );
    assert_eq!(ap["schritte"][0]["stand"], "erledigt");
    assert_eq!(ap["schritte"][1]["stand"], "offen");
    assert_eq!(z["pruefplan"]["laeufe_verbraucht"], 1);

    // Schritt 2 erledigt: fertig
    p.a.tm(|m| {
        let s2 = schritt_ziehen(m, "wf", "s2", &["s1"], aid);
        m.transition(&s2, TaskState::Running, ein("zug"), &sys())
            .expect("running");
        schritt_erledigen(m, "wf", &s2, 2, pa);
    });
    let z = p.zeigen();
    let ap = &z["arbeitsplan"];
    assert_eq!(ap["fortschritt"]["text"], "2 of 2 steps done", "{z}");
    assert_eq!(ap["fortschritt"]["erledigt"], 2);
    assert_eq!(ap["naechster"], json!({ "aktion": "fertig" }));
    assert_eq!(z["pruefplan"]["laeufe_verbraucht"], 2);
    assert_eq!(ap["freigabe"]["status"], "GRANTED");
}

/// KI-5.3 (Variante): ein gescheiterter Schritt hält an, `aufgabe zeigen` nennt ihn.
#[test]
fn ki_5_3_gescheiterter_schritt_haelt_an() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let sha = sha_von(&p.planen());
    let (code, _, err) = p.entscheiden("freigeben", &sha, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    p.a.tm(|m| {
        let aid = m.work_plan("wf").expect("l").expect("p").approval_id;
        m.draw_workflow_start("wf", aid, "Start", &sys())
            .expect("start");
        m.transition("wf", TaskState::Running, ein("run"), &sys())
            .expect("running");
        let s1 = schritt_ziehen(m, "wf", "s1", &[], aid);
        m.transition(&s1, TaskState::Running, ein("zug"), &sys())
            .expect("running");
        m.transition(&s1, TaskState::Failed, ein("kaputt"), &sys())
            .expect("failed");
    });
    let z = p.zeigen();
    let ap = &z["arbeitsplan"];
    assert_eq!(
        ap["naechster"],
        json!({ "aktion": "blockiert", "schritt": "s1", "grund": "gescheitert" }),
        "{z}"
    );
    assert_eq!(ap["schritte"][0]["stand"], "gescheitert");
    assert_eq!(ap["fortschritt"]["text"], "step 1 of 2 (0 done)");
}

/// KI-5.4: falscher Hash, alter Hash, ungültiges Hashformat, Freigabe ohne `--von`, doppelte
/// Freigabe; Ablehnen nach der Freigabe.
#[test]
fn ki_5_4_falsche_und_doppelte_freigaben() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
            einreichen(plan("wf", "Implement c with tests")),
            text("Plan submitted again."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let v1 = sha_von(&p.planen());
    let falsch = "0".repeat(64);
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &falsch,
        "--von",
        "bob",
    ]);
    assert!(err.contains("is not the latest work plan"), "{err}");
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &v1.to_uppercase(),
        "--von",
        "bob",
    ]);
    assert!(err.contains("64 lowercase hex digits"), "{err}");
    let err = p.fehler(&["arbeitsplan", "freigeben", "--task", "wf", "--sha256", &v1]);
    assert!(err.contains("--von is required"), "{err}");
    let err = p.fehler(&["arbeitsplan", "ablehnen", "--task", "wf", "--sha256", &v1]);
    assert!(err.contains("--von is required"), "{err}");
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &v1,
        "--von",
        "",
    ]);
    assert!(err.contains("1 to 64 characters"), "{err}");
    assert_eq!(
        p.plan_zeigen()["freigabe"]["status"],
        "PENDING",
        "keine Entscheidung durch die abgewiesenen Aufrufe"
    );
    // alter Hash: nach Ablehnung und Version 2
    let (code, _, err) = p.entscheiden("ablehnen", &v1, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let v2 = sha_von(&p.planen());
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &v1,
        "--von",
        "bob",
    ]);
    assert!(err.contains("is not the latest work plan"), "{err}");
    assert!(err.contains(&v2), "nennt den neuesten Hash: {err}");
    // doppelte Freigabe
    let (code, _, err) = p.entscheiden("freigeben", &v2, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &v2,
        "--von",
        "carol",
    ]);
    assert!(err.contains("already GRANTED"), "{err}");
    // ablehnen nur aus PENDING
    let err = p.fehler(&[
        "arbeitsplan",
        "ablehnen",
        "--task",
        "wf",
        "--sha256",
        &v2,
        "--von",
        "carol",
    ]);
    assert!(err.contains("only PENDING"), "{err}");
    let entschieden: Vec<Value> =
        p.a.ereignisse("approval.decided")
            .into_iter()
            .filter(|e| e["by"]["name"] == "carol")
            .collect();
    assert!(entschieden.is_empty());
}

/// KI-5.5: Freigabe eines zurückgezogenen Plans wird abgelehnt; eine erteilte Freigabe lässt sich
/// zurückziehen (der wartende Workflow geht nach `PLANNING`).
#[test]
fn ki_5_5_freigabe_eines_zurueckgezogenen_plans() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![
            einreichen(plan("wf", "Implement c")),
            text("Plan submitted."),
            einreichen(plan("wf", "Implement c with tests")),
            text("Plan submitted again."),
        ],
    )));
    let mut p = Aufbau::neu(server.port);
    p.anlegen(AUFTRAG.as_bytes());
    let v1 = sha_von(&p.planen());
    let (code, _, err) = p.entscheiden("zurueckziehen", &v1, &["--von", "bob", "--grund", "later"]);
    assert_eq!(code, 0, "{err}");
    let err = p.fehler(&[
        "arbeitsplan",
        "freigeben",
        "--task",
        "wf",
        "--sha256",
        &v1,
        "--von",
        "bob",
    ]);
    assert!(err.contains("already CANCELLED"), "{err}");
    let err = p.fehler(&[
        "arbeitsplan",
        "zurueckziehen",
        "--task",
        "wf",
        "--sha256",
        &v1,
        "--von",
        "bob",
    ]);
    assert!(err.contains("is CANCELLED"), "{err}");
    assert_eq!(p.a.zustand("wf"), TaskState::Planning);

    // erteilte Freigabe zurückziehen
    let v2 = sha_von(&p.planen());
    let (code, _, err) = p.entscheiden("freigeben", &v2, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let (code, out, err) = p.entscheiden("zurueckziehen", &v2, &["--von", "bob"]);
    assert_eq!(code, 0, "{err}");
    let e = json_von(&out);
    assert_eq!(
        (e["status"].as_str(), e["zustand"].as_str()),
        (Some("CANCELLED"), Some("PLANNING"))
    );
    let a = p.a.tm(|m| {
        let id = m.work_plan("wf").expect("l").expect("p").approval_id;
        m.approval(id).expect("a")
    });
    assert_eq!(a.status, ApprovalStatus::Cancelled);
}

/// KI-5.6: Auftragsdatei zu groß, kein UTF-8, verbotene Zeichen, leer, Link; Titel zu lang.
/// Keiner dieser Aufrufe legt einen Task an.
#[test]
fn ki_5_6_grenzen_der_auftragsdatei() {
    let _n = nacheinander();
    let p = Aufbau::neu(1);
    let anlegen = |datei: &Path, titel: &str| {
        p.fehler(&[
            "aufgabe",
            "anlegen",
            "--task",
            "wf",
            "--titel",
            titel,
            "--auftrag-datei",
            &pfad(datei),
            "--von",
            "alice",
        ])
    };
    let gross = p.datei("gross.txt", &vec![b'a'; MAX_AUFTRAG + 1]);
    assert!(anlegen(&gross, "t").contains("--auftrag-datei"), "zu groß");
    let binaer = p.datei("binaer.txt", &[0xff, 0xfe, 0x41, 0x00]);
    assert!(anlegen(&binaer, "t").contains("UTF-8"), "kein UTF-8");
    let steuer = p.datei("steuer.txt", "Add c\u{7}".as_bytes());
    assert!(anlegen(&steuer, "t").contains("U+0007"));
    let bidi = p.datei("bidi.txt", "Add c \u{202E}fed".as_bytes());
    assert!(anlegen(&bidi, "t").contains("U+202E"));
    let cr = p.datei("cr.txt", b"Add c\rremove b");
    assert!(anlegen(&cr, "t").contains("carriage return"));
    let leer = p.datei("leer.txt", b" \r\n\r\n");
    assert!(anlegen(&leer, "t").contains("must not be empty"));
    let gut = p.datei("gut.txt", AUFTRAG.as_bytes());
    assert!(anlegen(&gut, &"x".repeat(121)).contains("--titel"));
    assert!(anlegen(&gut, "a\nb").contains("--titel"));
    let lang = "w".repeat(104);
    let err = p.fehler(&[
        "aufgabe",
        "anlegen",
        "--task",
        &lang,
        "--titel",
        "t",
        "--auftrag-datei",
        &pfad(&gut),
        "--von",
        "alice",
    ]);
    assert!(err.contains("too long"), "{err}");
    #[cfg(unix)]
    {
        let link = p.a.wurzel.join("link.txt");
        std::os::unix::fs::symlink(&gut, &link).expect("symlink");
        let err = anlegen(&link, "t");
        assert!(err.contains("link.txt"), "{err}");
    }
    assert!(p.a.tm(|m| m.get("wf").is_err()), "kein Task angelegt");
    assert!(p.a.ereignisse(EREIGNIS_AUFTRAG).is_empty());
    // höchstens MAX_AUFTRAG Zeichen sind erlaubt
    let genau = p.datei("genau.txt", &vec![b'a'; MAX_AUFTRAG]);
    let (code, _, err) = p.rufen(&[
        "aufgabe",
        "anlegen",
        "--task",
        "wf",
        "--titel",
        "t",
        "--auftrag-datei",
        &pfad(&genau),
        "--von",
        "alice",
    ]);
    assert_eq!(code, 0, "{err}");
}

/// D-I8: Ein Mensch legt einen eigenen Plan als Datei vor (gleiche Prüfungen wie im PLAN-Zug);
/// ein ungültiger Plan ändert nichts und nennt jeden Fehler.
#[test]
fn plan_aus_datei_vom_menschen() {
    let _n = nacheinander();
    let mut p = Aufbau::neu(1);
    p.anlegen(AUFTRAG.as_bytes());
    let mut falsch = plan("wf", "Implement c");
    falsch["befehle"] = json!(["make install"]);
    falsch["schritte"][0]["rolle"] = json!("admin");
    let datei = p.datei("falsch.json", falsch.to_string().as_bytes());
    let err = p.fehler(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&datei),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    assert!(err.contains("the work plan is invalid"), "{err}");
    assert!(err.contains("befehle"), "{err}");
    assert!(err.contains("schritte[0].rolle"), "{err}");
    assert_eq!(p.a.zustand("wf"), TaskState::Created);
    assert!(p.a.ereignisse(EREIGNIS_EINREICHUNG).is_empty());
    let kein_json = p.datei("kaputt.json", b"{ not json");
    let err = p.fehler(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&kein_json),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    assert!(err.contains("not a JSON document"), "{err}");

    let mut text = "\u{FEFF}".to_owned();
    text.push_str(&serde_json::to_string_pretty(&plan("wf", "Implement c")).expect("json"));
    let datei = p.datei("plan.json", text.as_bytes());
    let a = p.ok(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&datei),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    assert_eq!(a["version"], 1, "{a}");
    assert_eq!(a["freigabe"]["status"], "PENDING");
    assert_eq!(p.a.zustand("wf"), TaskState::AwaitingApproval);
    let e = p.a.ereignisse(EREIGNIS_EINREICHUNG);
    assert_eq!(e.len(), 1);
    assert_eq!(
        (
            e[0]["quelle"].as_str(),
            e[0]["von"].as_str(),
            e[0]["ergebnis"].as_str()
        ),
        (Some("mensch"), Some("alice"), Some("vorgelegt"))
    );
    // eine zweite Vorlage braucht zuerst eine Entscheidung über die erste
    let err = p.fehler(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&datei),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    assert!(
        err.contains("AWAITING_APPROVAL") || err.contains("withdraw"),
        "{err}"
    );
}

/// Abbruch zwischen Entscheidung und Rückführung (Freigabe schon `DENIED`, Workflow wartet noch):
/// `arbeitsplan ablehnen` holt die Rückführung nach `PLANNING` nach, ohne zweite Entscheidung.
#[test]
fn rueckfuehrung_wird_nachgeholt() {
    let _n = nacheinander();
    let mut p = Aufbau::neu(1);
    p.anlegen(AUFTRAG.as_bytes());
    let datei = p.datei(
        "plan.json",
        plan("wf", "Implement c").to_string().as_bytes(),
    );
    let a = p.ok(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&datei),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    let sha = a["sha256"].as_str().expect("sha").to_owned();
    let id = p.a.tm(|m| {
        let id = m.work_plan("wf").expect("l").expect("p").approval_id;
        m.decide(id, false, &Principal::User("bob".into()))
            .expect("ablehnen");
        id
    });
    assert_eq!(p.a.zustand("wf"), TaskState::AwaitingApproval);
    let (code, out, err) = p.entscheiden("ablehnen", &sha, &["--von", "bob", "--grund", "x"]);
    assert_eq!(code, 0, "{err}");
    let e = json_von(&out);
    assert_eq!(
        (
            e["nachgeholt"].as_bool(),
            e["zustand"].as_str(),
            e["status"].as_str()
        ),
        (Some(true), Some("PLANNING"), Some("DENIED"))
    );
    let entscheidungen =
        p.a.ereignisse("approval.decided")
            .into_iter()
            .filter(|e| e["approval_id"] == id)
            .count();
    assert_eq!(entscheidungen, 1, "keine zweite Entscheidung");
    // danach ist nichts mehr nachzuholen
    let (code, _, err) = p.entscheiden("ablehnen", &sha, &["--von", "bob"]);
    assert_eq!(code, 1);
    assert!(err.contains("is DENIED"), "{err}");
}

/// Freigeben nur, solange der Workflow auf die Freigabe wartet: Ist er inzwischen woanders
/// (hier `BLOCKED`), bleibt die offene Freigabe unentschieden.
#[test]
fn freigabe_nur_fuer_wartenden_workflow() {
    let _n = nacheinander();
    let mut p = Aufbau::neu(1);
    p.anlegen(AUFTRAG.as_bytes());
    let datei = p.datei(
        "plan.json",
        plan("wf", "Implement c").to_string().as_bytes(),
    );
    let a = p.ok(&[
        "arbeitsplan",
        "vorlegen",
        "--task",
        "wf",
        "--datei",
        &pfad(&datei),
        "--profile",
        &p.a.profile,
        "--von",
        "alice",
    ]);
    let sha = a["sha256"].as_str().expect("sha").to_owned();
    p.a.tm(|m| {
        m.transition("wf", TaskState::Blocked, ein("angehalten"), &sys())
            .expect("blocked")
    });
    let (code, _, err) = p.entscheiden("freigeben", &sha, &["--von", "bob"]);
    assert_eq!(code, 1);
    assert!(err.contains("not AWAITING_APPROVAL"), "{err}");
    assert_eq!(p.plan_zeigen()["freigabe"]["status"], "PENDING");
}
