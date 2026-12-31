//! AP 4.K-a, K-V3 (F-K3, ADR-028): Aufgabe ohne Prüfplan, nur über Befehle.
//!
//! - KK-3.2: Auftrag anlegen → `aufgabe freigeben --ohne-pruefplan` → `zug` ohne `--auftrag` →
//!   das Programm wird mitten im Zug hart beendet → Fortsetzen in derselben Sitzung mit einer
//!   Nachricht des Menschen → `aufgabe beenden` → `NOT_VERIFIED`.
//! - AK-9: anderer Hash, Schritt, Aufgabe mit Plan, ohne den Schalter, zweite Freigabe: abgelehnt,
//!   nichts verändert.
//! - AK-14: kein Werkzeug des Modells erteilt eine Freigabe; ein Zug schließt die Aufgabe nie ab.
//! - KK-3.4: `kennzahlen` nach echten Zügen gleich den Ereignissen.
//!
//! Das Modell ist der Skript-Server (**kein Modell**: die Antworten stehen im Skript, keine
//! Leistungsaussage). Nach jedem Fall ist die Hash-Kette gültig.

mod gemeinsam;

use gemeinsam::abbruchhilfe::{befehl_abbrechen_bei, haengt, programm};
use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::originalhilfe::textzeilen;
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, rufen, schreibaufruf, skript, text, texte,
    werkzeugnamen, ALIAS, UEBER, ZUSAMMENFASSUNG,
};
use proxy_goose_bridge::antwortabgleich::EREIGNIS_ANTWORTABGLEICH;
use proxy_goose_bridge::arbeitsplan;
use proxy_tasks::{Principal, TaskState, UNCHECKED_SUBJECT_PREFIX};
use serde_json::{json, Value};

const AUFTRAG: &str = "Correct the README of the library.\nStop after SCHRITT 2.";
/// Der Satz, mit dem auch K1 einen unterbrochenen Lauf fortsetzt (`bench/ablauf/k1_lauf.sh`).
const FORTSETZEN: &str = "Die Arbeit wurde unterbrochen. Setze den Auftrag fort.";

fn ok(args: &[&str]) -> Value {
    let (code, out, err) = rufen(args);
    assert_eq!(code, 0, "{args:?}: {err}\n{out}");
    json_von(&out)
}

/// Aufgabe `doc` mit Auftrag; gibt den Hash des Auftrags zurück.
fn anlegen(a: &Zugaufbau, id: &str) -> String {
    let datei = a.wurzel.join("auftrag.txt");
    std::fs::write(&datei, AUFTRAG).expect("auftrag");
    let e = ok(&[
        "aufgabe",
        "anlegen",
        "--db",
        &a.db,
        "--task",
        id,
        "--titel",
        "Fix docs",
        "--auftrag-datei",
        &pfad(&datei),
        "--von",
        "alice",
    ]);
    e["auftrag"]["sha256"].as_str().expect("sha").to_owned()
}

fn freigeben_args<'a>(a: &'a Zugaufbau, id: &'a str, sha: &'a str) -> Vec<&'a str> {
    vec![
        "aufgabe",
        "freigeben",
        "--db",
        &a.db,
        "--task",
        id,
        "--sha256",
        sha,
        "--ohne-pruefplan",
        "--von",
        "alice",
    ]
}

fn zug_args(a: &Zugaufbau, task: &str, sitzung: &str, auftrag: Option<&str>) -> Vec<String> {
    let ordner = pfad(&a.proj);
    let mut v: Vec<String> = a
        .zug_args(task, sitzung, &ordner)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let i = v.iter().position(|x| x == "--auftrag").expect("auftrag");
    match auftrag {
        Some(t) => v[i + 1] = t.to_owned(),
        None => {
            v.drain(i..=i + 1);
        }
    }
    v
}

fn zug(a: &Zugaufbau, task: &str, sitzung: &str, auftrag: Option<&str>) -> (i32, String, String) {
    let v = zug_args(a, task, sitzung, auftrag);
    rufen(&v.iter().map(String::as_str).collect::<Vec<_>>())
}

