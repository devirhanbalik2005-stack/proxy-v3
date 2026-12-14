//! AP 4.E-a, V-6: End-to-End mit echtem Broker. Goose-Bridge (Werkzeug `build` über MCP wie in
//! Goose, Stop-Gate als P-B-Operation) <-> `proxy-sandbox` (Prüflauf, Ziehung aus der
//! Prüfplan-Freigabe, GCC-Kette) <-> Broker 0.5.0 <-> AppContainer <-> GCC 15.2.0 (MSYS2 UCRT64).
//! Event Store über `ablage::oeffnen` (R-2), Dateien echt im Arbeitsordner, Richtlinie mit
//! `RealFs`.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_verify -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_VERIFY_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld` und eigenem,
//!   leerem `zustand_basis` (frisches Journal, nie ein produktives)
//! * `PSB_ERHOEHT_ERLAUBT=ci`
//!
//! Fehlt `PSB_GCC_BROKER`, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft die letzte Kennung
//! `VERIFY-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

use std::path::PathBuf;
use std::time::Duration;

use gemeinsam::bis_running;
use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, kinder, mensch, rezept, s, schreiben, Aufbau,
};
use gemeinsam::torlauf::{ende, ereignisse, runde, stand_von, weiter, zustand};
use proxy_goose_bridge::pruefung::{
    BrokerZugang, Pruefung, Verbindung, EREIGNIS_LAGE, EREIGNIS_TOR, STILLSTAND_LAEUFE,
};
use proxy_goose_bridge::Sitzung;
use proxy_policy::fs::RealFs;
use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::client::Client;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::Programmname;
use proxy_sandbox::prueflauf::Fristen;
use proxy_tasks::{TaskManager, TaskState};
use serde_json::json;

fn start() -> Option<BrokerStart> {
    let exe = std::env::var_os("PSB_GCC_BROKER")?;
    let konfig = std::env::var_os("PSB_VERIFY_KONFIG").expect("PSB_VERIFY_KONFIG fehlt");
    Some(BrokerStart {
        exe: PathBuf::from(exe),
        konfig: PathBuf::from(konfig),
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
        start_frist: Duration::from_secs(20),
    })
}

/// Der echte Broker als Zugang der Bridge (abgeglichen über `hello` mit dem Anker).
struct EchterZugang {
    client: Client<PipeTransport>,
    programme: Vec<Programmname>,
    info: BrokerInfo,
}

impl BrokerZugang for EchterZugang {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Ok(Verbindung {
            dienst: &mut self.client,
            programme: self.programme.clone(),
            info: self.info.clone(),
            ablage: None,
        })
    }
}

