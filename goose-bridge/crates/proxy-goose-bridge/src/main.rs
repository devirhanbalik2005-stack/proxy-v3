//! `proxy-goose`: Goose-Sitzungen und Züge eines Proxy-Task (G-5, AP 4.G; siehe
//! [`proxy_goose_bridge::cli`]).
//!
//! Unter Windows startet das Programm für `zug --broker` den Broker über
//! `proxy_sandbox::launcher` (`broker_start.rs`); sonst startet es keine Prozesse (G-4).

#[cfg(windows)]
mod broker_start;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut err = std::io::stderr().lock();
    // Vor allem anderen, solange nur dieser Thread läuft: Umgebung für Goose
    // (eigener Goose-Ordner, Ausgabegrenze IK-1a, fremde GOOSE_* entfernt).
    match proxy_goose_bridge::cli::umgebung_fuer(&args)
        .and_then(|u| u.map(|u| u.anwenden()).transpose())
    {
        Ok(_) => {}
        Err(e) => {
            use std::io::Write;
            let _ = writeln!(err, "error: {e}");
            std::process::exit(1);
        }
    }
    let mut out = std::io::stdout().lock();
    #[cfg(windows)]
    let quelle = broker_start::LauncherQuelle {
        erhoeht_erlaubt_ci: false,
    };
    #[cfg(not(windows))]
    let quelle = proxy_goose_bridge::cli::OhneBroker;
    std::process::exit(proxy_goose_bridge::cli::run_mit(
        &args, &mut out, &mut err, &quelle,
    ));
}
