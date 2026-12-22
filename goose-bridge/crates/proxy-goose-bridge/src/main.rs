//! `proxy-goose`: Goose-Sitzungen und Züge eines Proxy-Task (G-5, AP 4.G; siehe
//! [`proxy_goose_bridge::cli`]).
//!
//! Unter Windows startet das Programm für `zug --broker` den Broker über
//! `proxy_sandbox::launcher` (`broker_start.rs`); sonst startet es keine Prozesse (G-4).
//!
//! Umgebung, Arbeitsthread und Standardeingabe: [`proxy_goose_bridge::cli::programm`].

#[cfg(windows)]
mod broker_start;

fn main() {
    #[cfg(windows)]
    let quelle = broker_start::LauncherQuelle {
        erhoeht_erlaubt_ci: false,
    };
    #[cfg(not(windows))]
    let quelle = proxy_goose_bridge::cli::OhneBroker;
    std::process::exit(proxy_goose_bridge::cli::programm(&quelle));
}
