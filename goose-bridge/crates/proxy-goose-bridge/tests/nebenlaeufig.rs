//! AP 4.I-b, I-V10 (Spezifikation `ap4/AP4_4I_B_SPEZIFIKATION.md`, NB-1 bis NB-11): mehrere Züge in
//! einem Prozess. Skript-Server (**kein Modell**, keine Leistungsaussage), Testbroker mit
//! nachgebautem GCC.
//!
//! - KI-10.1 / KI-10.4 / KI-10.5: zwei Züge gleichzeitig mit einem Broker, je eigener Arbeitsordner
//!   und Modellserver, eine Goose-Datenbank: beide bauen, bestehen und schließen ab; jede Datei
//!   landet im Ordner ihrer Sitzung.
//! - KI-10.2: die alte Anmeldung (jeder Dienst für alle Sitzungen) macht zwei Dienste mehrdeutig
//!   (NB-1); Dienste je Sitzung bedienen jede Sitzung genau einmal.
//! - KI-10.3: ein langer Prüflauf hält den Event Store; der andere Zug wartet, nichts hängt (NB-2),
//!   auch mit nur zwei Threads der Laufzeit (NB-11).
//! - KI-10.6: Züge mit Verdichtungsvorlagen verschiedener Kontextgröße laufen nicht gleichzeitig
//!   (NB-4).
//! - KI-10.3b (Befund zu R-B6): wer beim Warten auf den Event Store abgebrochen wird, zieht keinen
//!   Prüflauf.
//! - KI-10.7: alle bestehenden Tests der Bridge laufen unverändert (ganze Testsuite, nicht hier).

mod gemeinsam;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gemeinsam::bis_running;
use gemeinsam::pruefaufbau::{
    aufbau, bauen, client, client_von, gelesen, kinder, rezept, rufen as mcp_rufen, s, schreiben,
    TestZugang,
};
use gemeinsam::skriptserver::{props_json, Chat, Props, Skript, Skriptserver};
use gemeinsam::zugaufbau::{nacheinander, Zugaufbau};
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, pfad, regeln_text, rufen, text, ALIAS, KONTEXT, MODELL,
};
use proxy_goose_bridge::lesewerkzeuge::INDEX;
use proxy_goose_bridge::modell::{prozessumgebung, Modellzugang};
use proxy_goose_bridge::pruefung::{
    BrokerZugang, KeinBroker, Verbindung, META_AUFRUF, META_SITZUNG, WERKZEUG, WERKZEUG_VOLL,
};
use proxy_goose_bridge::verdichtung::VORLAGEN_BELEGT;
use proxy_goose_bridge::zug::{zug, zug_gemeinsam, Zugangaben, Zugergebnis};
use proxy_goose_bridge::{Bridge, Sitzung};
use proxy_models::Profile;
use proxy_policy::fs::{FakeFs, RealFs};
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_sandbox::prueflauf::Fristen;
use proxy_tasks::{TaskManager, TaskState};
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, ClientRequest, MetaObject, RequestMetaObject,
};
use rmcp::service::PeerRequestOptions;
use serde_json::{json, Map};

const ALIAS2: &str = "coder-test-2";

// ---------------------------------------------------------------------------------------------
// Zwei Stränge in einem Prozess

/// Profil mit zwei Servern: `k1` (S1, S2) auf `port1` für die Rolle `coder`, `k2` (S3) auf
/// `port2` mit Kontext `kontext2` für die Rolle `coder2`. Keine Frage an den Entscheider.
fn profil_zwei(port1: u16, port2: u16, kontext2: u64) -> String {
    format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"tief\"\n\
         [[profil.server]]\nname = \"k1\"\nstufen = [\"S1\", \"S2\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port1}\"\nmodell_alias = \"{ALIAS}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {KONTEXT}\nslots = 1\n\
         vram_mib = [6000]\n\
         [[profil.server]]\nname = \"k2\"\nstufen = [\"S3\"]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port2}\"\nmodell_alias = \"{ALIAS2}\"\n\
         modell_datei = \"{MODELL}\"\nmodell_sha256 = \"{sha}\"\nkontext = {kontext2}\nslots = 1\n\
         vram_mib = [6000]\n\
         [routing]\nstandard_stufe = \"S2\"\n\
         stufen = {{ S1 = \"tief\", S2 = \"tief\", S3 = \"tief\" }}\n\
         rollen = {{ coder = \"S2\", coder2 = \"S3\" }}\n",
        sha = "cd".repeat(32)
    )
}

