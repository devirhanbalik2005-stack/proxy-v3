//! AP 4.H, H-V4 (Plan `ap4/AP4_4H_PLAN.md`, IK-1c, D-H3, D-H9): Nach einer Verdichtung spielt die
//! Bridge geänderte Dateien und die letzte fehlgeschlagene Prüfung als Schicht für das Modell neu
//! ein (`proxy_context`). Seit AP 4.K-e steht der Auftrag nicht mehr gekürzt in der Schicht,
//! sondern wörtlich als eigene Nachricht davor (`tests/originale.rs`). Zug mit Skript-Server (**kein
//! Modell**, keine Leistungsaussage).
//!
//! KF-4.1 belegt zuerst R-H1: Nach einer Verdichtung nimmt Goose als letzte Aufgabe die letzte für
//! das Modell sichtbare Benutzer-Nachricht, im Proxy die Diagnose des Stop-Gate; der Auftrag fehlt
//! in der nächsten Anfrage ohne den Proxy (vor H-V4 so gescheitert, 15.12.2026). KF-4.2 Datei mit
//! SHA-256, KF-4.3 Diagnose strukturiert (auch im Ereignis `goose.stop_gate`), KF-4.4 genau eine
//! Schicht je Verdichtung, KF-4.5 verbotene Datei nicht genannt, KF-4.6 Link nicht gehasht, KF-4.7
//! gelöschte Datei als fehlend, KF-4.8 ohne Verdichtung keine Schicht; dazu zu kleiner Kontext.

mod gemeinsam;

use goose::agents::state_machine::{
    ConversationEffect, Emitter, GooseEffect, Operation, OperationResult,
};
use goose::conversation::message::{Message, MessageMetadata};
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_policy::fs::FakeFs;
use proxy_tasks::Principal;
use serde_json::{json, Value};

use gemeinsam::aufbau;
use gemeinsam::originalhilfe::{begonnen, gespraech, nach_zusammenfassung, stellen, textzeilen};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, rufen, schreibaufruf, skript, text, texte,
    ALIAS, UEBER, ZUSAMMENFASSUNG,
};
use proxy_context::{kopfzeile, Art, BEGINN, ENDE};
use proxy_goose_bridge::kontext::{
    letzte_diagnose, KontextOperation, EREIGNIS_KONTEXT, EREIGNIS_VERDICHTUNG, NAME, NOTIZ_SCHICHT,
    NOTIZ_ZUGBEGINN,
};
use proxy_goose_bridge::originale::{Zugnachricht, NOTIZ_KOPIE};
use proxy_goose_bridge::pruefung::{EREIGNIS_TOR, TOR_PRAEFIX};
use proxy_goose_bridge::zug::Zugart;
use proxy_sandbox::protokoll::Sha256Hex;

/// Auftrag des Zuges (`Zugaufbau::zug_args`).
const AUFTRAG: &str = "Build the library and finish.";
const KAPUTT_A: &str = "#include \"a.h\"\n/* FEHLER */\nint a(void){return 1;}\n";
const HEIL_A: &str = "#include \"a.h\"\nint a(void){return 7;}\n";

fn angefragt_verdichtung(anfrage: &Value) -> bool {
    anfrage["messages"]
        .to_string()
        .contains("This conversation is being compacted")
}

/// Text aller Nachrichten einer Anfrage an das Modell.
fn nachrichten(anfrage: &Value) -> String {
    anfrage["messages"].to_string()
}

/// Die Anfrage nach der `n`-ten Verdichtung (ab 1).
fn nach_verdichtung(anfragen: &[Value], n: usize) -> &Value {
    let i = anfragen
        .iter()
        .enumerate()
        .filter(|(_, x)| angefragt_verdichtung(x))
        .nth(n - 1)
        .map(|(i, _)| i)
        .expect("Verdichtung");
    &anfragen[i + 1]
}

/// Zug: `src/a.c` kaputt schreiben, fertig melden (Stop-Gate: FAIL mit Diagnose), `src/a.c`
/// reparieren (mit vielen Eingabe-Tokens: Goose verdichtet), fertig melden (Stop-Gate: PASS).
fn zug_mit_diagnose_und_verdichtung() -> (Zugaufbau, Vec<Value>, Value) {
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.plan_freigeben("t1", &a.proj);
    a.schreiben_erlauben();
    let a_c = a.proj.join("src").join("a.c");
    {
        let mut sk = server.skript.lock().expect("skript");
        sk.folge = vec![
            schreibaufruf(&a_c, KAPUTT_A, 42),
            text("Done."),
            schreibaufruf(&a_c, HEIL_A, UEBER),
            text(ZUSAMMENFASSUNG),
            text("The library builds now. Done."),
        ]
        .into();
    }
    let ordner = pfad(&a.proj);
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &ordner);
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(&server);
    (a, anfragen, json_von(&out))
}