/// Broker starten, Journal mit Freigabe eines Menschen anlegen (Genesis), abgleichen.
fn broker_bereit(a: &Aufbau<RealFs>, st: &BrokerStart) -> (Broker, EchterZugang, u32) {
    let broker = Broker::starten(st).expect("Broker startet");
    let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
    a.tm(|tm| {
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
    });
    drop(c0);
    let anker = a.tm(|tm| anker_lesen(tm)).expect("anker").expect("Anker");
    let (client, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
    let info = BrokerInfo {
        version: hello.broker.clone(),
        konfig_sha256: hello.konfig_sha256.as_str().to_owned(),
    };
    let tabelle = client.garantien().tabelle_version;
    println!(
        "VERIFY-00 ok: Broker {} bereit, Garantietabelle {tabelle}, Allowlist {:?}",
        hello.broker,
        hello
            .programme
            .iter()
            .map(Programmname::as_str)
            .collect::<Vec<_>>()
    );
    (
        broker,
        EchterZugang {
            client,
            programme: hello.programme,
            info,
        },
        tabelle,
    )
}

fn quelle_a(fehler: bool, n: usize) -> String {
    if fehler {
        format!("#include \"a.h\"\n/* Versuch {n} */\nint a(void){{ return undefined_name; }}\n")
    } else {
        format!("#include \"a.h\"\n/* Versuch {n} */\nint a(void){{ return 1; }}\n")
    }
}

#[tokio::test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer und GCC 15.2.0 (Job gcc-einzelschritte)"]
async fn verify_e2e_mit_echtem_broker() {
    let Some(st) = start() else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER nicht gesetzt");
        return;
    };
    let a = aufbau("e2e-verify", |_| RealFs);
    let (broker, zugang, tabelle) = broker_bereit(&a, &st);
    let info = zugang.info.clone();
    let r = rezept(&["src/*.c", "include/*.h"]);
    let proj = a.proj.clone();
    a.plan_fuer("t1", &info, tabelle, &proj, vec![r.clone()], 8, true);
    let _p: Pruefung = a.bridge.pruefung(Box::new(zugang), Fristen::default());
    let c = client().await;

    // VERIFY-01: build über MCP, echter Compiler-Fehler mit Diagnose
    schreiben(&a.proj, "src/a.c", &quelle_a(true, 1));
    let antwort = bauen(&c, Some(&a.sitzung), json!({})).await;
    println!("VERIFY-01 Antwort:\n{}", antwort.text);
    assert!(!antwort.fehler, "{}", antwort.text);
    assert!(
        antwort
            .text
            .starts_with("FAIL: recipe 'lib' did not build (check run 1 of 8)."),
        "{}",
        antwort.text
    );
    assert!(antwort.text.contains("src/a.c:3:"), "{}", antwort.text);
    assert!(antwort.text.contains("undefined_name"), "{}", antwort.text);
    assert_eq!(kinder(&a), vec![(s("t1.pruef-1"), TaskState::Failed)]);
    println!("VERIFY-01 ok: FAIL mit Diagnose von GCC 15.2.0");

    // VERIFY-02: Zugende mit unveränderten Dateien: das Gate hält an, ohne zu ziehen
    let t = weiter(runde(&a).await);
    assert!(t.contains("unchanged since check run 1 of 8"), "{t}");
    assert_eq!(kinder(&a).len(), 1);
    println!("VERIFY-02 ok: Stop-Gate ohne Ziehung angehalten");

    // VERIFY-03: behoben; das Gate baut selbst, PASS mit Nachweis, Abschluss
    schreiben(&a.proj, "src/a.c", &quelle_a(false, 2));
    let t = ende(runde(&a).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert_eq!(
        kinder(&a).last().cloned(),
        Some((s("t1.pruef-2"), TaskState::Completed))
    );
    let nachweis = format!("t1.pruef-2:{}", stand_von(&a, "t1.pruef-2"));
    let pass = ereignisse(&a, EREIGNIS_TOR);
    assert_eq!(
        pass.last().expect("Ereignis")["nachweise"],
        json!([nachweis])
    );
    // ohne den Nachweis kein Abschluss (F-E4), mit ihm schon
    assert!(abschliessen(&a, "t1.pruef-1:falsch").is_err());
    assert_eq!(zustand(&a), TaskState::Validating);
    abschliessen(&a, &nachweis).expect("Abschluss mit Nachweis");
    assert_eq!(zustand(&a), TaskState::Completed);
    println!("VERIFY-03 ok: Stop-Gate PASS, Abschluss mit Nachweis {nachweis}");

    // VERIFY-04: zweiter Task, Stillstand (IK-2) mit echtem GCC: Lagemeldung, dann NOT_VERIFIED
    a.tm(|tm| bis_running(tm, "t2"));
    let sitzung2 = format!("{}-t2", a.sitzung);
    a.bridge
        .sitzung_anmelden(
            &sitzung2,
            Sitzung {
                task_id: s("t2"),
                rolle: s("coder"),
                projekt: Some(s("clib")),
                arbeitsordner: proj.clone(),
            },
        )
        .expect("anmelden");
    a.plan_fuer("t2", &info, tabelle, &proj, vec![r], 8, true);
    let a2 = Aufbau {
        sitzung: sitzung2,
        ..a
    };
    for n in 1..=STILLSTAND_LAEUFE + 1 {
        schreiben(&a2.proj, "src/a.c", &quelle_a(true, 10 + n));
        let x = runde(&a2).await;
        if n <= STILLSTAND_LAEUFE {
            let t = weiter(x);
            assert_eq!(t.contains("Status report"), n == STILLSTAND_LAEUFE, "{t}");
        } else {
            let t = ende(x);
            assert!(t.contains("also after the status report"), "{t}");
        }
    }
    let t2 = a2.tm(|tm| tm.get("t2").expect("t2").state);
    assert_eq!(t2, TaskState::NotVerified);
    let lage = a2.tm(|tm| {
        tm.store()
            .task_events("t2")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == EREIGNIS_LAGE)
            .count()
    });
    assert_eq!(lage, 1);
    println!("VERIFY-04 ok: Lagemeldung nach {STILLSTAND_LAEUFE} Läufen, dann NOT_VERIFIED");

    // VERIFY-05: Hash-Kette des Event Store intakt
    let n = a2.tm(|tm| tm.store().verify_chain().expect("Kette"));
    println!("VERIFY-05 ok: Hash-Kette intakt ({n} Ereignisse)");

    c.cancel().await.expect("schliessen");
    drop(_p);
    let status = broker
        .beenden(Duration::from_secs(10))
        .expect("Broker beendet");
    println!("Broker beendet: {status:?}");
    println!("VERIFY-ENDE ok");
}
