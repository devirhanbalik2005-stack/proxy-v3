//! AP 4.G, G-V5: `proxy-goose zug` End-to-End mit echtem Broker. Die Befehlszeile startet den
//! Broker genau wie das Programm `proxy-goose` über `src/broker_start.rs` (`proxy_sandbox::launcher`:
//! Job Object, Zufalls-Token, Pipe), gleicht ihn mit dem Event Store ab und lässt Goose einen Zug
//! machen: Modell = Skript-Server (**kein Modell**, die Antworten stehen im Skript; keine Aussage
//! über Leistung), Werkzeug `build` über MCP, Prüflauf im AppContainer mit GCC 15.2.0, Stop-Gate,
//! Abschluss des Task mit Nachweis.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_zug -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_ZUG_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld` und eigenem,
//!   leerem `zustand_basis` (frisches Journal, nie ein produktives)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt `PSB_GCC_BROKER` oder `PSB_ZUG_KONFIG`, meldet der Test "NICHT AUSGEFUEHRT"; die CI
//! prüft die letzte Kennung `ZUG-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::path::{Path, PathBuf};
use std::time::Duration;

use broker_start::LauncherQuelle;
use gemeinsam::bis_running;
use gemeinsam::pruefaufbau::{mensch, real, schreiben};
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zugaufbau::goose_ordner_setzen;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, json_von, laufzeit, pfad, plan_freigeben, profiltext, regeln_text,
    rufen_mit, schreibaufruf, sitzung_starten, skript, text, ALIAS,
};
use proxy_goose_bridge::modell::EREIGNIS_AUFRUF;
use proxy_goose_bridge::pruefung::EREIGNIS_TOR;
use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_tasks::{TaskManager, TaskState};
use serde_json::Value;

struct Umgebung {
    exe: PathBuf,
    konfig: PathBuf,
    erhoeht: bool,
}

