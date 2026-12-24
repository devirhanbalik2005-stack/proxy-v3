//! AP 4.K-a, K-V2 (F-K8): Die Prüfplan-Vorlagen der Messung K2 (`bench/k2/vorlage-*.json`) sind
//! gültige Pläne der Versionen 4 und 3. Dass sie zu `clib` passen, prüft die CI (Job `k2-paket` und
//! VERIFY-13 bis VERIFY-15 mit echtem Broker); hier wird nichts gebaut und nichts gemessen.

use proxy_sandbox::harness::BrokerInfo;
use proxy_sandbox::protokoll::Programmname;
use proxy_sandbox::pruefplan::{
    PlanVorlage, PlanZiel, Pruefplan, MAX_PLAN_BYTES, PLAN_VERSION_ABBILDUNG,
    PLAN_VERSION_EINZELDATEI, PRUEFLING,
};

const CORE: &str = include_str!("../../../bench/k2/vorlage-core.json");
const META: &str = include_str!("../../../bench/k2/vorlage-meta.json");
const JETZT: i64 = 1_765_400_000_000;

fn plan(text: &str) -> Pruefplan {
    assert!(text.contains("\"@ARBEITSORDNER@\""));
    let text = text.replace("@ARBEITSORDNER@", "E:\\\\K2\\\\laeufe\\\\B01-1");
    let broker = BrokerInfo {
        version: "0.5.0".into(),
        konfig_sha256: "0".repeat(64),
    };
    let programme: Vec<Programmname> = ["gcc", "cc1", "as", "ld", PRUEFLING]
        .iter()
        .map(|p| Programmname::neu(p).expect("Name"))
        .collect();
    PlanVorlage::aus_json(&text)
        .expect("Vorlage lesbar")
        .plan(JETZT, &broker, 1, &programme)
        .expect("Plan gueltig")
}

#[test]
fn vorlage_core_ist_ein_plan_der_version_4_mit_testlauf() {
    let p = plan(CORE);
    assert_eq!(p.version, PLAN_VERSION_EINZELDATEI);
    assert_eq!(p.max_laeufe, 8);
    assert_eq!(p.gueltig_bis_ms, JETZT + 24 * 60 * 60 * 1000);
    assert_eq!(p.rezepte.len(), 1);
    let r = &p.rezepte[0];
    assert_eq!(r.name, "core");
    assert_eq!((r.abbildung.len(), r.beigaben.len()), (6, 15));
    // AP 4.K-d, V4: library.json und der Selbsttest des Testrahmens gehören zum Bau
    for datei in [
        "libs/core/library.json",
        "tests/framework/selftest/test_failure.c",
    ] {
        assert!(r.deckt_pfad(datei, false), "{datei}");
    }
    assert!(!r.deckt_pfad("libs/core/README.md", false));
    // V5: die Zahl der Läufe setzt `plan vorlegen` nach dem Arbeitsplan
    assert!(!CORE.contains("max_laeufe") && !META.contains("max_laeufe"));
    assert!(r.test.is_some());
    // jede Beigabe ist lesbar und nennt sich als Teil des Plans; keine nennt den Prüfsatz
    for b in &r.beigaben {
        assert!(b.inhalt.contains("/*"), "{}", b.name);
        assert!(!b.inhalt.contains("versteckt"), "{}", b.name);
    }
    // weit unter der Grenze der Freigabe
    assert!(p.kanonisch().len() < MAX_PLAN_BYTES / 4);
}

#[test]
fn vorlage_meta_baut_nur() {
    let p = plan(META);
    assert_eq!(p.version, PLAN_VERSION_ABBILDUNG);
    let r = &p.rezepte[0];
    assert_eq!(r.name, "meta");
    assert!(r.beigaben.is_empty() && r.test.is_none());
    assert_eq!(r.ziel, PlanZiel::Programm("clib_meta.exe".into()));
}