fn kette_ok(a: &Zugaufbau) {
    let (code, out, err) = rufen(&["pruefen", "--db", &a.db]);
    assert_eq!(code, 0, "{err}\n{out}");
}

/// KK-3.2
#[test]
fn kk_3_2_von_der_freigabe_bis_nicht_verifiziert() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    let sha = anlegen(&a, "doc");
    let e = ok(&freigeben_args(&a, "doc", &sha));
    assert_eq!(e["zustand"], "RUNNING", "{e}");
    let id = e["approval_id"].as_i64().expect("id");
    let f = a.tm(|tm| tm.approval(id).expect("freigabe"));
    assert_eq!(f.subject, format!("{UNCHECKED_SUBJECT_PREFIX}{sha}"));
    assert_eq!(f.decided_by.as_deref(), Some("user:alice"));
    let z = ok(&["aufgabe", "zeigen", "--db", &a.db, "--task", "doc"]);
    assert_eq!(
        z["ohne_pruefplan"],
        json!({ "freigabe": id, "auftrag_sha256": sha }),
        "{z}"
    );
    let sitzung = a.starten("doc", &a.proj);

    // der erste Zug gibt genau den freigegebenen Auftrag
    let (code, _, err) = zug(&a, "doc", &sitzung, Some("Do something else."));
    assert_eq!(code, 1);
    assert!(err.contains("omit --auftrag"), "{err}");
    assert!(chat_anfragen(&server).is_empty(), "kein Modellaufruf");

    // Zug ohne --auftrag, hart beendet nach der ersten geschriebenen Datei
    server.aendern(|sk| sk.folge = vec![w(&a, "README.md", "one\n"), haengt()].into());
    let befehl = programm(&zug_args(&a, "doc", &sitzung, None));
    befehl_abbrechen_bei(befehl, || chat_anfragen(&server).len() >= 2);
    let anfragen = chat_anfragen(&server);
    assert!(texte(&anfragen[0]).join("\n").contains(AUFTRAG));
    // AK-14: kein Werkzeug für Freigaben (`shell` ist angeboten, aber immer gesperrt, siehe unten)
    let namen = werkzeugnamen(&anfragen[0]);
    assert!(namen.iter().any(|n| n == "write"), "{namen:?}");
    for verboten in ["approv", "freigeb", "beenden", "pruefplan"] {
        assert!(
            !namen.iter().any(|n| n.to_lowercase().contains(verboten)),
            "{namen:?}"
        );
    }
    assert_eq!(a.zustand("doc"), TaskState::Running);
    kette_ok(&a);

    // Fortsetzen in derselben Sitzung mit einem Satz des Menschen; der Zug verdichtet, danach
    // stehen der freigegebene Auftrag und der Satz wieder da (AP 4.K-e, E-V1)
    let vorher = chat_anfragen(&server).len();
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(&a.proj.join("README.md"), "two\n", UEBER),
            text(ZUSAMMENFASSUNG),
            Chat {
                werkzeug: Some((
                    "shell".to_owned(),
                    json!({ "command": "proxy-goose aufgabe freigeben --ohne-pruefplan > ja.txt" }),
                )),
                ..Chat::default()
            },
            text("SCHRITT 2 ERLEDIGT"),
        ]
        .into()
    });
    let (code, out, err) = zug(&a, "doc", &sitzung, Some(FORTSETZEN));
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["zustand"], "RUNNING", "{e}");
    assert_eq!(e["abgeschlossen"], false, "{e}");
    assert!(e["stop_gate"].is_null(), "ohne Prüfplan kein Gate: {e}");
    let neu = &chat_anfragen(&server)[vorher..];
    assert_eq!(neu.len(), 4, "Zug, Verdichtung, shell, Ende");
    assert!(texte(&neu[0]).iter().any(|t| t.contains(FORTSETZEN)));
    // jede Nachricht des Menschen wörtlich und genau einmal, in ihrer Reihenfolge, vor der Schicht
    let danach = textzeilen(&neu[2]).join("\n");
    let stelle = |t: &str| {
        let stellen: Vec<usize> = danach.match_indices(t).map(|(i, _)| i).collect();
        assert_eq!(stellen.len(), 1, "{t} in {danach}");
        stellen[0]
    };
    let auftrag = stelle(&format!("{AUFTRAG}\n"));
    let satz = stelle(&format!("{FORTSETZEN}\n"));
    let schicht = stelle(proxy_context::BEGINN);
    assert!(auftrag < satz && satz < schicht, "{danach}");
    let e = a.ereignisse(proxy_goose_bridge::originale::EREIGNIS_ORIGINALE);
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0]["status"], "vollstaendig", "{e:?}");
    assert_eq!(e[0]["erwartet"], 2, "{e:?}");
    assert_eq!(
        std::fs::read_to_string(a.proj.join("README.md")).expect("readme"),
        "two\n"
    );
    // AK-14: der Versuch über `shell` ist abgelehnt, keine neue Freigabe
    assert!(!a.proj.join("ja.txt").exists());
    let antwort = texte(&chat_anfragen(&server)[vorher + 3]).join("\n");
    assert!(antwort.contains("shell"), "{antwort}");
    assert!(a.tm(|tm| tm.approval(id + 1).is_err()), "keine Freigabe");

    // Ende durch den Menschen: ungeprüft
    let (code, _, err) = rufen(&[
        "aufgabe", "beenden", "--db", &a.db, "--task", "doc", "--grund", "done",
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("--von is required"), "{err}");
    let e = ok(&[
        "aufgabe", "beenden", "--db", &a.db, "--task", "doc", "--von", "bob", "--grund", "done",
    ]);
    assert_eq!(e["zustand"], "NOT_VERIFIED", "{e}");
    assert_eq!(e["auftrag_sha256"], sha.as_str());
    let letzter = a
        .ereignisse("task.transition")
        .into_iter()
        .rev()
        .find(|t| t["to"] == "NOT_VERIFIED")
        .expect("uebergang");
    assert_eq!(letzter["by"], json!({ "type": "user", "name": "bob" }));
    assert_eq!(letzter["input"]["evidence"][0]["status"], "NOT_EXECUTED");
    assert_eq!(
        letzter["input"]["evidence"][0]["reference"],
        format!("{UNCHECKED_SUBJECT_PREFIX}{sha}")
    );
    // danach kein Zug und kein zweites Ende
    assert_eq!(zug(&a, "doc", &sitzung, Some(FORTSETZEN)).0, 1);
    let (code, _, err) = rufen(&[
        "aufgabe", "beenden", "--db", &a.db, "--task", "doc", "--von", "bob", "--grund", "x",
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("NOT_VERIFIED"), "{err}");
    kette_ok(&a);

    // KK-3.4: der hart beendete Aufruf steht in keinem Ereignis, der Zug aber ohne Ende da
    let k = ok(&["kennzahlen", "--db", &a.db, "--task", "doc"]);
    assert_eq!(k["ausgang"], "ungeprueft", "{k}");
    assert_eq!(k["ohne_pruefplan"], true);
    assert_eq!(k["zuege"]["begonnen"], 2, "{k}");
    assert_eq!(k["zuege"]["ohne_ende"], 1, "{k}");
    let aufrufe = a.ereignisse("goose.modell_aufruf");
    assert_eq!(k["modellaufrufe"]["gesamt"], aufrufe.len(), "{k}");
    let summe = |f: &str| aufrufe.iter().filter_map(|p| p[f].as_u64()).sum::<u64>();
    assert_eq!(
        k["modellaufrufe"]["eingabe_tokens"],
        summe("eingabe_tokens")
    );
    assert_eq!(
        k["modellaufrufe"]["ausgabe_tokens"],
        summe("ausgabe_tokens")
    );
    assert_eq!(k["modellaufrufe"]["modellzeit_ms"], summe("dauer_ms"));
}

/// ADR-051: Ohne geänderte Datei legt das Gate dem Modell die Aufgabe einmal vor. Die neue Antwort ist
/// die letzte; Ausgang und Zustand bleiben ungeprüft. Beim nächsten Zug fragt es nicht noch einmal.
#[test]
fn antwort_wird_einmal_mit_der_aufgabe_verglichen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    let sha = anlegen(&a, "doc");
    ok(&freigeben_args(&a, "doc", &sha));
    let sitzung = a.starten("doc", &a.proj);
    server.aendern(|sk| sk.folge = vec![text("In a.c."), text("In src/a.c, function a.")].into());
    let (code, out, err) = zug(&a, "doc", &sitzung, None);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    let anfragen = chat_anfragen(&server);
    assert_eq!(anfragen.len(), 2, "{e}");
    let frage = texte(&anfragen[1]).join("\n");
    assert!(
        frage.contains("[proxy check] Before the task ends, compare your answer with the task."),
        "{frage}"
    );
    assert!(
        frage.contains(&format!("The task:\n{AUFTRAG}\n")),
        "{frage}"
    );
    assert_eq!(e["zustand"], "RUNNING", "{e}");
    assert_eq!(e["abgeschlossen"], false, "{e}");
    assert!(e["stop_gate"].is_null(), "keine Entscheidung: {e}");
    let letzte = e["antworten"].as_array().and_then(|l| l.last()).cloned();
    assert_eq!(letzte, Some(json!("In src/a.c, function a.")), "{e}");
    let ereignisse = |a: &Zugaufbau| a.ereignisse(EREIGNIS_ANTWORTABGLEICH).len();
    assert_eq!(ereignisse(&a), 1);

    server.aendern(|sk| sk.folge = vec![text("Still src/a.c.")].into());
    let (code, out, err) = zug(&a, "doc", &sitzung, Some(FORTSETZEN));
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(chat_anfragen(&server).len(), 3);
    assert_eq!(ereignisse(&a), 1);
    kette_ok(&a);
}

