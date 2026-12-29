//! ADR-043: vier Korrekturen nach der dritten Praxisprobe (28.12.2026). Modelltests ohne Modell, mit
//! Testbroker und Skript-Server.
//!
//! - Leerlauf: Wer nur noch bekannte Ergebnisse abruft, bekommt erst einen Hinweis, dann prüft das
//!   Stop-Gate den Zug.
//! - Programmstarts zählen für sich; nach einem Halt geht es mit `weiter` am selben Auftrag weiter.
//! - Abgleich: Vor dem Ende legt der Proxy dem Modell Auftrag und Ausgaben einmal nebeneinander.
//! - Textdateien stehen zum Ansehen im Bericht und halten das Ergebnis nicht auf.

mod gemeinsam;
#[path = "gemeinsam/schreibfaelle.rs"]
#[allow(dead_code)]
mod schreibfaelle;

use gemeinsam::auftraghilfe::{Tippt, Werkstatt};
use gemeinsam::pruefaufbau::{
    aufbau, bauen, client, info, kinder, mensch, rufen, schreiben, version_fuer, Aufbau,
};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::torlauf::{ende, ereignisse, runde_mit, weiter, zugende_ohne_aenderung, Ausgang};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{chat_anfragen, laufzeit, skript, text, texte, ALIAS};
use goose::conversation::message::Message;
use proxy_goose_bridge::abgleich::ABGLEICH;
use proxy_goose_bridge::ohne_lauf::{EREIGNIS_OHNE_LAUF, LEERLAUF_ENDE, LEERLAUF_HINWEIS};
use proxy_goose_bridge::projekt::{self, Projekt};
use proxy_goose_bridge::pruefung::{Antwort, Pruefung, EREIGNIS_TOR};
use proxy_goose_bridge::start::{EREIGNIS_START, WERKZEUG, WERKZEUG_VOLL as START_VOLL};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::harness::SandboxDienst;
use proxy_sandbox::pruefplan::{BrokerBindung, Pruefplan};
use proxy_tasks::{Principal, TaskState};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::RunningService;
use rmcp::RoleClient;
use serde_json::{json, Value};
use Tippt::{Ja, Zeile};

const BAUEN_VOLL: &str = "proxy_verify__build";
const NICHTS_NEUES: &str = "in a row that shows nothing new.";

/// Eigenes Projekt mit seinem Prüfplan: 8 Prüfläufe, dazu `starts` Programmstarts.
struct Fall {
    a: Aufbau,
    _p: Pruefung,
}

impl Fall {
    fn neu(name: &str, starts: Option<u32>) -> Fall {
        let a = aufbau(name, |_| FakeFs::default());
        schreiben(&a.proj, "app/main.c", "int main(void) { return 0; }\n");
        schreiben(&a.proj, "tests/test_a.c", "int main(void) { return 0; }\n");
        let rezepte = projekt::pruefplan(&Projekt::oeffnen(&a.proj).expect("projekt")).rezepte;
        let (mut b, ablage, _) = a.broker_mit_pruefling();
        b.einzellauf = Some(Box::new(|_| (0, b"ok\n".to_vec())));
        let tabelle_version = b.garantien().tabelle_version;
        let arbeitsordner = a.proj.to_str().expect("utf8").to_owned();
        a.tm(|tm| {
            let jetzt = tm.store().now_ms();
            let p = Pruefplan {
                version: version_fuer(&rezepte),
                projekt: "rechner".to_owned(),
                arbeitsordner,
                rezepte,
                max_laeufe: 8,
                max_starts: starts,
                gueltig_bis_ms: jetzt + 3_600_000,
                broker: BrokerBindung::from(&info()),
                tabelle_version,
            };
            p.pruefen(jetzt).expect("Plan gueltig");
            let wert = serde_json::to_value(&p).expect("json");
            let ap = tm
                .present_check_plan("t1", p.sha256().as_str(), &wert, &Principal::System)
                .expect("vorlegen");
            tm.decide(ap.id, true, &mensch()).expect("freigeben");
        });
        let p = a.pruefung_mit(b, Some(ablage));
        Fall { a, _p: p }
    }

