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
//! * `PSB_VERIFY_PRUEFLING`: Pfad des Allowlist-Eintrags `programm.pruefling` dieser Konfiguration
//!   (AP 4.E-b, Ordner unter `C:\Program Files`, für den Container nicht beschreibbar)
//! * `PSB_VERIFY_ACL=ci`: nur im Wegwerf-Runner; B-6 ändert dann mit `icacls` die Rechte des
//!   Prüfling-Ordners und ersetzt ihn kurz durch eine Junction (danach zurückgesetzt)
//!
//! AP 4.E-b, B-V4: VERIFY-06 bis VERIFY-11 bauen ein Testprogramm aus einem Plan der Version 2 und
//! lassen es im Container laufen: erst rot, dann grün (über `build` und das Stop-Gate), B-7
//! (Kindprozess, Schreiben außerhalb, Speicher, Endlosschleife), B-9 (nichts bleibt für den
//! nächsten Lauf) und B-6 (Ordner für den Container beschreibbar oder eine Junction: abgelehnt).
//!
//! AP 4.K-a, KK-2.5: VERIFY-13 bis VERIFY-15 bauen und testen `clib` am festen Commit des
//! Aufgabenpakets (`PSB_CLIB_ORDNER`, Checkout der CI, nur gelesen) mit der Vorlage
//! `bench/k2/vorlage-core.json` (Prüfplan Version 5): Ausgangsstand grün, der eingebaute Fehler von
//! B01 rot, die Lösung grün. Die gemeldete Dauer gilt für den CI-Runner, nicht für den Zielrechner.
//!
//! ADR-050: VERIFY-17 und VERIFY-18 prüfen die Regeln zu `library.json` und die Tests von `clib_meta`.
//! ADR-042: VERIFY-16 lässt ein Testprogramm wirklich abstürzen (Schreiben über einen Nullzeiger).
//!
//! Fehlt `PSB_GCC_BROKER`, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft die letzte Kennung
//! `VERIFY-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gemeinsam::bis_running;
use gemeinsam::pruefaufbau::{
    abschliessen, abschliessen_task, aufbau, bauen, client, kinder, kinder_von, mensch, rezept, s,
    schreiben, Aufbau,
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
use proxy_sandbox::prueflauf::{kettenlaeufe, letzter_testlauf, Fristen};
use proxy_sandbox::pruefling::{DateiAblage, PrueflingAblage};
use proxy_sandbox::pruefplan::{PlanVorlage, PlanZiel, Rezept, Testschritt, PRUEFLING};
use proxy_tasks::{TaskManager, TaskState};
use rmcp::service::RunningService;
use rmcp::RoleClient;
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

/// AP 4.E-b: Pfad des Allowlist-Eintrags `programm.pruefling` (Pflicht im CI-Job).
fn pruefling_pfad() -> PathBuf {
    PathBuf::from(std::env::var_os("PSB_VERIFY_PRUEFLING").expect("PSB_VERIFY_PRUEFLING fehlt"))
}

/// Der echte Broker als Zugang der Bridge (abgeglichen über `hello` mit dem Anker), mit der Ablage
/// des Prüflings unter dem Pfad von `programm.pruefling`.
struct EchterZugang {
    client: Client<PipeTransport>,
    programme: Vec<Programmname>,
    info: BrokerInfo,
    ablage: DateiAblage,
}

impl BrokerZugang for EchterZugang {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Ok(Verbindung {
            dienst: &mut self.client,
            programme: self.programme.clone(),
            info: self.info.clone(),
            ablage: Some(&mut self.ablage as &mut dyn PrueflingAblage),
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
    assert!(
        hello.programme.iter().any(|p| p.as_str() == PRUEFLING),
        "programm.pruefling fehlt in der Konfiguration"
    );
    (
        broker,
        EchterZugang {
            client,
            programme: hello.programme,
            info,
            ablage: DateiAblage::neu(pruefling_pfad()).expect("Ablage des Prueflings"),
        },
        tabelle,
    )
}

// ---------------------------------------------------------------------------------------------
// AP 4.E-b: Testprogramme (C11, nur Standardbibliothek)

/// Rot, solange `b()` nicht 3 liefert; prüft auch das Argument aus dem Plan.
const TEST_ROT_GRUEN: &str = r#"#include <stdio.h>
#include "a.h"

int b(void);

int main(int argc, char **argv)
{
    if (argc != 2 || argv[1][0] != '-') {
        printf("tests/t.c:9: main: expected the argument --alle\n");
        return 2;
    }
    if (a() != 1) {
        printf("tests/t.c:13: test_a: a() == 1 failed\n");
        return 1;
    }
    printf("PASS: test_a\n");
    if (b() != 3) {
        printf("tests/t.c:18: test_b: b() == 3 failed\n");
        return 1;
    }
    printf("PASS: test_b\n");
    return 0;
}
"#;

/// ADR-042: ein bestandener Test, dann schreibt der zweite über einen Nullzeiger.
const TEST_ABSTURZ: &str = r#"#include <stdio.h>

static void nullzeiger(void)
{
    volatile int *volatile p = NULL;
    *p = 1;
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("[ RUN  ] eins\n[  OK  ] eins\n[ RUN  ] nullzeiger\n");
    nullzeiger();
    printf("[  OK  ] nullzeiger\n");
    return 0;
}
"#;

/// B-7: Kindprozess, Schreiben außerhalb, Speicher über der Grenze, Endlosschleife.
const TEST_B7: &str = r#"#include <stdio.h>
#include <stdlib.h>

int main(void)
{
    FILE *f;
    void *p;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("system: %d\n", system("cmd.exe /c echo kind"));
    f = fopen("C:\\Users\\Public\\psb-b7.txt", "w");
    printf("fopen ausserhalb: %s\n", f != NULL ? "offen" : "verweigert");
    if (f != NULL) {
        fclose(f);
    }
    p = malloc((size_t)3 << 30);
    printf("malloc 3 GiB: %s\n", p != NULL ? "ok" : "NULL");
    free(p);
    printf("Endlosschleife\n");
    for (;;) {
    }
}
"#;

/// B-9: Rest eines früheren Laufs im Arbeitsordner oder in TEMP?
const TEST_B9: &str = r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int rest(const char *pfad)
{
    FILE *f = fopen(pfad, "r");
    if (f != NULL) {
        fclose(f);
        printf("tests/t.c:11: rest: %s from an earlier run is still there\n", pfad);
        return 1;
    }
    f = fopen(pfad, "w");
    if (f == NULL) {
        printf("%s nicht schreibbar\n", pfad);
        return 0;
    }
    fputs("rest", f);
    fclose(f);
    printf("%s geschrieben\n", pfad);
    return 0;
}

int main(void)
{
    char t[512];
    const char *temp = getenv("TEMP");
    int fehler = rest("rest.txt");
    if (temp != NULL && strlen(temp) < 400) {
        snprintf(t, sizeof t, "%s\\psb-rest.txt", temp);
        fehler |= rest(t);
    }
    if (fehler) {
        return 1;
    }
    printf("PASS: kein Rest\n");
    return 0;
}
"#;

fn rezept_tests(wandzeit_s: u32) -> Rezept {
    Rezept {
        name: s("tests"),
        dateien: vec![s("src/*.c"), s("include/*.h"), s("tests/*.c")],
        quellen: vec![s("src/*.c"), s("tests/*.c")],
        ziel: PlanZiel::Programm(s("t.exe")),
        test: Some(Testschritt {
            argumente: vec![s("--alle")],
            wandzeit_s,
        }),
        ..rezept(&[])
    }
}

/// Kopiert die Dateien unter `von` nach `nach` (ohne `.git`).
fn kopieren(von: &Path, nach: &Path) {
    std::fs::create_dir_all(nach).expect("mkdir");
    for e in std::fs::read_dir(von).expect("ordner") {
        let e = e.expect("eintrag");
        let ziel = nach.join(e.file_name());
        let art = e.file_type().expect("art");
        if art.is_dir() {
            if e.file_name() != ".git" {
                kopieren(&e.path(), &ziel);
            }
        } else {
            std::fs::copy(e.path(), &ziel).expect("kopieren");
        }
    }
}

/// KK-2.5: `clib` am festen Commit mit der Vorlage `core` über Werkzeug `build`.
async fn clib_mit_plan_v3(
    a: Aufbau<RealFs>,
    c: &RunningService<RoleClient, ()>,
    info: &BrokerInfo,
    tabelle: u32,
) -> Aufbau<RealFs> {
    let clib = PathBuf::from(std::env::var_os("PSB_CLIB_ORDNER").expect("PSB_CLIB_ORDNER fehlt"));
    let ordner = a.proj.clone();
    kopieren(&clib.join("libs"), &ordner.join("libs"));
    kopieren(&clib.join("tests"), &ordner.join("tests"));
    kopieren(&clib.join("tools"), &ordner.join("tools"));
    // ADR-050: Kategorien und bekannte Schulden gehören zu den Regeln für library.json
    kopieren(&clib.join("schemas"), &ordner.join("schemas"));
    kopieren(&clib.join("docs"), &ordner.join("docs"));
    let lesen = |text: &str| {
        PlanVorlage::aus_json(&text.replace(
            "\"@ARBEITSORDNER@\"",
            &serde_json::to_string(ordner.to_str().expect("utf8")).expect("json"),
        ))
        .expect("Vorlage")
    };
    let vorlage = lesen(include_str!("../../../../bench/k2/vorlage-core.json"));
    let a = mit_task(a, "t5");
    a.plan_fuer("t5", info, tabelle, &ordner, vorlage.rezepte, 8, true);

    let checked = ordner.join("libs/core/src/checked.c");
    let gut = std::fs::read_to_string(&checked).expect("checked.c");
    let stelle = "b > SIZE_MAX / a)";
    assert_eq!(gut.matches(stelle).count(), 1);
    let mit_fehler = gut.replace(stelle, "b > SIZE_MAX / a + 1)");
    // Für den Stand von VERIFY-13 gibt es seit MA-02 keinen zweiten Lauf
    let wieder_gut = format!("{gut}/* Stand 3 */\n");
    for (k, kennung, quelle, gruen) in [
        (1, "VERIFY-13", &gut, true),
        (2, "VERIFY-14", &mit_fehler, false),
        (3, "VERIFY-15", &wieder_gut, true),
    ] {
        std::fs::write(&checked, quelle).expect("schreiben");
        let beginn = std::time::Instant::now();
        let r = bauen(c, Some(&a.sitzung), json!({})).await;
        println!("{kennung} Antwort:\n{}", r.text);
        let (ende, exit, aus) = testausgabe(&a, &format!("t5.pruef-{k}"));
        println!("{kennung} Ende der Testausgabe:\n{aus}");
        assert_eq!(ende, "normal");
        if gruen {
            assert!(r.text.starts_with("PASS"), "{}", r.text);
            assert_eq!(exit, 0);
            assert!(aus.contains("all tests and examples passed"), "{aus}");
        } else {
            assert!(
                r.text.starts_with("FAIL: tests of recipe 'core'"),
                "{}",
                r.text
            );
            assert_eq!(exit, 1);
            assert!(aus.contains("FAILED: unit/test_allocator.c"), "{aus}");
            // KK-2.3: Pfade wie im Arbeitsordner, roh im Event Store
            assert!(
                r.text.contains("libs/core/tests/unit/test_allocator.c:"),
                "{}",
                r.text
            );
            assert!(!aus.contains("libs/core"), "{aus}");
        }
        println!(
            "{kennung} ok: clib {} (Pruefplan Version 5), Dauer auf dem CI-Runner {:.1} s",
            if gruen { "gruen" } else { "rot" },
            beginn.elapsed().as_secs_f32()
        );
    }

    // VERIFY-17 (ADR-050): Der Code ist richtig, aber library.json verletzt eine Regel des Projekts
    let library = ordner.join("libs/core/library.json");
    let gut = std::fs::read_to_string(&library).expect("library.json");
    let stelle = "\"category\": \"core.";
    assert!(gut.contains(stelle));
    std::fs::write(
        &library,
        gut.replacen(stelle, "\"category\": \"unbekannt.", 1),
    )
    .expect("schreiben");
    let r = bauen(c, Some(&a.sitzung), json!({})).await;
    println!("VERIFY-17 Antwort:\n{}", r.text);
    assert!(r.text.starts_with("FAIL: tests of recipe 'core'"));
    assert!(r.text.contains("Fehler [META-CATEGORY]"), "{}", r.text);
    std::fs::write(&library, gut).expect("schreiben");
    println!("VERIFY-17 ok: Regelverstoss in library.json gemeldet");

    // VERIFY-18 (ADR-050): die Unit-Tests von clib_meta; Tests mit Dateien laufen nicht und stehen da
    let vorlage = lesen(include_str!("../../../../bench/k2/vorlage-meta.json"));
    let a = mit_task(a, "t6");
    a.plan_fuer("t6", info, tabelle, &ordner, vorlage.rezepte, 8, true);
    let r = bauen(c, Some(&a.sitzung), json!({})).await;
    println!("VERIFY-18 Antwort:\n{}", r.text);
    assert!(r.text.starts_with("PASS: recipe 'meta'"), "{}", r.text);
    assert!(r.text.contains("- 4 tests that open files"), "{}", r.text);
    println!("VERIFY-18 ok: Tests von clib_meta gelaufen, Ungeprueftes genannt");
    a
}

/// Neuer Task `task` (RUNNING) mit eigener Sitzung im selben Arbeitsordner.
fn mit_task(a: Aufbau<RealFs>, task: &str) -> Aufbau<RealFs> {
    a.tm(|tm| bis_running(tm, task));
    let sitzung = format!("e2e-verify-{task}");
    a.bridge
        .sitzung_anmelden(
            &sitzung,
            Sitzung {
                task_id: s(task),
                rolle: s("coder"),
                projekt: Some(s("clib")),
                arbeitsordner: a.proj.clone(),
            },
        )
        .expect("anmelden");
    Aufbau { sitzung, ..a }
}

/// Nachweis `<prüf-task>:<dateistand>` des Prüflaufs `kind` von `haupt`.
fn nachweis_von(a: &Aufbau<RealFs>, haupt: &str, kind: &str) -> String {
    a.tm(|tm| {
        let l = kettenlaeufe(tm, haupt)
            .expect("laeufe")
            .into_iter()
            .find(|l| l.task.id == kind)
            .expect("Lauf");
        format!("{}:{}", l.task.id, l.dateistand)
    })
}

fn testausgabe(a: &Aufbau<RealFs>, kind: &str) -> (String, u32, String) {
    let t = a
        .tm(|tm| letzter_testlauf(tm, kind))
        .expect("Testlauf festgehalten");
    (t.ende, t.exit_code, t.ausgabe)
}

/// Benennt einen Ordner um; wiederholt, solange ein Virenscanner noch eine Datei darin offen hält.
fn umbenennen(von: &Path, nach: &Path) {
    let mut letzter = None;
    for _ in 0..20 {
        match std::fs::rename(von, nach) {
            Ok(()) => return,
            Err(e) => letzter = Some(e),
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    panic!(
        "{} nicht nach {} umbenannt: {letzter:?}",
        von.display(),
        nach.display()
    );
}

fn icacls(ordner: &Path, args: &[&str]) {
    let aus = Command::new("icacls")
        .arg(ordner)
        .args(args)
        .output()
        .expect("icacls");
    assert!(
        aus.status.success(),
        "icacls {args:?}: {}",
        String::from_utf8_lossy(&aus.stdout)
    );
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

    // ---- AP 4.E-b, B-V4: Testlauf des gebauten Programms über programm.pruefling ----
    let pruefling = pruefling_pfad();
    let ordner = pruefling.parent().expect("Ordner").to_path_buf();

    // VERIFY-06: Task t3, Plan Version 2; build über MCP: Test rot (b() liefert 2)
    let a3 = mit_task(a2, "t3");
    schreiben(&a3.proj, "src/a.c", &quelle_a(false, 30));
    schreiben(&a3.proj, "src/b.c", "int b(void){ return 2; }\n");
    schreiben(&a3.proj, "tests/t.c", TEST_ROT_GRUEN);
    a3.plan_fuer("t3", &info, tabelle, &proj, vec![rezept_tests(60)], 8, true);
    let antwort = bauen(&c, Some(&a3.sitzung), json!({})).await;
    println!("VERIFY-06 Antwort:\n{}", antwort.text);
    assert!(!antwort.fehler, "{}", antwort.text);
    assert!(
        antwort.text.starts_with(
            "FAIL: tests of recipe 'tests' failed (exit 1, normal), check run 1 of 8."
        ),
        "{}",
        antwort.text
    );
    assert!(
        antwort
            .text
            .contains("\n| PASS: test_a\n| tests/t.c:18: test_b: b() == 3 failed"),
        "{}",
        antwort.text
    );
    assert_eq!(
        kinder_von(&a3, "t3"),
        vec![(s("t3.pruef-1"), TaskState::Failed)]
    );
    assert_eq!(
        kinder_von(&a3, "t3.pruef-1"),
        vec![(s("t3.pruef-1.test"), TaskState::Failed)]
    );
    println!("VERIFY-06 ok: Testprogramm gebaut und im Container gestartet, rot (exit 1)");

    // VERIFY-07: Zugende mit unveränderten Dateien: keine Ziehung, die Testausgabe kommt wieder
    let t = weiter(runde(&a3).await);
    assert!(
        t.contains("unchanged since check run 1 of 8, whose tests failed"),
        "{t}"
    );
    assert!(t.contains("| tests/t.c:18: test_b"), "{t}");
    assert_eq!(kinder_von(&a3, "t3").len(), 1);
    println!("VERIFY-07 ok: Stop-Gate ohne Ziehung angehalten (Test unverändert rot)");

    // VERIFY-08: behoben; das Gate baut und testet selbst, PASS, Abschluss mit Nachweis
    schreiben(&a3.proj, "src/b.c", "int b(void){ return 3; }\n");
    let t = ende(runde(&a3).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert_eq!(
        kinder_von(&a3, "t3").last().cloned(),
        Some((s("t3.pruef-2"), TaskState::Completed))
    );
    assert_eq!(
        kinder_von(&a3, "t3.pruef-2"),
        vec![(s("t3.pruef-2.test"), TaskState::Completed)]
    );
    let (ende3, exit3, ausgabe3) = testausgabe(&a3, "t3.pruef-2");
    assert_eq!((ende3.as_str(), exit3), ("normal", 0), "{ausgabe3}");
    assert!(ausgabe3.contains("PASS: test_b"), "{ausgabe3}");
    // abgelegt ist genau das Programm dieser Ziehung
    let abgelegt = a3.tm(|tm| {
        tm.store()
            .task_events("t3.pruef-2")
            .expect("ev")
            .into_iter()
            .rfind(|e| e.kind == "sandbox.pruefling_abgelegt")
            .map(|e| serde_json::from_str::<serde_json::Value>(&e.payload).expect("json"))
            .expect("abgelegt")
    });
    let datei = DateiAblage::neu(&pruefling)
        .expect("ablage")
        .hash()
        .expect("hash");
    assert_eq!(abgelegt["sha256"], json!(datei.as_str()));
    let nachweis = nachweis_von(&a3, "t3", "t3.pruef-2");
    assert!(abschliessen_task(&a3, "t3", "t3.pruef-1:falsch").is_err());
    abschliessen_task(&a3, "t3", &nachweis).expect("Abschluss mit Test-PASS");
    println!(
        "VERIFY-08 ok: Test grün (exit 0), Abschluss mit Nachweis {nachweis}, Prüfling {}",
        datei.as_str()
    );

    // VERIFY-09 (B-7): Task t4, Wandzeit 5 s; Kindprozess, Schreiben außerhalb, Speicher und
    // Endlosschleife enden an den Grenzen, FAIL
    let a4 = mit_task(a3, "t4");
    let b7_datei = Path::new(r"C:\Users\Public\psb-b7.txt");
    let _ = std::fs::remove_file(b7_datei);
    schreiben(&a4.proj, "tests/t.c", TEST_B7);
    a4.plan_fuer("t4", &info, tabelle, &proj, vec![rezept_tests(5)], 8, true);
    let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
    println!("VERIFY-09 Antwort:\n{}", antwort.text);
    assert!(
        antwort
            .text
            .starts_with("FAIL: tests of recipe 'tests' failed (exit "),
        "{}",
        antwort.text
    );
    assert!(
        antwort.text.contains(", wandzeit), check run 1 of 8."),
        "{}",
        antwort.text
    );
    for zeile in [
        "| fopen ausserhalb: verweigert",
        "| malloc 3 GiB: NULL",
        "| Endlosschleife",
    ] {
        assert!(antwort.text.contains(zeile), "{zeile}: {}", antwort.text);
    }
    assert!(
        !antwort.text.contains("| kind"),
        "Kindprozess lief: {}",
        antwort.text
    );
    assert!(!b7_datei.exists(), "Datei ausserhalb geschrieben");
    println!("VERIFY-09 ok: B-7 Grenzen greifen (kein Kindprozess, kein Schreiben ausserhalb, Speicher, Wandzeit)");

    // VERIFY-10 (B-9): zwei Läufe; der zweite findet nichts vom ersten. Seit MA-02 zieht `build` für
    // unveränderte Dateien keinen Lauf; ein Kommentar macht jeden Stand neu.
    let neuer_stand = |n: u32| {
        schreiben(&proj, "tests/t.c", &format!("{TEST_B9}/* Stand {n} */\n"));
    };
    for k in [2, 3] {
        neuer_stand(k);
        let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
        assert!(
            antwort
                .text
                .contains(&format!("built and its tests passed (check run {k} of 8")),
            "{}",
            antwort.text
        );
        let (_, _, aus) = testausgabe(&a4, &format!("t4.pruef-{k}"));
        println!("VERIFY-10 Lauf {k}:\n{aus}");
        assert!(aus.contains("geschrieben"), "nichts geschrieben: {aus}");
        assert!(aus.contains("PASS: kein Rest"), "{aus}");
    }
    println!("VERIFY-10 ok: B-9 der zweite Lauf findet keinen Rest des ersten");

    // VERIFY-11 (B-6): Ordner des Prüflings für den Container beschreibbar oder eine Junction
    if std::env::var("PSB_VERIFY_ACL").as_deref() == Ok("ci") {
        neuer_stand(4);
        icacls(&ordner, &["/grant", "*S-1-15-2-1:(OI)(CI)M"]);
        let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
        icacls(&ordner, &["/remove:g", "*S-1-15-2-1"]);
        println!("VERIFY-11 beschreibbar:\n{}", antwort.text);
        assert!(antwort.fehler, "{}", antwort.text);
        assert!(
            antwort.text.contains("AppContainer haben Rechte"),
            "{}",
            antwort.text
        );
        assert!(
            antwort
                .text
                .contains("Check run 4 of 8 was used and did not complete."),
            "{}",
            antwort.text
        );
        let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
        assert!(
            antwort.text.contains("tests passed (check run 5 of 8"),
            "{}",
            antwort.text
        );

        neuer_stand(6);
        let echt = ordner.with_file_name("proxy-verify-pruefling-echt");
        umbenennen(&ordner, &echt);
        let mklink = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&ordner)
            .arg(&echt)
            .output()
            .expect("mklink");
        assert!(
            mklink.status.success(),
            "{}",
            String::from_utf8_lossy(&mklink.stdout)
        );
        let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
        std::fs::remove_dir(&ordner).expect("Junction entfernen");
        umbenennen(&echt, &ordner);
        println!("VERIFY-11 Junction:\n{}", antwort.text);
        assert!(antwort.fehler, "{}", antwort.text);
        assert!(antwort.text.contains("Link"), "{}", antwort.text);
        assert!(
            antwort.text.contains("Check run 6 of 8 was used"),
            "{}",
            antwort.text
        );
        let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
        assert!(
            antwort.text.contains("tests passed (check run 7 of 8"),
            "{}",
            antwort.text
        );
        println!("VERIFY-11 ok: B-6 beschreibbarer Ordner (Broker, PE-6) und Junction (Ablage) abgelehnt, danach wieder PASS");
    } else {
        println!("VERIFY-11 NICHT AUSGEFUEHRT - PSB_VERIFY_ACL nicht ci");
    }

    // VERIFY-16 (ADR-042): ein echter Absturz im Container; Windows meldet 0xC0000005
    let a4 = mit_task(a4, "t9");
    schreiben(&a4.proj, "tests/t.c", TEST_ABSTURZ);
    a4.plan_fuer("t9", &info, tabelle, &proj, vec![rezept_tests(60)], 8, true);
    let antwort = bauen(&c, Some(&a4.sitzung), json!({})).await;
    println!("VERIFY-16 Antwort:\n{}", antwort.text);
    let (ende9, exit9, ausgabe9) = testausgabe(&a4, "t9.pruef-1");
    assert_eq!(
        (ende9.as_str(), exit9),
        ("normal", 0xC000_0005),
        "{ausgabe9}"
    );
    assert!(
        antwort.text.starts_with(
            "FAIL: tests of recipe 'tests' CRASHED in test 'nullzeiger' (access violation, exit \
             0xC0000005), check run 1 of 8."
        ),
        "{}",
        antwort.text
    );
    assert!(
        antwort.text.contains("\ntests/t.c:\n") && antwort.text.contains("→    *p = 1;"),
        "{}",
        antwort.text
    );
    println!("VERIFY-16 ok: Absturz mit Art, Test und Codezeilen gemeldet");
    let a4 = clib_mit_plan_v3(a4, &c, &info, tabelle).await;

    let n = a4.tm(|tm| tm.store().verify_chain().expect("Kette"));
    println!("VERIFY-12 ok: Hash-Kette intakt ({n} Ereignisse)");

    c.cancel().await.expect("schliessen");
    drop(_p);
    let status = broker
        .beenden(Duration::from_secs(10))
        .expect("Broker beendet");
    println!("Broker beendet: {status:?}");
    println!("VERIFY-ENDE ok");
}