/// Gegenprobe zu ADR-051: Wer eine Datei geändert hat, wird nicht gefragt.
#[test]
fn nach_einer_aenderung_kein_abgleich_der_antwort() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    let sha = anlegen(&a, "doc");
    ok(&freigeben_args(&a, "doc", &sha));
    let sitzung = a.starten("doc", &a.proj);
    server.aendern(|sk| sk.folge = vec![w(&a, "README.md", "one\n"), text("Done.")].into());
    let (code, out, err) = zug(&a, "doc", &sitzung, None);
    assert_eq!(code, 0, "{err}\n{out}");
    assert_eq!(chat_anfragen(&server).len(), 2);
    assert!(a.ereignisse(EREIGNIS_ANTWORTABGLEICH).is_empty());
}

/// AK-9: jede Ablehnung lässt den Event Store unverändert.
#[test]
fn ak_9_nur_genau_diese_freigabe() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    let sha = anlegen(&a, "doc");
    let ablehnen = |args: &[&str], teil: &str| {
        let vorher = a.anzahl_ereignisse();
        let (code, out, err) = rufen(args);
        assert_eq!(code, 1, "{args:?}: {out}");
        assert!(err.contains(teil), "{err}");
        assert_eq!(a.anzahl_ereignisse(), vorher, "nichts geschrieben");
    };
    let anderer = "ab".repeat(32);
    ablehnen(
        &freigeben_args(&a, "doc", &anderer),
        "is not the assignment",
    );
    ablehnen(&freigeben_args(&a, "doc", &sha[..63]), "64 lowercase hex");
    // ohne den Schalter, zweimal, ohne Namen
    let ohne: Vec<&str> = freigeben_args(&a, "doc", &sha)
        .into_iter()
        .filter(|x| *x != "--ohne-pruefplan")
        .collect();
    ablehnen(&ohne, "--ohne-pruefplan is required");
    let mut doppelt = freigeben_args(&a, "doc", &sha);
    doppelt.push("--ohne-pruefplan");
    ablehnen(&doppelt, "--ohne-pruefplan is required");
    let ohne_von = &freigeben_args(&a, "doc", &sha)[..9];
    ablehnen(ohne_von, "--von is required");
    // Task ohne Auftrag (`t1` läuft mit einer gewöhnlichen Freigabe), unbekannter Task
    ablehnen(&freigeben_args(&a, "t1", &sha), "has no assignment");
    ablehnen(&freigeben_args(&a, "fehlt", &sha), "");
    ablehnen(
        &[
            "aufgabe", "beenden", "--db", &a.db, "--task", "t1", "--von", "bob", "--grund", "x",
        ],
        "was not started with",
    );
    // Prüfplan vorgelegt: der Mensch entscheidet über den Plan
    let sha_p = anlegen(&a, "geplant");
    a.plan_freigeben("geplant", &a.proj);
    ablehnen(&freigeben_args(&a, "geplant", &sha_p), "has a check plan");
    assert_eq!(a.zustand("geplant"), TaskState::Created);
    // Kind-Aufgabe, auch mit einem Auftrag
    a.tm(|tm| {
        tm.create("kind", "Kind", Some("t1"), &[], &Principal::System)
            .expect("kind");
        let p = a_auftrag(tm, "doc");
        tm.record_goose("kind", arbeitsplan::EREIGNIS_AUFTRAG, p, &Principal::System)
            .expect("auftrag");
    });
    ablehnen(&freigeben_args(&a, "kind", &sha), "is a child task");
    assert_eq!(a.zustand("kind"), TaskState::Created);
    // zweimal freigeben
    ok(&freigeben_args(&a, "doc", &sha));
    ablehnen(&freigeben_args(&a, "doc", &sha), "is RUNNING");
    kette_ok(&a);
}

