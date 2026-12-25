//! MA-01: Werkzeugliste, Grundanweisung und Meldungen ([`proxy_goose_bridge::grundanweisung`],
//! [`proxy_goose_bridge::meldungen`]).
//!
//! Ganze Züge im Prozess mit dem Skript-Server (**kein Modell**): geprüft wird, was das Modell
//! wirklich bekommt, also `tools` und die Systemnachricht der Anfragen.

mod gemeinsam;

use std::collections::BTreeSet;

use gemeinsam::ablaufhilfe::{plan_mit, schritt_json, w, Ablauf};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    chat_anfragen, laufzeit, pfad, skript, text, texte, werkzeugnamen, ALIAS,
};
use proxy_goose_bridge::grundanweisung::{
    self, Angebot, EREIGNIS_NICHT_ANGEBOTEN, EREIGNIS_WERKZEUGE,
};
use proxy_goose_bridge::meldungen;
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use proxy_goose_bridge::zug::Zugart;
use proxy_sandbox::prueflauf::{Fehlerart, PlanFehler};
use proxy_tasks::TaskState;
use serde_json::{json, Value};

const ARTEFAKT: &str = "proxy_index__artifact";
/// Lesewerkzeuge, die die Regeln der Tests erlauben.
const LESEN: [&str; 5] = [
    "proxy_index__callers",
    "proxy_index__includes",
    "proxy_index__read",
    "proxy_index__search",
    "proxy_index__symbols",
];
const REGISTRY: [&str; 4] = [
    "proxy_knowledge__check_usage",
    "proxy_knowledge__contract",
    "proxy_knowledge__describe",
    "proxy_knowledge__find_function",
];
const NEU_PLANEN: &str = "proxy_plan__request_replan";
const EINREICHEN: &str = "proxy_plan__submit_plan";

/// Alle Werkzeugnamen, die ein Text nennen könnte.
fn alle_namen() -> Vec<&'static str> {
    let mut v = vec![
        "edit",
        "read_image",
        "tree",
        "write",
        WERKZEUG_VOLL,
        NEU_PLANEN,
        EINREICHEN,
        "proxy_knowledge__memory",
        ARTEFAKT,
    ];
    v.extend(LESEN);
    v.extend(REGISTRY);
    v
}

/// Systemnachricht einer Anfrage.
fn system(anfrage: &Value) -> String {
    let v: Vec<String> = anfrage["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "system")
        .map(|m| match &m["content"] {
            Value::String(t) => t.clone(),
            x => x
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t["text"].as_str())
                .collect(),
        })
        .collect();
    assert_eq!(v.len(), 1, "genau eine Systemnachricht");
    v[0].clone()
}

/// Werkzeuge, die `text` in Backticks nennt.
fn genannt(text: &str) -> BTreeSet<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|t| alle_namen().contains(t))
        .map(str::to_owned)
        .collect()
}

/// Der Systemtext nennt genau die angebotenen Werkzeuge und nichts, was es nicht gibt.
fn text_passt_zur_liste(anfrage: &Value) {
    let s = system(anfrage);
    let liste: BTreeSet<String> = werkzeugnamen(anfrage).into_iter().collect();
    assert_eq!(genannt(&s), liste, "{s}");
    for falsch in [
        "goose",
        "developer extension",
        "operate a terminal",
        "via shell",
        "findstr",
        "Select-String",
        "prefer rg",
        "python3",
        "enable or disable extensions",
    ] {
        assert!(!s.contains(falsch), "{falsch:?} in {s}");
    }
    assert!(s.contains("There is no terminal."), "{s}");
    assert!(!s.contains("{{") && !s.contains("{%"), "{s}");
}

fn sortiert(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| (*s).to_owned()).collect();
    v.sort();
    v
}

fn angeboten(anfrage: &Value) -> Vec<String> {
    let mut v = werkzeugnamen(anfrage);
    v.sort();
    v
}

