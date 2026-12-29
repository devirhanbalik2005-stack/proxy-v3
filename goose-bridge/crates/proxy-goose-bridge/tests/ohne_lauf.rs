//! MA-02: `build` und Stop-Gate ohne unnötige Prüfläufe ([`proxy_goose_bridge::ohne_lauf`]).
//!
//! Modelltests ohne Modell, mit dem Testbroker. Die Fälle folgen den Läufen aus K2b und K2, an denen
//! die Schwächen auffielen: A07-1 und B05-1 (Läufe auf unveränderten Dateien), A04-1 (bestandener
//! Stand, danach kein Kontingent mehr), A03-1 (Leerlauf nach der Lagemeldung).

mod gemeinsam;

use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, info, kinder, mensch, rezept, rezept_mit_test, s,
    schreiben, version_fuer, Aufbau,
};
use gemeinsam::torlauf::{
    ende, ereignisse, nachweis_not_verified, runde, runde_mit, stand_von, weiter, zugende_mit,
    zustand, Ausgang,
};
use goose::conversation::message::Message;
use proxy_goose_bridge::ohne_lauf::{
    EREIGNIS_OHNE_LAUF, LEERLAUF_ENDE, MAX_ABGELEHNT, MAX_WIEDERHOLT,
};
use proxy_goose_bridge::pruefung::{Pruefung, EREIGNIS_TOR, STILLSTAND_LAEUFE};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::harness::SandboxDienst;
use proxy_sandbox::protokoll::Ende;
use proxy_sandbox::pruefplan::{BrokerBindung, Pruefplan};
use proxy_tasks::{CheckStatus, Principal, TaskState};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde_json::{json, Value};

const DATEIEN: [&str; 2] = ["src/*.c", "include/*.h"];

/// Aufbau mit Plan (`max` Läufe, freigegeben) und Prüfdienst. Eine Quelle mit `FEHLER` scheitert im
/// GCC-Modell mit einer Diagnose, sonst baut sie.
fn mit_plan(name: &str, max: u32) -> (Aufbau, Pruefung) {
    let a = aufbau(name, |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&DATEIEN), max, true);
    let p = a.pruefung(b);
    (a, p)
}

fn gut(a: &Aufbau, n: usize) {
    schreiben(
        &a.proj,
        "src/b.c",
        &format!("/* Versuch {n} */\nint b(void){{return 2;}}\n"),
    );
}

/// Immer derselbe Fehler, aber andere Dateien (IK-2: gleicher Fingerabdruck).
fn kaputt(a: &Aufbau, n: usize) {
    schreiben(
        &a.proj,
        "src/b.c",
        &format!("/* Versuch {n} */\n{}\n", "int b(void) { FEHLER }"),
    );
}

/// Mitten im Zug: Das Modell hat zuletzt `build` aufgerufen und die Antwort bekommen.
fn nach_build() -> Vec<Message> {
    nach_werkzeug("proxy_verify__build")
}

fn nach_werkzeug(name: &str) -> Vec<Message> {
    vec![
        Message::user().with_text("Fix the build of the library"),
        Message::assistant()
            .with_tool_request("r1", Ok(CallToolRequestParams::new(name.to_owned()))),
        Message::user().with_tool_response(
            "r1",
            Ok(CallToolResult::success(vec![ContentBlock::text("...")])),
        ),
    ]
}