    async fn bau(&self, c: &RunningService<RoleClient, ()>) -> Antwort {
        let args = json!({ "recipe": projekt::REZEPT_PROGRAMM });
        bauen(c, Some(&self.a.sitzung), args).await
    }

    async fn start(&self, c: &RunningService<RoleClient, ()>, args: &[&str]) -> Antwort {
        let args = json!({ "arguments": args });
        rufen(c, WERKZEUG, Some(&self.a.sitzung), args).await
    }

    fn leerlaeufe(&self) -> Vec<u64> {
        ereignisse(&self.a, EREIGNIS_OHNE_LAUF)
            .iter()
            .map(|p| p["leerlauf"].as_u64().expect("Zahl"))
            .collect()
    }
}

/// Gespräch bis zur Antwort auf einen Aufruf von `werkzeug`, davor eine geschriebene Datei.
fn mitten_im_zug(werkzeug: &str, geschrieben: &str) -> Vec<Message> {
    let mut n = gemeinsam::torlauf::zugende_mit("write", geschrieben, true);
    n.pop();
    n.push(
        Message::assistant()
            .with_tool_request("r1", Ok(CallToolRequestParams::new(werkzeug.to_owned()))),
    );
    n.push(Message::user().with_tool_response(
        "r1",
        Ok(CallToolResult::success(vec![ContentBlock::text("...")])),
    ));
    n
}

// ---------------------------------------------------------------------------------------------
// Leerlauf

