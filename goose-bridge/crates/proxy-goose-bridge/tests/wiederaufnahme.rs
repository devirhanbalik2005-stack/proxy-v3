//! AP 4.J-a (Plan `ap4/AP4_4J_PLAN.md`, D-J2): Wiederaufnahme unterbrochener Züge.
//!
//! J-V1, Ende eines Zuges im Event Store: Jeder Zug hinterlässt `goose.zug` mit `phase: beginn`
//! (nach dem Routing, bevor das Modell handeln kann) und, wenn er regulär endet, `phase: ende` mit
//! dem Ausgang. Ein Beginn ohne Ende derselben Sitzung heißt: unterbrochen
//! ([`proxy_goose_bridge::zug::letzter_zug`]).
//!
//! - KJ-1.1: Schritt-Zug mit bestandenem Stop-Gate: Beginn nach `goose.routing`, Ende nach
//!   `goose.stop_gate`, Ausgang `gate_pass`.
//! - KJ-1.2: Ausgänge `gate_fail`, `grenze` (`--max-schritte`), `planaenderung`.
//! - KJ-1.3: externer Killer im Modellaufruf (ADR-014): Beginn ohne Ende, `letzter_zug` meldet
//!   unterbrochen; der nächste Aufruf beginnt einen neuen Zug und beendet ihn.
//! - KJ-1.4: Ausführungszug und PLAN-Zug haben Beginn und Ende mit ihrer Zugart.
//! - KJ-1.5 (Koordinator, Abbruch eines Strangs) steht in `koordinator.rs` bei KI-12.7.
//!
//! Nicht getestet: Ausgang `fehler` (Fehler im Strom von Goose). Mit dem Skript-Server lässt er
//! sich nicht auslösen: Eine Fehlerantwort des Servers (etwa 400) schreibt Goose `9cb35ed` als
//! Nachricht ins Gespräch, der Strom selbst endet ohne Fehler (geprüft am 21.12.2026). Der Zweig
//! ist nur aus dem Code gefolgert.
//!
//! Das Modell ist der Skript-Server (**kein Modell**: die Antworten stehen im Skript, keine
//! Leistungsaussage). Nach jedem Fall ist die Hash-Kette gültig.

mod gemeinsam;

use gemeinsam::abbruchhilfe::{abbrechen_bei, haengt};
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf, AUFTRAG, KAPUTT};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, rufen, skript, text, ALIAS,
};
use proxy_goose_bridge::modell::EREIGNIS_ROUTING;
use proxy_goose_bridge::planung::WERKZEUG_NEU_VOLL;
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_goose_bridge::zug::{letzter_zug, Ausgang, Zugstand, EREIGNIS_ZUG};
use proxy_tasks::{Principal, TaskManager, TaskState};
use serde_json::{json, Value};

/// Ein Schritt `s1`, der `include/c.h` schreibt.
fn plan1() -> Value {
    plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])])
}

/// Ereignisse `goose.zug` des Task `task` mit Folgenummer.
fn zuege(tm: &TaskManager, task: &str) -> Vec<(i64, Value)> {
    tm.store()
        .task_events(task)
        .expect("events")
        .into_iter()
        .filter(|e| e.kind == EREIGNIS_ZUG)
        .map(|e| (e.seq, e.payload_value().expect("payload")))
        .collect()
}

/// Folgenummern der Ereignisse `art` des Task `task`.
fn folgen(tm: &TaskManager, task: &str, art: &str) -> Vec<i64> {
    tm.store()
        .task_events(task)
        .expect("events")
        .into_iter()
        .filter(|e| e.kind == art)
        .map(|e| e.seq)
        .collect()
}

