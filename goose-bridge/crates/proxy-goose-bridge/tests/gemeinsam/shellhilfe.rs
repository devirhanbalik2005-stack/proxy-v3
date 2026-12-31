//! ADR-049: eine Projekt-Shell für den Testbroker. Sie versteht wenige Befehle, damit dieselben Fälle auf
//! jedem Betriebssystem laufen (**keine Sandbox**; den echten Broker prüft die Windows-CI):
//!
//! `put <datei> <text>` (mit `\n` für Zeilenenden), `del <datei>`, `mkdir <ordner>`, `link <name> <ziel>`,
//! `hart <name> <datei>`, `say <text>`, `exit <code>`. Pfade gelten ab `quelle`. Das Prüfkommando scheitert,
//! wenn eine Datei `KAPUTT` enthält.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use proxy_goose_bridge::pruefung::Shellzugang;
use proxy_goose_bridge::shell::WERKZEUG_VOLL;
use proxy_sandbox::projektkopie::Projektkopie;
use proxy_sandbox::protokoll::{ShellAuftrag, ShellGrenzen};
use proxy_sandbox::shelllauf::ShellOrt;
use proxy_sandbox::testbroker::ShellModell;
use serde_json::json;

use super::auftraghilfe::{Tippt, Werkstatt};
use super::skriptserver::Chat;

/// Was zwischen den Zügen eines Tests geschieht: bekommt `quelle` nach jedem Kommando des Modells.
type Danach = Box<dyn Fn(&Path) + Send>;

pub struct TestShell {
    pub basis: PathBuf,
    pub grenzen: ShellGrenzen,
    pub werkzeuge: String,
    /// Nach so vielen weiteren Starts des Brokers nennt er andere Programme.
    pub spaeter: Option<(usize, String)>,
    /// Skripte aller Läufe ohne Vorspann, ältestes zuerst.
    pub kommandos: Arc<Mutex<Vec<String>>>,
    /// Zahl der Prüfungen und die Namen der Dateien in der letzten.
    pub geprueft: Arc<Mutex<Vec<Vec<String>>>>,
    /// Einmal nach der nächsten Prüfung, bevor der Proxy weitermacht.
    pub nach_pruefung: Arc<Mutex<Option<Danach>>>,
}

impl TestShell {
    pub fn neu(basis: PathBuf) -> TestShell {
        TestShell {
            basis,
            grenzen: ShellGrenzen {
                wandzeit_ms: 900_000,
                cpu_ms: 1_800_000,
                prozesse: 64,
                speicher_prozess_mb: 2048,
                speicher_job_mb: 4096,
                platte_mb: 512,
                ausgabe_kb: 1024,
            },
            werkzeuge: "a".repeat(64),
            spaeter: None,
            kommandos: Arc::default(),
            geprueft: Arc::default(),
            nach_pruefung: Arc::default(),
        }
    }

    /// Nach `starts` weiteren Starts mit Shell liegen andere Programme in `shell.pfade`.
    pub fn werkzeuge_nach(&mut self, starts: usize, zeichen: &str) {
        self.spaeter = Some((starts, zeichen.repeat(64)));
    }

    pub fn zugang(&mut self) -> Shellzugang {
        match self.spaeter.take() {
            Some((0, neu)) => self.werkzeuge = neu,
            Some((n, neu)) => self.spaeter = Some((n - 1, neu)),
            None => {}
        }
        Shellzugang {
            ort: ShellOrt {
                kopie_basis: self.basis.clone(),
                pfade: vec![self.basis.join("werkzeuge")],
            },
            grenzen: self.grenzen.clone(),
            werkzeuge_sha256: self.werkzeuge.clone(),
        }
    }

    pub fn modell(&self) -> ShellModell {
        let basis = self.basis.clone();
        let (kommandos, geprueft, danach) = (
            Arc::clone(&self.kommandos),
            Arc::clone(&self.geprueft),
            Arc::clone(&self.nach_pruefung),
        );
        Box::new(move |a: &ShellAuftrag| {
            let quelle = Projektkopie::unter(&basis, a.kopie_id.clone()).quelle();
            let skript = String::from_utf8(a.skript.clone()).expect("utf8");
            let text = skript
                .split_once("cd quelle || exit /b 1\r\n")
                .expect("Vorspann")
                .1
                .replace("\r\n", "\n");
            kommandos.lock().expect("kommandos").push(text.clone());
            if text.starts_with("cargo ") || text.starts_with("cmake ") {
                let namen = dateien(&quelle);
                let rot = namen.iter().any(|n| {
                    std::fs::read(quelle.join(n))
                        .is_ok_and(|b| String::from_utf8_lossy(&b).contains("KAPUTT"))
                });
                geprueft.lock().expect("geprueft").push(namen);
                if let Some(f) = danach.lock().expect("danach").take() {
                    f(&quelle);
                }
                return if rot {
                    (101, b"test result: FAILED. KAPUTT gefunden\n".to_vec())
                } else {
                    (0, b"test result: ok. 1 passed\n".to_vec())
                };
            }
            ausfuehren(&quelle, &text)
        })
    }
}

