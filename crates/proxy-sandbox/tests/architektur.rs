//! Architekturregeln des Workspace (AP 3, Paket 3, PE-4 und E-10), geprueft auf allen Plattformen.
//!
//! * Unsicherer Code nur an den zwei freigegebenen Stellen (ADR-006):
//!   `proxy-policy/src/fs.rs` und `proxy-sandbox/src/win.rs`.
//! * Prozesse startet nur `proxy-sandbox/src/launcher.rs` (der Broker); sonst kein
//!   `std::process::Command` im Produktionscode (`src/`). Tests duerfen Prozesse starten.
//! * Beide Regeln gelten auch fuer die Goose-Bridge (`goose-bridge/crates/*/src`, AP 4.C G-4,
//!   ADR-018): dort weder `unsafe` noch ein Prozessstart. Ausgenommen ist nur das
//!   Entwicklungswerkzeug `goose-bridge/holen` (ruft `git` beim Holen von Goose, gehoert nicht
//!   zum Proxy zur Laufzeit).

use std::fs;
use std::path::{Path, PathBuf};

const UNSAFE_ERLAUBT: [&str; 2] = ["proxy-policy/src/fs.rs", "proxy-sandbox/src/win.rs"];
const COMMAND_ERLAUBT: [&str; 1] = ["proxy-sandbox/src/launcher.rs"];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .to_path_buf()
}

fn rs_dateien(ordner: &Path, aus: &mut Vec<PathBuf>) {
    for e in fs::read_dir(ordner).expect("read_dir") {
        let p = e.expect("eintrag").path();
        if p.is_dir() {
            rs_dateien(&p, aus);
        } else if p.extension().is_some_and(|x| x == "rs") {
            aus.push(p);
        }
    }
}

/// Bridge-Crates (eigener Workspace neben `crates/`).
fn bridge_crates() -> PathBuf {
    crates()
        .parent()
        .expect("Repository")
        .join("goose-bridge")
        .join("crates")
}

/// Alle .rs-Dateien unter `<basis>/*/src`, als `<praefix>crate/src/...` mit `/`.
fn quellen_unter(basis: &Path, praefix: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for c in fs::read_dir(basis).expect("Crate-Ordner") {
        let src = c.expect("crate").path().join("src");
        if src.is_dir() {
            rs_dateien(&src, &mut v);
        }
    }
    v.into_iter()
        .map(|p| {
            let name = p
                .strip_prefix(basis)
                .expect("unter dem Crate-Ordner")
                .to_string_lossy()
                .replace('\\', "/");
            (
                format!("{praefix}{name}"),
                fs::read_to_string(&p).expect("lesen"),
            )
        })
        .collect()
}

/// Alle .rs-Dateien unter `crates/*/src` (als `crate/src/...`) und
/// `goose-bridge/crates/*/src` (als `goose-bridge/crate/src/...`).
fn quellen() -> Vec<(String, String)> {
    let kern = quellen_unter(&crates(), "");
    assert!(
        kern.len() > 10,
        "zu wenige Quellen gefunden: {}",
        kern.len()
    );
    let bridge = quellen_unter(&bridge_crates(), "goose-bridge/");
    assert!(
        bridge.len() >= 3,
        "zu wenige Bridge-Quellen gefunden: {}",
        bridge.len()
    );
    kern.into_iter().chain(bridge).collect()
}

/// Code ohne Zeilenkommentare (`//`, `///`, `//!`). Reicht hier: die gesuchten Woerter stehen in
/// keinem Textliteral des Workspace.
fn code(text: &str) -> String {
    text.lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn enthaelt_unsafe(c: &str) -> bool {
    let w: Vec<&str> = c
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|s| !s.is_empty())
        .collect();
    w.iter()
        .any(|&x| x == "unsafe" || x == "unsafe_code" && c.contains("allow(unsafe_code)"))
}

#[test]
fn unsafe_nur_an_freigegebenen_stellen() {
    let mut gefunden = Vec::new();
    for (name, text) in quellen() {
        let c = code(&text);
        if enthaelt_unsafe(&c) {
            gefunden.push(name.clone());
            assert!(
                UNSAFE_ERLAUBT.contains(&name.as_str()),
                "unsafe ausserhalb der freigegebenen Stellen: {name}"
            );
        }
    }
    gefunden.sort();
    assert_eq!(gefunden, UNSAFE_ERLAUBT, "beide Stellen sind bekannt");
}

#[test]
fn jeder_unsafe_block_hat_einen_safety_kommentar() {
    for (name, text) in quellen() {
        if !UNSAFE_ERLAUBT.contains(&name.as_str()) {
            continue;
        }
        let zeilen: Vec<&str> = text.lines().collect();
        for (i, z) in zeilen.iter().enumerate() {
            if code(z).contains("unsafe {") || code(z).contains("unsafe fn") {
                let davor = zeilen[i.saturating_sub(4)..i].join("\n");
                assert!(
                    davor.contains("SAFETY") || z.contains("SAFETY"),
                    "{name}:{}: unsafe ohne SAFETY-Kommentar",
                    i + 1
                );
            }
        }
    }
}

#[test]
fn prozesse_startet_nur_der_launcher() {
    for (name, text) in quellen() {
        let c = code(&text);
        let startet = c.contains("process::Command")
            || c.contains("Command::new")
            || c.contains("CreateProcess")
            || c.contains("ShellExecute");
        if startet {
            assert!(
                COMMAND_ERLAUBT.contains(&name.as_str()),
                "Prozessstart ausserhalb des Launchers: {name}"
            );
        }
    }
}

#[test]
fn bridge_verbietet_unsafe_im_workspace() {
    let toml = fs::read_to_string(
        bridge_crates()
            .parent()
            .expect("goose-bridge")
            .join("Cargo.toml"),
    )
    .expect("goose-bridge/Cargo.toml");
    assert!(toml.contains("unsafe_code = \"forbid\""));
    let namen: Vec<String> = quellen()
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with("goose-bridge/"))
        .collect();
    assert!(
        namen.contains(&"goose-bridge/proxy-goose-bridge/src/inspector.rs".to_owned()),
        "{namen:?}"
    );
}

#[test]
fn launcher_und_win_nur_fuer_windows() {
    let lib = fs::read_to_string(crates().join("proxy-sandbox/src/lib.rs")).expect("lib.rs");
    let c = code(&lib);
    assert!(
        c.contains("#[cfg(windows)]\nmod win;"),
        "win nur unter Windows und privat"
    );
    assert!(c.contains("#[cfg(windows)]\npub mod launcher;"));
}