fn umgebung() -> Option<Umgebung> {
    Some(Umgebung {
        exe: PathBuf::from(std::env::var_os("PSB_GCC_BROKER")?),
        konfig: PathBuf::from(std::env::var_os("PSB_ZUG_KONFIG")?),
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

/// Einmalig, mit der Freigabe eines Menschen: Journal des Brokers anlegen (Genesis) und mit dem
/// Event Store abgleichen. Danach endet der Broker; `zug` startet ihn selbst. Liefert, woran der
/// Prüfplan gebunden wird.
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

/// `src/a.c`, wie das Modell sie in ZUG-01 ändert (baut wie die ursprüngliche Datei).
const A_NEU: &str = "#include \"a.h\"\nint a(void){return 3;}\n";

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
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_ZUG_KONFIG)"]
fn zug_e2e_mit_echtem_broker() {
    let Some(u) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER oder PSB_ZUG_KONFIG nicht gesetzt");
        return;
    };
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));

    // Event Store, Task, Journal (Genesis mit Freigabe), Sitzung, Prüfplan über die Befehlszeile
    let ordner = tempfile::tempdir().expect("tempdir");
    let wurzel = real(ordner.path());
    let proj = projekt(&wurzel);
    let db = wurzel.join("events.db");
    let db_text = pfad(&db);
    tm(&db, |tm| bis_running(tm, "t1"));
    let (info, tabelle) = journal_mit_freigabe(&db, &u);
    println!(
        "ZUG-00 ok: Journal angelegt, Broker {} beendet, Garantietabelle {tabelle}",
        info.version
    );
    let session = sitzung_starten(&db_text, "t1", &proj);
    let jetzt = tm(&db, |tm| tm.store().now_ms());
    plan_freigeben(&db_text, &wurzel, "t1", &proj, &info, tabelle, jetzt);
    let regeln = wurzel.join("regeln.toml");
    std::fs::write(
        &regeln,
        format!(
            "{}\n[[rule]]\nid = \"werkzeuge\"\neffect = \"allow\"\ncategories = [\"mcp\"]\n\
             tools = [\"write\"]\n",
            regeln_text(&proj)
        ),
    )
    .expect("regeln");
    let profile = wurzel.join("profile.toml");
    std::fs::write(&profile, profiltext(server.port, 1, true)).expect("profile");
    let (regeln, profile, proj_text) = (pfad(&regeln), pfad(&profile), pfad(&proj));
    let exe = pfad(&u.exe);
    let konfig = pfad(&u.konfig);
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    // Goose liest Konfiguration und Vorlagen aus dem Goose-Ordner des jeweiligen Event Store,
    // wie im Programm `proxy-goose` (AP 4.H, D-H5); der Test läuft allein (`--test-threads=1`).
    let zug = |db: &str, session: &str, exe: &str| {
        goose_ordner_setzen(Path::new(db));
        rufen_mit(
            &[
                "zug",
                "--db",
                db,
                "--task",
                "t1",
                "--session",
                session,
                "--arbeitsordner",
                &proj_text,
                "--regeln",
                &regeln,
                "--profile",
                &profile,
                "--auftrag",
                "Build the library and finish.",
                "--max-schritte",
                "10",
                "--broker",
                exe,
                "--broker-konfig",
                &konfig,
            ],
            &quelle,
        )
    };

    // ZUG-01: der Zug startet den Broker über den Launcher, das Modell ändert eine Quelle (ohne
    // Änderung schließt seit AP 4.K-d, V3 kein Task ab) und baut im Container, das Gate findet den
    // bestandenen Lauf, der Task schließt mit Nachweis ab.
    let quelltext = proj.join("src").join("a.c");
    server.aendern(|sk| {
        sk.folge = vec![
            schreibaufruf(&quelltext, A_NEU, 42),
            bauaufruf(),
            text("The library builds. Done."),
        ]
        .into()
    });
    let (code, out, err) = zug(&db_text, &session, &exe);
    assert_eq!(code, 0, "{err}\n{out}");
    let e = json_von(&out);
    assert_eq!(e["stop_gate"]["ergebnis"], "PASS", "{e}");
    assert_eq!(e["zustand"], "COMPLETED", "{e}");
    assert_eq!(e["abgeschlossen"], true, "{e}");
    assert_eq!(e["modell_aufrufe"], 3, "{e}");
    assert_eq!(chat_anfragen(&server).len(), 3);
    assert_eq!(
        std::fs::read_to_string(&quelltext).expect("a.c"),
        A_NEU,
        "die Änderung des Modells steht in der Datei"
    );
    assert_eq!(
        tm(&db, |tm| tm.get("t1").expect("t1").state),
        TaskState::Completed
    );
    let tor = ereignisse(&db, EREIGNIS_TOR);
    assert_eq!(tor.len(), 1, "keine Rückfrage: {tor:?}");
    assert_eq!(tor[0]["geaendert"], 1, "{tor:?}");
    let nachweise = tor[0]["nachweise"].clone();
    assert_eq!(ereignisse(&db, EREIGNIS_AUFRUF).len(), 3);
    println!(
        "ZUG-01 ok: Zug mit echtem Broker, Stop-Gate PASS, Task COMPLETED, Nachweise {nachweise}"
    );

    // ZUG-02: zweiter Event Store, dasselbe Journal: der Broker passt nicht zum Event Store, kein
    // Zug, kein Modellaufruf, der Task bleibt RUNNING.
    let ordner2 = tempfile::tempdir().expect("tempdir");
    let db2 = real(ordner2.path()).join("events.db");
    let db2_text = pfad(&db2);
    tm(&db2, |tm| bis_running(tm, "t1"));
    let session2 = sitzung_starten(&db2_text, "t1", &proj);
    let (code, out, err) = zug(&db2_text, &session2, &exe);
    assert_eq!(code, 1, "{out}");
    assert!(err.contains("sandbox broker"), "{err}");
    assert_eq!(chat_anfragen(&server).len(), 3);
    assert_eq!(
        tm(&db2, |tm| tm.get("t1").expect("t1").state),
        TaskState::Running
    );
    println!(
        "ZUG-02 ok: Broker passt nicht zum Event Store, abgelehnt: {}",
        err.trim()
    );

    // ZUG-03: Broker nur mit absolutem Pfad
    let (code, _, err) = zug(&db2_text, &session2, "proxy-sandbox-broker.exe");
    assert_eq!(code, 1);
    assert!(err.contains("must be an absolute path"), "{err}");
    println!("ZUG-03 ok: relativer Pfad des Brokers abgelehnt");

    println!("ZUG-ENDE ok");
}
