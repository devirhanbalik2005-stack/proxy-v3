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
//! * AP 4.G (D-G5, G-4 praezisiert): Die Bridge-Bibliothek startet keine Prozesse. Nur das
//!   Programm `proxy-goose` startet den Broker, und nur ueber `proxy_sandbox::launcher`
//!   (`src/main.rs` bindet `src/broker_start.rs` unter Windows ein, die Bibliothek nie). Der
//!   Schalter `erhoeht_erlaubt_ci` (erhoehter Runner der CI) ist im Produktionscode nie gesetzt.
//! * AP 4.H (H-V3, D-H2): Die Context Engine `proxy-context` ist reine Logik: im Produktionscode
//!   weder Datei- noch Netz-, Prozess- oder Umgebungszugriff, kein Event Store; ihre
//!   Abhaengigkeiten sind nur `proxy-index` (Darstellung als Daten), `sha2` und `thiserror`.
//! * AP 4.J-a (J-V4, KJ-4.6): Die Recovery per Befehl startet den Broker nur ueber den einen Weg
//!   in `broker_start.rs`; entscheiden darf in `cli/broker.rs` nur ein Mensch. AP 4.K-a: das erste
//!   Journal, der Start ohne Prüfplan und ein neuer Event Store haben je eine Stelle.
//! * AP 4.I (I-V2, D-I4): Das Planformat `proxy-plan` ist reine Logik: kein Datei-, Netz-,
//!   Prozess- oder Umgebungszugriff; aus `proxy-store` nur `canonical_json` (kein Event Store);
//!   Abhaengigkeiten nur `proxy-store`, `serde_json`, `sha2` und `thiserror`.
//! * AP 4.L: `proxy-diagnostics` beobachtet nur: kein Prozess, kein Netz, kein Schreiben in den
//!   Event Store, keine Entscheidung; die Messpunkte der Bridge (`spur.rs`) veraendern keine Aufgabe.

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

/// Dateien der Bridge, die `proxy_sandbox::launcher` verwenden duerfen (nur das Programm).
const LAUNCHER_IN_DER_BRIDGE: [&str; 2] = [
    "goose-bridge/proxy-goose-bridge/src/main.rs",
    "goose-bridge/proxy-goose-bridge/src/broker_start.rs",
];

#[test]
fn bridge_startet_den_broker_nur_im_programm() {
    let alle = quellen();
    let mut verwendet = Vec::new();
    for (name, text) in &alle {
        let c = code(text);
        if name.starts_with("goose-bridge/") && c.contains("launcher") {
            assert!(
                LAUNCHER_IN_DER_BRIDGE.contains(&name.as_str()),
                "launcher ausserhalb des Programms proxy-goose: {name}"
            );
            verwendet.push(name.clone());
        }
        // Nie im Produktionscode gesetzt; die Variable fuer den Broker setzt nur der Launcher
        // aus dem Schalter (und entfernt sie sonst).
        assert!(
            !c.contains("erhoeht_erlaubt_ci: true"),
            "erhoeht_erlaubt_ci im Produktionscode gesetzt: {name}"
        );
        assert!(
            !c.contains("PSB_ERHOEHT_ERLAUBT") || COMMAND_ERLAUBT.contains(&name.as_str()),
            "PSB_ERHOEHT_ERLAUBT ausserhalb des Launchers: {name}"
        );
    }
    assert_eq!(
        verwendet,
        ["goose-bridge/proxy-goose-bridge/src/broker_start.rs"],
        "nur broker_start.rs verwendet den Launcher"
    );
    let text_von = |n: &str| {
        &alle
            .iter()
            .find(|(name, _)| name == n)
            .unwrap_or_else(|| panic!("{n} fehlt"))
            .1
    };
    // Die Bibliothek bindet broker_start nicht ein; das Programm nur unter Windows und setzt den
    // Schalter der CI nicht.
    let lib = code(text_von("goose-bridge/proxy-goose-bridge/src/lib.rs"));
    assert!(
        !lib.contains("broker_start"),
        "lib.rs bindet broker_start ein"
    );
    let main = code(text_von("goose-bridge/proxy-goose-bridge/src/main.rs"));
    assert!(
        main.contains("#[cfg(windows)]\nmod broker_start;"),
        "{main}"
    );
    assert!(main.contains("erhoeht_erlaubt_ci: false"), "{main}");
    assert_eq!(
        alle.iter()
            .filter(|(_, t)| code(t).contains("mod broker_start"))
            .count(),
        1,
        "broker_start nur in main.rs eingebunden"
    );
    // AP 4.K-a, K-V4: Das einzige Beispiel ist das Programm fuer den Trockenlauf in der CI; den
    // Schalter nimmt es aus der Umgebung des Runners, nie fest.
    let beispiele = bridge_crates().join("proxy-goose-bridge").join("examples");
    let namen: Vec<_> = std::fs::read_dir(&beispiele)
        .expect("examples")
        .map(|e| e.expect("eintrag").file_name().into_string().expect("name"))
        .collect();
    assert_eq!(namen, ["proxy-goose-ci.rs"]);
    let ci = std::fs::read_to_string(beispiele.join(&namen[0])).expect("beispiel");
    assert!(
        ci.contains(
            "erhoeht_erlaubt_ci: std::env::var(\"PSB_ERHOEHT_ERLAUBT\").as_deref() == Ok(\"ci\")"
        ),
        "{ci}"
    );
}

