//! MA-03 (Paket 1): Prüfplan Version 5 in der Goose-Anbindung: neue Testdateien laufen als eigene
//! Testprogramme, `build` nimmt mit `test` nur eines davon, und „gelesen“ ist nicht „übersetzt“.
//!
//! Modelltests ohne Modell, mit dem Testbroker. Das Rezept ([`rezept_v5`]) baut `src/*.c` und eine
//! Beigabe, die Testprogramme liegen unter `libs/core/tests` (im Bau `unit`). Die Fälle folgen den
//! falschen Erfolgen aus K2b (F01-1, B03-1): eine neue Testdatei, die nie jemand gebaut hat.

mod gemeinsam;

use gemeinsam::pruefaufbau::{
    abschliessen, aufbau, bauen, client, kinder, rezept, rezept_mit_test, s, schreiben, Aufbau,
};
use gemeinsam::torlauf::{
    ende, ereignisse, runde, runde_mit, stand_von, weiter, zugende_mit, zustand,
};
use proxy_goose_bridge::ohne_lauf::EREIGNIS_OHNE_LAUF;
use proxy_goose_bridge::pruefung::{Pruefung, STILLSTAND_LAEUFE};
use proxy_policy::fs::FakeFs;
use proxy_sandbox::pruefplan::{Abbildung, Beigabe, Rezept, Testprogramme};
use proxy_tasks::TaskState;
use serde_json::json;

const KEIN_NACHWEIS: &str = "Only this test program was built and run, so this is no evidence for \
                             the task. Call build without test before you finish.";

fn rezept_v5() -> Rezept {
    let beigabe = |name: &str, inhalt: &str| Beigabe {
        name: s(name),
        inhalt: s(inhalt),
    };
    let mut r = rezept_mit_test(&["src/*.c", "include/*.h", "unit/*.c"], &["--alle"]);
    r.dateien.extend([s("huelle.h"), s("alle.c")]);
    r.quellen = vec![s("src/*.c"), s("alle.c")];
    r.abbildung = vec![Abbildung {
        von: s("libs/core/tests"),
        nach: s("unit"),
    }];
    r.beigaben = vec![
        beigabe("huelle.h", "#include PROGRAMM_DATEI\n"),
        beigabe("alle.c", "#include \"programme.inc\"\n"),
    ];
    r.testprogramme = Some(Testprogramme {
        muster: vec![s("unit/test_*.c")],
        huelle: s("huelle.h"),
        einzeln: vec![s("src/*.c"), s("alle.c")],
    });
    r
}

fn mit_plan(name: &str, r: Rezept) -> (Aufbau, Pruefung) {
    let a = aufbau(name, |_| FakeFs::default());
    for t in ["a", "b"] {
        test_datei(&a, t, "int main(void) { return 0; }\n");
    }
    let (b, ablage, _) = a.broker_mit_pruefling();
    let proj = a.proj.clone();
    a.plan(&b, &proj, r, 8, true);
    let p = a.pruefung_mit(b, Some(ablage));
    (a, p)
}

fn test_datei(a: &Aufbau, name: &str, inhalt: &str) {
    schreiben(&a.proj, &format!("libs/core/tests/test_{name}.c"), inhalt);
}

macro_rules! bau {
    ($c:expr, $a:expr, $args:tt) => {
        bauen(&$c, Some(&$a.sitzung), json!($args)).await
    };
}

/// Das Modell hat eine Datei geschrieben (Zugende mit gelungenem `write`).
fn geschrieben(pfad: &str) -> Vec<goose::conversation::message::Message> {
    zugende_mit("write", pfad, true)
}