/// Payload des Auftrags von `task` (ohne Zusätze).
fn a_auftrag(tm: &proxy_tasks::TaskManager, task: &str) -> Value {
    let au = arbeitsplan::auftrag(tm, task)
        .expect("lesen")
        .expect("auftrag");
    json!({ "text": au.text, "sha256": au.sha256, "zeichen": au.text.chars().count(),
            "von": au.von })
}

/// AK-9, KK-3.4: ein Workflow mit Arbeitsplan und seine Schritte starten nicht ohne Prüfplan; die
/// Kennzahlen zählen die gezogenen Prüfläufe der Schritte.
#[test]
fn ak_9_schritte_und_kennzahlen_mit_prueflauf() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let x = Ablauf::neu(
        server.port,
        plan_mit(vec![schritt_json("s1", "Declare c", "include/c.h", &[])]),
        Some((4, 3_600_000)),
    );
    let sha = x.a.tm(|tm| {
        arbeitsplan::auftrag(tm, "wf")
            .expect("lesen")
            .expect("auftrag")
            .sha256
    });
    let (code, _, err) = rufen(&freigeben_args(&x.a, "wf", &sha));
    assert_eq!(code, 1);
    assert!(err.contains("AWAITING_APPROVAL"), "{err}");
    server.aendern(|sk| {
        sk.folge = vec![
            w(&x.a, "include/c.h", "int c(void);\n"),
            bauaufruf(),
            text("Done."),
        ]
        .into()
    });
    let e = x.schritt();
    assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
    let (code, _, err) = rufen(&freigeben_args(&x.a, "wf.schritt-s1", &sha));
    assert_eq!(code, 1);
    assert!(err.contains("has no assignment"), "{err}");
    x.schritt();
    let k = ok(&["kennzahlen", "--db", &x.a.db, "--task", "wf"]);
    let gezogen = x.a.ereignisse("approval.drawn").len();
    assert!(gezogen >= 1);
    assert_eq!(k["prueflaeufe"]["gezogen"], gezogen, "{k}");
    assert_eq!(k["prueflaeufe"]["je_zustand"]["COMPLETED"], gezogen, "{k}");
    assert_eq!(k["ausgang"], "abgeschlossen", "{k}");
    assert_eq!(k["stop_gate"]["letzte"], "PASS", "{k}");
    assert_eq!(
        k["modellaufrufe"]["gesamt"],
        x.a.ereignisse("goose.modell_aufruf").len(),
        "{k}"
    );
    let ids: Vec<&str> = k["aufgaben"]
        .as_array()
        .expect("aufgaben")
        .iter()
        .filter_map(|t| t["task_id"].as_str())
        .collect();
    assert_eq!(
        ids,
        ["wf", "wf.schritt-s1"],
        "Prüf-Tasks stehen unter prueflaeufe"
    );
    x.kette_ok();
}
