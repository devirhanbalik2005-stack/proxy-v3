//! AP 4.F, F-V4, D-F7: Die Hinweise aus der Registry gehen als Anweisung von `proxy_knowledge` an
//! Goose (Systemprompt). Eigenes Testprogramm: Die Anweisung hängt von allen angemeldeten Diensten
//! des Prozesses ab, andere Tests liefen sonst gleichzeitig mit anderen Registries.

mod gemeinsam;

use std::path::Path;

use gemeinsam::pruefaufbau::{aufbau, client_von, real};
use proxy_goose_bridge::lesewerkzeuge::{INDEX, WISSEN};
use proxy_goose_bridge::umgebung::STANDARD_KONTEXT;
use proxy_policy::fs::RealFs;

#[tokio::test]
async fn anweisung_mit_hinweisen_der_registry() {
    let a = aufbau("wissen-anweisung", |_| RealFs);
    let quelle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../crates/proxy-knowledge/tests/daten/sort_v3.json");
    let ziel = real(a.proj.parent().expect("Ordner")).join("sort_v3.json");
    std::fs::copy(quelle, &ziel).expect("kopieren");
    let reg = proxy_knowledge::Registry::laden(&ziel.to_string_lossy()).expect("registry");
    let erwartet = proxy_knowledge::hinweise::hinweise(&reg);

    {
        let _w = a
            .bridge
            .lesewerkzeuge(Some(&ziel.to_string_lossy()), STANDARD_KONTEXT)
            .expect("lesewerkzeuge");
        let c = client_von(WISSEN).await;
        let anweisung = c
            .peer_info()
            .and_then(|i| i.instructions.clone())
            .expect("Anweisung");
        assert!(anweisung.starts_with(&erwartet), "{anweisung}");
        assert!(anweisung.contains("DO NOT USE"), "{anweisung}");
        assert!(anweisung.ends_with("Never use a function marked DO NOT USE; use its replacement."));
        // proxy_index nennt die Registry nicht
        let c = client_von(INDEX).await;
        let anweisung = c
            .peer_info()
            .and_then(|i| i.instructions.clone())
            .expect("Anweisung");
        assert!(!anweisung.contains("clib"), "{anweisung}");
    }
    // Dienst beendet: allgemeine Anweisung ohne Registry
    let c = client_von(WISSEN).await;
    let anweisung = c
        .peer_info()
        .and_then(|i| i.instructions.clone())
        .expect("Anweisung");
    assert!(
        anweisung.starts_with("proxy_knowledge looks up the functions"),
        "{anweisung}"
    );
}