fn phasen(z: &[(i64, Value)]) -> Vec<String> {
    z.iter()
        .map(|(_, p)| {
            format!(
                "{}:{}",
                p["phase"].as_str().unwrap_or("?"),
                p["ausgang"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

fn stand(x: &Ablauf, task: &str, sid: &str) -> Option<Zugstand> {
    x.a.tm(|tm| letzter_zug(tm, task, sid).expect("letzter_zug"))
}

/// Erlaubt `proxy_plan__request_replan` (Kategorie `mcp`).
fn neu_planen_erlauben(x: &Ablauf) {
    let mut r = std::fs::read_to_string(&x.a.regeln).expect("regeln");
    r.push_str(&format!(
        "\n[[rule]]\nid = \"plan-werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
         tools = [\"{WERKZEUG_NEU_VOLL}\"]\n"
    ));
    std::fs::write(&x.a.regeln, r).expect("regeln");
}

// ---------------------------------------------------------------------------------------------
// KJ-1.1

/// KJ-1.1: Ein Schritt-Zug, der mit bestandenem Stop-Gate endet: genau ein Beginn und ein Ende,
/// Beginn nach dem Routing des Zuges, Ende nach der Entscheidung des Gate, beide mit der Sitzung
/// des Schritts und der Zugart `schritt`; Ausgang `gate_pass`, Feld `tor` `PASS`. Keine Inhalte.
#[test]
fn kj_1_1_zug_mit_bestandenem_gate() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((4, 3_600_000)));
    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n"), text("Done.")].into()
    });
    let e = x.schritt();
    let s = &e["schritt"];
    assert_eq!(s["zustand"], "COMPLETED", "{e}");
    let sid = s["session_id"].as_str().expect("sid").to_owned();
    let task = "wf.schritt-s1";

    let (z, routing, tor) = x.a.tm(|tm| {
        (
            zuege(tm, task),
            folgen(tm, task, EREIGNIS_ROUTING),
            folgen(tm, task, EREIGNIS_TOR),
        )
    });
    assert_eq!(phasen(&z), ["beginn:-", "ende:gate_pass"], "{z:?}");
    let (b, beginn) = &z[0];
    let (en, ende) = &z[1];
    assert_eq!(beginn["session_id"], sid.as_str());
    assert_eq!(ende["session_id"], sid.as_str());
    assert_eq!(beginn["zugart"], "schritt");
    assert_eq!(ende["zugart"], "schritt");
    assert_eq!(beginn["stufe"], "S2", "{beginn}");
    assert_eq!(ende["tor"], "PASS", "{ende}");
    assert_eq!(routing.len(), 1);
    assert!(routing[0] < *b, "Beginn nach dem Routing");
    assert!(tor.iter().all(|t| t < en), "Ende nach dem Gate");
    // nur die vereinbarten Felder (keine Inhalte; `by` setzt der Event Store)
    let mut felder: Vec<&str> = beginn
        .as_object()
        .expect("obj")
        .keys()
        .map(String::as_str)
        .collect();
    felder.sort_unstable();
    assert_eq!(felder, ["by", "phase", "session_id", "stufe", "zugart"]);
    let mut felder: Vec<&str> = ende
        .as_object()
        .expect("obj")
        .keys()
        .map(String::as_str)
        .collect();
    felder.sort_unstable();
    assert_eq!(
        felder,
        ["ausgang", "by", "phase", "session_id", "tor", "zugart"]
    );

    let st = stand(&x, task, &sid).expect("zug");
    assert!(!st.unterbrochen(), "{st:?}");
    assert_eq!(st.ausgang, Some(Ausgang::GatePass));
    assert_eq!((st.beginn, st.ende), (*b, Some(*en)));
    assert_eq!(st.zugart, "schritt");
    // eine fremde Sitzung hat keinen Zug
    assert_eq!(stand(&x, task, "fremd"), None);
    x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KJ-1.2

/// KJ-1.2 (`gate_fail`): Der erste Zug endet mit `FAIL` des Gate an der Grenze der Schritte, der
/// zweite in derselben Sitzung mit `PASS`. Je Zug ein Paar, das letzte zählt.
#[test]
fn kj_1_2_gate_fail_dann_pass() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(
        server.port,
        plan_mit(vec![schritt_json("s1", "Implement c", "src/c.c", &[])]),
        Some((4, 3_600_000)),
    );
    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "src/c.c", KAPUTT),
            text("Done."),
            w(&x.a, "src/c.c", "int c(void){return 3;}\n"),
            text("Done."),
        ]
        .into()
    });
    let (code, out, err) = x.schritt_mit("2");
    assert_eq!(code, 0, "{err}\n{out}");
    let e1 = json_von(&out);
    assert_eq!(e1["schritt"]["stop_gate"]["ergebnis"], "FAIL", "{e1}");
    let sid = e1["schritt"]["session_id"]
        .as_str()
        .expect("sid")
        .to_owned();
    let st = stand(&x, "wf.schritt-s1", &sid).expect("zug");
    assert_eq!(st.ausgang, Some(Ausgang::GateFail), "{st:?}");
    assert!(!st.unterbrochen());

    let e2 = x.schritt();
    assert_eq!(e2["schritt"]["zustand"], "COMPLETED", "{e2}");
    let z = x.a.tm(|tm| zuege(tm, "wf.schritt-s1"));
    assert_eq!(
        phasen(&z),
        ["beginn:-", "ende:gate_fail", "beginn:-", "ende:gate_pass"],
        "{z:?}"
    );
    assert_eq!(z[1].1["tor"], "FAIL");
    let st = stand(&x, "wf.schritt-s1", &sid).expect("zug");
    assert_eq!(st.ausgang, Some(Ausgang::GatePass));
    assert_eq!(st.beginn, z[2].0, "der letzte Beginn");
    x.kette_ok();
}