/// Ein Mensch gibt einen weiteren Plan für `t1` frei, gültig für `gueltig_ms`.
fn neuer_plan(a: &Aufbau, tabelle: u32, max: u32, gueltig_ms: i64) -> Pruefplan {
    let rezepte = vec![rezept(&DATEIEN)];
    a.tm(|tm| {
        let jetzt = tm.store().now_ms();
        let p = Pruefplan {
            version: version_fuer(&rezepte),
            projekt: s("clib"),
            arbeitsordner: a.proj.to_str().expect("utf8").to_owned(),
            rezepte,
            max_laeufe: max,
            max_starts: None,
            gueltig_bis_ms: jetzt + gueltig_ms,
            broker: BrokerBindung::from(&info()),
            tabelle_version: tabelle,
        };
        let wert = serde_json::to_value(&p).expect("json");
        let ap = tm
            .present_check_plan("t1", p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        tm.decide(ap.id, true, &mensch()).expect("freigeben");
        p
    })
}

/// Freigabe des neuesten Prüfplans von `t1`.
fn freigabe(a: &Aufbau) -> i64 {
    a.tm(|tm| {
        tm.store()
            .task_events("t1")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "approval.requested")
            .filter_map(|e| e.payload_value().expect("payload")["approval_id"].as_i64())
            .next_back()
            .expect("Freigabe")
    })
}

fn ohne(a: &Aufbau) -> Vec<Value> {
    ereignisse(a, EREIGNIS_OHNE_LAUF)
}

macro_rules! bau {
    ($c:expr, $a:expr) => {
        bauen(&$c, Some(&$a.sitzung), json!({})).await
    };
}

/// K2b B01, A01: `build` nach einem bestandenen Lauf ohne Änderung. Kein zweiter Lauf, der
/// Nachweis des ersten trägt das Gate und den Abschluss.
#[tokio::test]
async fn bestanden_und_unveraendert_zieht_keinen_lauf() {
    let (a, _p) = mit_plan("ohne-pass", 8);
    let c = client().await;
    let r = bau!(c, a);
    assert!(r.text.starts_with("PASS: recipe 'lib' built"), "{}", r.text);
    // Beim LEERLAUF_ENDE-ten Mal prüft das Gate, sonst geht der Zug weiter (ADR-043, ADR-044)
    for i in 1..=MAX_WIEDERHOLT + 1 {
        let r = bau!(c, a);
        assert!(!r.fehler, "{}", r.text);
        assert!(
            r.text
                .starts_with("PASS: recipe 'lib' has already passed with exactly these files."),
            "{}",
            r.text
        );
        assert!(r.text.contains("no check run was used"), "{}", r.text);
        assert!(!r.text.contains("does not read"), "{}", r.text);
        let e = ohne(&a);
        assert_eq!(e.len(), i);
        let l = &e[i - 1];
        assert_eq!(
            (
                &l["art"],
                &l["ergebnis"],
                &l["kind"],
                &l["zahl"],
                &l["ende"]
            ),
            (
                &json!("wiederholt"),
                &json!("PASS"),
                &json!("t1.pruef-1"),
                &json!(i),
                &json!(i == LEERLAUF_ENDE)
            )
        );
        let nach = runde_mit(&a, nach_build()).await;
        if i == LEERLAUF_ENDE {
            assert!(weiter(nach).contains("no file was changed in this task"));
        } else {
            assert!(matches!(nach, Ausgang::Nicht), "{i}");
        }
    }
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Completed)]);
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 1);
    let n = format!("t1.pruef-1:{}", stand_von(&a, "t1.pruef-1"));
    abschliessen(&a, &n).expect("Abschluss");
    a.tm(|tm| {
        assert!(tm.store().verify_chain().is_ok());
        assert!(tm.projection_matches_events().expect("proj"));
    });
}

/// Ein einziges geändertes Byte in einer Datei des Rezepts: neuer Lauf.
#[tokio::test]
async fn ein_geaendertes_byte_zieht_einen_lauf() {
    let (a, _p) = mit_plan("ohne-byte", 8);
    gut(&a, 1);
    let c = client().await;
    bau!(c, a);
    gut(&a, 2);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 2 of 8"), "{}", r.text);
    // auch in einem Header, und eine neue Datei
    schreiben(&a.proj, "include/a.h", "int a(void); \n");
    let r = bau!(c, a);
    assert!(r.text.contains("check run 3 of 8"), "{}", r.text);
    schreiben(&a.proj, "src/neu.c", "int neu(void){return 3;}\n");
    let r = bau!(c, a);
    assert!(r.text.contains("check run 4 of 8"), "{}", r.text);
    assert!(ohne(&a).is_empty());
    assert_eq!(kinder(&a).len(), 4);
}

