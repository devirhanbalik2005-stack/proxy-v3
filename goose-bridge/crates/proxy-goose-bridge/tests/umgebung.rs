//! G-5, IK-1a: Goose übernimmt die Umgebung des Launchers.
//!
//! Eigene Testdatei mit genau einem Test: `Umgebung::anwenden` ändert die
//! Umgebung des ganzen Prozesses und darf nicht neben anderen Tests laufen.

use goose::config::paths::Paths;
use goose::config::Config;
use proxy_goose_bridge::umgebung::{Umgebung, STANDARD_KONTEXT};

#[test]
fn goose_liest_ausgabegrenze_und_eigenen_ordner() {
    let ordner = tempfile::tempdir().expect("tempdir");
    let u = Umgebung {
        goose_wurzel: ordner.path().join("goose"),
        kontext_tokens: STANDARD_KONTEXT,
    };
    std::env::set_var("GOOSE_PROVIDER", "aus-der-shell");
    std::env::set_var("GOOSE_MAX_TOOL_RESPONSE_SIZE", "999999");

    let entfernt = u.anwenden().expect("anwenden");
    assert!(
        entfernt.contains(&"GOOSE_PROVIDER".to_owned()),
        "{entfernt:?}"
    );
    assert!(std::env::var_os("GOOSE_PROVIDER").is_none());

    // Goose liest die Grenze über Config::get_param wie
    // agents/large_response_handler.rs (max_tool_response_size).
    let grenze: usize = Config::global()
        .get_param("GOOSE_MAX_TOOL_RESPONSE_SIZE")
        .expect("Ausgabegrenze");
    assert_eq!(grenze, 12_288);
    // Fremde Einstellungen aus der Shell sind weg.
    assert!(Config::global()
        .get_param::<String>("GOOSE_PROVIDER")
        .is_err());

    // Konfiguration, Daten und Plugins von Goose liegen im eigenen Ordner.
    assert_eq!(Paths::config_dir(), u.goose_wurzel.join("config"));
    assert_eq!(Paths::data_dir(), u.goose_wurzel.join("data"));
    assert!(Paths::plugins_dir().starts_with(&u.goose_wurzel));
}
