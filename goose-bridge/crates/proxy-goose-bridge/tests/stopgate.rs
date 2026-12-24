//! AP 4.E-a, V-5: Stop-Gate (P-B) mit Diagnosen, Kontingent als Rundengrenze und IK-2.
//!
//! Modelltests ohne Modell: Das Gespräch endet jeweils mit einer Antwort des Assistenten ohne
//! Werkzeugaufruf (Zugende). Zwischen den Runden ändert der Test die Dateien wie das Modell. Die
//! Compiler-Ausgaben sind **aufgezeichnete K1-Folgen** (`daten/k1_folgen.json`, Messlauf 4.D-6):
//! Die Quelle `src/a.c` trägt eine Marke `K1 <ausgabe>`, und das nachgebaute `cc1` des Testbrokers
//! liefert dann genau diese Ausgabe mit Exit-Code 1. Gleiche Dateien ergeben so dieselbe Ausgabe
//! wie bei GCC.

mod gemeinsam;

use std::collections::HashMap;

use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, gelesen, kinder, rezept, s, schreiben, Aufbau,
};
use gemeinsam::torlauf::{
    ende, ereignisse, nachweis_not_verified, runde, runde_mit, stand_von, weiter, zugende,
    zugende_mit, zugende_ohne_aenderung, zustand, Ausgang,
};
use goose::agents::state_machine::{Emitter, Operation, OperationResult};
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::session::Session;
use proxy_goose_bridge::aenderungen::{AenderungsOperation, EREIGNIS_GEAENDERT};
use proxy_goose_bridge::pruefung::{
    KeinBroker, EREIGNIS_LAGE, EREIGNIS_TOR, MAX_OHNE_ZIEHUNG, NACHFRAGE, STILLSTAND_LAEUFE,
    TOR_PRAEFIX, TOR_WERKZEUG,
};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::prueflauf::Fristen;
use proxy_sandbox::testbroker::{gcc_modell, TestBroker};
use proxy_tasks::{CheckStatus, Evidence, TaskState, MAX_CHECK_RUNS};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------------------------
// Aufgezeichnete K1-Folgen

fn k1() -> Value {
    serde_json::from_str(include_str!("daten/k1_folgen.json")).expect("k1_folgen.json")
}

/// Die Ausgaben der Folge `lauf`, in der Reihenfolge der Bauläufe (`None`: Bau ohne Fehler).
fn folge(lauf: &str) -> Vec<Option<String>> {
    let d = k1();
    d["folgen"][lauf]
        .as_array()
        .expect("Folge")
        .iter()
        .map(|k| k.as_str().map(str::to_owned))
        .collect()
}

/// Testbroker, dessen `cc1` für eine Quelle mit Marke `K1 <ausgabe>` die aufgezeichnete Ausgabe
/// liefert (Exit-Code 1); sonst das GCC-Modell.
fn k1_broker(a: &Aufbau) -> TestBroker {
    let d = k1();
    let ausgaben: HashMap<String, String> = d["ausgaben"]
        .as_object()
        .expect("ausgaben")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("Text").to_owned()))
        .collect();
    let mut b = a.broker();
    b.simulator = Some(Box::new(move |auftrag, dateien| {
        if auftrag.programm.as_str() == "cc1" {
            let quelle = auftrag
                .argv
                .iter()
                .find(|x| x.ends_with(".c"))
                .and_then(|q| dateien.get(q.as_str()))
                .map(|q| String::from_utf8_lossy(q).into_owned())
                .unwrap_or_default();
            if quelle.contains("/* ABSTURZ */") {
                // Fehlschlag ohne Diagnose von GCC
                return (1, b"Speicherzugriffsfehler\n".to_vec());
            }
            if let Some(text) = quelle
                .lines()
                .find_map(|z| z.strip_prefix("/* K1 "))
                .and_then(|r| r.strip_suffix(" */"))
                .and_then(|k| ausgaben.get(k))
            {
                return (1, text.clone().into_bytes());
            }
        }
        gcc_modell(auftrag, dateien)
    }));
    b
}