/// Die Schicht der Bridge in einer Anfrage (genau eine; Goose fasst aufeinanderfolgende
/// Benutzer-Nachrichten für den Server zusammen, die Schicht steht dann am Ende der letzten).
fn schicht(anfrage: &Value) -> String {
    let alle = texte(anfrage).join("\n");
    assert_eq!(
        alle.matches(BEGINN).count(),
        1,
        "genau eine Schicht: {alle}"
    );
    let ab = alle.find(BEGINN).expect("Beginn");
    let bis = alle[ab..].find(ENDE).expect("Ende") + ab + ENDE.len();
    alle[ab..bis].to_owned()
}

/// KF-4.1: Zug mit Stop-Gate-Diagnose und anschließender Verdichtung; in der nächsten Anfrage
/// steht der Auftrag genau einmal wörtlich als eigene Nachricht, vor der Diagnose und vor der
/// Schicht der Bridge (AP 4.K-e). KF-4.2: die geänderte Datei mit dem SHA-256 ihres
/// Inhalts. KF-4.3: die letzte Diagnose strukturiert, auch im Ereignis `goose.stop_gate`.
#[test]
fn kf_4_1_bis_4_3_auftrag_dateien_diagnose_nach_verdichtung() {
    let _n = nacheinander();
    let (a, anfragen, e) = zug_mit_diagnose_und_verdichtung();
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["modell_aufrufe"], 5, "{e}");
    // Die Anfrage zur Verdichtung sagt, dass Proxy Auftrag, Dateien und Prüfung neu einspielt.
    assert!(anfragen
        .iter()
        .any(|x| angefragt_verdichtung(x) && nachrichten(x).contains("Proxy re-sends the task")));
    let nach = nach_verdichtung(&anfragen, 1);
    let danach = nachrichten(nach);
    // R-H1: Goose stellt die Diagnose des Stop-Gate als letzte Aufgabe neu.
    assert!(danach.contains(TOR_PRAEFIX), "{danach}");
    let s = schicht(nach);
    let zeilen = textzeilen(nach);
    let auftrag = stellen(&zeilen, |z| z == AUFTRAG);
    let diagnose = stellen(&zeilen, |z| z.starts_with(TOR_PRAEFIX));
    let kontext = stellen(&zeilen, |z| z == BEGINN);
    assert_eq!(
        (auftrag.len(), diagnose.len(), kontext.len()),
        (1, 1, 1),
        "{zeilen:#?}"
    );
    assert!(
        auftrag[0] < diagnose[0] && diagnose[0] < kontext[0],
        "{zeilen:#?}"
    );
    // Im gespeicherten Gespräch drei Nachrichten: Auftrag wörtlich, Diagnose, Schicht
    let gespeichert = nach_zusammenfassung(&gespraech(&a.goose_wurzel(), &a.session));
    assert_eq!(gespeichert.len(), 3, "{gespeichert:#?}");
    assert_eq!(gespeichert[0], AUFTRAG);
    assert!(gespeichert[1].starts_with(TOR_PRAEFIX));
    assert_eq!(gespeichert[2], s);
    // Die Schicht steht am Ende, nach der neu gestellten Aufgabe.
    assert!(texte(nach).last().is_some_and(|t| t.ends_with(&s)));
    assert!(!s.contains(AUFTRAG), "nicht noch einmal gekürzt: {s}");
    // KF-4.2
    let sha = Sha256Hex::von_bytes(HEIL_A.as_bytes()).as_str().to_owned();
    assert!(s.contains(&format!("\n| src/a.c sha256:{sha}\n")), "{s}");
    // KF-4.3
    let fail = "FAIL: recipe 'lib' did not build (check run 1 of 4)";
    assert!(s.contains(&format!("\n| {fail}\n")), "{s}");
    assert!(s.contains("\n| src/a.c:1:1: error: FEHLER\n"), "{s}");
    let tor = a.ereignisse(EREIGNIS_TOR);
    let f = tor.iter().find(|t| t["ergebnis"] == "FAIL").expect("FAIL");
    let d: Vec<&str> = f["diagnosen"]
        .as_array()
        .expect("diagnosen")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(d.first(), Some(&fail), "{f}");
    assert!(d.contains(&"src/a.c:1:1: error: FEHLER"), "{f}");
    assert!(d.len() <= 40);
    // Reihenfolge der Schichten, kein Plan (bis 4.I)
    let i = |art: Art| s.find(&format!("--- layer {} ", art.name()));
    assert!(i(Art::Plan).is_none(), "{s}");
    assert!(i(Art::Dateien).is_some() && i(Art::Dateien) < i(Art::Diagnosen));
    // Ereignis `goose.kontext`: Schichten, Größen, Hashes, kein Inhalt
    let k = a.ereignisse(EREIGNIS_KONTEXT);
    assert_eq!(k.len(), 1, "{k:?}");
    let k = &k[0];
    let v = a.ereignisse(EREIGNIS_VERDICHTUNG);
    assert_eq!(k["nachricht"], v[0]["nachricht"]);
    assert_eq!(k["verdichtung_nr"], 1);
    assert_eq!(k["anlass"], "verdichtung");
    assert_eq!(k["sha256"], Sha256Hex::von_bytes(s.as_bytes()).as_str());
    assert_eq!(k["zeichen"], s.chars().count());
    let arten: Vec<&str> = k["schichten"]
        .as_array()
        .expect("schichten")
        .iter()
        .filter_map(|x| x["art"].as_str())
        .collect();
    // H-V7: dazu die Ausschnitte (Ort der Diagnose, Symbole von `src/a.c`)
    assert_eq!(arten, ["dateien", "ausschnitte", "diagnosen"]);
    for x in k["schichten"].as_array().expect("schichten") {
        let art = match x["art"].as_str() {
            Some("dateien") => Art::Dateien,
            Some("ausschnitte") => Art::Ausschnitte,
            _ => Art::Diagnosen,
        };
        let kopf = kopfzeile(art, x["sha256"].as_str().expect("sha256"));
        assert!(s.contains(&kopf), "{kopf}");
    }
    let roh = k.to_string();
    for inhalt in [AUFTRAG, "FEHLER", "src/a.c"] {
        assert!(!roh.contains(inhalt), "{inhalt} in {roh}");
    }
}

