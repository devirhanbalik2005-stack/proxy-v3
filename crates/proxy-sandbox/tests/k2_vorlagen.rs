//! AP 4.K-a, K-V2 (F-K8): Die Prüfplan-Vorlagen der Messung K2 (`bench/k2/vorlage-*.json`) sind
//! gültige Pläne der Versionen 5 und 6 (Rust, nur mit `-RustPaket`). Dass sie zu `clib` passen, prüft die CI (Job `k2-paket` und
//! VERIFY-13 bis VERIFY-18 mit echtem Broker); hier wird nichts gebaut und nichts gemessen.

use proxy_sandbox::harness::BrokerInfo;
use proxy_sandbox::protokoll::Programmname;
use proxy_sandbox::pruefplan::{
    Abdeckung, PlanSprache, PlanVorlage, PlanZiel, Pruefplan, Rezept, MAX_PLAN_BYTES,
    PLAN_VERSION_RUST, PLAN_VERSION_TESTPROGRAMME, PRUEFLING,
};

const CORE: &str = include_str!("../../../bench/k2/vorlage-core.json");
const META: &str = include_str!("../../../bench/k2/vorlage-meta.json");
const RUST: &str = include_str!("../../../bench/k2/vorlage-rust.json");
const JETZT: i64 = 1_765_400_000_000;

fn plan(text: &str) -> Pruefplan {
    assert!(text.contains("\"@ARBEITSORDNER@\""));
    let text = text.replace("@ARBEITSORDNER@", "E:\\\\K2\\\\laeufe\\\\B01-1");
    let broker = BrokerInfo {
        version: "0.6.0".into(),
        konfig_sha256: "0".repeat(64),
    };
    let programme: Vec<Programmname> = ["gcc", "cc1", "as", "ld", "rustc", PRUEFLING]
        .iter()
        .map(|p| Programmname::neu(p).expect("Name"))
        .collect();
    PlanVorlage::aus_json(&text)
        .expect("Vorlage lesbar")
        .plan(JETZT, &broker, 1, &programme)
        .expect("Plan gueltig")
}

/// Warnschalter des Projekts für GCC (`clib/cmake/ClibWarnings.cmake` am Commit des Aufgabenpakets).
const WARNUNGEN: [&str; 12] = [
    "-Wall",
    "-Wextra",
    "-Wpedantic",
    "-Wconversion",
    "-Wsign-conversion",
    "-Wshadow",
    "-Wstrict-prototypes",
    "-Wmissing-prototypes",
    "-Wcast-qual",
    "-Wformat=2",
    "-Wundef",
    "-Werror",
];

fn mit_projektwarnungen(r: &Rezept) {
    for w in WARNUNGEN {
        assert!(r.optionen.iter().any(|o| o == w), "{w} fehlt in {}", r.name);
    }
    // nichts wird wieder ausgeschaltet
    assert!(!r
        .optionen
        .iter()
        .any(|o| o.starts_with("-Wno-") || o == "-w"));
}

#[test]
fn vorlage_core_ist_ein_plan_der_version_5_mit_testlauf() {
    let p = plan(CORE);
    assert_eq!(p.version, PLAN_VERSION_TESTPROGRAMME);
    assert_eq!(p.max_laeufe, 8);
    assert_eq!(p.gueltig_bis_ms, JETZT + 24 * 60 * 60 * 1000);
    assert_eq!(p.rezepte.len(), 1);
    let r = &p.rezepte[0];
    assert_eq!(r.name, "core");
    assert_eq!((r.abbildung.len(), r.beigaben.len()), (6, 5));
    mit_projektwarnungen(r);
    // AP 4.K-d, V4: library.json und der Selbsttest des Testrahmens gehören zum Bau. MA-03: auch
    // Testdateien und Beispiele, die es bei der Freigabe noch nicht gibt
    for datei in [
        "libs/core/library.json",
        "libs/core/CMakeLists.txt",
        "schemas/categories.json",
        "docs/TECH_DEBT.md",
        "tests/framework/selftest/test_failure.c",
        "libs/core/tests/unit/test_reallocate_memory_leak.c",
        "libs/core/examples/checked_sizes.c",
        "libs/core/src/buffer.c",
    ] {
        assert_eq!(r.abdeckung(datei, false), Abdeckung::Uebersetzt, "{datei}");
    }
    // gelesen, aber hier nicht übersetzt
    assert_eq!(
        r.abdeckung("libs/core/tests/unit/hilfe.c", false),
        Abdeckung::NurGelesen
    );
    assert_eq!(r.abdeckung("libs/core/README.md", false), Abdeckung::Nicht);
    // V5: die Zahl der Läufe setzt `plan vorlegen` nach dem Arbeitsplan
    assert!(!CORE.contains("max_laeufe") && !META.contains("max_laeufe"));
    assert!(r.test.is_some());
    // jede Beigabe ist lesbar und nennt sich als Teil des Plans; keine nennt den Prüfsatz
    for b in &r.beigaben {
        assert!(b.inhalt.contains("/*"), "{}", b.name);
        assert!(!b.inhalt.contains("versteckt"), "{}", b.name);
    }
    // weit unter der Grenze der Freigabe
    assert!(p.kanonisch().len() < MAX_PLAN_BYTES / 2);
}