/// K2b A07-1, B05-1: derselbe Fehler auf unveränderten Dateien. Kein Lauf; die Antwort trägt die
/// Diagnose, beim dritten Mal ohne Änderung endet der Zug.
#[tokio::test]
async fn gleicher_fehler_ohne_aenderung_endet_nach_der_grenze() {
    let (a, _p) = mit_plan("ohne-fail", 8);
    kaputt(&a, 1);
    let c = client().await;
    let erster = bau!(c, a);
    assert!(erster.text.contains("check run 1 of 8"), "{}", erster.text);
    for i in 1..=MAX_WIEDERHOLT {
        let r = bau!(c, a);
        assert!(!r.fehler, "FAIL ist kein Werkzeugfehler: {}", r.text);
        assert!(
            r.text.starts_with(
                "FAIL: the files of recipe 'lib' are unchanged since check run 1 of 8, which failed."
            ),
            "{}",
            r.text
        );
        assert!(r.text.contains("no check run was used"), "{}", r.text);
        assert!(r.text.contains("src/b.c:"), "Diagnose: {}", r.text);
        assert_eq!(
            r.text.contains("If you call it again without a change"),
            i + 1 == MAX_WIEDERHOLT,
            "{}",
            r.text
        );
        assert_eq!(
            r.text.ends_with("The task ends now as NOT VERIFIED."),
            i == MAX_WIEDERHOLT,
            "{}",
            r.text
        );
        if i < MAX_WIEDERHOLT {
            assert!(matches!(runde_mit(&a, nach_build()).await, Ausgang::Nicht));
        }
    }
    assert_eq!(zustand(&a), TaskState::Running);
    // ohne vorherigen Aufruf von `build` greift das Gate nicht
    assert!(matches!(
        runde_mit(&a, nach_werkzeug("read")).await,
        Ausgang::Nicht
    ));
    let t = ende(runde_mit(&a, nach_build()).await);
    assert!(
        t.contains(
            "NOT VERIFIED (build was called 3 times in a row for files that did not change since \
             check run 1 of 8, which failed)"
        ),
        "{t}"
    );
    assert_eq!(zustand(&a), TaskState::NotVerified);
    let n = nachweis_not_verified(&a);
    assert_eq!(n.status, CheckStatus::Failed);
    assert_eq!(
        n.reference,
        format!("t1.pruef-1:{}", stand_von(&a, "t1.pruef-1"))
    );
    assert_eq!(kinder(&a).len(), 1, "ein einziger Lauf");
    assert_eq!(ereignisse(&a, EREIGNIS_TOR).len(), 1);
}

/// Eine Änderung zwischen den Aufrufen beginnt neu, auch wenn das Rezept die Datei nicht liest; die
/// Antwort nennt sie (K2b B03, F01: neue Testdatei, die der Prüfplan nicht baut).
#[tokio::test]
async fn aenderung_ausserhalb_des_rezepts_wird_genannt_und_beginnt_neu() {
    let (a, _p) = mit_plan("ohne-ausserhalb", 8);
    kaputt(&a, 1);
    let c = client().await;
    bau!(c, a);
    for _ in 1..MAX_WIEDERHOLT {
        bau!(c, a);
    }
    // Das Modell schreibt eine Testdatei, die kein Rezept liest
    assert!(matches!(
        {
            let mut n = zugende_mit("write", "unit/test_neu.c", true);
            n.pop();
            runde_mit(&a, n).await
        },
        Ausgang::Nicht
    ));
    let r = bau!(c, a);
    assert!(
        r.text.contains(
            "You changed files that this recipe does not read, so no build of it can check them: \
             unit/test_neu.c."
        ),
        "{}",
        r.text
    );
    assert!(r.text.starts_with("FAIL: "), "{}", r.text);
    assert!(!r.text.contains("ends"), "beginnt neu: {}", r.text);
    assert_eq!(ohne(&a).last().expect("Ereignis")["zahl"], 1);
    assert!(matches!(runde_mit(&a, nach_build()).await, Ausgang::Nicht));
    // dasselbe nach einem bestandenen Lauf
    gut(&a, 1);
    bau!(c, a);
    let r = bau!(c, a);
    assert!(r.text.starts_with("PASS: "), "{}", r.text);
    assert!(r.text.contains("unit/test_neu.c."), "{}", r.text);
}