/// KF-4.4: zwei Verdichtungen, je genau eine Schicht. Bei der zweiten stellt Goose die erste
/// Schicht als letzte Aufgabe neu; die Bridge blendet diese Kopie aus.
#[test]
fn kf_4_4_genau_eine_schicht_je_verdichtung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let mit = |c: Chat| Chat {
        eingabe_tokens: UEBER,
        ..c
    };
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.plan_freigeben("t1", &a.proj);
    a.schreiben_erlauben();
    // Eine geänderte Datei: ohne sie gibt es seit AP 4.K-e nichts für die Schicht
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(
                &a.proj.join("src").join("c.c"),
                "int c(void){return 3;}\n",
                UEBER,
            ),
            text(ZUSAMMENFASSUNG),
            mit(bauaufruf()),
            text(&ZUSAMMENFASSUNG.replace("build passed", "built twice")),
            text("Done."),
        ]
        .into();
    });
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(&server);
    let erste = schicht(nach_verdichtung(&anfragen, 1));
    let zweite_anfrage = nach_verdichtung(&anfragen, 2);
    let zweite = schicht(zweite_anfrage);
    // Der Auftrag steht nach jeder Verdichtung genau einmal wörtlich, vor der Schicht
    for n in [1, 2] {
        let zeilen = textzeilen(nach_verdichtung(&anfragen, n));
        let auftrag = stellen(&zeilen, |z| z == AUFTRAG);
        assert_eq!(auftrag.len(), 1, "{n}: {zeilen:#?}");
        assert!(auftrag[0] < stellen(&zeilen, |z| z == BEGINN)[0]);
    }
    // Die neu gestellte Kopie der ersten Schicht erreicht das Modell nicht (`schicht` prüft:
    // genau einmal der Beginn einer Schicht in der Anfrage).
    assert_eq!(erste.lines().next(), Some(BEGINN));
    assert_eq!(zweite.lines().next(), Some(BEGINN));
    let k = a.ereignisse(EREIGNIS_KONTEXT);
    assert_eq!(
        k.iter()
            .map(|x| x["verdichtung_nr"].as_u64())
            .collect::<Vec<_>>(),
        [Some(1), Some(2)],
        "{k:?}"
    );
}