/// MA-03: Was der Kern zu den Testprogrammen erzeugt, im Wortlaut. bench/k2/vorlagen_pruefen.sh bildet
/// es ohne den Kern nach.
#[test]
fn erzeugte_dateien_der_vorlage_core() {
    let p = plan(CORE);
    let r = &p.rezepte[0];
    let d: Vec<(String, Vec<u8>)> = [
        "ex/allocator_basics.c",
        "fw/clib_test.c",
        "fw/selftest/test_failure.c",
        "src/status.c",
        "unit/test_status.c",
    ]
    .map(|n| (n.to_owned(), b"/* */".to_vec()))
    .to_vec();
    let (dateien, quellen) = r.auswahl(&d).expect("auswahl");
    assert_eq!(
        quellen,
        [
            "alle.c",
            "fw/clib_test.c",
            "h_register.c",
            "prog_1.c",
            "prog_2.c",
            "prog_3.c",
            "src/status.c"
        ]
    );
    let text = |dateien: &[(String, Vec<u8>)], name: &str| {
        let (_, b) = dateien.iter().find(|(n, _)| n == name).expect("Datei");
        String::from_utf8(b.clone()).expect("Text")
    };
    assert_eq!(
        text(&dateien, "programme.inc"),
        "/* test programs of this run */\n\
         PROGRAMM(1, \"allocator_basics\", \"ex/allocator_basics.c\")\n\
         PROGRAMM(2, \"test_failure\", \"fw/selftest/test_failure.c\")\n\
         PROGRAMM(3, \"test_status\", \"unit/test_status.c\")\n"
    );
    assert_eq!(
        text(&dateien, "prog_3.c"),
        "#define PROGRAMM_NR 3\n#define PROGRAMM_DATEI \"unit/test_status.c\"\n\
         #include \"huelle.h\"\n"
    );
    let (dateien, quellen) = r
        .auswahl_fuer(&d, Some("unit/test_status.c"))
        .expect("auswahl");
    assert_eq!(
        quellen,
        ["alle.c", "fw/clib_test.c", "prog_1.c", "src/status.c"]
    );
    assert_eq!(
        text(&dateien, "programme.inc"),
        "/* test programs of this run */\n#define PROGRAMM_EINZELN 1\n\
         PROGRAMM(1, \"test_status\", \"unit/test_status.c\")\n"
    );
}

/// ADR-050: Die Unit-Tests von `clib_meta` gehören zum Rezept, auch neue; jede Quelle wird übersetzt.
#[test]
fn vorlage_meta_mit_testlauf() {
    let p = plan(META);
    assert_eq!(p.version, PLAN_VERSION_TESTPROGRAMME);
    let r = &p.rezepte[0];
    assert_eq!(r.name, "meta");
    mit_projektwarnungen(r);
    assert!(r.test.is_some());
    assert_eq!(r.ziel, PlanZiel::Programm("tests.exe".into()));
    for datei in [
        "tools/clib_meta/src/main.c",
        "tools/clib_meta/src/check.c",
        "tools/clib_meta/tests/unit/test_neu.c",
    ] {
        assert_eq!(r.abdeckung(datei, false), Abdeckung::Uebersetzt, "{datei}");
    }
    // eine neue Quelle steht nicht im Rezept: gelesen, nicht übersetzt
    assert_eq!(
        r.abdeckung("tools/clib_meta/src/neu.c", false),
        Abdeckung::NurGelesen
    );
    assert_eq!(
        r.abdeckung("tools/clib_meta/tests/CMakeLists.txt", false),
        Abdeckung::Nicht
    );
    for b in &r.beigaben {
        assert!(b.inhalt.contains("/*"), "{}", b.name);
        assert!(!b.inhalt.contains("versteckt"), "{}", b.name);
    }
}

/// ADR-047: übersetzt alle Pakete unter `crates/` und deren Tests, startet nichts. Dass die
/// Referenzlösungen damit bestehen, prüft `faelle_aus_den_messungen`.
#[test]
fn vorlage_rust_uebersetzt_nur() {
    let sha = "a".repeat(64);
    assert_eq!(RUST.matches("@RUST_PAKET@").count(), 1);
    let p = plan(&RUST.replace("@RUST_PAKET@", &sha));
    assert_eq!(p.version, PLAN_VERSION_RUST);
    assert_eq!(p.gueltig_bis_ms, JETZT + 24 * 60 * 60 * 1000);
    let r = &p.rezepte[0];
    let PlanSprache::Rust(rust) = &r.sprache else {
        panic!("{:?}", r.sprache)
    };
    assert_eq!(rust.pakete, ["crates/*"]);
    assert_eq!(rust.rust_paket.as_deref(), Some(sha.as_str()));
    // wie `clippy -- -D warnings` und `unsafe_code = "forbid"` im Projekt
    assert_eq!(r.optionen, ["-Dwarnings", "-Dunsafe_code"]);
    assert!(r.test.is_none() && r.testprogramme.is_none());
    // ohne eingesetzten Hash entsteht kein Plan
    let broker = BrokerInfo {
        version: "0.6.0".into(),
        konfig_sha256: "0".repeat(64),
    };
    let rustc = [Programmname::neu("rustc").expect("Name")];
    let offen = PlanVorlage::aus_json(RUST).and_then(|v| v.plan(JETZT, &broker, 1, &rustc));
    assert!(offen.is_err());
}