/// KJ-1.2 (`grenze`): Goose beendet den Zug an der Grenze der Schritte (`--max-schritte 2`) nach
/// Schreiben und Bauen, ohne Entscheidung des Gate.
#[test]
fn kj_1_2_grenze_der_schritte() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((8, 3_600_000)));
    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n"), bauaufruf()].into()
    });
    let (code, out, err) = x.schritt_mit("2");
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert!(e["schritt"]["stop_gate"].is_null(), "kein Gate: {e}");
    assert_eq!(e["schritt"]["zustand"], "RUNNING", "{e}");
    let z = x.a.tm(|tm| zuege(tm, "wf.schritt-s1"));
    assert_eq!(phasen(&z), ["beginn:-", "ende:grenze"], "{z:?}");
    assert!(z[1].1["tor"].is_null(), "{z:?}");
    x.kette_ok();
}

/// KJ-1.2 (`planaenderung`): Das Modell verlangt im Schritt-Zug eine neue Planversion; der
/// Schritt endet `CANCELLED`, der Zug mit Ausgang `planaenderung`.
#[test]
fn kj_1_2_planaenderung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((4, 3_600_000)));
    neu_planen_erlauben(&x);
    server.aendern(|sk| {
        sk.folge = vec![
            Chat {
                werkzeug: Some((
                    WERKZEUG_NEU_VOLL.to_owned(),
                    json!({ "reason": "The header must come later." }),
                )),
                ..Chat::default()
            },
            text("Stopping."),
        ]
        .into()
    });
    let e = x.schritt();
    assert!(e["schritt"]["planaenderung"].is_object(), "{e}");
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Cancelled);
    let z = x.a.tm(|tm| zuege(tm, "wf.schritt-s1"));
    assert_eq!(phasen(&z), ["beginn:-", "ende:planaenderung"], "{z:?}");
    x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KJ-1.3