/// KF-4.5 bis KF-4.7: zwei Züge derselben Sitzung (ohne Prüfplan, der Task läuft weiter). Im ersten
/// schreibt das Modell `src/c.c`, `src/d.c` und eine Datei unter `geheim/` (Lesen verboten).
/// Zwischen den Zügen wird `src/d.c` gelöscht und (Unix) `src/c.c` durch einen Link ersetzt. Im
/// zweiten verdichtet Goose: die Schicht nennt die verbotene Datei nicht, meldet die gelöschte als
/// fehlend und hasht den Link nicht (schon die Richtlinie lehnt das Lesen über einen Link ab; er
/// wird dann wie eine verbotene Datei nicht genannt).
#[test]
fn kf_4_5_bis_4_7_dateien_in_der_schicht() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let a = Zugaufbau::neu(server.port, true);
    a.schreiben_erlauben();
    std::fs::create_dir_all(a.proj.join("geheim")).expect("geheim");
    let src = a.proj.join("src");
    {
        let mut sk = server.skript.lock().expect("skript");
        sk.folge = vec![
            schreibaufruf(&src.join("c.c"), "int c(void){return 3;}\n", 42),
            schreibaufruf(&src.join("d.c"), "int d(void){return 4;}\n", 42),
            schreibaufruf(&a.proj.join("geheim").join("x.txt"), "GEHEIM-INHALT", 42),
            text("Written."),
        ]
        .into();
    }
    let ordner = pfad(&a.proj);
    let (code, out, err) = rufen(&a.zug_args("t1", &a.session, &ordner));
    assert_eq!(code, 0, "{err}\n{out}");
    assert!(a.ereignisse(EREIGNIS_KONTEXT).is_empty());

    std::fs::remove_file(src.join("d.c")).expect("d.c");
    #[cfg(unix)]
    {
        std::fs::remove_file(src.join("c.c")).expect("c.c");
        std::os::unix::fs::symlink(src.join("b.c"), src.join("c.c")).expect("link");
    }
    let e_c = "int e(void){return 5;}\n";
    {
        let mut sk = server.skript.lock().expect("skript");
        sk.folge = vec![
            schreibaufruf(&src.join("e.c"), e_c, UEBER),
            text(ZUSAMMENFASSUNG),
            text("Done."),
        ]
        .into();
    }
    let (code, out, err) = rufen(&a.zug_args("t1", &a.session, &ordner));
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(&server);
    let s = schicht(nach_verdichtung(&anfragen, 1));
    // KF-4.5: weder Name noch Inhalt der verbotenen Datei; die Ablehnung steht im Event Store
    assert!(!s.contains("geheim") && !s.contains("GEHEIM"), "{s}");
    let abgelehnt: Vec<Value> = a
        .ereignisse("policy.decision")
        .into_iter()
        .filter(|p| p["action"]["tool"] == "proxy_kontext" && p["decision"]["effect"] == "deny")
        .map(|p| p["goose"]["datei"].clone())
        .collect();
    let einmal = if cfg!(unix) {
        vec![json!("geheim/x.txt"), json!("src/c.c")]
    } else {
        vec![json!("geheim/x.txt")]
    };
    // H-V7: geprüft und festgehalten für jede Schicht, zu Zugbeginn und nach der Verdichtung
    let erwartet = [einmal.clone(), einmal].concat();
    assert_eq!(abgelehnt, erwartet);
    // KF-4.7
    assert!(
        s.contains("\n| src/d.c missing (deleted or moved)\n"),
        "{s}"
    );
    let sha_e = Sha256Hex::von_bytes(e_c.as_bytes()).as_str().to_owned();
    assert!(s.contains(&format!("\n| src/e.c sha256:{sha_e}\n")), "{s}");
    // KF-4.6
    #[cfg(unix)]
    {
        assert!(!s.contains("src/c.c"), "{s}");
        let sha_b = Sha256Hex::von_bytes(b"int b(void){return 2;}\n")
            .as_str()
            .to_owned();
        assert!(!s.contains(&sha_b), "{s}");
    }
    // Das Ereignis der Verdichtung nennt die verbotene Datei als verweigert (nicht das Modell).
    let v = a.ereignisse(EREIGNIS_VERDICHTUNG);
    assert_eq!(v.len(), 1);
    assert!(v[0]["dateien"]
        .as_array()
        .expect("dateien")
        .contains(&json!({ "pfad": "geheim/x.txt", "zustand": "verweigert" })));
}

