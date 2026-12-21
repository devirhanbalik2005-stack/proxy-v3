//! `proxy-goose`: Goose-Sitzungen und Züge eines Proxy-Task (G-5, AP 4.G; siehe
//! [`proxy_goose_bridge::cli`]).
//!
//! Unter Windows startet das Programm für `zug --broker` den Broker über
//! `proxy_sandbox::launcher` (`broker_start.rs`); sonst startet es keine Prozesse (G-4).
//!
//! Die Befehle laufen in einem Arbeitsthread mit 8 MiB Stapel, nicht im Hauptthread (I-V8).

#[cfg(windows)]
mod broker_start;

/// Stapelgröße des Arbeitsthreads (8 MiB, wie `RUST_MIN_STACK` der Goose-CI).
const ARBEITSSTAPEL: usize = 8 * 1024 * 1024;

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
    drop(err);
    // Die Arbeit läuft in einem eigenen Thread mit größerem Stapel: Goose baut tiefe
    // async-Stapel, und der Hauptthread hat unter Windows nur 1 MiB (I-V8, Befund aus der
    // Windows-CI: Debug-Build lief im ersten Modellaufruf über).
    let arbeit = std::thread::Builder::new()
        .name("proxy-goose".to_owned())
        .stack_size(ARBEITSSTAPEL)
        .spawn(move || {
            let mut out = std::io::stdout().lock();
            let mut err = std::io::stderr().lock();
            #[cfg(windows)]
            let quelle = broker_start::LauncherQuelle {
                erhoeht_erlaubt_ci: false,
            };
            #[cfg(not(windows))]
            let quelle = proxy_goose_bridge::cli::OhneBroker;
            // AP 4.J-a, J-V4: Standardeingabe für die Bestätigung von `broker recover`
            let mut eingabe = std::io::stdin().lock();
            proxy_goose_bridge::cli::run_mit_eingabe(
                &args,
                &mut eingabe,
                &mut out,
                &mut err,
                &quelle,
            )
        });
    let code = match arbeit.map(|t| t.join()) {
        Ok(Ok(code)) => code,
        // Panik im Arbeitsthread: die Meldung hat Rust schon ausgegeben
        Ok(Err(_)) => 101,
        Err(e) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "error: cannot start the worker thread: {e}"
            );
            1
        }
    };
    std::process::exit(code);
}