/// AP 4.J-a, J-V4, KJ-4.6: Die Recovery per Befehl (`proxy-goose broker`) startet den Broker auf
/// demselben einzigen Weg wie `zug` und `schritt` (`LauncherQuelle::broker_starten`, genau ein
/// `Broker::starten`), die Befehle selbst starten nichts, und nur ein Mensch entscheidet: in
/// `cli/broker.rs` jede Entscheidung mit `Principal::User`, die Bibliothek
/// (`wiederaufnahme.rs`) entscheidet nie.
#[test]
fn bridge_recovery_ueber_einen_start_und_nur_mit_menschen() {
    let alle = quellen();
    let text_von = |n: &str| {
        code(
            &alle
                .iter()
                .find(|(name, _)| name == n)
                .unwrap_or_else(|| panic!("{n} fehlt"))
                .1,
        )
    };
    let start = text_von("goose-bridge/proxy-goose-bridge/src/broker_start.rs");
    assert_eq!(start.matches("Broker::starten(").count(), 1, "{start}");
    assert_eq!(start.matches("self.broker_starten(").count(), 2, "{start}");
    let befehle = text_von("goose-bridge/proxy-goose-bridge/src/cli/broker.rs");
    for verboten in ["launcher", "Command", "Broker::starten", "erhoeht"] {
        assert!(!befehle.contains(verboten), "cli/broker.rs: {verboten}");
    }
    let entscheidungen: Vec<&str> = befehle
        .match_indices(".decide(")
        .map(|(i, _)| &befehle[i..(i + 80).min(befehle.len())])
        .collect();
    assert!(!entscheidungen.is_empty());
    for e in entscheidungen {
        assert!(
            e.contains("&Principal::User("),
            "Entscheidung ohne Menschen: {e}"
        );
    }
    let bibliothek = text_von("goose-bridge/proxy-goose-bridge/src/wiederaufnahme.rs");
    assert!(
        !bibliothek.contains(".decide("),
        "die Bibliothek entscheidet nie"
    );
    assert!(!bibliothek.contains("Broker::starten") && !bibliothek.contains("launcher"));
}