/// KF-4.8: ohne Verdichtung keine Schicht und kein Ereignis `goose.kontext`.
#[test]
fn kf_4_8_ohne_verdichtung_keine_schicht() {
    let _n = nacheinander();
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(
        ALIAS,
        vec![bauaufruf(), text("The library builds. Done.")],
    )));
    let a = Zugaufbau::neu(server.port, true);
    a.plan_freigeben("t1", &a.proj);
    a.frueher_geaendert();
    let (code, out, err) = a.zug_mit_broker("t1", &a.session, &pfad(&a.proj));
    assert_eq!(code, 0, "{err}\n{out}");
    let anfragen = chat_anfragen(&server);
    assert_eq!(anfragen.len(), 2);
    assert!(anfragen.iter().all(|x| !nachrichten(x).contains(BEGINN)));
    assert!(a.ereignisse(EREIGNIS_KONTEXT).is_empty());
    assert!(a.ereignisse(EREIGNIS_VERDICHTUNG).is_empty());
}

fn zusammenfassung(id: &str) -> Message {
    Message::user()
        .with_id(id)
        .with_text("# Conversation Summary\n\n## Task\n- direkt")
        .with_metadata(MessageMetadata::agent_only().with_compaction_summary())
}

async fn laufen(
    op: &KontextOperation<FakeFs>,
    nachrichten: Vec<Message>,
) -> OperationResult<GooseEffect> {
    let conv = Conversation::new_unvalidated(nachrichten);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
    let session = Session {
        id: "s1".to_owned(),
        ..Session::default()
    };
    op.run(&session, &conv, &emit).await.expect("run")
}

/// Die angehängten Nachrichten und ausgeblendeten Kennungen eines Ergebnisses.
fn wirkung(r: OperationResult<GooseEffect>) -> (Vec<Message>, Vec<String>) {
    let OperationResult::Applied(effekte) = r else {
        return (Vec::new(), Vec::new());
    };
    let mut neu = Vec::new();
    let mut aus = Vec::new();
    for e in effekte.effects {
        match e {
            GooseEffect::Conversation(ConversationEffect::AppendMessage(m)) => neu.push(m),
            GooseEffect::Conversation(ConversationEffect::SetMessageVisibility {
                message_id,
                agent_visible: false,
                ..
            }) => aus.push(message_id),
            _ => panic!("unerwartete Wirkung"),
        }
    }
    (neu, aus)
}

/// Letzte Entscheidung des Stop-Gate `FAIL` mit einer Diagnose: dann gibt es etwas für die Schicht.
fn diagnose_festhalten(bridge: &proxy_goose_bridge::Bridge<FakeFs>) {
    bridge
        .mit_ablage(|a| {
            a.tm()
                .record_goose(
                    "t1",
                    EREIGNIS_TOR,
                    json!({ "ergebnis": "FAIL", "diagnosen": ["FAIL: x", "a.c:1:1: error: y"] }),
                    &Principal::System,
                )
                .expect("record");
        })
        .expect("ablage");
}