/// Auftrag 1 der Probe: 57 `build` am Stück nach einem bestandenen Lauf. Jetzt fragt die Antwort beim
/// zweiten Mal nach dem, was fehlt, und beim dritten prüft das Gate. Es prüft wirklich: Das Rezept
/// `tests` war noch offen.
#[tokio::test]
async fn leerlauf_nach_bestandenem_bau_endet_mit_der_pruefung() {
    let f = Fall::neu("leer-bau", None);
    let c = client().await;
    assert!(f
        .bau(&c)
        .await
        .text
        .starts_with("PASS: recipe 'programm' built"));
    for i in 1..=LEERLAUF_ENDE {
        // Eine Runde vor dem Aufruf: Die geschriebene Datei ist schon festgehalten
        let vorher = runde_mit(&f.a, mitten_im_zug(BAUEN_VOLL, "src/a.c")).await;
        assert!(matches!(vorher, Ausgang::Nicht), "{i}: {vorher:?}");
        let r = f.bau(&c).await;
        assert!(r.text.starts_with("PASS: "), "{}", r.text);
        assert_eq!(r.text.contains(NICHTS_NEUES), i >= LEERLAUF_HINWEIS, "{i}");
        assert_eq!(
            r.text.contains("is still missing, write it now"),
            (LEERLAUF_HINWEIS..LEERLAUF_ENDE).contains(&i),
            "{i}"
        );
    }
    assert_eq!(kinder(&f.a).len(), 1);
    // Nach einem anderen Werkzeug läuft der Zug weiter
    let n = runde_mit(&f.a, mitten_im_zug("read", "src/a.c")).await;
    assert!(matches!(n, Ausgang::Nicht), "{n:?}");
    let t = ende(runde_mit(&f.a, mitten_im_zug(BAUEN_VOLL, "src/a.c")).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert!(t.ends_with("so the proxy ended the turn."), "{t}");
    assert_eq!(kinder(&f.a).len(), 2, "das Gate baute das zweite Rezept");
    let tore = ereignisse(&f.a, EREIGNIS_TOR);
    assert_eq!(tore.len(), 1);
    assert_eq!(tore[0]["ergebnis"], "PASS");
}

/// ADR-044, Messung K3: Beim zweiten Mal kommt der Hinweis, beim dritten prüft das Gate. Die Zahlen stehen
/// hier fest, damit eine andere Grenze auffällt.
#[tokio::test]
async fn leerlauf_endet_beim_dritten_mal() {
    let f = Fall::neu("leer-drei", None);
    let c = client().await;
    f.bau(&c).await;
    // Die geschriebene Datei festhalten, sonst beginnt die Folge mit der nächsten Runde neu
    let n = runde_mit(&f.a, mitten_im_zug("read", "src/a.c")).await;
    assert!(matches!(n, Ausgang::Nicht), "{n:?}");
    let r = f.bau(&c).await;
    assert!(!r.text.contains("in a row"), "{}", r.text);
    let r = f.bau(&c).await;
    assert!(r.text.contains("call number 2 in a row"), "{}", r.text);
    assert!(r.text.contains("write it now"), "{}", r.text);
    let n = runde_mit(&f.a, mitten_im_zug(BAUEN_VOLL, "src/a.c")).await;
    assert!(matches!(n, Ausgang::Nicht), "{n:?}");
    let r = f.bau(&c).await;
    assert!(r.text.contains("call number 3 in a row"), "{}", r.text);
    assert!(r.text.contains("The turn ends here"), "{}", r.text);
    let t = ende(runde_mit(&f.a, mitten_im_zug(BAUEN_VOLL, "src/a.c")).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
}

/// Das Ende eines Leerlaufs ist keine Abkürzung: Hat das Modell nichts geändert, gilt die Rückfrage wie
/// am Ende jeder Antwort, und ein roter Test bleibt rot.
#[tokio::test]
async fn leerlauf_umgeht_das_gate_nicht() {
    let f = Fall::neu("leer-nichts", None);
    let c = client().await;
    for _ in 0..=LEERLAUF_ENDE {
        f.bau(&c).await;
    }
    let mut n = zugende_ohne_aenderung();
    n.pop();
    n.extend(mitten_im_zug(BAUEN_VOLL, "x").split_off(3));
    let t = weiter(runde_mit(&f.a, n).await);
    assert!(t.contains("no file was changed in this task"), "{t}");

    let f = Fall::neu("leer-rot", None);
    f.bau(&c).await;
    let vorher = runde_mit(&f.a, mitten_im_zug("read", "tests/test_b.c")).await;
    assert!(matches!(vorher, Ausgang::Nicht));
    schreiben(&f.a.proj, "tests/test_b.c", "int main(void) { FEHLER }\n");
    for _ in 0..LEERLAUF_ENDE {
        f.bau(&c).await;
    }
    let t = weiter(runde_mit(&f.a, mitten_im_zug(BAUEN_VOLL, "tests/test_b.c")).await);
    assert!(t.contains("recipe 'tests' did not build"), "{t}");
}

/// Eine Änderung, ein neuer Lauf und eine Entscheidung des Gate beginnen die Folge neu. Gleiche Starts
/// zählen mit: In Auftrag 4 startete das Modell 17-mal dasselbe, bevor es die letzte Datei schrieb.
#[tokio::test]
async fn leerlauf_beginnt_neu() {
    let f = Fall::neu("leer-neu", Some(8));
    let c = client().await;
    f.bau(&c).await;
    f.start(&c, &["1"]).await;
    f.bau(&c).await;
    f.start(&c, &["1"]).await;
    let r = f.start(&c, &["1"]).await;
    assert!(r.text.contains("call number 3 in a row"), "{}", r.text);
    // Ein neuer Start zeigt etwas Neues
    f.start(&c, &["2"]).await;
    f.start(&c, &["1"]).await;
    f.bau(&c).await;
    // Eine geschriebene Datei, auch außerhalb der Rezepte
    let n = runde_mit(&f.a, mitten_im_zug("read", "docs/x.md")).await;
    assert!(matches!(n, Ausgang::Nicht));
    f.bau(&c).await;
    assert_eq!(f.leerlaeufe(), [1, 2, 3, 1, 2, 1]);
    // Steht in derselben Nachricht wie der letzte Aufruf eine Änderung, geht der Zug weiter
    for _ in 1..LEERLAUF_ENDE {
        f.start(&c, &["2"]).await;
    }
    assert_eq!(f.leerlaeufe().last(), Some(&(LEERLAUF_ENDE as u64)));
    let mut args = serde_json::Map::new();
    args.insert("path".into(), json!("src/a.c"));
    let ok = || Ok(CallToolResult::success(vec![ContentBlock::text("ok")]));
    let n = vec![
        Message::user().with_text("Fix it"),
        Message::assistant()
            .with_tool_request("r1", Ok(CallToolRequestParams::new(START_VOLL)))
            .with_tool_request(
                "r2",
                Ok(CallToolRequestParams::new("write").with_arguments(args)),
            ),
        Message::user()
            .with_tool_response("r1", ok())
            .with_tool_response("r2", ok()),
    ];
    let n = runde_mit(&f.a, n).await;
    assert!(matches!(n, Ausgang::Nicht), "{n:?}");
}

// ---------------------------------------------------------------------------------------------
// Programmstarts mit eigener Zählung

/// Auftrag 3 der Probe hielt an, weil Starts die Prüfläufe verbrauchten. Mit `max_starts` bleiben alle
/// Prüfläufe übrig, und nach dem letzten Start ist Schluss.
#[tokio::test]
async fn starts_verbrauchen_keine_prueflaeufe() {
    let f = Fall::neu("starts-eigen", Some(8));
    let c = client().await;
    let r = f.start(&c, &["0"]).await;
    assert!(
        r.text.contains("(program start 1 of 8, 7 left)"),
        "{}",
        r.text
    );
    let r = f.start(&c, &["0"]).await;
    assert!(
        r.text
            .contains("exactly these files in program start 1 of 8")
            && r.text.contains("no program start was used"),
        "{}",
        r.text
    );
    for n in 1..8 {
        let r = f.start(&c, &[&n.to_string()]).await;
        assert!(!r.fehler, "{}", r.text);
    }
    let r = f.start(&c, &["8"]).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("all program starts of this step are used"),
        "{}",
        r.text
    );
    assert_eq!(kinder(&f.a).len(), 8);
    let r = f.bau(&c).await;
    assert!(r.text.contains("check run 1 of 8"), "{}", r.text);
    // Ein Start ist weiter kein Nachweis: Das Gate baut das offene Rezept
    let t = ende(runde_mit(&f.a, gemeinsam::torlauf::zugende()).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert_eq!(kinder(&f.a).len(), 10);
    let k =
        f.a.tm(|tm| proxy_goose_bridge::kennzahlen::kennzahlen(tm, "t1").expect("kennzahlen"));
    assert_eq!(k["prueflaeufe"]["gezogen"], 2, "{k}");
    assert_eq!(k["prueflaeufe"]["starts"], 8, "{k}");
}

// ---------------------------------------------------------------------------------------------
// Ganzer Auftrag

const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";
const TEST_ROT: &str = "/* TEST_ROT */\nint main(void) { return 1; }\n";
const AUFTRAG: &str = "Add mal(). Example: rechner 2 3 prints 6.";
const FRAGE: &str = "compare the program with the task";

const ALLES_JA: [(&str, Tippt); 3] = [
    ("Beschreiben Sie den Auftrag", Zeile(AUFTRAG)),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
];

fn umsetzung(w: &Werkstatt) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
    ]
}