/// Steht in derselben Nachricht wie der letzte `build` eine Änderung, endet der Zug nicht.
#[tokio::test]
async fn aenderung_in_derselben_nachricht_haelt_den_zug_offen() {
    let (a, _p) = mit_plan("ohne-parallel", 8);
    kaputt(&a, 1);
    let c = client().await;
    for _ in 0..=MAX_WIEDERHOLT {
        bau!(c, a);
    }
    assert_eq!(ohne(&a).last().expect("Ereignis")["ende"], true);
    let mut args = serde_json::Map::new();
    args.insert("path".into(), json!("src/b.c"));
    let n = vec![
        Message::user().with_text("Fix the build of the library"),
        Message::assistant()
            .with_tool_request("r1", Ok(CallToolRequestParams::new("proxy_verify__build")))
            .with_tool_request(
                "r2",
                Ok(CallToolRequestParams::new("write").with_arguments(args)),
            ),
        Message::user()
            .with_tool_response(
                "r1",
                Ok(CallToolResult::success(vec![ContentBlock::text("...")])),
            )
            .with_tool_response(
                "r2",
                Ok(CallToolResult::success(vec![ContentBlock::text("Wrote")])),
            ),
    ];
    assert!(matches!(runde_mit(&a, n).await, Ausgang::Nicht));
    assert_eq!(zustand(&a), TaskState::Running);
}

/// Zurück zu einem früheren, gescheiterten Stand: ebenfalls kein Lauf, aber mit anderem Wortlaut.
#[tokio::test]
async fn frueherer_gescheiterter_stand_zieht_keinen_lauf() {
    let (a, _p) = mit_plan("ohne-frueher", 8);
    let c = client().await;
    kaputt(&a, 1);
    bau!(c, a);
    gut(&a, 2);
    bau!(c, a);
    kaputt(&a, 1);
    let r = bau!(c, a);
    assert!(
        r.text.starts_with(
            "FAIL: the files of recipe 'lib' are the same as in check run 1 of 8, which failed."
        ),
        "{}",
        r.text
    );
    // und zurück zum bestandenen Stand
    gut(&a, 2);
    let r = bau!(c, a);
    assert!(r.text.starts_with("PASS: "), "{}", r.text);
    assert_eq!(kinder(&a).len(), 2);
}

/// Ohne erkannten Fehler (Absturz, Zeitgrenze) darf derselbe Stand noch einmal gebaut werden.
#[tokio::test]
async fn zeitgrenze_und_absturz_duerfen_wiederholt_werden() {
    let a = aufbau("ohne-zeitgrenze", |_| FakeFs::default());
    let (mut b, ablage, starts) = a.broker_mit_pruefling();
    b.ende_statt_normal = Some(Ende::Wandzeit);
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept_mit_test(&DATEIEN, &["--alle"]), 8, true);
    let _p = a.pruefung_mit(b, Some(ablage));
    let c = client().await;
    for i in 1..=2 {
        let r = bau!(c, a);
        assert!(
            r.text
                .contains(&format!("(exit 0, wandzeit), check run {i} of 8")),
            "{}",
            r.text
        );
    }
    assert_eq!(starts.lock().expect("starts").len(), 2);
    assert!(ohne(&a).is_empty());
}