/// Operation direkt: ohne angemeldeten Zug keine Nachricht (nur das Ereignis der Verdichtung); mit
/// Zug genau der Auftrag und eine Schicht, beide mit Notiz; steht die Schicht zu dieser
/// Zusammenfassung schon im Gespräch, nichts mehr (auch für eine neue Operation nach einem
/// Neustart). Eine frühere Schicht nach der Zusammenfassung wird ausgeblendet. Nach dem Zug wieder
/// keine Schicht.
#[test]
fn kf_4_4_operation_direkt_einmal_je_zusammenfassung() {
    let rt = laufzeit();
    let auf = aufbau(FakeFs::default());
    diagnose_festhalten(&auf.bridge);
    let (nachricht, auftrag) = begonnen(&auf.bridge, Zugart::Ausfuehrung, "Direkt bauen.");
    let z1 = zusammenfassung("z1");
    rt.block_on(async {
        let op = KontextOperation::new(auf.bridge.clone());
        let (neu, _) = wirkung(laufen(&op, vec![auftrag.clone(), z1.clone()]).await);
        assert!(neu.is_empty(), "ohne Zug keine Schicht");

        let zug = auf
            .bridge
            .kontext_zug("s1", &nachricht, 32_768)
            .expect("zug");
        let op = KontextOperation::new(auf.bridge.clone());
        let (neu, aus) = wirkung(laufen(&op, vec![auftrag.clone(), z1.clone()]).await);
        assert_eq!(neu.len(), 2);
        assert!(aus.is_empty());
        // Zuerst der Auftrag wörtlich als eigene Nachricht (AP 4.K-e), dann die Schicht
        let kopie = neu[0].clone().with_id("o1");
        assert_eq!(kopie.as_concat_text(), "Direkt bauen.");
        assert!(!kopie.is_user_visible() && kopie.is_agent_visible());
        assert_eq!(
            kopie.metadata.operation_note(NAME, NOTIZ_KOPIE),
            Some(&json!({ "id": nachricht.id, "zusammenfassung": "z1" }))
        );
        let schicht = neu[1].clone().with_id("l1");
        assert!(schicht.as_concat_text().starts_with(BEGINN));
        assert!(!schicht.as_concat_text().contains("Direkt bauen."));
        assert!(!schicht.is_user_visible() && schicht.is_agent_visible());
        assert_eq!(
            schicht.metadata.operation_note(NAME, NOTIZ_SCHICHT),
            Some(&json!("z1"))
        );
        // Schon da: nichts (auch mit neuer Operation)
        let mit = vec![auftrag.clone(), z1.clone(), kopie.clone(), schicht.clone()];
        assert!(matches!(
            laufen(&op, mit.clone()).await,
            OperationResult::NotApplicable
        ));
        let op = KontextOperation::new(auf.bridge.clone());
        assert!(matches!(
            laufen(&op, mit.clone()).await,
            OperationResult::NotApplicable
        ));
        // Nächste Verdichtung: Goose stellt die Schicht `l1` neu (ohne Notiz); die Kopie wird
        // ausgeblendet, die neue Schicht angehängt.
        let mut von_goose = Message::user()
            .with_id("k1")
            .with_text(schicht.as_concat_text());
        von_goose.metadata = MessageMetadata::agent_only();
        let danach = vec![
            auftrag.clone(),
            z1,
            kopie,
            schicht,
            zusammenfassung("z2"),
            von_goose,
        ];
        let (neu, aus) = wirkung(laufen(&op, danach).await);
        assert_eq!(neu.len(), 2);
        assert_eq!(neu[0].as_concat_text(), "Direkt bauen.");
        assert!(neu[1].as_concat_text().starts_with(BEGINN));
        assert_eq!(aus, ["k1"]);
        drop(zug);
        // Nach dem Zug keine Schicht. (Die dritte Verdichtung ohne neuen Nachweis beendet hier
        // zugleich den Task, H-V5: der Hinweis dazu ist keine Schicht, siehe `tests/schutz.rs`.)
        let (neu, _) = wirkung(laufen(&op, vec![auftrag, zusammenfassung("z3")]).await);
        assert!(
            neu.iter().all(|m| !m.as_concat_text().contains(BEGINN)),
            "nach dem Zug keine Schicht"
        );
    });
    let n = auf
        .bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_KONTEXT)
                .count()
        })
        .expect("ablage");
    assert_eq!(n, 2);
}