/// Skript eines Servers mit Alias `alias` und Kontext `kontext`.
fn skript_mit(alias: &str, kontext: u64, folge: Vec<Chat>) -> Skript {
    Skript {
        props: Props::Antwort(200, props_json(alias, MODELL, kontext, 1)),
        chat: text("Done."),
        folge: folge.into(),
        schluessel: None,
        je: Vec::new(),
    }
}

/// `write` mit einem Pfad **relativ** zum Arbeitsverzeichnis der Sitzung (NB-6).
fn schreiben_relativ(rel: &str, inhalt: &str) -> Chat {
    Chat {
        werkzeug: Some((
            "write".to_owned(),
            json!({ "path": rel, "content": inhalt }),
        )),
        ..Chat::default()
    }
}

/// `proxy_index__read` mit einem relativen Pfad.
fn lesen(rel: &str) -> Chat {
    Chat {
        werkzeug: Some(("proxy_index__read".to_owned(), json!({ "path": rel }))),
        ..Chat::default()
    }
}

/// Ergebnis des Werkzeugs vor Anfrage `nr` (ab 0) an `server`: letzte Nachricht der Anfrage.
fn gelesen_im_zug(server: &Skriptserver, nr: usize) -> String {
    let anfragen = chat_anfragen(server);
    let letzte = anfragen[nr]["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    assert_eq!(letzte["role"], "tool", "{letzte}");
    let t = letzte["content"].to_string();
    assert!(!t.contains("linked more than once"), "{t}");
    t
}

fn verzoegert(mut c: Chat, ms: u64) -> Chat {
    c.verzoegerung = Duration::from_millis(ms);
    c
}

/// Broker, der vor jeder Verbindung `pause` wartet (ein langer Prüflauf, NB-2).
struct LangsamerZugang {
    innen: TestZugang,
    pause: Duration,
}

impl BrokerZugang for LangsamerZugang {
    fn verbinden(&mut self, tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        std::thread::sleep(self.pause);
        self.innen.verbinden(tm)
    }
}

/// Zwei Tasks `t1` (Ordner `proj`, Rolle `coder`) und `t2` (Ordner `proj2`, Rolle `coder2`), je
/// mit freigegebenem Prüfplan und Goose-Sitzung, Regeln für beide Ordner.
struct Zwei {
    a: Zugaufbau,
    proj2: PathBuf,
    s1: String,
    s2: String,
}

fn zwei_aufbauen(port1: u16, port2: u16, kontext2: u64) -> Zwei {
    let a = Zugaufbau::neu(port1, true);
    std::fs::write(&a.profile, profil_zwei(port1, port2, kontext2)).expect("profil");
    let proj2 = a.wurzel.join("proj2");
    schreiben(&proj2, "src/a.c", "int a(void){return 1;}\n");
    schreiben(&proj2, "include/a.h", "int a(void);\n");
    let p2 = proj2.to_string_lossy().into_owned();
    std::fs::write(
        &a.regeln,
        format!(
            "{}\n[[rule]]\nid = \"proj2-read\"\neffect = \"allow\"\ncategories = [\"read\"]\n\
             paths = ['{p2}']\n\
             [[rule]]\nid = \"proj2-write\"\neffect = \"allow\"\ncategories = [\"write\"]\n\
             paths = ['{p2}']\ntask_states = [\"RUNNING\"]\n",
            regeln_text(&a.proj)
        ),
    )
    .expect("regeln");
    a.schreiben_erlauben();
    a.tm(|tm| bis_running(tm, "t2"));
    let (code, out, err) = rufen(&[
        "starten",
        "--db",
        &a.db,
        "--task",
        "t2",
        "--rolle",
        "coder2",
        "--arbeitsordner",
        &pfad(&proj2),
        "--projekt",
        "clib",
    ]);
    assert_eq!(code, 0, "{err}");
    let s2 = json_von(&out)["session_id"]
        .as_str()
        .expect("session")
        .to_owned();
    a.plan_freigeben("t1", &a.proj.clone());
    a.plan_freigeben("t2", &proj2);
    let s1 = a.session.clone();
    Zwei { a, proj2, s1, s2 }
}

fn angaben(z: &Zwei, task: &str, session: &str, ordner: &Path) -> Zugangaben {
    Zugangaben {
        task_id: task.to_owned(),
        session_id: session.to_owned(),
        arbeitsordner: ordner.to_path_buf(),
        auftrag: "Build the library and finish.".into(),
        max_schritte: Some(10),
        registry: None,
        goose_wurzel: z.a.goose_wurzel(),
    }
}

fn bridge_von(z: &Zwei) -> Bridge<RealFs> {
    let regeln = std::fs::read_to_string(&z.a.regeln).expect("regeln");
    let policy = Policy::from_toml(&regeln, PathFlavor::native()).expect("policy");
    let ablage = proxy_sandbox::ablage::oeffnen(Path::new(&z.a.db)).expect("ablage");
    Bridge::new(policy, RealFs, ablage).expect("bridge")
}

fn zugang_von(z: &Zwei) -> Modellzugang {
    let text = std::fs::read_to_string(&z.a.profile).expect("profil");
    Modellzugang::neu(Profile::aus_toml(&text).expect("profil"), prozessumgebung())
}

fn laufzeit_mit(threads: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
        .expect("laufzeit")
}

/// Ein Zug mit Zeitpunkten (Beginn, Ende) relativ zu `t0`.
async fn zug_zeit(
    bridge: &Bridge<RealFs>,
    zugang: &Modellzugang,
    angaben: &Zugangaben,
    t0: Instant,
    vorher: Duration,
) -> (Result<Zugergebnis, String>, Duration, Duration) {
    tokio::time::sleep(vorher).await;
    let beginn = t0.elapsed();
    let r = zug_gemeinsam(bridge, zugang, angaben).await;
    (r, beginn, t0.elapsed())
}

fn ok(r: &Result<Zugergebnis, String>) -> &Zugergebnis {
    r.as_ref().unwrap_or_else(|e| panic!("Zug: {e}"))
}

fn kein_doppelter_dienst(e: &Zugergebnis) {
    for t in e.antworten.iter().chain(&e.notizen) {
        assert!(!t.contains("linked more than once"), "{t}");
    }
}

/// KI-10.1, KI-10.3 bis KI-10.5: zwei Stränge gleichzeitig; `pause` verlängert jeden Prüflauf.
fn zwei_straenge(pause: Duration, threads: usize) {
    let _n = nacheinander();
    let rt = laufzeit_mit(threads);
    // Strang 1 schreibt src/c.c, Strang 2 src/d.c, beide relativ; Strang 2 schreibt öfter, damit
    // er Werkzeugaufrufe macht, während Strang 1 baut
    let s1 = rt.block_on(Skriptserver::starten(skript_mit(
        ALIAS,
        KONTEXT,
        vec![
            verzoegert(
                schreiben_relativ("src/c.c", "int c(void){return 3;}\n"),
                300,
            ),
            lesen("src/a.c"),
            bauaufruf(),
            text("Done."),
        ],
    )));
    let s2 = rt.block_on(Skriptserver::starten(skript_mit(
        ALIAS2,
        KONTEXT,
        vec![
            verzoegert(
                schreiben_relativ("src/d.c", "int d(void){return 4;}\n"),
                300,
            ),
            lesen("src/a.c"),
            schreiben_relativ("src/e.c", "int e(void){return 5;}\n"),
            schreiben_relativ("src/f.c", "int f(void){return 6;}\n"),
            bauaufruf(),
            text("Done."),
        ],
    )));
    let z = zwei_aufbauen(s1.port, s2.port, KONTEXT);
    let broker =
        z.a.quelle
            .broker
            .lock()
            .expect("broker")
            .take()
            .expect("broker");
    let (a1, a2) = (
        angaben(&z, "t1", &z.s1, &z.a.proj),
        angaben(&z, "t2", &z.s2, &z.proj2),
    );
    let bridge = bridge_von(&z);
    let zugang = zugang_von(&z);
    // NB-1, NB-3: ein Prüfdienst für beide Sitzungen, ein Broker
    let _pruefung = bridge.pruefung_fuer(
        Box::new(LangsamerZugang {
            innen: TestZugang {
                broker,
                verbindungen: 0,
                ablage: None,
            },
            pause,
        }),
        Fristen::default(),
        &[z.s1.clone(), z.s2.clone()],
    );
    let t0 = Instant::now();
    let ((r1, b1, e1), (r2, b2, e2)) = rt.block_on(async {
        tokio::join!(
            zug_zeit(&bridge, &zugang, &a1, t0, Duration::ZERO),
            zug_zeit(&bridge, &zugang, &a2, t0, Duration::ZERO)
        )
    });
    let gesamt = t0.elapsed();
    let (e1x, e2x) = (ok(&r1), ok(&r2));
    // beide bestanden und abgeschlossen
    for e in [e1x, e2x] {
        kein_doppelter_dienst(e);
        assert!(e.abgeschlossen, "{e:?}");
        assert_eq!(e.zustand, TaskState::Completed);
        assert_eq!(e.tor.as_ref().expect("tor")["ergebnis"], "PASS");
    }
    // die Züge liefen gleichzeitig
    assert!(
        b1 < e2 && b2 < e1,
        "nicht gleichzeitig: {b1:?}-{e1:?}, {b2:?}-{e2:?}"
    );
    // NB-6: jede Datei im Ordner ihrer Sitzung
    for (ordner, da, fehlt) in [
        (
            &z.a.proj,
            ["src/c.c"].as_slice(),
            ["src/d.c", "src/e.c", "src/f.c"].as_slice(),
        ),
        (&z.proj2, &["src/d.c", "src/e.c", "src/f.c"], &["src/c.c"]),
    ] {
        for d in da {
            assert!(ordner.join(d).is_file(), "{d} fehlt in {ordner:?}");
        }
        for d in fehlt {
            assert!(!ordner.join(d).exists(), "{d} in {ordner:?}");
        }
    }
    // jeder Server sprach nur mit seinem Zug; `proxy_index__read` las im eigenen Ordner
    assert_eq!(chat_anfragen(&s1).len(), 4);
    assert_eq!(chat_anfragen(&s2).len(), 6);
    assert!(
        gelesen_im_zug(&s1, 2).contains("#include"),
        "Strang 1 las proj"
    );
    let zwei = gelesen_im_zug(&s2, 2);
    assert!(
        zwei.contains("int a(void)") && !zwei.contains("#include"),
        "{zwei}"
    );
    drop(_pruefung);
    drop(bridge);
    // je Task genau ein bestandener Prüflauf; Hash-Kette und Projektion gültig
    z.a.tm(|tm| {
        for t in ["t1", "t2"] {
            let kinder: Vec<_> = tm
                .list()
                .expect("list")
                .into_iter()
                .filter(|k| k.parent_id.as_deref() == Some(t))
                .map(|k| (k.id, k.state))
                .collect();
            assert_eq!(kinder, vec![(format!("{t}.pruef-1"), TaskState::Completed)]);
        }
        assert!(tm.store().verify_chain().is_ok());
        assert!(tm.projection_matches_events().expect("projektion"));
    });
    eprintln!(
        "zwei Stränge, Prüflauf-Pause {pause:?}, {threads} Threads: gesamt {gesamt:?}, \
         Strang 1 {b1:?}-{e1:?}, Strang 2 {b2:?}-{e2:?}"
    );
}

#[test]
fn ki_10_1_zwei_zuege_gleichzeitig_ein_broker() {
    zwei_straenge(Duration::ZERO, 4);
}

/// KI-10.1b: ein Zug mit eigenem Broker meldet seinen Prüfdienst nur für die eigene Sitzung an;
/// ein gleichzeitiger Zug mit dem gemeinsamen Prüfdienst baut ungestört.
#[test]
fn ki_10_1b_eigener_broker_nur_fuer_die_eigene_sitzung() {
    let _n = nacheinander();
    let rt = laufzeit_mit(4);
    // Strang 1 (eigener Dienst ohne Broker) bleibt 2 s im ersten Modellaufruf
    let s1 = rt.block_on(Skriptserver::starten(skript_mit(
        ALIAS,
        KONTEXT,
        vec![verzoegert(text("Thinking."), 2000)],
    )));
    let s2 = rt.block_on(Skriptserver::starten(skript_mit(
        ALIAS2,
        KONTEXT,
        vec![
            verzoegert(
                schreiben_relativ("src/d.c", "int d(void){return 4;}\n"),
                500,
            ),
            bauaufruf(),
            text("Done."),
        ],
    )));
    let z = zwei_aufbauen(s1.port, s2.port, KONTEXT);
    let broker = z.a.quelle.broker.lock().expect("broker").take();
    let (a1, a2) = (
        angaben(&z, "t1", &z.s1, &z.a.proj),
        angaben(&z, "t2", &z.s2, &z.proj2),
    );
    let bridge = bridge_von(&z);
    let zugang = zugang_von(&z);
    let _pruefung = bridge.pruefung_fuer(
        Box::new(TestZugang {
            broker: broker.expect("broker"),
            verbindungen: 0,
            ablage: None,
        }),
        Fristen::default(),
        std::slice::from_ref(&z.s2),
    );
    let t0 = Instant::now();
    let ((r1, b1, e1), (r2, b2, e2)) = rt.block_on(async {
        tokio::join!(
            async {
                let beginn = t0.elapsed();
                let eigen = Box::new(KeinBroker("eigen".into()));
                let r = zug(&bridge, &zugang, eigen, &a1).await;
                (r, beginn, t0.elapsed())
            },
            zug_zeit(&bridge, &zugang, &a2, t0, Duration::from_millis(200))
        )
    });
    assert!(b1 < e2 && b2 < e1, "nicht gleichzeitig");
    assert!(!ok(&r1).abgeschlossen);
    let e = ok(&r2);
    kein_doppelter_dienst(e);
    assert!(e.abgeschlossen, "{e:?}");
    assert_eq!(e.zustand, TaskState::Completed);
}

#[test]
fn ki_10_3_langer_prueflauf_mit_zwei_threads() {
    zwei_straenge(Duration::from_millis(1500), 2);
}

#[test]
fn ki_10_6_vorlagen_verschiedener_kontextgroesse_nacheinander() {
    let _n = nacheinander();
    let rt = laufzeit_mit(4);
    let klein = KONTEXT / 2;
    // Strang 1 hält seinen ersten Modellaufruf 2 s an
    let s1 = rt.block_on(Skriptserver::starten(skript_mit(
        ALIAS,
        KONTEXT,
        vec![verzoegert(text("Thinking."), 2000)],
    )));
    let s2 = rt.block_on(Skriptserver::starten(skript_mit(ALIAS2, klein, vec![])));
    let z = zwei_aufbauen(s1.port, s2.port, klein);
    let (a1, a2) = (
        angaben(&z, "t1", &z.s1, &z.a.proj),
        angaben(&z, "t2", &z.s2, &z.proj2),
    );
    let bridge = bridge_von(&z);
    let zugang = zugang_von(&z);
    let _pruefung = bridge.pruefung_fuer(
        Box::new(KeinBroker::plattform()),
        Fristen::default(),
        &[z.s1.clone(), z.s2.clone()],
    );
    let t0 = Instant::now();
    let ((r1, _, _), (r2, _, _)) = rt.block_on(async {
        tokio::join!(
            zug_zeit(&bridge, &zugang, &a1, t0, Duration::ZERO),
            zug_zeit(&bridge, &zugang, &a2, t0, Duration::from_millis(700))
        )
    });
    // Strang 1 lief (ohne Broker endet er nicht mit PASS), Strang 2 startete nicht
    let e1 = ok(&r1);
    assert!(!e1.abgeschlossen);
    let f2 = r2.expect_err("Strang 2 darf nicht laufen");
    assert_eq!(f2, VORLAGEN_BELEGT);
    assert!(
        chat_anfragen(&s2).is_empty(),
        "kein Modellaufruf in Strang 2"
    );
    let zustand = |t: &str| {
        bridge
            .mit_ablage(|x| x.tm().get(t).expect("task").state)
            .expect("ablage")
    };
    assert_eq!(
        zustand("t2"),
        TaskState::Running,
        "abgewiesener Zug ändert nichts"
    );
    // danach läuft Strang 2 mit seinen Vorlagen (ohne Broker endet er fail closed)
    let r2 = rt.block_on(zug_gemeinsam(&bridge, &zugang, &a2));
    let e2 = ok(&r2);
    assert!(!e2.abgeschlossen);
    assert_eq!(e2.zustand, TaskState::NotVerified);
    assert_eq!(chat_anfragen(&s2).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Dienste je Sitzung (NB-1)

#[tokio::test]
async fn ki_10_2_dienste_je_sitzung() {
    let a = aufbau("nb1", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let zweite = s("nb1-zweite");
    a.bridge
        .mit_ablage(|x| bis_running(x.tm(), "t2"))
        .expect("ablage");
    a.bridge
        .sitzung_anmelden(
            &zweite,
            Sitzung {
                task_id: s("t2"),
                rolle: s("coder"),
                projekt: Some(s("clib")),
                arbeitsordner: proj.clone(),
            },
        )
        .expect("anmelden");

    // vorher: jeder Zug meldete seine Dienste für alle Sitzungen an; zwei Züge → mehrdeutig
    {
        let _p1 = a
            .bridge
            .pruefung(Box::new(KeinBroker("erster".into())), Fristen::default());
        let _p2 = a
            .bridge
            .pruefung(Box::new(KeinBroker("zweiter".into())), Fristen::default());
        let c = client().await;
        let r = bauen(&c, Some(&a.sitzung), json!({})).await;
        assert!(
            r.fehler && r.text.contains("linked more than once"),
            "{}",
            r.text
        );
        let _l1 = a.bridge.lesewerkzeuge(None, KONTEXT as u32).expect("lesen");
        let _l2 = a.bridge.lesewerkzeuge(None, KONTEXT as u32).expect("lesen");
        let ci = client_von(INDEX).await;
        let r = mcp_rufen(&ci, "read", Some(&a.sitzung), json!({ "path": "src/a.c" })).await;
        assert!(
            r.fehler && r.text.contains("linked more than once"),
            "{}",
            r.text
        );
        c.cancel().await.expect("schliessen");
        ci.cancel().await.expect("schliessen");
    }
    // jetzt: je Sitzung genau ein Dienst; der Broker des ersten bedient nur die erste Sitzung
    let _p1 = a.bridge.pruefung_fuer(
        Box::new(TestZugang {
            broker: b,
            verbindungen: 0,
            ablage: None,
        }),
        Fristen::default(),
        std::slice::from_ref(&a.sitzung),
    );
    let _p2 = a.bridge.pruefung_fuer(
        Box::new(KeinBroker("zweiter Dienst".into())),
        Fristen::default(),
        std::slice::from_ref(&zweite),
    );
    let c = client().await;
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(!r.fehler && r.text.starts_with("PASS"), "{}", r.text);
    let r = bauen(&c, Some(&zweite), json!({})).await;
    assert!(r.fehler, "{}", r.text);
    assert!(!r.text.contains("linked more than once"), "{}", r.text);
    // fremde Sitzung: von keinem Dienst bedient
    let r = bauen(&c, Some("fremd"), json!({})).await;
    assert!(r.text.contains("not linked to a proxy task"), "{}", r.text);
    let _l1 = a
        .bridge
        .lesewerkzeuge_fuer(None, KONTEXT as u32, std::slice::from_ref(&a.sitzung))
        .expect("lesen");
    let _l2 = a
        .bridge
        .lesewerkzeuge_fuer(None, KONTEXT as u32, std::slice::from_ref(&zweite))
        .expect("lesen");
    let ci = client_von(INDEX).await;
    for sitzung in [&a.sitzung, &zweite] {
        let r = mcp_rufen(&ci, "read", Some(sitzung), json!({ "path": "src/a.c" })).await;
        assert!(!r.fehler && r.text.contains("int a(void)"), "{}", r.text);
    }
    c.cancel().await.expect("schliessen");
    ci.cancel().await.expect("schliessen");
}

// ---------------------------------------------------------------------------------------------
// Abbruch beim Warten (R-B6)

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ki_10_3b_abbruch_beim_warten_zieht_keinen_lauf() {
    let a = aufbau("warten", |_| FakeFs::default());
    let b = a.broker();
    let proj = a.proj.clone();
    a.plan(&b, &proj, rezept(&["src/*.c", "include/*.h"]), 8, true);
    let _p = a.pruefung(b);
    let c = client().await;
    // Ein anderer Strang hält den Event Store (wie ein laufender Prüflauf)
    let (belegt, warten) = std::sync::mpsc::channel();
    let (frei, loslassen) = std::sync::mpsc::channel::<()>();
    let bridge = a.bridge.clone();
    let halter = std::thread::spawn(move || {
        bridge.mit_ablage(|_| {
            belegt.send(()).expect("senden");
            let _ = loslassen.recv_timeout(Duration::from_secs(30));
        })
    });
    warten.recv().expect("belegt");
    // build senden, warten lassen, abbrechen (wie die Frist von Goose)
    let mut meta = Map::new();
    meta.insert(META_SITZUNG.into(), json!(a.sitzung));
    meta.insert(META_AUFRUF.into(), json!("aufruf-warten"));
    let mut p = CallToolRequestParams::new(WERKZEUG.to_owned()).with_arguments(Map::new());
    p.meta = Some(RequestMetaObject(MetaObject(meta)));
    let h = c
        .send_cancellable_request(
            ClientRequest::CallToolRequest(CallToolRequest::new(p)),
            PeerRequestOptions::no_options(),
        )
        .await
        .expect("senden");
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.cancel(Some("timeout".into())).await.expect("abbrechen");
    tokio::time::sleep(Duration::from_millis(200)).await;
    frei.send(()).expect("frei");
    halter.join().expect("halter");
    // Der Dienst liest danach die Dateien (Entscheidungen) und endet ohne Ziehung
    let bis = Instant::now() + Duration::from_secs(20);
    while gelesen(&a, WERKZEUG_VOLL).len() < 3 {
        assert!(Instant::now() < bis, "Dienst lief nicht weiter");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(kinder(&a).is_empty(), "kein Prüf-Task: {:?}", kinder(&a));
    // ein neuer Aufruf baut normal (Lauf 1 von 8: der abgebrochene zählt nicht)
    let r = bauen(&c, Some(&a.sitzung), json!({})).await;
    assert!(
        r.text
            .starts_with("PASS: recipe 'lib' built (check run 1 of 8"),
        "{}",
        r.text
    );
    c.cancel().await.expect("schliessen");
}