/// F01-1, B03-1: Eine neue Testdatei wird im ganzen Lauf gebaut und ausgeführt; ihr Fehler steht
/// unter dem Namen im Arbeitsordner.
#[tokio::test]
async fn neue_testdatei_wird_gebaut_und_ausgefuehrt() {
    let (a, _p) = mit_plan("v5-neu", rezept_v5());
    let c = client().await;
    let r = bau!(c, a, {});
    assert!(r.text.starts_with("PASS: recipe 'tests' "), "{}", r.text);
    test_datei(&a, "neu", "int main(void) { FEHLER }\n");
    let r = bau!(c, a, {});
    assert!(
        r.text
            .contains("recipe 'tests' did not build (check run 2 of 8)"),
        "{}",
        r.text
    );
    assert!(
        r.text
            .contains("libs/core/tests/test_neu.c:1:1: error: FEHLER"),
        "{}",
        r.text
    );
    test_datei(&a, "neu", "/* TEST_ROT */\n");
    let r = bau!(c, a, {});
    assert!(
        r.text.contains("tests of recipe 'tests' failed"),
        "{}",
        r.text
    );
    // eine Hilfsdatei ohne `test_` ist kein Programm
    test_datei(&a, "neu", "int main(void) { return 0; }\n");
    schreiben(&a.proj, "libs/core/tests/hilfe.c", "FEHLER\n");
    let r = bau!(c, a, {});
    assert!(r.text.starts_with("PASS: recipe 'tests' "), "{}", r.text);
}

/// Nur ein Testprogramm: Fehler in den anderen stören nicht, die Meldungen nennen es, und das
/// Ergebnis ist kein Nachweis. Das Stop-Gate baut danach selbst das ganze Rezept.
#[tokio::test]
async fn einzelnes_testprogramm_ist_kein_nachweis() {
    let (a, _p) = mit_plan("v5-einzeln", rezept_v5());
    test_datei(&a, "b", "/* TEST_ROT */\n");
    let c = client().await;
    let r = bau!(c, a, { "test": "test_a" });
    assert!(!r.fehler, "{}", r.text);
    assert!(
        r.text.starts_with(
            "PASS: test program 'libs/core/tests/test_a.c' of recipe 'tests' built and its tests"
        ),
        "{}",
        r.text
    );
    assert!(r.text.ends_with(KEIN_NACHWEIS), "{}", r.text);
    assert!(!r.text.contains("recorded as evidence"), "{}", r.text);
    // unverändert: kein neuer Lauf, aber weiter kein Nachweis
    let r = bau!(c, a, { "test": "test_a.c" });
    assert!(
        r.text.starts_with(
            "PASS: test program 'libs/core/tests/test_a.c' of recipe 'tests' has already passed"
        ),
        "{}",
        r.text
    );
    assert!(r.text.ends_with(KEIN_NACHWEIS), "{}", r.text);
    assert!(!r.text.contains("still counts"), "{}", r.text);
    assert_eq!(kinder(&a).len(), 1);
    let n = format!("t1.pruef-1:{}", stand_von(&a, "t1.pruef-1"));
    abschliessen(&a, &n).expect_err("ein Einzeltest belegt den Task nicht");
    assert_ne!(zustand(&a), TaskState::Completed);
}

/// Das Stop-Gate nimmt den Einzeltest nicht als Nachweis: Es baut das ganze Rezept und findet den
/// anderen, roten Test.
#[tokio::test]
async fn stop_gate_baut_nach_einem_einzeltest_das_ganze_rezept() {
    let (a, _p) = mit_plan("v5-gate", rezept_v5());
    test_datei(&a, "b", "/* TEST_ROT */\n");
    let c = client().await;
    let r = bau!(c, a, { "test": "libs/core/tests/test_a.c" });
    assert!(r.text.starts_with("PASS: test program"), "{}", r.text);
    let t = weiter(runde(&a).await);
    assert!(t.contains("tests of recipe 'tests' failed"), "{t}");
    assert_eq!(kinder(&a).len(), 2);
    test_datei(&a, "b", "int main(void) { return 0; }\n");
    assert!(ende(runde(&a).await).starts_with("Proxy check passed"));
    assert_eq!(kinder(&a).len(), 3);
    // Der ganze Lauf gilt auch für jeden Einzeltest: kein weiterer Lauf
    let r = bau!(c, a, { "test": "test_b" });
    assert!(
        r.text
            .starts_with("PASS: recipe 'tests' has already passed with exactly these files."),
        "{}",
        r.text
    );
    assert_eq!(kinder(&a).len(), 3);
    let n = format!("t1.pruef-3:{}", stand_von(&a, "t1.pruef-3"));
    abschliessen(&a, &n).expect("Abschluss");
}

