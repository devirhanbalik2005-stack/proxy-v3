//! `proxy-goose`: Goose-Sitzungen eines Proxy-Task (G-5, siehe [`proxy_goose_bridge::cli`]).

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
    std::process::exit(proxy_goose_bridge::cli::run(&args, &mut out, &mut err));
}
