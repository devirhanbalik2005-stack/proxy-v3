//! Architekturregeln des Workspace (AP 3, Paket 3, PE-4 und E-10), geprueft auf allen Plattformen.
//!
//! * Unsicherer Code nur an den zwei freigegebenen Stellen (ADR-006):
//!   `proxy-policy/src/fs.rs` und `proxy-sandbox/src/win.rs`.
//! * Prozesse startet nur `proxy-sandbox/src/launcher.rs` (der Broker); sonst kein
//!   `std::process::Command` im Produktionscode (`src/`). Tests duerfen Prozesse starten.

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

/// Alle .rs-Dateien unter `crates/*/src`, als `crate/src/...` mit `/`.
fn quellen() -> Vec<(String, String)> {
    let basis = crates();
    let mut v = Vec::new();
    for c in fs::read_dir(&basis).expect("crates/") {
        let src = c.expect("crate").path().join("src");
        if src.is_dir() {
            rs_dateien(&src, &mut v);
        }
    }
    assert!(v.len() > 10, "zu wenige Quellen gefunden: {}", v.len());
    v.into_iter()
        .map(|p| {
            let name = p
                .strip_prefix(&basis)
                .expect("unter crates/")
                .to_string_lossy()
                .replace('\\', "/");
            (name, fs::read_to_string(&p).expect("lesen"))
        })
        .collect()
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
fn launcher_und_win_nur_fuer_windows() {
    let lib = fs::read_to_string(crates().join("proxy-sandbox/src/lib.rs")).expect("lib.rs");
    let c = code(&lib);
    assert!(
        c.contains("#[cfg(windows)]\nmod win;"),
        "win nur unter Windows und privat"
    );
    assert!(c.contains("#[cfg(windows)]\npub mod launcher;"));
}