/// Alle Dateien unter `o`, mit `/`, sortiert.
pub fn dateien(o: &Path) -> Vec<String> {
    let (mut aus, mut offen) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(rel) = offen.pop() {
        for e in std::fs::read_dir(o.join(&rel)).expect("read_dir") {
            let e = e.expect("eintrag");
            let r = rel.join(e.file_name());
            if e.file_type().expect("art").is_dir() {
                offen.push(r);
            } else {
                aus.push(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    aus.sort();
    aus
}

fn ausfuehren(quelle: &Path, text: &str) -> (u32, Vec<u8>) {
    let mut aus = String::new();
    for z in text.lines() {
        let (befehl, rest) = z.split_once(' ').unwrap_or((z, ""));
        let (a, b) = rest.split_once(' ').unwrap_or((rest, ""));
        let p = quelle.join(a);
        let r = match befehl {
            "put" => std::fs::create_dir_all(p.parent().expect("ordner"))
                .and_then(|()| std::fs::write(&p, b.replace("\\n", "\n"))),
            "del" => std::fs::remove_file(&p),
            "mkdir" => std::fs::create_dir_all(&p),
            "hart" => std::fs::hard_link(quelle.join(b), &p),
            "link" => link(Path::new(b), &p),
            "say" => {
                aus.push_str(&format!("{rest}\n"));
                Ok(())
            }
            "exit" => return (a.parse().expect("code"), aus.into_bytes()),
            _ => panic!("unbekannt: {z}"),
        };
        if let Err(e) = r {
            return (1, format!("{aus}{z}: {e}\n").into_bytes());
        }
    }
    (0, aus.into_bytes())
}

#[cfg(unix)]
fn link(ziel: &Path, name: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(ziel, name)
}

/// Abzweigung (Junction): Die legt jeder Prozess ohne besondere Rechte an.
#[cfg(windows)]
fn link(ziel: &Path, name: &Path) -> std::io::Result<()> {
    let s = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(name)
        .arg(ziel)
        .status()?;
    if s.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("mklink"))
    }
}

// ---------------------------------------------------------------------------------------------

/// Aufruf der Projekt-Shell durch das Modell.
pub fn sh(kommando: &str) -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({ "command": kommando }))),
        ..Chat::default()
    }
}

/// `write` mit einem Pfad relativ zum Projekt, wie das Modell ihn nennt.
pub fn schreiben(rel: &str, inhalt: &str) -> Chat {
    Chat {
        werkzeug: Some((
            "write".to_owned(),
            json!({ "path": rel, "content": inhalt }),
        )),
        ..Chat::default()
    }
}

/// Cargo-Projekt im Arbeitsordner, Einstellung `shell = an`, Broker mit Projekt-Shell.
pub fn cargowerkstatt(port: u16) -> Werkstatt {
    let mut w = Werkstatt::neu(port);
    im_arbeitsordner(&mut w);
    std::fs::create_dir_all(w.proj.join("src")).expect("src");
    for (n, t) in [
        ("Cargo.toml", CARGO_TOML),
        ("src/lib.rs", "pub mod alt;\n"),
        ("src/alt.rs", "pub fn alt() {}\n"),
    ] {
        std::fs::write(w.proj.join(n), t).expect("datei");
    }
    shell_an(&w);
    w
}

/// Verschiebt das Projekt (noch leer) in den Arbeitsordner `Projekte`.
pub fn im_arbeitsordner<Q>(w: &mut Werkstatt<Q>) {
    w.proj = w.wurzel.join("Projekte").join("rechner");
    std::fs::create_dir_all(&w.proj).expect("mkdir");
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    let neu = format!(
        "{alt}arbeitsordner = {}\n",
        super::zughilfe::pfad(&w.wurzel.join("Projekte"))
    );
    std::fs::write(&w.einstellungen, neu).expect("einstellungen");
}

pub const CARGO_TOML: &str = "[package]\nname = \"rechner\"\nversion = \"0.1.0\"\n";

/// Schaltet die Projekt-Shell in Einstellungen und Broker ein.
pub fn shell_an(w: &Werkstatt) {
    let basis = w.wurzel.join("kopien");
    std::fs::create_dir(&basis).expect("kopien");
    *w.quelle.shell.lock().expect("shell") = Some(TestShell::neu(basis));
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    std::fs::write(&w.einstellungen, alt + "shell = an\n").expect("einstellungen");
}

pub const PLAENE: &str = "Arbeitsplan, Version 1";
pub const FRAGE: &str = "Rückfrage vom Proxy, nicht vom Modell";

/// Auftrag tippen und zustimmen, dann `dann`.
pub fn auftrag_und(dann: &[(&'static str, Tippt)]) -> Vec<(&'static str, Tippt)> {
    let mut f = vec![
        ("Beschreiben Sie den Auftrag", Tippt::Zeile("Add neu().")),
        ("> ", Tippt::Zeile("ENDE")),
        (PLAENE, Tippt::Ja),
    ];
    f.extend_from_slice(dann);
    f
}