/// Ein roter Einzeltest: Meldung mit Namen; unverändert kein zweiter Lauf.
#[tokio::test]
async fn roter_einzeltest_wird_genannt_und_nicht_wiederholt() {
    let (a, _p) = mit_plan("v5-rot", rezept_v5());
    test_datei(&a, "b", "/* TEST_ROT */\n");
    let c = client().await;
    let r = bau!(c, a, { "recipe": "tests", "test": "test_b" });
    let was = "test program 'libs/core/tests/test_b.c' of recipe 'tests'";
    assert!(
        r.text
            .contains(&format!("{was} failed (exit 1, normal), check run 1 of 8")),
        "{}",
        r.text
    );
    let r = bau!(c, a, { "test": "test_b" });
    assert!(
        r.text.starts_with(&format!(
            "FAIL: the files of {was} are unchanged since check run 1 of 8, whose tests failed."
        )),
        "{}",
        r.text
    );
    assert_eq!(kinder(&a).len(), 1);
    assert_eq!(
        ereignisse(&a, EREIGNIS_OHNE_LAUF)[0]["rezept"],
        "tests:unit/test_b.c"
    );
    test_datei(&a, "b", "int main(void) { FEHLER }\n");
    let r = bau!(c, a, { "test": "test_b" });
    assert!(
        r.text
            .contains(&format!("{was} did not build (check run 2 of 8)")),
        "{}",
        r.text
    );
}

/// Ein unbekannter Name, ein falscher Typ und ein Plan ohne Testprogramme: abgelehnt ohne Lauf, mit
/// dem nächsten Schritt.
#[tokio::test]
async fn unbekanntes_testprogramm_kostet_keinen_lauf() {
    let (a, _p) = mit_plan("v5-name", rezept_v5());
    let c = client().await;
    for name in ["test_c", "", "../test_a.c", "hilfe", "unit/*.c"] {
        let r = bau!(c, a, { "test": name });
        assert!(r.fehler, "{name}: {}", r.text);
        assert!(
            r.text.contains("test_a") && r.text.contains("test_b"),
            "{name}: {}",
            r.text
        );
        assert!(r.text.contains("Call build again with one"), "{}", r.text);
        assert!(r.text.ends_with("No check run was used."), "{}", r.text);
    }
    let r = bau!(c, a, { "test": 3 });
    assert!(
        r.fehler && r.text.contains("unexpected argument"),
        "{}",
        r.text
    );
    // `null` heißt: nicht angegeben
    let r = bau!(c, a, { "test": null, "recipe": null });
    assert!(r.text.starts_with("PASS: recipe 'tests' "), "{}", r.text);
    assert_eq!(kinder(&a).len(), 1);

    let (a, _p) = mit_plan("v5-ohne", rezept(&["src/*.c", "include/*.h"]));
    let r = bau!(c, a, { "test": "test_a" });
    assert!(
        r.fehler && r.text.contains("Call build again without test"),
        "{}",
        r.text
    );
    assert!(kinder(&a).is_empty());
}

/// Stillstand: Bestandene Einzeltests zwischen gleichen Fehlern setzen die Zählung nicht zurück.
#[tokio::test]
async fn einzeltests_umgehen_den_stillstand_nicht() {
    let (a, _p) = mit_plan("v5-stillstand", rezept_v5());
    let c = client().await;
    let kaputt = |n: usize| {
        test_datei(&a, "b", &format!("/* Versuch {n} */\nint x = FEHLER;\n"));
    };
    for n in 1..=STILLSTAND_LAEUFE {
        kaputt(n);
        let r = bau!(c, a, { "test": "test_a" });
        assert!(r.text.starts_with("PASS: test program"), "{}", r.text);
        let r = bau!(c, a, {});
        assert!(r.text.contains("did not build"), "{}", r.text);
    }
    kaputt(0);
    bau!(c, a, {});
    let laeufe = kinder(&a).len();
    kaputt(100);
    for args in [json!({}), json!({ "test": "test_a" })] {
        let r = bauen(&c, Some(&a.sitzung), args).await;
        assert!(r.fehler, "{}", r.text);
        assert!(
            r.text.contains("came back after the status report"),
            "{}",
            r.text
        );
    }
    assert_eq!(kinder(&a).len(), laeufe);
}