/// Für jede Kombination aus Prüfplan und Regeln genau die passende Liste, der passende Text und das
/// Ereignis mit den Gründen.
#[test]
fn liste_und_text_je_plan_und_richtlinie() {
    let _n = nacheinander();
    let rt = laufzeit();
    for (plan, schreiben) in [(true, true), (true, false), (false, true), (false, false)] {
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, vec![text("Done.")])));
        let a = Zugaufbau::neu(server.port, true);
        if plan {
            a.plan_freigeben("t1", &a.proj);
        }
        if schreiben {
            a.erlauben("dateien", &["edit", "write", "tree", ARTEFAKT]);
        }
        let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
        assert_eq!(code, 0, "{err}\n{out}");
        let anfragen = chat_anfragen(&server);
        let mut soll: Vec<&str> = LESEN.to_vec();
        if plan {
            soll.push(WERKZEUG_VOLL);
        }
        if schreiben {
            soll.extend(["edit", "write", "tree", ARTEFAKT]);
        }
        let fall = format!("Plan {plan}, Schreiben {schreiben}");
        assert_eq!(angeboten(&anfragen[0]), sortiert(&soll), "{fall}");
        anfragen.iter().for_each(text_passt_zur_liste);
        let s = system(&anfragen[0]);
        assert_eq!(s.matches(ABLEHNUNG).count(), 1, "{fall}: {s}");
        assert_eq!(
            s.contains("Nothing can be compiled or tested in this session."),
            !plan,
            "{fall}: {s}"
        );

        let e = a.ereignisse(EREIGNIS_WERKZEUGE);
        assert_eq!(e.len(), 1, "ein Ereignis je Zug");
        assert_eq!(e[0]["zugart"], Zugart::Ausfuehrung.als_str(), "{}", e[0]);
        let mut im_ereignis: Vec<String> =
            serde_json::from_value(e[0]["angeboten"].clone()).expect("angeboten");
        im_ereignis.sort();
        assert_eq!(im_ereignis, sortiert(&soll), "{fall}");
        let fehlt = |w: &str| {
            e[0]["weggelassen"]
                .as_array()
                .expect("weggelassen")
                .iter()
                .find(|x| x["werkzeug"] == w)
                .map(|x| x["grund"].as_str().expect("grund").to_owned())
        };
        assert_eq!(fehlt(WERKZEUG_VOLL).is_none(), plan, "{fall}");
        if !plan {
            let g = fehlt(WERKZEUG_VOLL).expect("Grund");
            assert!(g.contains("kein Pruefplan"), "{g}");
        }
        assert_eq!(
            fehlt(REGISTRY[0]).as_deref(),
            Some("no clib registry is configured")
        );
        assert!(fehlt("read_image").is_some(), "keine Regel erlaubt es");
        assert_eq!(fehlt("write").is_none(), schreiben, "{fall}");
    }
}