/// AP 4.E-b: Ein Test, der von selbst scheitert, wird auf denselben Dateien nicht wiederholt.
#[tokio::test]
async fn gescheiterter_test_ohne_aenderung_zieht_keinen_lauf() {
    let a = aufbau("ohne-test", |_| FakeFs::default());
    let (b, ablage, starts) = a.broker_mit_pruefling();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept_mit_test(&DATEIEN, &["--alle"]), 8, true);
    let _p = a.pruefung_mit(b, Some(ablage));
    schreiben(
        &a.proj,
        "src/b.c",
        "/* TEST_ROT */\nint b(void){return 2;}\n",
    );
    let c = client().await;
    bau!(c, a);
    let r = bau!(c, a);
    assert!(
        r.text.starts_with(
            "FAIL: the files of recipe 'tests' are unchanged since check run 1 of 8, whose tests \
             failed."
        ),
        "{}",
        r.text
    );
    assert!(
        r.text.contains("test_b: Assertion `b() == 3' failed."),
        "{}",
        r.text
    );
    assert_eq!(starts.lock().expect("starts").len(), 1);
}

/// K2b A04-1: Der letzte Lauf besteht, das Kontingent ist verbraucht. Der Nachweis gilt weiter,
/// auch nach einem Umweg über einen anderen Stand.
#[tokio::test]
async fn verbrauchtes_kontingent_nimmt_den_nachweis_nicht_weg() {
    let (a, _p) = mit_plan("ohne-kontingent", 2);
    let c = client().await;
    gut(&a, 1);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 1 of 2"), "{}", r.text);
    kaputt(&a, 2);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 2 of 2"), "{}", r.text);
    // zurück zum bestandenen Stand
    gut(&a, 1);
    let r = bau!(c, a);
    assert!(!r.fehler, "{}", r.text);
    assert!(r.text.starts_with("PASS: "), "{}", r.text);
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 2);
    let n = format!("t1.pruef-1:{}", stand_von(&a, "t1.pruef-1"));
    abschliessen(&a, &n).expect("Abschluss");
}