/// Das Modell ändert `src/a.c`: Versuch `n`, mit der Ausgabe `k1` des Compilers (oder fehlerfrei).
fn aendern(a: &Aufbau, n: usize, k1: Option<&str>) {
    let marke = k1.map(|k| format!("/* K1 {k} */\n")).unwrap_or_default();
    schreiben(
        &a.proj,
        "src/a.c",
        &format!("#include \"a.h\"\n/* Versuch {n} */\n{marke}int a(void){{return 1;}}\n"),
    );
}

/// Aufbau mit Plan (`max` Läufe, freigegeben) und angemeldetem Prüfdienst mit K1-Broker.
fn mit_plan(name: &str, max: u32) -> (Aufbau, proxy_goose_bridge::pruefung::Pruefung) {
    let a = aufbau(name, |_| FakeFs::default());
    let b = k1_broker(&a);
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), max, true);
    let p = a.pruefung(b);
    (a, p)
}

// ---------------------------------------------------------------------------------------------
// Tests

#[tokio::test]
async fn greift_nur_am_zugende_eines_task_mit_pruefplan() {
    // ohne Prüfplan: nicht zuständig, nichts im Event Store
    let a = aufbau("gate-ohne-plan", |_| FakeFs::default());
    let _p = a.pruefung(a.broker());
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
    assert!(ereignisse(&a, EREIGNIS_TOR).is_empty());

    // mit Plan, aber kein Zugende (Werkzeugaufruf offen): nicht zuständig
    let (a, _p) = mit_plan("gate-kein-zugende", 8);
    let mut n = zugende();
    *n.last_mut().expect("Zugende") = Message::assistant()
        .with_tool_request("r1", Ok(CallToolRequestParams::new("proxy_verify__build")));
    assert!(matches!(runde_mit(&a, n).await, Ausgang::Nicht));
    assert!(kinder(&a).is_empty());

    // Sitzung ohne Task: nicht zuständig
    let fremd = Aufbau {
        sitzung: s("gibt-es-nicht"),
        ..a
    };
    assert!(matches!(runde(&fremd).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_a03_3_fehler_dann_pass_mit_nachweis_und_abschluss() {
    let (a, _p) = mit_plan("gate-a03", 8);
    let f = folge("A03-3");
    assert_eq!(f.len(), 3);

    aendern(&a, 1, f[0].as_deref());
    let t1 = weiter(runde(&a).await);
    assert!(t1.contains("The task cannot end yet: the build of the current files failed."));
    assert!(
        t1.contains("FAIL: recipe 'lib' did not build (check run 1 of 8)"),
        "{t1}"
    );
    assert!(
        t1.contains("implicit declaration of function ‘memset’"),
        "{t1}"
    );
    assert!(t1.contains("7 check runs left"), "{t1}");

    aendern(&a, 2, f[1].as_deref());
    let t2 = weiter(runde(&a).await);
    assert!(t2.contains("check run 2 of 8"), "{t2}");
    assert!(t2.contains("CLLIB_TEST_ENTRY"), "{t2}");
    assert!(
        !t2.contains("Status report"),
        "neue Fehler: keine Lagemeldung"
    );

    aendern(&a, 3, f[2].as_deref());
    let t3 = ende(runde(&a).await);
    assert!(t3.starts_with("Proxy check passed"), "{t3}");
    let pass = ereignisse(&a, EREIGNIS_TOR);
    let pass = pass.last().expect("Ereignis");
    assert_eq!(pass["ergebnis"], "PASS");
    let nachweis = format!("t1.pruef-3:{}", stand_von(&a, "t1.pruef-3"));
    assert_eq!(pass["nachweise"], json!([nachweis]));
    assert_eq!(pass["goose"]["session_id"], json!(a.sitzung));
    // Das Gate las die Dateien gegen die Richtlinie (je Runde, je Datei).
    let gelesen = gelesen(&a, TOR_WERKZEUG);
    assert_eq!(gelesen.len(), 3 * 3, "{gelesen:?}");
    assert!(gelesen.iter().all(|(_, e)| e == "allow"));

    // Unveränderte Dateien: PASS ohne neuen Lauf; der Task bleibt RUNNING.
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 3);
    assert_eq!(zustand(&a), TaskState::Running);
    // Mit dem Nachweis kann der Task abschließen (F-E4); danach greift das Gate nicht mehr.
    abschliessen(&a, &nachweis).expect("Abschluss mit Nachweis");
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_e01_3_gleiche_fehler_lagemeldung_dann_not_verified() {
    let (a, _p) = mit_plan("gate-e01", 8);
    let f = folge("E01-3");
    // Aufzeichnung: viermal dieselbe Ausgabe trotz Änderungen
    assert!(f[..4].iter().all(|x| x == &f[0] && x.is_some()));
    // die Aufzeichnung reicht für Lagemeldung und den Lauf danach
    const { assert!(STILLSTAND_LAEUFE < 4) };

    for n in 1..STILLSTAND_LAEUFE {
        aendern(&a, n, f[n - 1].as_deref());
        let t = weiter(runde(&a).await);
        assert!(
            t.contains("no previous prototype for ‘Clib_MinSize’"),
            "{t}"
        );
        assert!(!t.contains("Status report"), "{t}");
    }
    aendern(&a, STILLSTAND_LAEUFE, f[STILLSTAND_LAEUFE - 1].as_deref());
    let t = weiter(runde(&a).await);
    assert!(
        t.starts_with(&format!(
            "{TOR_PRAEFIX} Status report: the same errors came back in {STILLSTAND_LAEUFE} \
             builds in a row."
        )),
        "{t}"
    );
    assert!(t.contains("the task ends as NOT VERIFIED"), "{t}");
    assert!(
        t.contains("no previous prototype for ‘Clib_MinSize’"),
        "{t}"
    );
    let lage = ereignisse(&a, EREIGNIS_LAGE);
    assert_eq!(lage.len(), 1);
    assert_eq!(lage[0]["anlass"], "stillstand");
    assert_eq!(lage[0]["laeufe"], json!(STILLSTAND_LAEUFE));
    assert_eq!(lage[0]["kind"], format!("t1.pruef-{STILLSTAND_LAEUFE}"));

    // Nächster Lauf mit denselben Fehlern: Ende mit NOT_VERIFIED und Nachweis.
    let n = STILLSTAND_LAEUFE + 1;
    aendern(&a, n, f[n - 1].as_deref());
    let t = ende(runde(&a).await);
    assert!(t.contains("the task ends as NOT VERIFIED"), "{t}");
    assert!(t.contains("also after the status report"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    let kind = format!("t1.pruef-{n}");
    assert_eq!(
        nachweis_not_verified(&a),
        Evidence {
            check: s("pruefplan"),
            status: CheckStatus::Failed,
            reference: format!("{kind}:{}", stand_von(&a, &kind)),
        }
    );
    assert_eq!(kinder(&a).len(), n);
    let tor = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(tor.last().expect("Ereignis")["ergebnis"], "NOT_VERIFIED");
    // Danach greift das Gate nicht mehr (Task nicht RUNNING).
    assert!(matches!(runde(&a).await, Ausgang::Nicht));
}

#[tokio::test]
async fn k1_b03_3_neue_fehler_beenden_die_folge_und_rundengrenze_meldet_sich() {
    let (a, _p) = mit_plan("gate-b03", MAX_CHECK_RUNS);
    let f = folge("B03-3");
    assert_eq!(f.len(), 7);
    assert_eq!(MAX_CHECK_RUNS, 8);
    let mut texte = Vec::new();
    for (i, k) in f.iter().enumerate() {
        aendern(&a, i + 1, k.as_deref());
        texte.push(weiter(runde(&a).await));
    }
    let gemeldet: Vec<usize> = texte
        .iter()
        .enumerate()
        .filter(|(_, t)| t.contains("Status report"))
        .map(|(i, _)| i + 1)
        .collect();
    // Lauf 3: dreimal dieselben Fehler. Lauf 7: nur noch ein Lauf übrig.
    assert_eq!(gemeldet, [3, 7], "{texte:#?}");
    assert!(texte[2].contains("the same errors came back in 3 builds in a row"));
    assert!(texte[6].contains("only one check run is left (8 approved)"));
    // Lauf 4 brachte andere Fehler (fehlende Datei): die Folge begann neu, kein Ende.
    assert!(
        texte[3].contains("No such file or directory"),
        "{}",
        texte[3]
    );
    let lage = ereignisse(&a, EREIGNIS_LAGE);
    let anlass: Vec<&str> = lage.iter().filter_map(|l| l["anlass"].as_str()).collect();
    assert_eq!(anlass, ["stillstand", "rundengrenze"]);
    assert_eq!(zustand(&a), TaskState::Running);

    // Letzter Lauf: behoben, PASS.
    aendern(&a, 8, None);
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 8);
}

#[tokio::test]
async fn kontingent_verbraucht_endet_not_verified() {
    let (a, _p) = mit_plan("gate-kontingent", 2);
    aendern(&a, 1, Some("E01-3/1"));
    let t = weiter(runde(&a).await);
    assert!(t.contains("only one check run is left (2 approved)"), "{t}");
    aendern(&a, 2, Some("A03-3/1"));
    let t = ende(runde(&a).await);
    assert!(
        t.contains("all 2 approved check runs are used and the last build failed"),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::Failed);
    assert_eq!(kinder(&a).len(), 2);
}

#[tokio::test]
async fn unveraenderte_dateien_ziehen_nicht_und_enden_nach_der_grenze() {
    let (a, _p) = mit_plan("gate-unveraendert", 8);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    assert_eq!(kinder(&a).len(), 1);
    for i in 1..=MAX_OHNE_ZIEHUNG {
        let t = weiter(runde(&a).await);
        assert!(
            t.contains("are unchanged since check run 1 of 8, which failed"),
            "{t}"
        );
        assert!(t.contains("No check run was used."), "{t}");
        assert!(
            t.contains("implicit declaration of function ‘memset’"),
            "{t}"
        );
        assert_eq!(
            t.contains("the next time either"),
            i == MAX_OHNE_ZIEHUNG,
            "{t}"
        );
    }
    let t = ende(runde(&a).await);
    assert!(
        t.contains(&format!(
            "the turn was held {} times in a row without a new build",
            MAX_OHNE_ZIEHUNG + 1
        )),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert_eq!(kinder(&a).len(), 1, "kein weiterer Lauf");
}

#[tokio::test]
async fn ohne_diagnose_gescheitert_wird_neu_gebaut() {
    let (a, _p) = mit_plan("gate-absturz", 8);
    schreiben(
        &a.proj,
        "src/a.c",
        "#include \"a.h\"\n/* ABSTURZ */\nint a(void){return 1;}\n",
    );
    let t = weiter(runde(&a).await);
    assert!(t.contains("check run 1 of 8"), "{t}");
    assert!(t.contains("Speicherzugriffsfehler"), "{t}");
    // unveränderte Dateien, aber keine Compiler-Fehler: neuer Lauf statt Anhalten
    let t = weiter(runde(&a).await);
    assert!(t.contains("check run 2 of 8"), "{t}");
    assert_eq!(kinder(&a).len(), 2);
}

#[tokio::test]
async fn eine_ziehung_des_gate_setzt_die_grenze_ohne_ziehung_zurueck() {
    let (a, _p) = mit_plan("gate-zaehler", 8);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    weiter(runde(&a).await); // unverändert: 1 ohne Ziehung
    aendern(&a, 2, Some("A03-3/2"));
    weiter(runde(&a).await); // gezogen: Zähler beginnt neu
    for _ in 0..MAX_OHNE_ZIEHUNG {
        weiter(runde(&a).await);
    }
    assert!(ende(runde(&a).await).contains("without a new build"));
}

#[tokio::test]
async fn ohne_freigabe_oder_broker_endet_not_verified() {
    // Plan vorgelegt, aber nicht freigegeben
    let a = aufbau("gate-ohne-freigabe", |_| FakeFs::default());
    let b = k1_broker(&a);
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, false);
    let _p = a.pruefung(b);
    let t = ende(runde(&a).await);
    assert!(t.contains("no usable check plan"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert!(kinder(&a).is_empty());

    // Linux und macOS (D-E4): kein Broker
    let a = aufbau("gate-ohne-broker", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, true);
    let _p = a
        .bridge
        .pruefung(Box::new(KeinBroker::plattform()), Fristen::default());
    let t = ende(runde(&a).await);
    assert!(t.contains("no build is possible"), "{t}");
    assert!(t.contains(&KeinBroker::plattform().0), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert!(kinder(&a).is_empty());

    // Prüfdienst nicht eingerichtet: das Gate prüft trotzdem (fail closed)
    let a = aufbau("gate-ohne-dienst", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c"]), 8, true);
    let t = ende(runde(&a).await);
    assert!(
        t.contains("verification is not set up for this session"),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
}

#[tokio::test]
async fn richtlinie_beim_einlesen_haelt_ohne_ziehung_an() {
    let (a, _p) = {
        let a = aufbau("gate-richtlinie", |_| FakeFs::default());
        let b = k1_broker(&a);
        let proj = a.proj.clone();
        a.plan(&b, &proj, rezept(&["src/*.c", "geheim/*.h"]), 8, true);
        let p = a.pruefung(b);
        (a, p)
    };
    schreiben(&a.proj, "geheim/schluessel.h", "#define K 1\n");
    let t = weiter(runde(&a).await);
    assert!(
        t.contains(
            "the files of recipe 'lib' cannot be built (reading geheim/schluessel.h is not allowed"
        ),
        "{t}"
    );
    assert!(t.contains("No check run was used."), "{t}");
    assert!(gelesen(&a, TOR_WERKZEUG).contains(&(s("geheim/schluessel.h"), s("deny"))));
    assert!(kinder(&a).is_empty());
}

#[tokio::test]
async fn plan_fuer_anderen_arbeitsordner_endet_not_verified() {
    let a = aufbau("gate-ordner", |_| FakeFs::default());
    let b = k1_broker(&a);
    let anderer = a.proj.join("unter");
    a.plan(&b, &anderer, rezept(&["src/*.c"]), 8, true);
    let _p = a.pruefung(b);
    let t = ende(runde(&a).await);
    assert!(t.contains("another working directory"), "{t}");
    assert!(kinder(&a).is_empty());
}

#[tokio::test]
async fn stillstand_ueber_das_werkzeug_build_endet_am_zugende() {
    let (a, _p) = mit_plan("gate-werkzeug", 8);
    let c = client().await;
    let mut antworten = Vec::new();
    for n in 1..=STILLSTAND_LAEUFE + 1 {
        aendern(&a, n, Some("E01-3/1"));
        antworten.push(bauen(&c, Some(&a.sitzung), json!({})).await);
    }
    assert!(antworten
        .iter()
        .all(|r| !r.fehler && r.text.contains("FAIL")));
    let gemeldet: Vec<usize> = antworten
        .iter()
        .enumerate()
        .filter(|(_, r)| r.text.starts_with(&format!("{TOR_PRAEFIX} Status report")))
        .map(|(i, _)| i + 1)
        .collect();
    assert_eq!(gemeldet, [STILLSTAND_LAEUFE]);
    let letzte = &antworten[STILLSTAND_LAEUFE].text;
    assert!(letzte.contains("no further builds"), "{letzte}");
    assert_eq!(
        ereignisse(&a, EREIGNIS_LAGE)[0]["goose"]["werkzeug"],
        "proxy_verify__build"
    );

    // Weitere Aufrufe ziehen nicht mehr, auch mit geänderten Dateien.
    aendern(&a, 9, None);
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(
        r.text.contains("came back after the status report"),
        "{}",
        r.text
    );
    assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    assert_eq!(kinder(&a).len(), STILLSTAND_LAEUFE + 1);

    // Am Zugende beendet das Gate den Task, Nachweis: der letzte gescheiterte Lauf.
    let t = ende(runde(&a).await);
    assert!(t.contains("also after the status report"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(kinder(&a).len(), STILLSTAND_LAEUFE + 1);
    let kind = format!("t1.pruef-{}", STILLSTAND_LAEUFE + 1);
    assert_eq!(
        nachweis_not_verified(&a),
        Evidence {
            check: s("pruefplan"),
            status: CheckStatus::Failed,
            reference: format!("{kind}:{}", stand_von(&a, &kind)),
        }
    );
    c.cancel().await.expect("schliessen");
}

#[tokio::test]
async fn lagemeldung_zur_rundengrenze_ist_keine_zum_stillstand() {
    let (a, _p) = mit_plan("gate-meldungen", 4);
    aendern(&a, 1, Some("A03-3/1"));
    weiter(runde(&a).await);
    aendern(&a, 2, Some("E01-3/1"));
    weiter(runde(&a).await);
    aendern(&a, 3, Some("E01-3/1"));
    let t = weiter(runde(&a).await);
    assert!(t.contains("only one check run is left (4 approved)"), "{t}");
    // Lauf 4 über das Werkzeug: dritter Lauf mit denselben Fehlern, erst jetzt die Lagemeldung
    // zum Stillstand (die zur Rundengrenze zählt nicht).
    aendern(&a, 4, Some("E01-3/1"));
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .contains("Status report: the same errors came back in 3 builds in a row"),
        "{}",
        r.text
    );
    assert!(!r.text.contains("no further builds"), "{}", r.text);
    c.cancel().await.expect("schliessen");
}

// ---------------------------------------------------------------------------------------------
// AP 4.K-d, V3: nichts geändert, nicht geprüfte Dateien

/// D-V2: Die Dateien bauen, aber das Modell hat nichts geändert: eine Rückfrage, danach
/// `NOT_VERIFIED` statt PASS. Nur der erste Lauf wird gezogen.
#[tokio::test]
async fn ohne_aenderung_eine_rueckfrage_dann_not_verified() {
    let (a, _p) = mit_plan("gate-nichts-geaendert", 8);
    let t = weiter(runde_mit(&a, zugende_ohne_aenderung()).await);
    assert!(t.contains("no file was changed in this task"), "{t}");
    assert!(t.contains("make it now with edit or write"), "{t}");
    let tore = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(tore.len(), 1);
    assert_eq!(tore[0]["ergebnis"], NACHFRAGE);
    assert_eq!(zustand(&a), TaskState::Running);

    let t = ende(runde_mit(&a, zugende_ohne_aenderung()).await);
    assert!(
        t.contains("NOT VERIFIED") && t.contains("no file was changed"),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert_eq!(kinder(&a).len(), 1, "ein Lauf, danach gilt er weiter");
    assert!(ereignisse(&a, EREIGNIS_GEAENDERT).is_empty());
}

/// Gegenprobe: Ändert das Modell nach der Rückfrage etwas, endet der Zug mit PASS.
#[tokio::test]
async fn aenderung_nach_der_rueckfrage_besteht() {
    let (a, _p) = mit_plan("gate-doch-geaendert", 8);
    weiter(runde_mit(&a, zugende_ohne_aenderung()).await);
    aendern(&a, 1, None);
    let t = ende(runde_mit(&a, zugende()).await);
    assert!(
        t.starts_with("Proxy check passed") && !t.contains("Warning"),
        "{t}"
    );
    let tore = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(tore.len(), 2);
    assert_eq!(tore[1]["ergebnis"], "PASS");
    assert_eq!(tore[1]["geaendert"], 1);
    assert_eq!(tore[1]["warnungen"], json!([]));
}

/// Ein `edit`, das scheiterte (etwa ohne Treffer), ist keine Änderung; ein anderes Werkzeug auch
/// nicht.
#[tokio::test]
async fn gescheiterter_schreibaufruf_zaehlt_nicht() {
    for (i, n) in [
        zugende_mit("edit", "src/a.c", false),
        zugende_mit("proxy_index__read", "src/a.c", true),
    ]
    .into_iter()
    .enumerate()
    {
        let (a, _p) = mit_plan(&format!("gate-gescheitert-{i}"), 8);
        weiter(runde_mit(&a, n).await);
        assert_eq!(ereignisse(&a, EREIGNIS_TOR)[0]["ergebnis"], NACHFRAGE);
        assert!(ereignisse(&a, EREIGNIS_GEAENDERT).is_empty());
    }
}

/// V2 (AD-12): Auch wenn ein `edit` ohne Treffer bis hierher kommt, liest die Hilfe nur mit
/// Entscheidung der Richtlinie: zu einer gesperrten Datei gibt es keine, zur erlaubten schon.
#[tokio::test]
async fn hilfe_nur_mit_leserecht() {
    for (i, (datei, erlaubt)) in [("src/neu.c", true), ("geheim/x.txt", false)]
        .into_iter()
        .enumerate()
    {
        let (a, _p) = mit_plan(&format!("hilfe-{i}"), 8);
        schreiben(&a.proj, datei, "eins\nzwei\ndrei\n");
        let mut args = serde_json::Map::new();
        args.insert("path".into(), json!(datei));
        args.insert("before".into(), json!(" zwei"));
        args.insert("after".into(), json!("neu"));
        let n = vec![
            Message::user().with_text("Fix the build of the library"),
            Message::assistant().with_tool_request(
                "e1",
                Ok(CallToolRequestParams::new("edit").with_arguments(args)),
            ),
            Message::user().with_tool_response(
                "e1",
                Ok(CallToolResult::error(vec![ContentBlock::text(
                    "No match found for the specified text.",
                )])),
            ),
        ];
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let emit = Emitter::new(tx, tokio_util::sync::CancellationToken::new());
        let session = Session {
            id: a.sitzung.clone(),
            ..Session::default()
        };
        let r = AenderungsOperation::new(a.bridge.clone())
            .run(&session, &Conversation::new_unvalidated(n), &emit)
            .await
            .expect("run");
        assert_eq!(
            matches!(r, OperationResult::Applied(_)),
            erlaubt,
            "Hilfe zu {datei}"
        );
        assert_eq!(
            gelesen(&a, proxy_goose_bridge::aenderungen::NAME),
            [(s(datei), s(if erlaubt { "allow" } else { "deny" }))]
        );
    }
}

/// Bauen die unveränderten Dateien nicht, bekommt das Modell zuerst die Fehler, nicht die
/// Rückfrage.
#[tokio::test]
async fn ohne_aenderung_zuerst_die_fehler() {
    let f = folge("A03-3");
    let k = f.iter().flatten().next().expect("Ausgabe");
    let (a, _p) = mit_plan("gate-rot-ohne-aenderung", 8);
    aendern(&a, 0, Some(k));
    let t = weiter(runde_mit(&a, zugende_ohne_aenderung()).await);
    assert!(t.contains("the build of the current files failed"), "{t}");
    assert_eq!(ereignisse(&a, EREIGNIS_TOR)[0]["ergebnis"], "FAIL");
}

/// V3 (c): Dateien, die kein Rezept liest, stehen als Warnung in der Notiz und im Ereignis. Jeder
/// Schreibaufruf steht einmal im Event Store, auch wenn das Gate mehrmals läuft.
#[tokio::test]
async fn nicht_gepruefte_dateien_werden_genannt() {
    let (a, _p) = mit_plan("gate-nicht-geprueft", 8);
    let mut n = zugende_mit("write", "docs/a.md", true);
    n.splice(1..1, zugende_mit("edit", "src/a.c", true).drain(1..3));
    // gleiche Kennung wie der erste Aufruf (manche Server zählen je Antwort): beide gelten
    let t = ende(runde_mit(&a, n.clone()).await);
    assert!(
        t.ends_with("Warning: changed files that no recipe of the check plan reads: docs/a.md."),
        "{t}"
    );
    let dateien = |a: &Aufbau| -> Vec<Value> {
        ereignisse(a, EREIGNIS_GEAENDERT)
            .iter()
            .map(|p| p["datei"].clone())
            .collect()
    };
    assert_eq!(dateien(&a), [json!("src/a.c"), json!("docs/a.md")]);
    ende(runde_mit(&a, n).await);
    assert_eq!(dateien(&a).len(), 2);
    let tore = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(
        tore[1]["warnungen"],
        json!(["changed files that no recipe of the check plan reads: docs/a.md"])
    );
}