/// H-V7, Operation direkt: zu Beginn eines Zuges genau eine Schicht (hier mit der
/// letzten fehlgeschlagenen Prüfung), Notiz `zugbeginn`; ohne Zug keine; im nächsten Zug wieder
/// eine. Hat der Zug eine Verdichtung schon mit einer Schicht beantwortet, folgt keine weitere zu
/// Zugbeginn.
#[test]
fn h_v7_zugbeginn_direkt_einmal_je_zug() {
    let rt = laufzeit();
    let auf = aufbau(FakeFs::default());
    diagnose_festhalten(&auf.bridge);
    let (nachricht, auftrag) = begonnen(&auf.bridge, Zugart::Ausfuehrung, "Direkt bauen.");
    rt.block_on(async {
        let op = KontextOperation::new(auf.bridge.clone());
        assert!(matches!(
            laufen(&op, vec![auftrag.clone()]).await,
            OperationResult::NotApplicable
        ));
        let zug = auf
            .bridge
            .kontext_zug("s1", &nachricht, 32_768)
            .expect("zug");
        let (neu, aus) = wirkung(laufen(&op, vec![auftrag.clone()]).await);
        assert_eq!(neu.len(), 1);
        assert!(aus.is_empty());
        let t = neu[0].as_concat_text();
        assert!(
            t.starts_with(BEGINN) && t.contains("\n| a.c:1:1: error: y\n"),
            "{t}"
        );
        assert!(!t.contains("Direkt bauen."), "kein Auftrag: {t}");
        assert!(!neu[0].is_user_visible() && neu[0].is_agent_visible());
        assert_eq!(
            neu[0].metadata.operation_note(NAME, NOTIZ_SCHICHT),
            Some(&json!(NOTIZ_ZUGBEGINN))
        );
        let mit = vec![auftrag.clone(), neu[0].clone().with_id("l1")];
        assert!(matches!(
            laufen(&op, mit.clone()).await,
            OperationResult::NotApplicable
        ));
        drop(zug);
        let zug = auf
            .bridge
            .kontext_zug("s1", &nachricht, 32_768)
            .expect("zug");
        let (neu, _) = wirkung(laufen(&op, mit).await);
        assert_eq!(neu.len(), 1, "neuer Zug: neue Schicht");
        drop(zug);
        // Verdichtung vor dem ersten Lauf im Zug: ihre Schicht ersetzt die zu Zugbeginn
        let _zug = auf
            .bridge
            .kontext_zug("s1", &nachricht, 32_768)
            .expect("zug");
        let z1 = zusammenfassung("z1");
        let (neu, _) = wirkung(laufen(&op, vec![auftrag.clone(), z1.clone()]).await);
        assert_eq!(neu.len(), 2);
        assert_eq!(neu[0].as_concat_text(), "Direkt bauen.");
        assert!(neu[1].as_concat_text().contains("\n| a.c:1:1: error: y\n"));
        let danach = vec![
            auftrag,
            z1,
            neu[0].clone().with_id("o2"),
            neu[1].clone().with_id("l2"),
        ];
        assert!(matches!(
            laufen(&op, danach).await,
            OperationResult::NotApplicable
        ));
    });
    let anlaesse: Vec<String> = auf
        .bridge
        .mit_ablage(|a| {
            a.tm()
                .store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == EREIGNIS_KONTEXT)
                .filter_map(|e| e.payload_value().ok())
                .filter_map(|p| p["anlass"].as_str().map(str::to_owned))
                .collect()
        })
        .expect("ablage");
    assert_eq!(anlaesse, ["zugbeginn", "zugbeginn", "verdichtung"]);
}

/// Die Diagnose der Schicht stammt nur aus einer letzten Entscheidung `FAIL` des Stop-Gate.
#[test]
fn letzte_diagnose_nur_nach_fail() {
    let auf = aufbau(FakeFs::default());
    let festhalten = |p: Value| {
        auf.bridge
            .mit_ablage(|a| {
                a.tm()
                    .record_goose("t1", EREIGNIS_TOR, p, &Principal::System)
                    .expect("record");
            })
            .expect("ablage");
    };
    assert!(letzte_diagnose(&auf.bridge, "t1").expect("d").is_empty());
    festhalten(json!({ "ergebnis": "FAIL", "diagnosen": ["FAIL: x", "a.c:1:1: error: y"] }));
    assert_eq!(
        letzte_diagnose(&auf.bridge, "t1").expect("d"),
        ["FAIL: x", "a.c:1:1: error: y"]
    );
    festhalten(json!({ "ergebnis": "ANGEHALTEN", "ziehung": false }));
    assert!(letzte_diagnose(&auf.bridge, "t1").expect("d").is_empty());
    festhalten(json!({ "ergebnis": "FAIL" }));
    assert!(letzte_diagnose(&auf.bridge, "t1").expect("d").is_empty());
}

/// Ein Kontext, der für die Schichten zu klein ist: kein Zug (Fehler statt Überlauf).
#[test]
fn zu_kleiner_kontext_kein_zug() {
    let auf = aufbau(FakeFs::default());
    let (nachricht, _) = Zugnachricht::neu(Zugart::Ausfuehrung, "x");
    let e = auf
        .bridge
        .kontext_zug("s1", &nachricht, 4_096)
        .err()
        .expect("Fehler");
    assert!(e.contains("too small"), "{e}");
    assert!(auf.bridge.kontext_zug("s1", &nachricht, 8_192).is_ok());
}