/// KJ-1.3 (externer Killer, ADR-014): `proxy-goose schritt` wird hart beendet, während der erste
/// Modellaufruf von `s1` wartet. Im Event Store steht ein Beginn ohne Ende; `letzter_zug` meldet
/// den Zug als unterbrochen. Der nächste Aufruf setzt in derselben Sitzung fort: ein neuer Beginn
/// mit Ende, der unterbrochene Beginn bleibt ohne Ende stehen.
#[test]
fn kj_1_3_abbruch_hinterlaesst_beginn_ohne_ende() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(server.port, plan1(), Some((4, 3_600_000)));
    server.aendern(|sk| sk.folge = vec![haengt()].into());
    abbrechen_bei(&x, || !chat_anfragen(&server).is_empty());
    assert_eq!(x.zustand("wf.schritt-s1"), TaskState::Running);
    let z = x.a.tm(|tm| zuege(tm, "wf.schritt-s1"));
    assert_eq!(phasen(&z), ["beginn:-"], "{z:?}");
    let sid = z[0].1["session_id"].as_str().expect("sid").to_owned();
    let st = stand(&x, "wf.schritt-s1", &sid).expect("zug");
    assert!(st.unterbrochen(), "{st:?}");
    assert_eq!((st.ende, st.ausgang), (None, None));
    x.kette_ok();

    server.aendern(|sk| {
        sk.folge = vec![w(&x.a, "include/c.h", "int c(void);\n"), text("Done.")].into()
    });
    let e = x.schritt();
    assert_eq!(e["schritt"]["session_id"], sid.as_str(), "{e}");
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    let z = x.a.tm(|tm| zuege(tm, "wf.schritt-s1"));
    assert_eq!(
        phasen(&z),
        ["beginn:-", "beginn:-", "ende:gate_pass"],
        "{z:?}"
    );
    let st = stand(&x, "wf.schritt-s1", &sid).expect("zug");
    assert!(!st.unterbrochen());
    assert_eq!(st.beginn, z[1].0, "das Ende gehört zum zweiten Beginn");
    x.kette_ok();
}

// ---------------------------------------------------------------------------------------------
// KJ-1.4

/// KJ-1.4 (Ausführungszug): `proxy-goose zug` für einen gewöhnlichen Task: Beginn und Ende mit
/// Zugart `ausfuehrung`.
#[test]
fn kj_1_4_ausfuehrungszug() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.plan_freigeben("t1", &a.proj);
    a.schreiben_erlauben();
    server.skript.lock().expect("skript").folge = vec![bauaufruf(), text("Built.")].into();
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
    assert_eq!(code, 0, "{err}\n{out}");
    let z = a.tm(|tm| zuege(tm, "t1"));
    assert_eq!(phasen(&z), ["beginn:-", "ende:gate_pass"], "{z:?}");
    assert!(z.iter().all(|(_, p)| p["zugart"] == "ausfuehrung"));
    assert!(z.iter().all(|(_, p)| p["session_id"] == a.session.as_str()));
}

/// KJ-1.4 (PLAN-Zug): `proxy-goose planen`, das Modell antwortet nur mit Text: Beginn und Ende
/// mit Zugart `plan`, Ausgang `ohne_gate` (der PLAN-Zug hat kein Stop-Gate).
#[test]
fn kj_1_4_plan_zug() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.tm(|tm| {
        tm.create(
            "wf",
            "Workflow",
            None,
            &[],
            &Principal::User("alice".into()),
        )
    })
    .expect("wf");
    let sitzung = a.starten("wf", &a.proj);
    server.skript.lock().expect("skript").folge = vec![text("I need to look first.")].into();
    let (code, out, err) = rufen(&[
        "planen",
        "--db",
        &a.db,
        "--task",
        "wf",
        "--session",
        &sitzung,
        "--arbeitsordner",
        &pfad(&a.proj),
        "--regeln",
        &a.regeln,
        "--profile",
        &a.profile,
        "--auftrag",
        AUFTRAG,
        "--max-schritte",
        "4",
    ]);
    assert_eq!(code, 0, "{err}\n{out}");
    let z = a.tm(|tm| zuege(tm, "wf"));
    assert_eq!(phasen(&z), ["beginn:-", "ende:ohne_gate"], "{z:?}");
    assert!(z.iter().all(|(_, p)| p["zugart"] == "plan"));
    assert!(z[1].1["tor"].is_null());
}

/// `Ausgang` lässt sich aus jedem Namen zurücklesen; unbekannte Namen ergeben keinen.
#[test]
fn kj_1_ausgang_namen() {
    for a in Ausgang::ALLE {
        assert_eq!(Ausgang::aus_str(a.als_str()), Some(a));
    }
    assert_eq!(Ausgang::aus_str("PASS"), None);
    assert_eq!(Ausgang::aus_str(""), None);
}
