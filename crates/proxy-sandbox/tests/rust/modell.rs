//! T-1b: `rustc` hinter dem Modellbroker, nur für Tests. Der Modellbroker prüft wie der echte, was in
//! der Kette starten darf; dieses Modell legt ihre Dateien in einen leeren Ordner und ruft dort das
//! `rustc` auf, mit dem auch dieser Test gebaut ist. So sind Schalter, Reihenfolge und Meldungen schon
//! ohne Windows am echten Compiler geprüft. Container und Grenzen prüft nur die Windows-CI.
//!
//! Die Datei liegt nicht in `src`, weil dort kein Prozess starten darf (`tests/architektur.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::protokoll::{RustUmgebung, StartAuftrag};
use crate::rustpaket::RustOrt;

fn dateien_in(wurzel: &Path, ordner: &Path, aus: &mut BTreeMap<String, Vec<u8>>) {
    for e in std::fs::read_dir(ordner).expect("read_dir") {
        let p = e.expect("eintrag").path();
        if p.is_dir() {
            dateien_in(wurzel, &p, aus);
        } else {
            let name = p.strip_prefix(wurzel).expect("darunter");
            aus.insert(
                name.to_str().expect("utf8").replace('\\', "/"),
                std::fs::read(&p).expect("lesen"),
            );
        }
    }
}

/// Der Ordner der Toolchain, mit der dieser Test läuft.
pub fn sysroot() -> String {
    let aus = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .expect("rustc");
    String::from_utf8(aus.stdout)
        .expect("utf8")
        .trim()
        .to_owned()
}

/// `rustc` und sein Ordner, wie ihn die Broker-Konfiguration nennt.
pub fn ort(sysroot: &str) -> (PathBuf, RustOrt) {
    let name = if cfg!(windows) { "rustc.exe" } else { "rustc" };
    let rustc = Path::new(sysroot).join("bin").join(name);
    let ort = RustOrt::aus_rustc(rustc.to_str().expect("utf8")).expect("bin/rustc");
    (rustc, ort)
}

/// Führt einen Auftrag der Rust-Kette aus. Wie im Broker sind nur die zwei Umgebungswerte gesetzt
/// (unter Windows dazu, was ein Prozess dort braucht), und stdout und stderr kommen zusammen zurück.
pub fn rustc(
    programm: &Path,
    a: &StartAuftrag,
    umgebung: Option<&RustUmgebung>,
    dateien: &mut BTreeMap<String, Vec<u8>>,
) -> (u32, Vec<u8>) {
    let d = tempfile::tempdir().expect("tempdir");
    for (n, inhalt) in dateien.iter() {
        let p = d.path().join(n);
        std::fs::create_dir_all(p.parent().expect("ordner")).expect("ordner");
        std::fs::write(p, inhalt).expect("schreiben");
    }
    let mut c = Command::new(programm);
    c.args(&a.argv).current_dir(d.path()).env_clear();
    if let Ok(w) = std::env::var("SystemRoot") {
        c.env("SystemRoot", w);
    }
    for (n, w) in umgebung.into_iter().flat_map(RustUmgebung::werte) {
        c.env(n, w);
    }
    let aus = c.output().expect("rustc");
    dateien.clear();
    dateien_in(d.path(), d.path(), dateien);
    let code = aus.status.code().map_or(0xDEAD_0001, |c| c as u32);
    (code, [aus.stdout, aus.stderr].concat())
}