/// Die Liste ist keine Sicherheitsgrenze: Ruft das Modell ein nicht angebotenes Werkzeug auf,
/// geschieht nichts, und der Zug geht mit einer Ablehnung weiter.
#[test]
fn nicht_angebotenes_werkzeug_wird_weiter_abgelehnt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let ruf = |name: &str, args: Value| Chat {
        werkzeug: Some((name.to_owned(), args)),
        ..Chat::default()
    };
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    // Regel nur für die Lesewerkzeuge; kein Prüfplan
    let a = Zugaufbau::neu(server.port, true);
    let ziel = a.proj.join("src/neu.c");
    server.aendern(|s| {
        s.folge = vec![
            ruf(WERKZEUG_VOLL, json!({})),
            ruf(
                "write",
                json!({ "path": pfad(&ziel), "content": "int x;\n" }),
            ),
            ruf("shell", json!({ "command": "echo x > src/neu.c" })),
            ruf(NEU_PLANEN, json!({ "reason": "x" })),
            text("Done."),
        ]
        .into()
    });
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(&server);
    assert_eq!(anfragen.len(), 5, "der Zug läuft weiter");
    for w in [WERKZEUG_VOLL, "write", "shell", NEU_PLANEN] {
        assert!(!werkzeugnamen(&anfragen[0]).iter().any(|x| x == w), "{w}");
    }
    assert!(!ziel.exists(), "nichts geschrieben");
    // Das Modell erfährt, was es gibt; kein Rat, denselben Aufruf mit anderem Pfad zu wiederholen
    let antworten = texte(&anfragen[4]).join("\n");
    for w in [WERKZEUG_VOLL, "write", NEU_PLANEN] {
        assert!(
            antworten.contains(&format!("Tool '{w}' was not available in this request")),
            "{antworten}"
        );
    }
    assert!(!antworten.contains("Call write again"), "{antworten}");
    // Jeder Versuch steht genau einmal im Event Store
    let versuche: Vec<String> = a
        .ereignisse(EREIGNIS_NICHT_ANGEBOTEN)
        .iter()
        .map(|p| p["werkzeug"].as_str().expect("werkzeug").to_owned())
        .collect();
    assert_eq!(versuche, [WERKZEUG_VOLL, "write", "shell", NEU_PLANEN]);
    assert_eq!(a.zustand("t1"), TaskState::Running);
    a.tm(|tm| {
        assert!(
            tm.list()
                .expect("list")
                .iter()
                .all(|t| !t.id.contains(".pruef-")),
            "kein Prüflauf"
        );
    });
}

/// Schritt-Zug: `request_replan` nur, wenn die Richtlinie es zulässt; Liste, Systemtext und
/// Nachricht an das Modell stimmen überein.
#[test]
fn planaenderung_nur_wenn_erlaubt() {
    let _n = nacheinander();
    let rt = laufzeit();
    for erlaubt in [true, false] {
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        let x = Ablauf::neu(
            server.port,
            plan_mit(vec![schritt_json("s1", "Implement c", "src/c.c", &[])]),
            Some((8, 3_600_000)),
        );
        if erlaubt {
            x.a.erlauben("neu-planen", &[NEU_PLANEN]);
        }
        server.aendern(|s| {
            s.folge = vec![
                w(&x.a, "src/c.c", "int c(void){return 3;}\n"),
                text("Done."),
            ]
            .into()
        });
        let e = x.schritt();
        assert_eq!(e["schritt"]["zustand"], "COMPLETED", "{e}");
        let anfragen = chat_anfragen(&server);
        let liste = angeboten(&anfragen[0]);
        assert_eq!(liste.iter().any(|w| w == NEU_PLANEN), erlaubt, "{liste:?}");
        assert!(liste.iter().any(|w| w == WERKZEUG_VOLL), "{liste:?}");
        text_passt_zur_liste(&anfragen[0]);
        let auftrag = texte(&anfragen[0]).join("\n");
        assert_eq!(auftrag.contains(NEU_PLANEN), erlaubt, "{auftrag}");
        assert_eq!(
            auftrag.contains("stop and explain in your answer why it cannot work"),
            !erlaubt,
            "{auftrag}"
        );
        // je Zug eine Liste, am Task des Schritts
        let ev = x.a.tm(|tm| {
            tm.store()
                .task_events("wf.schritt-s1")
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_WERKZEUGE)
                .count()
        });
        assert_eq!(ev, 1);
    }
}