/// AP 4.K-a, K-V3 (F-K3 bis F-K5, AK-14): Journal-Genesis, Start ohne Prüfplan und ein neuer Event
/// Store haben je genau eine Stelle in der Bridge; über den Start ohne Prüfplan entscheidet nur ein
/// Mensch.
#[test]
fn bridge_neue_freigaben_nur_an_einer_stelle() {
    let alle: Vec<(String, String)> = quellen()
        .into_iter()
        .filter(|(n, _)| n.starts_with("goose-bridge/"))
        .map(|(n, t)| (n, code(&t)))
        .collect();
    let mit = |was: &str| -> Vec<(&str, usize)> {
        alle.iter()
            .filter(|(_, t)| t.contains(was))
            .map(|(n, t)| (n.as_str(), t.matches(was).count()))
            .collect()
    };
    const SRC: &str = "goose-bridge/proxy-goose-bridge/src/";
    let broker = format!("{SRC}cli/broker.rs");
    let start = format!("{SRC}ohne_pruefplan.rs");
    let cli = format!("{SRC}cli.rs");
    assert_eq!(mit("JournalGenesis"), [(broker.as_str(), 1)]);
    assert_eq!(mit("journal_anlegen("), [(broker.as_str(), 1)]);
    assert_eq!(mit("request_unchecked_start("), [(start.as_str(), 1)]);
    assert_eq!(mit("ablage::anlegen("), [(cli.as_str(), 1)]);
    let (_, text) = alle.iter().find(|(n, _)| *n == start).expect("Modul");
    let i = text.find(".decide(").expect("Entscheidung");
    assert_eq!(text.matches(".decide(").count(), 1);
    assert!(
        text[i..].starts_with(".decide(a.id, true, &Principal::User(von.to_owned()))"),
        "{}",
        &text[i..(i + 80).min(text.len())]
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

/// Das Modell des Brokers (Feature `testbroker`, AP 4.E V-4) gibt es nur in Tests: Definiert wird
/// es nur in `proxy-sandbox` (Abschnitt `[features]`), eingeschaltet nur unter
/// `[dev-dependencies]`, nie unter `[dependencies]` oder `[workspace.dependencies]`.
#[test]
fn testbroker_nur_als_dev_dependency() {
    let repo = crates().parent().expect("Repository").to_path_buf();
    let mut tomls = vec![
        repo.join("Cargo.toml"),
        repo.join("goose-bridge/Cargo.toml"),
    ];
    for basis in [crates(), bridge_crates()] {
        for c in fs::read_dir(&basis).expect("Crate-Ordner") {
            let t = c.expect("crate").path().join("Cargo.toml");
            if t.is_file() {
                tomls.push(t);
            }
        }
    }
    let mut definiert = 0;
    for pfad in &tomls {
        let text = fs::read_to_string(pfad).expect("Cargo.toml");
        let name = pfad.to_string_lossy().replace('\\', "/");
        let mut abschnitt = String::new();
        for (i, zeile) in text.lines().enumerate() {
            let z = zeile.split('#').next().unwrap_or_default().trim();
            if z.starts_with('[') {
                abschnitt = z.to_owned();
                continue;
            }
            if !z.contains("testbroker") {
                continue;
            }
            let erlaubt = abschnitt.contains("dev-dependencies")
                || (abschnitt == "[features]" && name.ends_with("crates/proxy-sandbox/Cargo.toml"));
            assert!(
                erlaubt,
                "{name}:{}: testbroker in {abschnitt} (nur dev-dependencies)",
                i + 1
            );
            if abschnitt == "[features]" {
                definiert += 1;
            }
        }
    }
    assert_eq!(
        definiert, 1,
        "Feature testbroker in proxy-sandbox definiert"
    );
}

/// AP 4.H, H-V3: `proxy-context` liest weder Dateien noch den Event Store und greift nicht aufs
/// Netz zu; die Bridge reicht fertige Daten herein.
#[test]
fn context_engine_ohne_datei_netz_und_store() {
    let quellen: Vec<(String, String)> = quellen()
        .into_iter()
        .filter(|(n, _)| n.starts_with("proxy-context/src/"))
        .collect();
    assert!(
        quellen.len() >= 3,
        "proxy-context/src fehlt: {}",
        quellen.len()
    );
    let verboten = [
        "std::fs",
        "fs::",
        "File::",
        "OpenOptions",
        "std::net",
        "TcpStream",
        "UdpSocket",
        "std::process",
        "std::env",
        "env::var",
        "proxy_store",
        "proxy_policy::fs",
        "open_regular_file",
        "Arbeitsordner",
        "lesen(",
        "suchen(",
    ];
    for (name, text) in quellen {
        let c = code(&text);
        for v in verboten {
            assert!(!c.contains(v), "{name} enthaelt {v:?}");
        }
    }
    assert_eq!(
        abhaengigkeiten("proxy-context"),
        ["proxy-index", "sha2", "thiserror"]
    );
}

/// Abhaengigkeiten unter `[dependencies]` eines Kern-Crate.
fn abhaengigkeiten(crate_name: &str) -> Vec<String> {
    let manifest =
        fs::read_to_string(crates().join(crate_name).join("Cargo.toml")).expect("Cargo.toml");
    let mut abschnitt = String::new();
    let mut abhaengig = Vec::new();
    for zeile in manifest.lines().map(str::trim) {
        if zeile.starts_with('[') {
            abschnitt = zeile.to_owned();
        } else if abschnitt == "[dependencies]" && !zeile.is_empty() {
            abhaengig.push(zeile.split(['.', ' ', '=']).next().unwrap_or("").to_owned());
        }
    }
    abhaengig
}

/// AP 4.I, I-V2: `proxy-plan` prueft und hasht Plaene, ohne Dateien, Netz, Prozesse, Umgebung
/// oder Event Store; aus `proxy-store` nur die kanonische Form.
#[test]
fn planformat_ohne_datei_netz_und_store() {
    let quellen: Vec<(String, String)> = quellen()
        .into_iter()
        .filter(|(n, _)| n.starts_with("proxy-plan/src/"))
        .collect();
    assert!(
        quellen.len() >= 4,
        "proxy-plan/src fehlt: {}",
        quellen.len()
    );
    let verboten = [
        "std::fs",
        "fs::",
        "File::",
        "OpenOptions",
        "std::net",
        "TcpStream",
        "UdpSocket",
        "std::process",
        "std::env",
        "env::var",
        "rusqlite",
        "Store::",
        "proxy_tasks",
        "proxy_policy",
    ];
    for (name, text) in quellen {
        let c = code(&text);
        for v in verboten {
            assert!(!c.contains(v), "{name} enthaelt {v:?}");
        }
        for (i, _) in c.match_indices("proxy_store") {
            assert!(
                c[i..].starts_with("proxy_store::canonical_json"),
                "{name}: proxy_store nur fuer canonical_json"
            );
        }
    }
    assert_eq!(
        abhaengigkeiten("proxy-plan"),
        ["proxy-store", "serde_json", "sha2", "thiserror"]
    );
}

/// AP 4.J-b, KJ-7.8: Das Format eines Memory-Eintrags (`proxy-knowledge/src/gedaechtnis.rs`) ist reine
/// Logik: keine Dateien, kein Netz, keine Prozesse, kein Event Store. Aus `proxy-store` nutzt es
/// nur `canonical_json`. Es kennt keinen Weg, etwas zu speichern; schreiben kann nur die Bridge
/// (System und Befehl des Menschen).
#[test]
fn memory_format_ist_reine_logik() {
    let (name, text) = quellen()
        .into_iter()
        .find(|(n, _)| n == "proxy-knowledge/src/gedaechtnis.rs")
        .expect("proxy-knowledge/src/gedaechtnis.rs fehlt");
    let c = code(&text);
    for v in [
        "std::fs",
        "fs::",
        "File::",
        "OpenOptions",
        "std::net",
        "TcpStream",
        "UdpSocket",
        "std::process",
        "std::env",
        "env::var",
        "rusqlite",
        "Store::",
        "record_goose",
        "proxy_tasks",
        "proxy_policy",
        "proxy_index",
        "proxy_sandbox",
    ] {
        assert!(!c.contains(v), "{name} enthaelt {v:?}");
    }
    for (i, _) in c.match_indices("proxy_store") {
        assert!(
            c[i..].starts_with("proxy_store::canonical_json"),
            "{name}: proxy_store nur fuer canonical_json"
        );
    }
}

/// AP 4.L: Die Diagnose beobachtet nur. `proxy-diagnostics` kennt weder Tasks noch Richtlinie,
/// Sandbox oder Bridge, oeffnet den Event Store hoechstens lesend und startet weder Prozesse noch
/// Netzverbindungen. Dateien schreibt es nur an drei Stellen (Spur, Inhalte, Bericht).
#[test]
fn diagnose_beobachtet_nur() {
    let quellen: Vec<(String, String)> = quellen()
        .into_iter()
        .filter(|(n, _)| n.starts_with("proxy-diagnostics/src/"))
        .map(|(n, t)| {
            // Tests am Ende der Datei legen eigene Event Stores an
            let ohne_tests = t.split("#[cfg(test)]").next().unwrap_or_default();
            (n, code(ohne_tests))
        })
        .collect();
    assert!(quellen.len() >= 10, "proxy-diagnostics/src fehlt");
    let verboten = [
        "std::net",
        "TcpStream",
        "TcpListener",
        "UdpSocket",
        "process::Command",
        "process::exit",
        "env::var",
        "env::args",
        "env::set_",
        "Store::open(",
        "open_with_clock",
        "NewEvent",
        "transaction",
        "migrate_component",
        "Connection::open",
        ".execute",
        "INSERT ",
        "UPDATE ",
        "DELETE ",
        "remove_file",
        "remove_dir",
    ];
    const SCHREIBEN: [&str; 3] = [
        "proxy-diagnostics/src/schreiber.rs",
        "proxy-diagnostics/src/inhalte.rs",
        "proxy-diagnostics/src/bericht.rs",
    ];
    for (name, c) in &quellen {
        for v in verboten {
            assert!(!c.contains(v), "{name} enthaelt {v:?}");
        }
        for v in ["OpenOptions", "fs::write", "File::create", "create_dir"] {
            assert!(
                !c.contains(v) || SCHREIBEN.contains(&name.as_str()),
                "{name} schreibt Dateien ({v})"
            );
        }
    }
    assert_eq!(
        abhaengigkeiten("proxy-diagnostics"),
        [
            "proxy-store",
            "rusqlite",
            "serde",
            "serde_json",
            "sha2",
            "toml"
        ]
    );
}

/// AP 4.L, L-3: Das Messprogramm `ressourcen/` liest nur. Es startet und beendet nichts, kennt kein
/// Netz und keine Rechte, oeffnet fremde Prozesse nur zum Lesen ihrer Zaehler, laedt nur die
/// Bibliothek des Grafiktreibers und schreibt nur ueber `rm_datei_neu` (nie ueber Vorhandenes).
#[test]
fn messprogramm_liest_nur() {
    let ordner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ressourcen/src");
    let mut dateien = 0;
    for e in std::fs::read_dir(ordner).expect("ressourcen/src fehlt") {
        let pfad = e.expect("Eintrag").path();
        let name = pfad.file_name().expect("Name").to_string_lossy();
        let c = std::fs::read_to_string(&pfad).expect("Quelle");
        dateien += 1;
        for v in [
            "CreateProcess",
            "ShellExecute",
            "WinExec",
            "TerminateProcess",
            "WriteProcessMemory",
            "CreateRemoteThread",
            "AdjustTokenPrivileges",
            "RegSet",
            "RegCreate",
            "DeleteFile",
            "popen(",
            "system(\"",
            "fork(",
            "exec",
            "posix_spawn",
            "kill(",
            "ptrace",
            "setuid",
            "unlink(",
            "remove(",
            "rename(",
            "socket(",
            "connect(",
            "getenv",
            "environ",
            "cmdline",
            "KEY_",
        ] {
            assert!(!c.contains(v), "{name} enthaelt {v:?}");
        }
        for (v, wie_oft) in [
            (
                "OpenProcess(",
                "OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE,",
            ),
            ("O_CREAT", "O_CREAT | O_EXCL"),
            (
                "GENERIC_WRITE",
                "GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_NEW",
            ),
        ] {
            assert_eq!(
                c.matches(v).count(),
                c.matches(wie_oft).count(),
                "{name}: {v} nur als {wie_oft}"
            );
        }
        for (i, z) in c.lines().enumerate() {
            let auf = z
                .split("fopen(")
                .nth(1)
                .or_else(|| z.split("fdopen(").nth(1));
            if let Some(rest) = auf {
                let lesend = rest.contains("\"rbe\"");
                let eigene = z.contains("fdopen(");
                assert!(lesend || eigene, "{name}:{}: {z}", i + 1);
            }
        }
    }
    assert!(dateien >= 10, "ressourcen/src unvollstaendig");
}

/// AP 4.L: Die Messpunkte der Bridge lesen nur. `spur.rs` ruft nichts auf, was einen Task, eine
/// Freigabe oder den Event Store aendert; der Schreiber der Anfragen meldet Goose nie einen Fehler
/// (das wuerde den Modellaufruf scheitern lassen).
#[test]
fn messpunkte_der_bridge_aendern_nichts() {
    let (_, text) = quellen()
        .into_iter()
        .find(|(n, _)| n == "goose-bridge/proxy-goose-bridge/src/spur.rs")
        .expect("spur.rs fehlt");
    let c = code(text.split("#[cfg(test)]").next().unwrap_or_default());
    for v in [
        ".decide(",
        ".transition(",
        ".create(",
        ".request(",
        ".consume(",
        "record_goose",
        ".append(",
        "&mut TaskManager",
        "cancel()",
        "Broker",
    ] {
        assert!(!c.contains(v), "spur.rs enthaelt {v:?}");
    }
}
