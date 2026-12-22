//! `proxy-goose` für den Trockenlauf des Messablaufs K2 in der Windows-CI (AP 4.K-a, K-V4,
//! `tests/e2e_k2_block.rs`): dasselbe Programm mit demselben Broker-Start, nur darf der Broker mit
//! `PSB_ERHOEHT_ERLAUBT=ci` auch auf dem Runner starten, der erhöht läuft.
//!
//! Nie ausliefern: Ein Beispiel gehört zu keinem Programmpaket, `cargo build` baut es nicht, und
//! `proxy-goose` selbst setzt den Schalter nie (`proxy-sandbox/tests/architektur.rs`).

#[cfg(windows)]
#[path = "../src/broker_start.rs"]
mod broker_start;

fn main() {
    #[cfg(windows)]
    let quelle = broker_start::LauncherQuelle {
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
    };
    #[cfg(not(windows))]
    let quelle = proxy_goose_bridge::cli::OhneBroker;
    std::process::exit(proxy_goose_bridge::cli::programm(&quelle));
}