/// Kein Lauf mehr und kein Nachweis zum aktuellen Stand: zwei Ablehnungen, dann Ende statt Leerlauf.
#[tokio::test]
async fn verbrauchtes_kontingent_endet_nach_zwei_ablehnungen() {
    let (a, _p) = mit_plan("ohne-leerlauf", 1);
    let c = client().await;
    gut(&a, 1);
    bau!(c, a);
    for i in 1..=MAX_ABGELEHNT {
        gut(&a, 1 + i);
        let r = bau!(c, a);
        assert!(r.fehler, "{}", r.text);
        assert!(r.text.contains("No check run was used."), "{}", r.text);
        assert_eq!(
            r.text.contains("the task ends now as NOT VERIFIED"),
            i == MAX_ABGELEHNT,
            "{}",
            r.text
        );
        if i < MAX_ABGELEHNT {
            assert!(r.text.contains("then finish"), "{}", r.text);
            assert!(matches!(runde_mit(&a, nach_build()).await, Ausgang::Nicht));
        }
    }
    let t = ende(runde_mit(&a, nach_build()).await);
    assert!(t.contains("the task ends as NOT VERIFIED"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert_eq!(nachweis_not_verified(&a).status, CheckStatus::NotExecuted);
    assert_eq!(kinder(&a).len(), 1);
}

/// K2b A03-1: Stillstand nach der Lagemeldung. Weitere Aufrufe enden nach zwei Ablehnungen; ein
/// früherer bestandener Stand gilt trotzdem.
#[tokio::test]
async fn stillstand_endet_ohne_leerlauf_und_laesst_nachweise_gelten() {
    let (a, _p) = mit_plan("ohne-stillstand", 8);
    let c = client().await;
    gut(&a, 0);
    bau!(c, a);
    for n in 1..=STILLSTAND_LAEUFE + 1 {
        kaputt(&a, n);
        bau!(c, a);
    }
    let laeufe = kinder(&a).len();
    assert_eq!(laeufe, STILLSTAND_LAEUFE + 2);
    // der bestandene Stand
    gut(&a, 0);
    let r = bau!(c, a);
    assert!(r.text.starts_with("PASS: "), "{}", r.text);
    // weiter ohne Erfolg
    for n in 1..=MAX_ABGELEHNT {
        kaputt(&a, 100 + n);
        let r = bau!(c, a);
        assert!(r.fehler, "{}", r.text);
        assert!(
            r.text.contains("came back after the status report"),
            "{}",
            r.text
        );
    }
    assert_eq!(kinder(&a).len(), laeufe);
    // Wer den bestandenen Stand wiederherstellt und aufhört, hat einen Nachweis
    gut(&a, 0);
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    // Mitten im Zug nach der zweiten Ablehnung dagegen: Ende
    kaputt(&a, 102);
    let t = ende(runde_mit(&a, nach_build()).await);
    assert!(t.contains("came back after the status report"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
}

/// Widerrufen, abgelaufen: kein Nachweis, auch nicht zu unveränderten Dateien.
#[tokio::test]
async fn widerrufene_freigabe_gibt_keinen_nachweis() {
    let (a, _p) = mit_plan("ohne-widerruf", 8);
    let c = client().await;
    bau!(c, a);
    let id = freigabe(&a);
    a.tm(|tm| tm.cancel_approval(id, &mensch()).map(|_| ()))
        .expect("widerrufen");
    let r = bau!(c, a);
    assert!(r.fehler, "{}", r.text);
    assert!(!r.text.contains("PASS"), "{}", r.text);
    assert!(r.text.contains("No check run was used."), "{}", r.text);
    let t = ende(runde(&a).await);
    assert!(t.contains("no usable check plan"), "{t}");
    assert_eq!(zustand(&a), TaskState::NotVerified);
    assert!(ohne(&a).is_empty());
}

#[tokio::test]
async fn abgelaufene_freigabe_gibt_keinen_nachweis() {
    // einmal mit freiem und einmal mit verbrauchtem Kontingent
    for max in [8, 1] {
        let a = aufbau(&format!("ohne-ablauf-{max}"), |_| FakeFs::default());
        let b = a.broker();
        let p = neuer_plan(&a, b.garantien().tabelle_version, max, 3_000);
        let _p = a.pruefung(b);
        let c = client().await;
        let r = bau!(c, a);
        assert!(r.text.starts_with("PASS: "), "{}", r.text);
        while a.tm(|tm| tm.store().now_ms()) <= p.gueltig_bis_ms {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let r = bau!(c, a);
        assert!(r.fehler && !r.text.contains("PASS"), "{}", r.text);
        let t = ende(runde(&a).await);
        assert!(t.contains("no usable check plan"), "{t}");
        assert_eq!(zustand(&a), TaskState::NotVerified);
        assert_eq!(kinder(&a).len(), 1);
    }
}

/// Ein neuer Prüfplan beginnt neu: Ergebnisse des alten gelten nicht, weder PASS noch FAIL.
#[tokio::test]
async fn ergebnisse_eines_anderen_plans_gelten_nicht() {
    let a = aufbau("ohne-plan", |_| FakeFs::default());
    let b = a.broker();
    let tabelle = b.garantien().tabelle_version;
    neuer_plan(&a, tabelle, 1, 3_600_000);
    let _p = a.pruefung(b);
    let c = client().await;
    gut(&a, 1);
    bau!(c, a);
    neuer_plan(&a, tabelle, 4, 3_600_000);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 1 of 4"), "{}", r.text);
    kaputt(&a, 2);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 2 of 4"), "{}", r.text);
    // der verbrauchte alte Plan zählt für den neuen nicht
    neuer_plan(&a, tabelle, 3, 3_600_000);
    let r = bau!(c, a);
    assert!(r.text.contains("check run 1 of 3"), "{}", r.text);
    assert!(ohne(&a).is_empty());
}