fn ruf(name: &str, args: Value) -> Chat {
    Chat {
        werkzeug: Some((name.into(), args)),
        ..Chat::default()
    }
}

fn tore(w: &Werkstatt) -> Vec<String> {
    w.ereignisse(EREIGNIS_TOR)
        .iter()
        .map(|p| p["ergebnis"].as_str().unwrap_or("?").to_owned())
        .collect()
}

/// Vor dem Ende bekommt das Modell einmal Auftrag, geänderte Dateien und die Ausgaben seiner Starts mit
/// den jetzigen Dateien. Was es dann berichtigt, prüft das Gate, ohne noch einmal zu fragen.
#[test]
fn abgleich_mit_dem_auftrag_genau_einmal() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let w = Werkstatt::neu(s.port);
    let start = |a: &[&str]| ruf(START_VOLL, json!({ "arguments": a }));
    let mut folge = vec![start(&["9", "9"])];
    folge.extend(umsetzung(&w));
    folge.extend([
        start(&["2", "3"]),
        text("done"),
        // nach der Frage
        w.w("src/mal.c", &format!("/* neu */\n{MAL_C}")),
        text("fixed"),
    ]);
    s.aendern(|k| k.folge = folge.into());
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(tore(&w), [ABGLEICH, "PASS"]);
    assert_eq!(w.ereignisse(EREIGNIS_START).len(), 2);

    let anfragen = chat_anfragen(&s);
    assert_eq!(anfragen.len(), 8);
    let fragen: Vec<String> = texte(&anfragen[7])
        .into_iter()
        .filter(|t| t.contains(FRAGE))
        .collect();
    assert_eq!(fragen.len(), 1, "{fragen:?}");
    for teil in [
        "You are asked this only once.",
        &format!("The task:\n{AUFTRAG}\n"),
        "Files you changed: src/mal.c, src/mal.h, tests/test_mal.c\n",
        "- with the arguments [\"2\",\"3\"]: Exit code 0\n  | test programs passed: 2\n",
        "proxy_verify__start",
    ] {
        assert!(fragen[0].contains(teil), "{teil:?} fehlt in: {}", fragen[0]);
    }
    // Ein Start vor der letzten Änderung sagt nichts über die jetzigen Dateien
    assert!(!fragen[0].contains("[\"9\",\"9\"]"), "{}", fragen[0]);
    assert!(
        gespraech.contains("höchstens 8 Starts zusätzlich zu den Prüfläufen"),
        "{gespraech}"
    );
    assert!(bericht.contains(", 2 Programmstarts, "), "{bericht}");
}