/// Grundtext je Phase.
#[test]
fn grundtext_je_phase() {
    let mit = |n: &[&str]| Angebot {
        angeboten: n.iter().map(|s| (*s).to_owned()).collect(),
        weggelassen: Vec::new(),
    };
    let system = match std::env::consts::OS {
        "windows" => "on Windows",
        "macos" => "on macOS",
        _ => "on Linux",
    };
    let arbeit = grundanweisung::text(Zugart::Schritt, &mit(&["edit", WERKZEUG_VOLL]));
    assert_eq!(
        arbeit,
        grundanweisung::text(Zugart::Ausfuehrung, &mit(&["edit", WERKZEUG_VOLL]))
    );
    assert!(arbeit.contains("coding agent"), "{arbeit}");
    assert!(arbeit.contains(system), "{arbeit}");
    assert!(arbeit.contains("Do not build again before a file has changed."));
    let ohne = grundanweisung::text(Zugart::Ausfuehrung, &mit(&["edit"]));
    assert!(!ohne.contains("proxy_verify"), "{ohne}");
    assert!(ohne.contains("It was not."), "{ohne}");
    let plan = grundanweisung::text(Zugart::Plan, &mit(&["tree", EINREICHEN]));
    assert!(plan.contains("planning agent"), "{plan}");
    assert!(
        plan.contains(EINREICHEN) && !plan.contains("proxy_verify"),
        "{plan}"
    );
    for t in [&arbeit, &ohne, &plan] {
        // kürzer als der Text, den Goose bisher schickte (3.206 Zeichen)
        assert!(t.len() < 2_400, "{} Zeichen", t.len());
        assert!(!t.contains('{') && !t.contains('}'), "Vorlagenzeichen: {t}");
    }
}

/// Regel zu abgelehnten Aufrufen, wörtlich nach der Vorgabe vom 25.12.2026: Ein anderer Weg ist nur
/// erlaubt, wenn er für sich zulässig ist und die Ablehnung nicht umgeht.
const ABLEHNUNG: &str = "If a call is refused, read the reason. Do not repeat the refused call or \
try another tool to bypass the restriction. Use another method only if it is independently \
permitted and does not circumvent the refusal. Otherwise, stop and explain what is missing.";

/// Die Regel steht in jeder Fassung der Grundanweisung genau einmal, mit und ohne Prüfplan und in
/// der Planung, und die frühere Aufforderung, einen anderen Weg zu nehmen, in keiner.
#[test]
fn regel_zu_abgelehnten_aufrufen_in_jeder_fassung() {
    let mit = |n: &[&str]| Angebot {
        angeboten: n.iter().map(|s| (*s).to_owned()).collect(),
        weggelassen: Vec::new(),
    };
    for (fassung, t) in [
        (
            "mit Prüfplan",
            grundanweisung::text(Zugart::Ausfuehrung, &mit(&["edit", WERKZEUG_VOLL])),
        ),
        (
            "ohne Prüfplan",
            grundanweisung::text(Zugart::Ausfuehrung, &mit(&["edit"])),
        ),
        (
            "Schritt",
            grundanweisung::text(Zugart::Schritt, &mit(&["edit", WERKZEUG_VOLL])),
        ),
        (
            "Planung",
            grundanweisung::text(Zugart::Plan, &mit(&["tree", EINREICHEN])),
        ),
    ] {
        let zeile = format!("\n- {ABLEHNUNG}\n");
        assert_eq!(t.matches(&zeile).count(), 1, "{fassung}: {t}");
        for alt in ["use another way", "The same call is refused again"] {
            assert!(!t.contains(alt), "{fassung}: {alt:?} in {t}");
        }
    }
}

/// Jede Fehlerart des Kerns hat einen Text mit Handlung, der Text des Kerns steht dahinter.
#[test]
fn jede_fehlerart_hat_einen_naechsten_schritt() {
    let mut gesehen = BTreeSet::new();
    for art in Fehlerart::ALLE {
        let s = meldungen::satz(&PlanFehler {
            art,
            text: "KERNTEXT".to_owned(),
        });
        assert!(s.ends_with(" (KERNTEXT)"), "{art:?}: {s}");
        assert!(gesehen.insert(s.clone()), "{art:?} doppelt");
        assert!(s.is_ascii(), "{art:?}: {s}");
        // Verbraucht: die Handlung ergänzt `ohne_lauf` je nach Zahl der Ablehnungen
        if art != Fehlerart::Verbraucht {
            assert!(
                s.contains("in your answer") || s.contains("Call build again with"),
                "{art:?}: {s}"
            );
        }
    }
}