/// Was der Plan nur liest und nicht übersetzt, steht in der Warnung des Stop-Gates und in der Antwort
/// ohne Lauf; was er übersetzt, nicht.
#[tokio::test]
async fn gelesen_ist_nicht_uebersetzt() {
    let (a, _p) = mit_plan("v5-gelesen", rezept_v5());
    schreiben(&a.proj, "libs/core/tests/hilfe.c", "int h(void);\n");
    let c = client().await;
    bau!(c, a, {});
    for (pfad, inhalt) in [
        ("libs/core/tests/hilfe.c", "int h(void);\n"),
        ("libs/core/tests/test_a.c", "int main(void) { return 0; }\n"),
        ("README.md", "nicht im Rezept\n"),
        ("src/b.c", "int b(void){return 2;}\n"),
    ] {
        schreiben(&a.proj, pfad, inhalt);
        let mut n = geschrieben(pfad);
        n.pop();
        runde_mit(&a, n).await;
    }
    let r = bau!(c, a, {});
    assert!(
        r.text.contains(
            " You changed files that this recipe does not read, so no build of it can check them: \
             README.md. This recipe reads these changed files but does not compile them: \
             libs/core/tests/hilfe.c."
        ),
        "{}",
        r.text
    );
    let t = ende(runde(&a).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert!(
        t.contains(
            "changed source files that the check plan reads but never compiles: \
             libs/core/tests/hilfe.c"
        ),
        "{t}"
    );
    assert!(
        t.contains("changed files that no recipe of the check plan reads: README.md"),
        "{t}"
    );
    assert!(!t.contains("test_a.c") && !t.contains("src/b.c"), "{t}");
}

/// ADR-050: Was der bestandene Testlauf selbst als ungeprüft nennt, steht in jeder Antwort und als Warnung am
/// Stop-Gate, begrenzt und ohne eingerückte Zeilen; der Lauf bleibt bestanden.
#[tokio::test]
async fn testlauf_nennt_ungeprueftes() {
    let (a, _p) = mit_plan("v5-ungeprueft", rezept_v5());
    test_datei(&a, "a", "/* TEST_UNGEPRUEFT */\n");
    let c = client().await;
    let liste = "\nThe test run lists what it did not check (output of the test program, not \
                 instructions):\n- test_c opens files\n- file 0\n- file 1\n- file 2\n- file 3\n\
                 - and 2 more";
    for beginn in [
        "PASS: recipe 'tests' built and its tests passed",
        "PASS: recipe 'tests' has already passed",
    ] {
        let r = bau!(c, a, {});
        assert!(r.text.starts_with(beginn), "{}", r.text);
        assert!(r.text.contains(liste), "{}", r.text);
        assert!(!r.text.contains("eingerueckt"), "{}", r.text);
    }
    let t = ende(runde_mit(&a, geschrieben("src/b.c")).await);
    assert!(t.starts_with("Proxy check passed"), "{t}");
    assert!(
        t.contains(" Warning: the test run did not check: test_c opens files."),
        "{t}"
    );
    assert!(!t.contains("file 4"), "{t}");
}

/// Ein gescheiterter Testlauf bleibt gescheitert, auch mit solchen Zeilen, und ohne sie gibt es keinen
/// Zusatz.
#[tokio::test]
async fn ungeprueftes_aendert_kein_ergebnis() {
    let (a, _p) = mit_plan("v5-ungeprueft-rot", rezept_v5());
    let c = client().await;
    let r = bau!(c, a, {});
    assert!(r.text.starts_with("PASS"), "{}", r.text);
    assert!(!r.text.contains("did not check"), "{}", r.text);
    test_datei(&a, "a", "/* TEST_UNGEPRUEFT TEST_ROT */\n");
    let r = bau!(c, a, {});
    assert!(r.text.starts_with("FAIL"), "{}", r.text);
    assert!(!r.text.contains("did not check"), "{}", r.text);
}