/// Ohne eigene Zählung der Starts (alle Pläne der Messungen), ohne Änderung am Programm und ohne Auftrag
/// gibt es keine Frage.
#[tokio::test]
async fn ohne_abgleich() {
    for (name, starts) in [("abgleich-alt", None), ("abgleich-ohne-auftrag", Some(8))] {
        let f = Fall::neu(name, starts);
        let t = ende(runde_mit(&f.a, gemeinsam::torlauf::zugende()).await);
        assert!(t.starts_with("Proxy check passed"), "{name}: {t}");
    }
}

/// Der ganze Weg mit einem Modell, das nach getaner Arbeit nur noch baut: Der Auftrag wird fertig, und
/// nach höchstens zwei Folgen von Leerläufen ist Schluss.
#[test]
fn modell_in_der_schleife_wird_fertig() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let w = Werkstatt::neu(s.port);
    let mut folge = umsetzung(&w);
    let bau = ruf(BAUEN_VOLL, json!({ "recipe": projekt::REZEPT_PROGRAMM }));
    folge.extend(vec![bau; 40]);
    s.aendern(|k| k.folge = folge.into());
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(w.zustand("rechner-1"), TaskState::Completed);
    assert_eq!(tore(&w), [ABGLEICH, "PASS"]);
    // 3 Dateien, 1 Bau, dann zweimal bis zum Ende einer Folge
    assert_eq!(chat_anfragen(&s).len(), 4 + 2 * LEERLAUF_ENDE);
    assert!(bericht.contains(", 2 Prüfläufe, "), "{bericht}");
}

/// Nach einem Halt genügen `weiter` und das Ja zu den neuen Prüfläufen: keine Frage nach einem Grund,
/// keine Planung durch das Modell.
#[test]
fn weiter_nach_einem_halt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let w = Werkstatt::neu(s.port);
    s.aendern(|k| k.folge = vec![w.w("tests/test_mal.c", TEST_ROT)].into());
    let (code, _, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        ("Der Auftrag kommt so nicht weiter.", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    let vorher = chat_anfragen(&s).len();
    s.aendern(|k| k.folge = umsetzung(&w).into());
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        (
            "weiter      am selben Auftrag weiterarbeiten lassen, mit neuen Prüfläufen",
            Zeile("weiter"),
        ),
        ("Arbeitsplan, Version 2", Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(!gespraech.contains("Was soll der neue Plan"), "{gespraech}");
    assert!(!gespraech.contains("Das Modell plant"), "{gespraech}");
    assert!(
        gespraech.contains("Der vorige Schritt endete ohne bestandenen Prüflauf."),
        "{gespraech}"
    );
    // Die erste Anfrage danach ist schon der Schritt mit dem ganzen Auftrag
    let erste = texte(&chat_anfragen(&s)[vorher]).join("\n");
    assert!(erste.contains(AUFTRAG), "{erste}");
    assert!(erste.contains("Baue zuerst"), "{erste}");
}

/// Auftrag 4 der Probe: Neben dem Programm entsteht eine Beschreibung. Sie steht zum Ansehen da, das
/// Ergebnis ist trotzdem „fertig und geprüft“. Ändert das Modell nur Texte, belegt der Lauf nichts davon,
/// und eine Datei, die kein Text ist, hält das Ergebnis weiter auf.
#[test]
fn textdateien_halten_das_ergebnis_nicht_auf() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let mut w = Werkstatt::neu(s.port);
    schreibfaelle::mit_arbeitsordner(&mut w);
    let ansehen = "Diese Textdateien prüft kein Prüflauf, bitte ansehen: ";
    let mut mit_programm = umsetzung(&w);
    mit_programm.push(w.w("docs/einheiten.md", "# Einheiten\n"));
    mit_programm.push(w.w("liesmich.TXT", "x\n"));
    let mut mit_daten = umsetzung(&w);
    mit_daten[1] = w.w("src/mal.c", &format!("/* 2 */\n{MAL_C}"));
    mit_daten.push(w.w("docs/werte.csv", "1;2\n"));
    mit_daten.push(w.w("docs/mehr.md", "y\n"));
    for (folge, code, da, fehlt) in [
        (
            mit_programm,
            0,
            vec![
                "Ergebnis: fertig und geprüft",
                "bitte ansehen: docs/einheiten.md, liesmich.TXT.",
            ],
            "Kein Rezept des Prüfplans übersetzt",
        ),
        (
            vec![w.w("docs/nur.md", "z\n")],
            3,
            vec![
                "Ergebnis: nicht geprüft",
                "Kein Rezept des Prüfplans übersetzt diese geänderten Dateien: docs/nur.md.",
            ],
            ansehen,
        ),
        (
            mit_daten,
            3,
            vec![
                "Ergebnis: nicht geprüft",
                "Kein Rezept des Prüfplans übersetzt diese geänderten Dateien: docs/werte.csv.",
                "bitte ansehen: docs/mehr.md.",
            ],
            "docs/nur.md",
        ),
    ] {
        s.aendern(|k| k.folge = folge.into());
        let (c, bericht, gespraech) = w.auftrag(&ALLES_JA);
        assert_eq!(c, code, "{gespraech}\n{bericht}");
        for teil in da {
            assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
        }
        assert!(!bericht.contains(fehlt), "{fehlt:?} steht in: {bericht}");
    }
}
