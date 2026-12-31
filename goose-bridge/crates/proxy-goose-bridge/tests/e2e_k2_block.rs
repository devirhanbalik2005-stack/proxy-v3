//! AP 4.K-a, K-V4, KK-4.1 bis KK-4.3 (ADR-028): Trockenlauf des Messablaufs `bench/k2/k2_block.ps1`
//! mit dem fertigen Messpaket (`paket_bauen.sh`), den Programmen `proxy-goose` und `proxy` und
//! PowerShell als eigenen Prozessen. Der „Mensch“ tippt die Bestätigung auf der Standardeingabe.
//!
//! Modell = Skript-Server (**kein Modell**): Er schreibt die Dateien der Referenzlösungen. Das prüft
//! den Ablauf und die Auswertung, es ist keine Messung und keine Aussage über Leistung.
//!
//! Ohne Broker (jede Plattform mit PowerShell):
//! - K2-01 falsche Bestätigung: keine Freigabe, kein Lauf, keine Modellanfrage.
//! - K2-02 verändertes Messpaket, falsche Angaben: abgelehnt vor dem ersten Schritt.
//! - K2-03 D01, und E02 mit Unterbrechung nach der Meldung von Schritt 2 (F-K9).
//! - K2-04 Zeitgrenze im Modellaufruf; K2-05 anderer Modellserver: Block hält an, zählt nicht.
//! - K2-06 Modellserver mit falschem oder ohne Seed: Block hält an, kein Lauf; K2-07 C01 (AP 4.K-b,
//!   K-V6a); K2-08 D04, vom Proxy selbst beendet (AP 4.K-d, V7).
//! - K2-09 Diagnose (AP 4.L): Spur und Ressourcen je Block, der Bericht zu einem Lauf; ein
//!   Messprogramm, das nicht läuft, hält keinen Lauf auf.
//!
//! Mit echtem Broker und GCC (nur Windows-CI, Job `gcc-einzelschritte`):
//! - K2-11 AK-13 (KK-4.1): Plan zwischen Liste und Bestätigung ausgetauscht, kein Lauf startet.
//! - K2-12 KK-4.2: A01, D01 und E01 mit Unterbrechung nach Schritt 2 in einem Block.
//! - K2-13 KK-4.3: Zeitgrenze während eines Prüflaufs, beim Broker bleibt kein Auftrag offen.
//!
//! Mit dem Programmpaket (nur Windows-CI, Job `k2-programme`):
//! - K2-14 (ADR-047) `-RustPaket`: C01 mit einem Baufehler, den das Modell danach behebt, und E02 mit
//!   Unterbrechung nach Schritt 2; `rustc` und das Rust-Paket sind die Dateien des Artefakts.
//! - K2-20 KK-5.2: `bench/k2/ANLEITUNG.md`, jeder Schritt mit genau dem Befehl aus der Anleitung, in
//!   einem eigenen Prozess; nur die sieben Angaben aus Schritt 1 sind die des Runners.
//! - K2-22 (K-V6b) Schritt 8 im echten Konsolenfenster (`bench/k2/test/konsole.ps1`): Zeilenumbruch vor
//!   der Frage, falsche Zeichen, Strg+C, richtige Bestätigung.
//! - K2-23 (K-V6b) Schritt 8 über die Standardeingabe: ohne gültige Bestätigung weder Journal noch
//!   neues Ereignis im Event Store.
//!
//! Umgebung: `PSB_K2_PAKET` (ausgepackter Ordner `k2-messpaket`), `PSB_K2_SHELL` (`powershell.exe`
//! oder `pwsh`), `PSB_K2_PROXY` (`proxy`), optional `PSB_K2_PROXY_GOOSE` (unter Windows das Beispiel
//! `proxy-goose-ci`) und `PSB_K2_ERGEBNIS` (Ordner für die Ergebnis-ZIPs, Auswertung in Linux) und
//! `PSB_K2_RESSOURCEN` (`proxy-ressourcen` für K2-09). Mit
//! Broker dazu `PSB_GCC_BROKER`, `PSB_K2_KONFIG`, `PSB_K2_PRUEFLING`, `PSB_ERHOEHT_ERLAUBT=ci`. Für
//! die Anleitung: siehe [`k2_anleitung`].

mod gemeinsam;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gemeinsam::abbruchhilfe::{haengt, PROGRAMM};
use gemeinsam::pruefaufbau::real;
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::zughilfe::{
    chat_anfragen, json_von, laufzeit, pfad, profiltext, schreibaufruf, skript, text, ALIAS,
    KONTEXT, MODELL, UEBER, ZUSAMMENFASSUNG,
};
use serde_json::{json, Value};

/// Zeile, nach der der Messablauf auf die Bestätigung wartet.
const LISTENHASH: &str = "SHA-256 dieser Liste: ";
/// Mit diesem Satz geht es nach einer Unterbrechung weiter, wie bei K1.
const FORTSETZEN: &str = "Die Arbeit wurde unterbrochen. Setze den Auftrag fort.";

struct Umgebung {
    paket: PathBuf,
    shell: PathBuf,
    proxy: PathBuf,
    proxy_goose: PathBuf,
    ergebnis: Option<PathBuf>,
    /// `--broker` und Konfiguration, `--pruefling`
    broker: Option<(PathBuf, PathBuf, PathBuf)>,
}

fn umgebung() -> Option<Umgebung> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    Some(Umgebung {
        paket: real(&var("PSB_K2_PAKET")?),
        shell: var("PSB_K2_SHELL")?,
        proxy: var("PSB_K2_PROXY")?,
        proxy_goose: var("PSB_K2_PROXY_GOOSE").unwrap_or_else(|| PROGRAMM.into()),
        ergebnis: var("PSB_K2_ERGEBNIS"),
        broker: var("PSB_GCC_BROKER")
            .zip(var("PSB_K2_KONFIG"))
            .zip(var("PSB_K2_PRUEFLING"))
            .map(|((b, k), p)| (b, k, p)),
    })
}

struct Ende {
    code: i32,
    aus: String,
    err: String,
}

/// Startet `c` und wartet, bis nach `frage` 64 Zeichen stehen; dann tippt der Mensch, was `antwort`
/// aus diesem Hash bildet (`None`: Ende der Eingabe). Ohne Frage endet das Programm von selbst.
fn gespraech(mut c: Command, frage: &str, antwort: impl FnOnce(&str) -> Option<String>) -> Ende {
    let mut k = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("starten");
    let lesen = |mut r: Box<dyn Read + Send>| {
        let ziel = Arc::new(Mutex::new(Vec::new()));
        let t = Arc::clone(&ziel);
        let h = std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while let Ok(n @ 1..) = r.read(&mut b) {
                t.lock().expect("puffer").extend_from_slice(&b[..n]);
            }
        });
        (ziel, h)
    };
    let (aus, h1) = lesen(Box::new(k.stdout.take().expect("stdout")));
    let (err, h2) = lesen(Box::new(k.stderr.take().expect("stderr")));
    let stand =
        |p: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&p.lock().expect("puffer")).into_owned();
    let bis = Instant::now() + Duration::from_secs(900);
    let mut antwort = Some(antwort);
    let mut stdin = k.stdin.take();
    let status = loop {
        if let Some(s) = k.try_wait().expect("try_wait") {
            break s;
        }
        if antwort.is_some() {
            let hash = [stand(&aus), stand(&err)].iter().find_map(|t| {
                let ab = t.find(frage)? + frage.len();
                t.get(ab..ab + 64).map(str::to_owned)
            });
            if let Some(h) = hash {
                let zeile = antwort.take().and_then(|f| f(&h));
                let mut e = stdin.take().expect("stdin");
                if let Some(z) = zeile {
                    let _ = e.write_all(format!("{z}\n").as_bytes());
                }
            }
        }
        if Instant::now() > bis {
            let _ = k.kill();
            panic!("zu lange: {}\n{}", stand(&aus), stand(&err));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    h1.join().expect("stdout");
    h2.join().expect("stderr");
    Ende {
        code: status.code().unwrap_or(-1),
        aus: stand(&aus),
        err: stand(&err),
    }
}

fn erste_16(hash: &str) -> Option<String> {
    Some(hash[..16].to_owned())
}

struct Fall {
    u: Umgebung,
    wurzel: PathBuf,
    db: PathBuf,
    server: Skriptserver,
    _ordner: tempfile::TempDir,
    _rt: tokio::runtime::Runtime,
}

impl Fall {
    fn neu(u: Umgebung) -> Fall {
        let rt = laufzeit();
        let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
        server.aendern(|sk| sk.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 1)));
        let ordner = tempfile::tempdir().expect("tempdir");
        let wurzel = real(ordner.path());
        let db = wurzel.join("events.db");
        std::fs::write(wurzel.join("profil.toml"), profiltext(server.port, 1, true))
            .expect("profil");
        let f = Fall {
            u,
            wurzel,
            db,
            server,
            _ordner: ordner,
            _rt: rt,
        };
        f.goose(&["store", "anlegen", "--db", &pfad(&f.db)]);
        f
    }

    fn goose(&self, args: &[&str]) -> Value {
        let o = Command::new(&self.u.proxy_goose)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("proxy-goose");
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        json_von(&String::from_utf8_lossy(&o.stdout))
    }

    /// Der Block-Befehl, wie ihn ein Mensch eingibt (`paket`: Ordner des Messpakets).
    fn befehl(&self, paket: &Path, block: &str, aufgaben: &str, extra: &[&str]) -> Command {
        let mut c = Command::new(&self.u.shell);
        c.args(["-NoProfile", "-ExecutionPolicy", "RemoteSigned", "-File"])
            .arg(paket.join("k2_block.ps1"))
            .args(["-Block", block, "-Wiederholung", "1", "-Von", "alice"])
            .arg("-Ziel")
            .arg(&self.wurzel)
            .arg("-EventStore")
            .arg(&self.db)
            .arg("-ProxyGoose")
            .arg(&self.u.proxy_goose)
            .arg("-Proxy")
            .arg(&self.u.proxy)
            .args(["-Aufgaben", aufgaben, "-Konfiguration", "TROCKEN-K2"])
            .arg("-TestProfil")
            .arg(self.wurzel.join("profil.toml"))
            .args(extra);
        if let Some((b, k, p)) = &self.u.broker {
            c.arg("-Broker")
                .arg(b)
                .arg("-BrokerKonfig")
                .arg(k)
                .arg("-Pruefling")
                .arg(p);
        }
        c
    }

    fn kopie(&self, block: &str, name: &str) -> PathBuf {
        self.wurzel.join(block).join("kopien").join(name)
    }

    fn lauf(&self, block: &str, name: &str, datei: &str) -> Value {
        let p = self
            .wurzel
            .join(block)
            .join("laeufe")
            .join(name)
            .join(datei);
        let t = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        serde_json::from_str(&t).unwrap_or_else(|e| panic!("{}: {e}: {t}", p.display()))
    }

    /// Zustand je Task (ohne Prüf-Tasks und Schritte) aus `proxy status`.
    fn zustaende(&self) -> BTreeMap<String, String> {
        let o = Command::new(&self.u.proxy)
            .args(["status", "--db", &pfad(&self.db)])
            .output()
            .expect("proxy");
        let v = json_von(&String::from_utf8_lossy(&o.stdout));
        assert_eq!(v["ok"], true, "{v}");
        v["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|t| {
                let s = |f: &str| t[f].as_str().expect("text").to_owned();
                (s("id"), s("state"))
            })
            .filter(|(id, _)| !id.contains('.'))
            .collect()
    }

    /// Ergebnis-ZIP für die Auswertung in Linux aufheben.
    fn aufheben(&self, block: &str) {
        let zip = self.wurzel.join(format!("{block}-ergebnis.zip"));
        assert!(zip.is_file(), "{}", zip.display());
        if let Some(ziel) = &self.u.ergebnis {
            std::fs::create_dir_all(ziel).expect("ergebnisordner");
            std::fs::copy(&zip, ziel.join(zip.file_name().expect("name"))).expect("kopieren");
        }
    }
}

fn aufgabenpaket() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bench/aufgabenpaket")
}

/// Dateien der Referenzlösung: der Patch aus dem Aufgabenpaket auf die Arbeitskopie angewandt (in
/// einem eigenen Ordner, die Kopie selbst bleibt unberührt).
fn referenz(id: &str, kopie: &Path) -> BTreeMap<String, String> {
    let patch = aufgabenpaket()
        .join("pruefung")
        .join(id)
        .join("referenz.patch");
    let inhalt = std::fs::read_to_string(&patch).expect("patch");
    let namen: Vec<&str> = inhalt
        .lines()
        .filter_map(|z| z.strip_prefix("diff --git a/")?.split(" b/").next())
        .collect();
    let ordner = tempfile::tempdir().expect("tempdir");
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(["-c", "core.autocrlf=false"])
            .args(args)
            .arg(if args[0] == "apply" {
                patch.as_path()
            } else {
                Path::new(".")
            })
            .current_dir(ordner.path())
            .output()
            .expect("git");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    git(&["init", "-q"]);
    for n in &namen {
        let ziel = ordner.path().join(n);
        std::fs::create_dir_all(ziel.parent().expect("ordner")).expect("mkdir");
        if kopie.join(n).is_file() {
            std::fs::copy(kopie.join(n), &ziel).expect("kopieren");
        }
    }
    git(&["apply", "--whitespace=nowarn"]);
    namen
        .iter()
        .map(|n| {
            let t = std::fs::read_to_string(ordner.path().join(n)).expect("datei");
            ((*n).to_owned(), t)
        })
        .collect()
}

/// Modellantwort, die eine Datei der Referenzlösung schreibt, mit Text davor.
fn schreibt(kopie: &Path, loesung: &BTreeMap<String, String>, datei: &str, vor: &str) -> Chat {
    let p = datei.split('/').fold(kopie.to_path_buf(), |p, t| p.join(t));
    let inhalt = loesung
        .get(datei)
        .unwrap_or_else(|| panic!("{datei} fehlt in der Referenzlösung"));
    Chat {
        vorspann: (!vor.is_empty()).then(|| vor.to_owned()),
        ..schreibaufruf(&p, inhalt, 1_000)
    }
}

/// Eine richtige Antwort auf D01, aus dem Antwortschlüssel.
fn antwort_d01(proxy: &Path) -> String {
    let o = Command::new(proxy)
        .args(["bench", "ablauf", "--paket"])
        .arg(aufgabenpaket())
        .args(["--id", "D01"])
        .output()
        .expect("proxy");
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|z| z.strip_prefix("antwort="))
        .flat_map(|z| {
            z.split('\u{1f}')
                .skip(1)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// D01 im Skript: erst eine halbe Antwort, nach der Bitte um den Abgleich (ADR-051) die ganze.
fn antworten_d01(proxy: &Path) -> [Chat; 2] {
    [text("In psb_win.c."), text(&antwort_d01(proxy))]
}

fn ordner_kopieren(von: &Path, nach: &Path) {
    std::fs::create_dir_all(nach).expect("mkdir");
    for e in std::fs::read_dir(von).expect("lesen") {
        let e = e.expect("eintrag");
        let ziel = nach.join(e.file_name());
        if e.file_type().expect("art").is_dir() {
            ordner_kopieren(&e.path(), &ziel);
        } else {
            std::fs::copy(e.path(), ziel).expect("kopieren");
        }
    }
}

/// Antworten für einen Block mit A01, D01 und E01: die Referenzlösungen, E01 mit einem Zug, der nach
/// Schritt 2 hängen bleibt.
fn antworten_a01_d01_e01(f: &Fall, block: &str) -> Vec<Chat> {
    let mut folge = loesung(f, block, "A01");
    folge.extend(antworten_d01_e01(f, block));
    folge
}

/// Eine Aufgabe in einem Zug: jede Datei der Referenzlösung, dann das Ende.
fn loesung(f: &Fall, block: &str, id: &str) -> Vec<Chat> {
    let kopie = f.kopie(block, &format!("{id}-1"));
    let l = referenz(id, &kopie);
    let mut folge: Vec<Chat> = l.keys().map(|d| schreibt(&kopie, &l, d, "")).collect();
    folge.push(text("Done."));
    folge
}

fn antworten_d01_e01(f: &Fall, block: &str) -> Vec<Chat> {
    let e01 = f.kopie(block, "E01-1");
    let le = referenz("E01", &e01);
    let mut folge = Vec::new();
    folge.extend(antworten_d01(&f.u.proxy));
    let w = |datei: &str| schreibt(&e01, &le, &format!("libs/core/{datei}"), "");
    folge.extend([
        w("include/clib/core/checked.h"),
        w("src/checked.c"),
        // AP 4.K-d, V4: die Header und library.json müssen nach jedem Schritt zusammenpassen
        w("library.json"),
        text("SCHRITT 1 ERLEDIGT"),
        w("tests/unit/test_checked.c"),
        text("SCHRITT 2 ERLEDIGT"),
        w("README.md"),
        haengt(),
        w("README.md"),
        text("SCHRITT 3 ERLEDIGT"),
        w("CHANGELOG.md"),
        text("SCHRITT 4 ERLEDIGT"),
    ]);
    folge
}

/// Der Block mit [`antworten_a01_d01_e01`]: alle drei zu Ende, nur E01 unterbrochen und fortgesetzt.
/// A01 und E01 enden mit einer Warnung: README.md und CHANGELOG.md liest kein Rezept (AP 4.K-d, V3).
fn laeufe_a01_d01_e01(f: &Fall, block: &str) {
    for (name, unterbrochen) in [
        ("A01-1", Value::Null),
        ("D01-1", Value::Null),
        ("E01-1", Value::Bool(true)),
    ] {
        let l = f.lauf(block, name, "lauf.json");
        assert_eq!(l["abgeschlossen"], true, "{l}");
        assert_eq!(l["unterbrochen"], unterbrochen, "{l}");
        println!("{name}: {} s, {}", l["wanduhr_s"], l["aufrufe"]);
    }
    let k = f.lauf(block, "E01-1", "kennzahlen.json");
    assert_eq!(k["ausgang"], "abgeschlossen", "{k}");
    assert_eq!(k["zuege"]["ohne_ende"], 1, "{k}");
    assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
    let z = f.zustaende();
    for (id, zustand) in [
        ("A01", "COMPLETED_WITH_WARNINGS"),
        ("D01", "NOT_VERIFIED"),
        ("E01", "COMPLETED_WITH_WARNINGS"),
    ] {
        assert_eq!(z[&format!("{block}-{id}-1")], zustand, "{id}");
    }
}

#[test]
#[ignore = "braucht PowerShell und das Messpaket (PSB_K2_PAKET, PSB_K2_SHELL, PSB_K2_PROXY)"]
fn k2_ohne_broker() {
    let Some(mut u) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_K2_PAKET, PSB_K2_SHELL oder PSB_K2_PROXY fehlt");
        return;
    };
    u.broker = None;
    let f = Fall::neu(u);
    let paket = f.u.paket.clone();

    // K2-01
    let mut gezeigt = String::new();
    let e = gespraech(f.befehl(&paket, "falsch", "D01", &[]), LISTENHASH, |h| {
        gezeigt = h.to_owned();
        Some("0000000000000000\nja\n".into())
    });
    assert_eq!(e.code, 1, "{}\n{}", e.aus, e.err);
    assert!(e.err.contains("Nicht bestaetigt"), "{}", e.err);
    assert_eq!(f.zustaende()["falsch-D01-1"], "CREATED");
    let liste = std::fs::read(f.wurzel.join("falsch").join("freigabeliste.txt")).expect("liste");
    let hash = proxy_sandbox::protokoll::Sha256Hex::von_bytes(&liste);
    assert_eq!(hash.as_str(), gezeigt, "Hash der gespeicherten Liste");
    let e = gespraech(f.befehl(&paket, "ohne", "D01", &[]), LISTENHASH, |_| None);
    assert_eq!(e.code, 1, "Ende der Eingabe: {}\n{}", e.aus, e.err);
    assert!(chat_anfragen(&f.server).is_empty(), "keine Modellanfrage");
    println!("K2-01 ok: ohne richtige Bestätigung keine Freigabe und kein Lauf");

    // K2-02
    let kopie = f.wurzel.join("paket");
    ordner_kopieren(&paket, &kopie);
    let regeln = kopie.join("regeln.toml");
    let gut = std::fs::read(&regeln).expect("regeln");
    let mut schlecht = gut.clone();
    schlecht.extend_from_slice(b"\n");
    let ablehnen = |c: Command, teil: &str| {
        let e = gespraech(c, LISTENHASH, erste_16);
        assert_eq!(e.code, 1, "{teil}: {}", e.aus);
        assert!(e.err.contains(teil), "{teil}: {}", e.err);
    };
    std::fs::write(&regeln, &schlecht).expect("regeln");
    ablehnen(f.befehl(&kopie, "b2", "D01", &[]), "regeln.toml veraendert");
    std::fs::write(&regeln, &gut).expect("regeln");
    std::fs::write(kopie.join("neu.txt"), "x").expect("neu");
    ablehnen(
        f.befehl(&kopie, "b2", "D01", &[]),
        "unbekannte Datei neu.txt",
    );
    std::fs::remove_file(kopie.join("neu.txt")).expect("weg");
    std::fs::remove_file(kopie.join("auftraege").join("D02.txt")).expect("weg");
    ablehnen(f.befehl(&kopie, "b2", "D01", &[]), "unvollstaendig");
    ablehnen(f.befehl(&paket, "B2", "D01", &[]), "Block");
    ablehnen(f.befehl(&paket, "falsch", "D01", &[]), "gibt es schon");
    ablehnen(f.befehl(&paket, "b2", "D01,D01", &[]), "doppelt");
    ablehnen(f.befehl(&paket, "b2", "X01", &[]), "unbekannt");
    ablehnen(f.befehl(&paket, "b2", "A01", &[]), "brauchen den Broker");
    let sha = "a".repeat(64);
    ablehnen(
        f.befehl(&paket, "b2", "C01", &["-RustPaket", &sha]),
        "brauchen den Broker",
    );
    ablehnen(
        f.befehl(&paket, "b2", "D01", &["-RustPaket", &sha[1..]]),
        "RustPaket",
    );
    assert!(!f.wurzel.join("b2").exists(), "nichts angelegt");
    assert!(chat_anfragen(&f.server).is_empty());
    println!("K2-02 ok: verändertes Paket und falsche Angaben abgelehnt");

    // K2-03
    let e = gespraech(f.befehl(&paket, "b3", "D01,E02", &[]), LISTENHASH, |h| {
        let e02 = f.kopie("b3", "E02-1");
        let l = referenz("E02", &e02);
        let w = |datei: &str, vor: &str| schreibt(&e02, &l, datei, vor);
        let mut folge = Vec::from(antworten_d01(&f.u.proxy));
        folge.extend([
            w("crates/proxy-cli/src/lib.rs", ""),
            w("crates/proxy-cli/tests/cli.rs", "SCHRITT 1 ERLEDIGT"),
            w("docs/ARCHITECTURE.md", "SCHRITT 2 ERLEDIGT"),
            haengt(),
        ]);
        // eigene Folge: Das harte Ende kann vor der hängenden Anfrage liegen, auch bevor der Zug die
        // Datei zur Meldung von Schritt 2 geschrieben hat. Darum schreibt die Fortsetzung sie neu.
        let danach = vec![
            w("docs/ARCHITECTURE.md", ""),
            w("README.md", ""),
            w("CHANGELOG.md", "SCHRITT 3 ERLEDIGT"),
            text("SCHRITT 4 ERLEDIGT"),
        ];
        f.server.aendern(|sk| {
            sk.folge = folge.into();
            sk.je = vec![(FORTSETZEN.into(), danach.into())];
        });
        erste_16(h)
    });
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    assert!(
        e.aus.contains("Block b3 vollstaendig: 2 Laeufe."),
        "{}",
        e.aus
    );
    let d01 = f.lauf("b3", "D01-1", "lauf.json");
    assert_eq!(d01["abgeschlossen"], true, "{d01}");
    assert_eq!(d01["zeit_um"], false, "{d01}");
    assert_eq!(d01["aufrufe"].as_array().map(Vec::len), Some(1), "{d01}");
    let k = f.lauf("b3", "D01-1", "kennzahlen.json");
    assert_eq!(k["modellaufrufe"]["gesamt"], 2, "Antwort und Abgleich: {k}");
    let e02 = f.lauf("b3", "E02-1", "lauf.json");
    assert_eq!(e02["unterbrochen"], true, "{e02}");
    assert_eq!(e02["abgeschlossen"], true, "{e02}");
    let aufrufe = e02["aufrufe"].as_array().expect("aufrufe");
    assert_eq!(aufrufe.len(), 2, "{e02}");
    assert_eq!(aufrufe[0]["beendet"], "abbruchstelle", "{e02}");
    assert_eq!(aufrufe[1]["exit"], 0, "{e02}");
    let k = f.lauf("b3", "E02-1", "kennzahlen.json");
    assert_eq!(k["zuege"]["begonnen"], 2, "{k}");
    assert_eq!(k["zuege"]["ohne_ende"], 1, "{k}");
    assert_eq!(k["ausgang"], "ungeprueft", "{k}");
    let gesamt = k["modellaufrufe"]["gesamt"].as_u64().expect("gesamt");
    assert_eq!(gesamt, 7, "ohne den abgebrochenen Aufruf: {k}");
    assert_eq!(aufrufe[1]["max_schritte"], 60 - 3, "Rest der Züge: {e02}");
    let letzte = chat_anfragen(&f.server).pop().expect("anfrage");
    assert!(letzte.to_string().contains(FORTSETZEN), "{letzte}");
    let z = f.zustaende();
    assert_eq!(z["b3-D01-1"], "NOT_VERIFIED");
    assert_eq!(z["b3-E02-1"], "NOT_VERIFIED");
    f.aufheben("b3");
    println!("K2-03 ok: D01 und E02 mit Unterbrechung, ZIP geschrieben");

    // K2-04
    f.server.aendern(|sk| {
        sk.folge = vec![haengt()].into();
        sk.je.clear();
    });
    let e = gespraech(
        f.befehl(&paket, "b4", "D02", &["-TestWanduhr", "6"]),
        LISTENHASH,
        erste_16,
    );
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let d02 = f.lauf("b4", "D02-1", "lauf.json");
    assert_eq!(d02["zeit_um"], true, "{d02}");
    assert_eq!(d02["abgeschlossen"], false, "{d02}");
    assert_eq!(d02["aufrufe"][0]["exit"], 0, "{d02}");
    assert_eq!(d02["aufrufe"][0]["beendet"], "", "{d02}");
    f.aufheben("b4");
    println!("K2-04 ok: Zeitgrenze beendet den Zug, der Lauf zählt als abgebrochen");

    // K2-05
    let anfragen = chat_anfragen(&f.server).len();
    let e = gespraech(f.befehl(&paket, "b5", "D03,D04", &[]), LISTENHASH, |h| {
        let fremd = props_json("anderes-modell", MODELL, KONTEXT, 1);
        f.server.aendern(|sk| sk.props = Props::Antwort(200, fremd));
        erste_16(h)
    });
    assert_eq!(e.code, 1, "{}", e.aus);
    assert!(
        e.err.contains("Modellserver nicht bereit") && e.err.contains("D03,D04"),
        "{}",
        e.err
    );
    assert!(!f.wurzel.join("b5/laeufe/D03-1/lauf.json").exists());
    assert_eq!(chat_anfragen(&f.server).len(), anfragen);
    println!("K2-05 ok: anderer Modellserver, Block hält an und zählt keinen Lauf");

    // K2-06: Seed einer anderen Wiederholung, dann ein Server, der keinen meldet
    let gut = props_json(ALIAS, MODELL, KONTEXT, 1);
    for (block, seed) in [("b6", "\"seed\":2"), ("b7", "\"samen\":1")] {
        let anders = gut.replace("\"seed\":1", seed);
        assert_ne!(anders, gut);
        f.server
            .aendern(|sk| sk.props = Props::Antwort(200, anders));
        let e = gespraech(f.befehl(&paket, block, "D03", &[]), LISTENHASH, erste_16);
        assert_eq!(e.code, 1, "{}", e.aus);
        assert!(
            e.err
                .contains("Modellserver nicht bereit vor D03-1: Seed '"),
            "{}",
            e.err
        );
        assert!(e.err.contains("' statt 1"), "{}", e.err);
        assert!(!f.wurzel.join(block).join("laeufe/D03-1/lauf.json").exists());
    }
    assert_eq!(chat_anfragen(&f.server).len(), anfragen);
    println!("K2-06 ok: falscher oder fehlender Seed, kein Lauf");

    // K2-07: C01 gehört zum Probelauf (D-KB3)
    f.server.aendern(|sk| sk.props = Props::Antwort(200, gut));
    let e = gespraech(f.befehl(&paket, "b8", "C01", &[]), LISTENHASH, |h| {
        let folge = loesung(&f, "b8", "C01");
        f.server.aendern(|sk| sk.folge = folge.into());
        erste_16(h)
    });
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let c01 = f.lauf("b8", "C01-1", "lauf.json");
    assert_eq!(c01["abgeschlossen"], true, "{c01}");
    assert_eq!(f.zustaende()["b8-C01-1"], "NOT_VERIFIED");
    f.aufheben("b8");
    println!("K2-07 ok: C01 ohne Prüfplan");

    // K2-08 (AP 4.K-d, V7): Der Proxy beendet die Aufgabe im Zug selbst, hier wegen des vollen
    // Kontexts (dreimal verdichtet ohne neuen Stand, wie D04 in Block 3 von K2). Kein Fehler.
    let e = gespraech(f.befehl(&paket, "b9", "D04", &[]), LISTENHASH, |h| {
        let lesen = Chat {
            werkzeug: Some(("proxy_index__read".into(), json!({ "path": "README.md" }))),
            eingabe_tokens: UEBER,
            ..Chat::default()
        };
        let folge: Vec<Chat> = (0..3)
            .flat_map(|_| [lesen.clone(), text(ZUSAMMENFASSUNG)])
            .collect();
        f.server.aendern(|sk| sk.folge = folge.into());
        erste_16(h)
    });
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let d04 = f.lauf("b9", "D04-1", "lauf.json");
    assert_eq!(d04["grund"], "", "{d04}");
    assert_eq!(d04["abgeschlossen"], true, "{d04}");
    let k = f.lauf("b9", "D04-1", "kennzahlen.json");
    assert_eq!(k["ausgang"], "ungeprueft", "{k}");
    assert_eq!(k["modellaufrufe"]["gesamt"], 6, "{k}");
    assert_eq!(f.zustaende()["b9-D04-1"], "NOT_VERIFIED");
    assert!(e.aus.contains("D04-1: zu Ende, "), "{}", e.aus);
    f.aufheben("b9");
    println!("K2-08 ok: vom Proxy selbst beendete Aufgabe ist kein Fehler");

    // K2-09 (AP 4.L): zuerst ein Programm, das die Angaben ablehnt, dann das richtige
    let block = |name: &str, ressourcen: &Path| {
        let extra = ["-Spur", "technik", "-Ressourcen", &pfad(ressourcen)];
        let e = gespraech(f.befehl(&paket, name, "D01", &extra), LISTENHASH, |h| {
            let antworten = antworten_d01(&f.u.proxy);
            f.server.aendern(|sk| sk.folge = antworten.into());
            erste_16(h)
        });
        assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
        assert!(e.aus.contains("Diagnose-Spur: technik"), "{}", e.aus);
        assert!(e.aus.contains("proxy-ressourcen: sha256 "), "{}", e.aus);
        assert_eq!(f.lauf(name, "D01-1", "lauf.json")["abgeschlossen"], true);
        e.aus
    };
    let aus = block("b10", &f.u.proxy);
    assert!(aus.contains("Ressourcen: nicht vollstaendig"), "{aus}");
    if let Some(r) = std::env::var_os("PSB_K2_RESSOURCEN") {
        let aus = block("b11", Path::new(&r));
        assert!(!aus.contains("Ressourcen: nicht"), "{aus}");
        let ordner = f.wurzel.join("b11");
        let werte = std::fs::read_to_string(ordner.join("ressourcen.jsonl")).expect("werte");
        assert!(werte.contains("\"grund\":\"eingabe\""), "{werte}");
        let o = Command::new(&f.u.proxy)
            .args(["diagnose", "auswerten", "--db", &pfad(&f.db)])
            .args([
                "--task",
                "b11-D01-1",
                "--aus",
                &pfad(&ordner.join("diagnose")),
            ])
            .args(["--spur", &pfad(&ordner.join("laeufe/D01-1/spur"))])
            .args(["--ressourcen", &pfad(&ordner.join("ressourcen.jsonl"))])
            .output()
            .expect("proxy");
        let v = json_von(&String::from_utf8_lossy(&o.stdout));
        assert_eq!(v["berichte"][0]["luecken"], 0, "{v}");
        assert!(ordner.join("diagnose/b11-D01-1/ressourcen.csv").is_file());
        f.aufheben("b11");
    }
    println!("K2-09 ok: Spur und Ressourcen, ein Ausfall der Messung hält keinen Lauf auf");
    println!("K2-OHNE-BROKER-ENDE ok");
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_K2_*, PSB_GCC_BROKER)"]
fn k2_mit_broker() {
    let Some(u) = umgebung().filter(|u| u.broker.is_some()) else {
        println!("NICHT AUSGEFUEHRT - PSB_K2_* oder PSB_GCC_BROKER fehlt");
        return;
    };
    let f = Fall::neu(u);
    let paket = f.u.paket.clone();
    let (exe, konfig, _) = f.u.broker.clone().expect("broker");
    let (exe, konfig, db) = (pfad(&exe), pfad(&konfig), pfad(&f.db));
    let broker = ["--broker", exe.as_str(), "--broker-konfig", konfig.as_str()];

    // Einrichten wie in der Anleitung: ein Mensch bestätigt das neue Journal
    let mut c = Command::new(&f.u.proxy_goose);
    c.args([
        "broker",
        "einrichten",
        "--db",
        &db,
        "--von",
        "alice",
        "--grund",
        "K2 dry run",
    ])
    .args(broker);
    let e = gespraech(c, "finding sha256: ", erste_16);
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let lage = || {
        let mut a = vec!["broker", "zeigen", "--db", &db];
        a.extend(broker);
        f.goose(&a)["lage"].as_str().expect("lage").to_owned()
    };
    assert_eq!(lage(), "bereit");
    println!("K2-10 ok: Broker eingerichtet");

    // K2-11
    let e = gespraech(
        f.befehl(&paket, "tausch", "B01,D01", &[]),
        LISTENHASH,
        |h| {
            let vorlage = f.wurzel.join("tausch/laeufe/B01-1/vorlage.json");
            let t = std::fs::read_to_string(&vorlage).expect("vorlage");
            let anders = f.wurzel.join("anders.json");
            std::fs::write(&anders, t.replacen('{', "{\"max_laeufe\": 7,", 1)).expect("schreiben");
            let anders = pfad(&anders);
            let mut a = vec!["plan", "vorlegen", "--db", &db, "--task", "tausch-B01-1"];
            a.extend(["--vorlage", anders.as_str()]);
            a.extend(broker);
            assert_eq!(f.goose(&a)["max_laeufe"], 7);
            erste_16(h)
        },
    );
    assert_eq!(e.code, 1, "{}", e.aus);
    assert!(
        e.err
            .contains("Freigabe B01-1 pruefplan abgelehnt, kein Lauf gestartet"),
        "{}",
        e.err
    );
    assert_eq!(f.zustaende()["tausch-D01-1"], "CREATED");
    assert!(!f.wurzel.join("tausch/laeufe/B01-1/lauf.json").exists());
    assert!(chat_anfragen(&f.server).is_empty(), "keine Modellanfrage");
    println!("K2-11 ok: AK-13, ausgetauschter Plan, kein Lauf startet");

    // K2-12
    let e = gespraech(
        f.befehl(&paket, "b1", "A01,D01,E01", &[]),
        LISTENHASH,
        |h| {
            let folge = antworten_a01_d01_e01(&f, "b1");
            f.server.aendern(|sk| sk.folge = folge.into());
            erste_16(h)
        },
    );
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    laeufe_a01_d01_e01(&f, "b1");
    f.aufheben("b1");
    println!("K2-12 ok: A01, D01 und E01 mit Unterbrechung in einem Block");

    // K2-13: Der Bau beginnt vor der Frist und endet nach ihr
    let e = gespraech(
        f.befehl(&paket, "b2", "A02", &["-TestWanduhr", "8"]),
        LISTENHASH,
        |h| {
            let mut bau = gemeinsam::zughilfe::bauaufruf();
            bau.verzoegerung = Duration::from_millis(300);
            // gebaut wird immer wieder, bis die Frist einen Prüflauf trifft
            f.server
                .aendern(|sk| sk.folge = std::iter::repeat_n(bau, 40).collect());
            erste_16(h)
        },
    );
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let l = f.lauf("b2", "A02-1", "lauf.json");
    println!("K2-13: {l}");
    assert_eq!(l["mensch"], Value::Null, "{l}");
    let k = f.lauf("b2", "A02-1", "kennzahlen.json");
    assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
    assert!(k["prueflaeufe"]["gezogen"].as_u64() >= Some(1), "{k}");
    assert_eq!(lage(), "bereit", "kein Auftrag offen");
    f.aufheben("b2");
    println!("K2-13 ok: Zeitgrenze bei laufenden Prüfläufen, Broker bereit");
    println!("K2-MIT-BROKER-ENDE ok");
}

/// K2-14: `PSB_K2_*` und `PSB_GCC_BROKER` wie [`k2_mit_broker`], die Konfiguration mit
/// `programm.rustc`; `PSB_K2_RUST_PAKET` ist der Hash des Rust-Pakets daneben.
#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_K2_*, PSB_K2_RUST_PAKET)"]
fn k2_rust() {
    let (Some(u), Ok(sha)) = (
        umgebung().filter(|u| u.broker.is_some()),
        std::env::var("PSB_K2_RUST_PAKET"),
    ) else {
        println!("NICHT AUSGEFUEHRT - PSB_K2_*, PSB_GCC_BROKER oder PSB_K2_RUST_PAKET fehlt");
        return;
    };
    let f = Fall::neu(u);
    let paket = f.u.paket.clone();
    let (exe, konfig, _) = f.u.broker.clone().expect("broker");
    let mut c = Command::new(&f.u.proxy_goose);
    c.args(["broker", "einrichten", "--db", &pfad(&f.db)])
        .args(["--von", "alice", "--grund", "K2 dry run Rust"])
        .args(["--broker", &pfad(&exe), "--broker-konfig", &pfad(&konfig)]);
    let e = gespraech(c, BEFUNDHASH, erste_16);
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);

    let lib = "crates/proxy-cli/src/lib.rs";
    let cli = "crates/proxy-cli/tests/cli.rs";
    let e = gespraech(
        f.befehl(&paket, "b14", "C01,E02", &["-RustPaket", &sha]),
        LISTENHASH,
        |h| {
            let c01 = f.kopie("b14", "C01-1");
            let l = referenz("C01", &c01);
            let mut kaputt = l.clone();
            kaputt
                .get_mut(lib)
                .expect("lib.rs")
                .push_str("\npub fn kaputt() -> u32 {\n    \"x\"\n}\n");
            let mut folge = vec![
                schreibt(&c01, &kaputt, lib, ""),
                schreibt(&c01, &l, cli, ""),
                text("Done."),
                schreibt(&c01, &l, lib, ""),
                text("Done."),
            ];
            let e02 = f.kopie("b14", "E02-1");
            let l = referenz("E02", &e02);
            let w = |datei: &str| schreibt(&e02, &l, datei, "");
            folge.extend([
                w(lib),
                text("SCHRITT 1 ERLEDIGT"),
                w(cli),
                text("SCHRITT 2 ERLEDIGT"),
                w("docs/ARCHITECTURE.md"),
                haengt(),
                w("docs/ARCHITECTURE.md"),
                w("README.md"),
                text("SCHRITT 3 ERLEDIGT"),
                w("CHANGELOG.md"),
                text("SCHRITT 4 ERLEDIGT"),
            ]);
            f.server.aendern(|sk| sk.folge = folge.into());
            erste_16(h)
        },
    );
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    assert!(
        e.aus.contains(&format!("Rust-Paket: sha256 {sha}")),
        "{}",
        e.aus
    );
    for (name, unterbrochen) in [("C01-1", Value::Null), ("E02-1", Value::Bool(true))] {
        let l = f.lauf("b14", name, "lauf.json");
        assert_eq!(l["abgeschlossen"], true, "{l}");
        assert_eq!(l["unterbrochen"], unterbrochen, "{l}");
        let k = f.lauf("b14", name, "kennzahlen.json");
        assert_eq!(k["ausgang"], "abgeschlossen", "{k}");
        assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
        println!(
            "{name}: {} s, Prueflaeufe {}, {}",
            l["wanduhr_s"], k["prueflaeufe"], l["aufrufe"]
        );
        // Tests laufen nicht: nie ohne Warnung
        assert_eq!(
            f.zustaende()[&format!("b14-{name}")],
            "COMPLETED_WITH_WARNINGS"
        );
    }
    let k = f.lauf("b14", "C01-1", "kennzahlen.json");
    assert!(k["prueflaeufe"]["gezogen"].as_u64() >= Some(2), "{k}");
    let gemeldet = chat_anfragen(&f.server).iter().any(|a| {
        let t = a.to_string();
        t.contains("E0308") && t.contains("crates/proxy-cli/src/lib.rs:")
    });
    assert!(
        gemeldet,
        "Das Modell sieht den Baufehler mit Datei und Zeile"
    );
    f.aufheben("b14");
    println!("K2-14 ok: Rust-Aufgaben mit Prüfplan, Baufehler gemeldet und behoben");
}

// ---------------------------------------------------------------------------------------------
// KK-5.2: Anleitung

/// Angaben in Schritt 1 der Anleitung und die Umgebungsvariable mit dem Wert des Runners.
const ANGABEN: [(&str, &str); 7] = [
    ("Paket", "PSB_K2_PROGRAMME"),
    ("Basis", "PSB_K2_BASIS"),
    ("Toolchain", "PSB_K2_TOOLCHAIN"),
    ("ContainerName", "PSB_K2_CONTAINER"),
    ("ErwarteteSid", "PSB_K2_SID"),
    ("PrueflingOrdner", "PSB_K2_PRUEFLING_ORDNER"),
    ("Von", "PSB_K2_VON"),
];
/// Anzeige von `broker einrichten` vor dem Hash, den ein Mensch bestätigt.
const BEFUNDHASH: &str = "finding sha256: ";

/// Die Befehle der Anleitung: je Schritt genau ein Block, Schritte ab 1 in Folge.
fn schritte(anleitung: &str) -> Vec<String> {
    let teile: Vec<&str> = anleitung.split("\n### Schritt ").skip(1).collect();
    teile
        .iter()
        .enumerate()
        .map(|(i, t)| {
            assert!(t.starts_with(&format!("{}: ", i + 1)), "Schritt {}", i + 1);
            let t = t.split("\n## ").next().expect("teil");
            let bloecke: Vec<&str> = t.split("```powershell\n").skip(1).collect();
            assert_eq!(bloecke.len(), 1, "Schritt {}: genau ein Block", i + 1);
            let (befehl, _) = bloecke[0].split_once("\n```").expect("Ende des Blocks");
            assert!(befehl.is_ascii(), "Schritt {}: nur ASCII", i + 1);
            format!("{befehl}\n")
        })
        .collect()
}

/// Was `broker einrichten` hinterlässt: Ereignisse des Event Store der Reihe nach, bei Entscheidungen
/// mit Namen und Ergebnis, und das Journal des Brokers.
#[derive(Clone, Debug, PartialEq)]
struct Stand {
    ereignisse: Vec<String>,
    journal: Option<Vec<u8>>,
}

impl Stand {
    fn von(basis: &Path) -> Stand {
        let store = proxy_store::Store::open_read_only(&basis.join("events.db")).expect("store");
        let ereignisse = store
            .events()
            .expect("ereignisse")
            .iter()
            .map(|e| {
                let p = e.payload_value().expect("payload");
                match e.kind.as_str() {
                    "approval.decided" => {
                        format!("{} {} {}", e.kind, p["granted"], p["by"]["name"])
                    }
                    k => k.to_owned(),
                }
            })
            .collect();
        Stand {
            ereignisse,
            journal: std::fs::read(basis.join("zustand").join("jobs.log")).ok(),
        }
    }

    fn zahl(&self, art: &str) -> usize {
        self.ereignisse
            .iter()
            .filter(|e| e.starts_with(art))
            .count()
    }

    /// Angelegt mit genau einer erteilten Freigabe von alice
    fn eingerichtet(&self) {
        assert_eq!(self.zahl("approval.decided"), 1, "{self:?}");
        assert_eq!(self.zahl("approval.decided true \"alice\""), 1, "{self:?}");
        let j = String::from_utf8_lossy(self.journal.as_ref().expect("jobs.log")).into_owned();
        assert!(j.lines().next().expect("zeile").contains("\"genesis\""));
    }
}

/// Der eine Befehlsblock unter einer Überschrift außerhalb der Schritte (`### M4: `, `### Messblock`).
fn block_nach(anleitung: &str, titel: &str) -> String {
    let (_, t) = anleitung.split_once(titel).expect("Überschrift");
    let t = t.split("\n#").next().expect("teil");
    let bloecke: Vec<&str> = t.split("```powershell\n").skip(1).collect();
    assert_eq!(bloecke.len(), 1, "{titel}: genau ein Block");
    let (befehl, _) = bloecke[0].split_once("\n```").expect("Ende des Blocks");
    assert!(befehl.is_ascii(), "{titel}: nur ASCII");
    format!("{befehl}\n")
}

/// Schritt 1 mit den Angaben des Runners: genau diese sieben Zeilen, der Rest bleibt.
fn angaben(schritt: &str, wert: impl Fn(&str) -> String) -> String {
    let mut aus = String::new();
    for (i, z) in schritt.lines().enumerate() {
        match ANGABEN.get(i) {
            Some((name, _)) => {
                assert!(
                    z.starts_with(&format!("${name} = ")),
                    "Zeile {}: {z}",
                    i + 1
                );
                let w = wert(name);
                assert!(w.is_ascii() && !w.contains('\''), "{name}: {w}");
                aus.push_str(&format!("${name} = '{w}'\n"));
            }
            None => aus.push_str(&format!("{z}\n")),
        }
    }
    aus
}

/// Form der Anleitung auf jeder Plattform; die Vorlage der Broker-Konfiguration ist nach Schritt 6
/// vollständig.
#[test]
fn anleitung_hat_zwoelf_schritte() {
    let ordner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bench/k2");
    let text_der = std::fs::read_to_string(ordner.join("ANLEITUNG.md")).expect("anleitung");
    let s = schritte(&text_der);
    assert_eq!(s.len(), 12);
    let eins = angaben(&s[0], |n| format!("wert-{n}"));
    assert_eq!(eins.lines().count(), s[0].lines().count());
    for (name, _) in ANGABEN {
        assert!(eins.contains(&format!("${name} = 'wert-{name}'")), "{name}");
    }
    let vorlage = std::fs::read_to_string(ordner.join("broker.conf.vorlage")).expect("vorlage");
    assert!(vorlage.is_ascii());
    let marken: std::collections::BTreeSet<&str> = vorlage.split('@').skip(1).step_by(2).collect();
    assert_eq!(marken.len(), 6, "{marken:?}");
    for m in marken {
        assert_eq!(s[5].matches(&format!("'@{m}@'")).count(), 1, "{m}");
    }
    // Der Probelauf zählt nie als Messung
    assert!(s[10].contains("-Konfiguration TROCKEN-PROBE"), "{}", s[10]);
    assert!(!s.concat().contains("-Konfiguration K2"));
    // Die Messung steht nur im letzten Abschnitt: alle Aufgaben, Konfiguration K2 ist der Standard
    let messblock = block_nach(&text_der, "\n### Messblock\n");
    assert!(!messblock.contains("-Konfiguration") && !messblock.contains("-Aufgaben"));
    // K-V6a: Server und Dateien der VM heißen in der Anleitung wie im Messpaket und bei K1
    let m3 = block_nach(&text_der, "\n### M3: ");
    assert_eq!(
        m3,
        "wsl.exe -d k1-bench -u root -- /opt/k1/k2/k2_server.sh \
         /opt/k1/ablauf/konfiguration/K1-qwen3-coder-30b.toml 1 /var/k1/k2\n"
    );
    let k1 = ordner.join("../ablauf/konfiguration/K1-qwen3-coder-30b.toml");
    let hash = proxy_sandbox::protokoll::Sha256Hex::von_bytes(&std::fs::read(k1).expect("K1"));
    let skript = std::fs::read_to_string(ordner.join("server/k2_server.sh")).expect("server");
    assert!(skript.contains(&format!("K1_SHA256={}\n", hash.as_str())));
    for teil in [
        "tar -xkvf - -C /opt/k1 < k2-server.tar",
        "env -C /opt/k1/k2 sha256sum -c SHA256SUMS",
    ] {
        assert!(block_nach(&text_der, "\n### M2: ").contains(teil), "{teil}");
    }
    let alle: Vec<&str> = text_der
        .split("```powershell\n")
        .skip(1)
        .map(|b| b.split("\n```").next().expect("Ende des Blocks"))
        .collect();
    assert_eq!(alle.len(), 12 + 4 + 1);
    // Eingefügt im Fenster läuft nach `throw` die nächste Zeile weiter, außer in `& { }`
    for b in alle.iter().filter(|b| b.contains("throw ")) {
        assert!(b.starts_with("& {\n") && b.ends_with("\n}"), "{b}");
    }
}

/// K2-20: Variablen aus [`ANGABEN`], dazu `PSB_K2_SHELL`, `PSB_K2_PROXY_GOOSE` (Beispiel
/// `proxy-goose-ci`) und `PSB_K2_ERGEBNIS`. `PSB_K2_PROGRAMME` ist das ausgepackte Programmpaket.
///
/// Der Runner läuft erhöht. Das ausgelieferte `proxy-goose.exe` startet dort keinen Broker (das
/// prüft Schritt 8); danach tritt `proxy-goose-ci` an seine Stelle, dasselbe Programm mit Schalter.
#[test]
#[ignore = "nur in der Windows-CI mit dem Programmpaket (PSB_K2_PROGRAMME)"]
fn k2_anleitung() {
    let var = |n: &str| std::env::var(n).ok().filter(|w| !w.is_empty());
    let Some(programme) = var("PSB_K2_PROGRAMME").map(PathBuf::from) else {
        println!("NICHT AUSGEFUEHRT - PSB_K2_PROGRAMME fehlt");
        return;
    };
    let pflicht = |n: &str| var(n).unwrap_or_else(|| panic!("{n} fehlt"));
    let wert = |name: &str| {
        let (_, v) = ANGABEN.iter().find(|(n, _)| *n == name).expect("angabe");
        pflicht(v)
    };
    let text_der = std::fs::read_to_string(programme.join("ANLEITUNG.md")).expect("anleitung");
    let befehle = schritte(&text_der);
    let kopf = angaben(&befehle[0], wert);
    let basis = PathBuf::from(wert("Basis"));
    assert!(!basis.exists(), "{} ist neu", basis.display());

    // Modellserver an der Adresse aus profile.toml, mit Schlüssel
    let profil = proxy_models::Profile::aus_toml(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../crates/proxy-models/beispiel/profile.toml"),
        )
        .expect("profil"),
    )
    .expect("profil");
    let eintrag = &profil.profil("tief").expect("tief").server[0];
    let schluessel = "k2-dry-run-key-8c1d";
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten_auf(
        eintrag.adresse.port,
        skript(&eintrag.modell_alias, Vec::new()),
    ));
    server.aendern(|sk| {
        let props = props_json(
            &eintrag.modell_alias,
            &eintrag.modell_datei,
            u64::from(eintrag.kontext),
            u64::from(eintrag.slots),
        );
        sk.props = Props::Antwort(200, props);
        sk.schluessel = Some(schluessel.to_owned());
    });

    let ordner = tempfile::tempdir().expect("tempdir");
    let f = Fall {
        u: Umgebung {
            paket: basis.join("k2-messpaket"),
            shell: pflicht("PSB_K2_SHELL").into(),
            proxy: programme.join("proxy.exe"),
            proxy_goose: programme.join("proxy-goose.exe"),
            ergebnis: var("PSB_K2_ERGEBNIS").map(PathBuf::from),
            broker: None,
        },
        wurzel: basis.clone(),
        db: basis.join("events.db"),
        server,
        _ordner: ordner,
        _rt: rt,
    };
    // Ein Schritt wie in einem neuen Fenster: Schritt 1, dann sein Block. Ein Fehler hält an.
    let mit = |name: &str, kopf: &str, block: &str| {
        let datei = f._ordner.path().join(format!("schritt-{name}.ps1"));
        let t = format!(
            "$ErrorActionPreference = 'Stop'\n$global:LASTEXITCODE = 0\n{kopf}{block}exit $LASTEXITCODE\n"
        );
        std::fs::write(&datei, t).expect("schritt");
        let mut c = Command::new(&f.u.shell);
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&datei)
            // wie in einem normalen Fenster: der CI-Schritt vererbt den Modulpfad von PowerShell 7
            .env_remove("PSModulePath")
            .env("PROXY_MODELL_SCHLUESSEL", schluessel);
        c
    };
    let block = |n: usize| if n == 1 { "" } else { befehle[n - 1].as_str() };
    let befehl = |n: usize| mit(&n.to_string(), &kopf, block(n));
    let ohne_fehler = |name: &str, c: Command| {
        let e = gespraech(c, "\u{0}", |_| None);
        assert_eq!(e.code, 0, "Schritt {name}: {}\n{}", e.aus, e.err);
        println!("--- Schritt {name}\n{}", e.aus);
        e.aus
    };
    let ausfuehren = |name: &str, text: &str| ohne_fehler(name, mit(name, &kopf, text));
    let ohne_frage = |n: usize| ohne_fehler(&n.to_string(), befehl(n));

    ohne_frage(1);
    let aus = ohne_frage(2);
    for d in [
        "proxy-goose.exe",
        "proxy-sandbox-broker.exe",
        "k2-messpaket.zip",
    ] {
        assert!(aus.contains(&format!("ok {d}")), "{aus}");
    }
    let aus = ohne_frage(3);
    assert_eq!(aus.matches("angelegt: ").count(), 4, "{aus}");
    ohne_frage(4);
    ohne_frage(5);
    let aus = ohne_frage(6);
    assert!(!aus.contains('@'), "{aus}");
    ohne_frage(7);

    // Schritt 8 zuerst mit dem ausgelieferten Programm: erhöht startet es keinen Broker
    let e = gespraech(befehl(8), BEFUNDHASH, erste_16);
    assert_ne!(e.code, 0, "{}", e.aus);
    assert!(
        format!("{}{}", e.aus, e.err).contains("laeuft erhoeht - abgelehnt"),
        "{}\n{}",
        e.aus,
        e.err
    );
    assert!(
        std::fs::read_dir(basis.join("zustand"))
            .expect("zustand")
            .next()
            .is_none(),
        "kein Journal"
    );
    std::fs::copy(pflicht("PSB_K2_PROXY_GOOSE"), &f.u.proxy_goose).expect("tauschen");
    // K2-23: ohne gültige Bestätigung startet `broker einrichten` nicht einmal
    let leer = Stand::von(&basis);
    assert_eq!(leer.journal, None);
    let falsch = |h: &str| {
        let ende = if h.as_bytes()[15] == b'0' { '1' } else { '0' };
        format!("{}{ende}", &h[..15])
    };
    type Antwort<'a> = &'a dyn Fn(&str) -> Option<String>;
    let ungueltig: [(&str, Antwort<'_>); 5] = [
        ("Ende der Eingabe", &|_| None),
        ("fünf leere Zeilen", &|_| Some("\n\n\n\n".into())),
        ("falsches letztes Zeichen, fünfmal", &|h| {
            Some(vec![falsch(h); 5].join("\n"))
        }),
        ("zu kurz, zu lang, fremd, Wort, leer", &|h| {
            let (kurz, lang) = (&h[..15], &h[..17]);
            Some(format!("{kurz}\n{lang}\n{}\nExit\n", "0".repeat(16)))
        }),
        ("richtig erst nach der fünften Frage", &|h| {
            Some(format!("\n\n\n\n\n{}", erste_16(h)?))
        }),
    ];
    for (name, antwort) in ungueltig {
        let e = gespraech(befehl(8), BEFUNDHASH, antwort);
        assert_ne!(e.code, 0, "{name}: {}\n{}", e.aus, e.err);
        assert!(
            e.err.contains("nicht bestaetigt, nichts angelegt"),
            "{name}: {}",
            e.err
        );
        assert!(!format!("{}{}", e.aus, e.err).contains("approval "));
        assert_eq!(Stand::von(&basis), leer, "{name}");
        println!("K2-23 ok: {name}: abgelehnt, kein Journal, kein Ereignis");
    }
    // Der Befehl selbst, ohne den Block davor: Anfrage und Rücknahme stehen im Event Store, eine
    // erteilte Freigabe und ein Journal nicht.
    let direkt = "& $ProxyGoose broker einrichten --db $Db --von $Von --grund \"measurement K2\" \
                  --broker $Broker --broker-konfig $BrokerKonfig\n";
    let direkte: [(&str, Antwort<'_>); 2] = [
        ("leere Zeile", &|_| Some(String::new())),
        ("falsches letztes Zeichen", &|h| Some(falsch(h))),
    ];
    for (i, (name, antwort)) in direkte.into_iter().enumerate() {
        let e = gespraech(mit("8-direkt", &kopf, direkt), BEFUNDHASH, antwort);
        assert_eq!(e.code, 1, "{name}: {}\n{}", e.aus, e.err);
        assert!(e.err.contains("withdrawn, nothing created"), "{}", e.err);
        let s = Stand::von(&basis);
        assert_eq!(s.journal, None, "{name}");
        assert_eq!(s.zahl("approval.requested"), i + 1, "{name}: {s:?}");
        assert_eq!(s.zahl("approval.cancelled"), i + 1, "{name}: {s:?}");
        assert_eq!(s.zahl("approval.decided"), 0, "{name}: {s:?}");
        println!("K2-23 ok: direkt, {name}: zurückgezogen, kein Journal, nichts erteilt");
    }
    // Wiederholt: leer, falsch, dann richtig
    let e = gespraech(befehl(8), BEFUNDHASH, |h| {
        Some(format!("\n{}\nExit\n{}", falsch(h), erste_16(h)?))
    });
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    assert!(e.aus.contains("Exit: 0"), "{}", e.aus);
    println!("--- Schritt 8\n{}\n{}", e.aus, e.err);
    Stand::von(&basis).eingerichtet();
    println!(
        "K2-23 ok: leer, falsch, Wort, dann richtig: genau eine Freigabe von alice, Journal da"
    );
    let aus = ohne_frage(9);
    assert_eq!(json_von(&aus)["lage"], "bereit", "{aus}");
    // M2 und M4, soweit ohne VM möglich: Archiv über die Umleitung von cmd, nur lokal erreichbar
    let ziel = f._ordner.path().join("vm");
    std::fs::create_dir_all(&ziel).expect("vm");
    let m2: String = block_nach(&text_der, "\n### M2: ")
        .lines()
        .take(2)
        .map(|z| {
            z.replace("wsl.exe -d k1-bench -u root -- tar", "tar")
                .replace("/opt/k1", &pfad(&ziel))
                + "\n"
        })
        .collect();
    assert!(!m2.contains("wsl"), "{m2}");
    ausfuehren("M2", &m2);
    for d in ["k2_server.sh", "k2_relais.pl", "SHA256SUMS"] {
        assert!(ziel.join("k2").join(d).is_file(), "{d}");
    }
    let aus = ausfuehren("M4", &block_nach(&text_der, "\n### M4: "));
    assert!(aus.contains("127.0.0.1"), "{aus}");
    let aus = ohne_frage(10);
    assert!(aus.contains("\"seed\": 1"), "{aus}");

    let e = gespraech(befehl(11), LISTENHASH, |h| {
        let mut folge = loesung(&f, "probe1", "A01");
        folge.extend(loesung(&f, "probe1", "C01"));
        folge.extend(antworten_d01_e01(&f, "probe1"));
        f.server.aendern(|sk| sk.folge = folge.into());
        erste_16(h)
    });
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    laeufe_a01_d01_e01(&f, "probe1");
    let c01 = f.lauf("probe1", "C01-1", "lauf.json");
    assert_eq!(c01["abgeschlossen"], true, "{c01}");
    assert_eq!(f.zustaende()["probe1-C01-1"], "NOT_VERIFIED");
    let aus = ohne_frage(12);
    assert!(aus.contains("probe1-ergebnis.zip"), "{aus}");
    // Der Schlüssel steht in keiner Datei des Blocks (das ZIP enthält genau diesen Ordner)
    let mut offen = vec![basis.join("probe1")];
    while let Some(o) = offen.pop() {
        for e in std::fs::read_dir(&o).expect("lesen") {
            let e = e.expect("eintrag");
            if e.file_type().expect("art").is_dir() {
                offen.push(e.path());
                continue;
            }
            let t = std::fs::read(e.path()).expect("datei");
            let gefunden = t
                .windows(schluessel.len())
                .any(|w| w == schluessel.as_bytes());
            assert!(!gefunden, "Schlüssel in {}", e.path().display());
        }
    }
    f.aufheben("probe1");
    println!("K2-20 ok: Anleitung Schritt 1 bis 12 nachgestellt");

    // K2-21: Abschnitt Messung bis zur Freigabeliste mit allen 30 Aufgaben; ohne Bestätigung kein Lauf
    let basis2 = basis.with_file_name("proxy-k2-messung");
    assert!(!basis2.exists(), "{} ist neu", basis2.display());
    let kopf2 = angaben(&befehle[0], |n| match n {
        "Basis" => pfad(&basis2),
        n => wert(n),
    });
    let zweites = |n: usize| mit(&format!("m{n}"), &kopf2, block(n));
    let aus = ohne_fehler("3 (Messung)", zweites(3));
    assert_eq!(aus.matches("angelegt: ").count(), 3, "{aus}");
    assert_eq!(aus.matches("gibt es schon: ").count(), 1, "{aus}");
    for n in [4, 6, 7] {
        ohne_fehler(&format!("{n} (Messung)"), zweites(n));
    }
    let e = gespraech(zweites(8), BEFUNDHASH, erste_16);
    assert_eq!(e.code, 0, "{}\n{}", e.aus, e.err);
    let aus = ohne_fehler("9 (Messung)", zweites(9));
    assert_eq!(json_von(&aus)["lage"], "bereit", "{aus}");
    let anfragen = chat_anfragen(&f.server).len();
    let messblock = block_nach(&text_der, "\n### Messblock\n");
    let e = gespraech(mit("messblock", &kopf2, &messblock), LISTENHASH, |_| {
        Some("nein".into())
    });
    assert_eq!(e.code, 1, "{}\n{}", e.aus, e.err);
    assert!(e.err.contains("Nicht bestaetigt"), "{}", e.err);
    let liste =
        std::fs::read_to_string(basis2.join("k2-w1").join("freigabeliste.txt")).expect("liste");
    println!("{liste}");
    assert!(
        liste.contains("Konfiguration K2, Wiederholung 1"),
        "{liste}"
    );
    for (art, zahl) in [
        ("arbeitsplan", 17),
        ("pruefplan", 17),
        ("ohne-pruefplan", 13),
    ] {
        let n = liste
            .lines()
            .filter(|z| z.split_whitespace().nth(1) == Some(art))
            .count();
        assert_eq!(n, zahl, "{art}: {liste}");
    }
    assert_eq!(
        chat_anfragen(&f.server).len(),
        anfragen,
        "keine Modellanfrage"
    );
    assert!(!basis2.join("k2-w1/laeufe/A01-1/lauf.json").exists());
    println!("K2-21 ok: Messblock mit 30 Aufgaben bis zur Freigabeliste, kein Lauf");

    // K2-22: Schritt 8 im Konsolenfenster, eingefügt und getippt wie von einem Menschen
    let basis3 = basis.with_file_name("proxy-k2-konsole");
    assert!(!basis3.exists(), "{} ist neu", basis3.display());
    let kopf3 = angaben(&befehle[0], |n| match n {
        "Basis" => pfad(&basis3),
        n => wert(n),
    });
    for n in [3, 4, 6, 7] {
        ohne_fehler(
            &format!("{n} (Konsole)"),
            mit(&format!("k{n}"), &kopf3, block(n)),
        );
    }
    let programme_des_blocks = json!(["proxy-goose", "proxy-sandbox-broker"]);
    // Einfügen: jede Zeile endet mit Enter, dahinter noch eines zu viel
    let einfuegen = |t: &str| t.replace('\n', "\r");
    let fenster = |name: &str, befehl: &str, schritte: Vec<Value>| {
        let mut alle = vec![
            json!({"warte": "PS [^\n]*> ?", "ruhe": 1000, "sende": einfuegen(&kopf3)}),
            json!({"ruhe": 1500, "sende": einfuegen(befehl)}),
        ];
        alle.extend(schritte);
        // Das Fenster lebt noch und nichts läuft weiter
        alle.push(json!({"ruhe": 1500, "keine": programme_des_blocks}));
        alle.push(json!({"sende": "\"lebt $(40+2)\"\r"}));
        alle.push(json!({"warte": "lebt 42", "ruhe": 500}));
        let plan = f._ordner.path().join(format!("{name}.json"));
        let ausgabe = f._ordner.path().join(format!("{name}.txt"));
        std::fs::write(&plan, Value::from(alle).to_string()).expect("plan");
        let mut c = Command::new(&f.u.shell);
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bench/k2/test/konsole.ps1"))
            .arg("-Schritte")
            .arg(&plan)
            .arg("-Ausgabe")
            .arg(&ausgabe)
            .env_remove("PSModulePath");
        let e = gespraech(c, "\u{0}", |_| None);
        let t = std::fs::read_to_string(&ausgabe).unwrap_or_default();
        println!("--- Fenster {name}\n{t}\n---");
        let fehler = (e.code != 0).then(|| format!("{}{}", e.aus, e.err));
        (t, fehler)
    };
    // Alle Fälle laufen, auch nach einem Mangel; am Ende muss die Liste leer sein
    let mut maengel: Vec<String> = Vec::new();
    let mut werten = |name: &str, fehler: Option<String>, gut: bool, satz: &str| {
        if fehler.is_none() && gut {
            println!("K2-22 ok: {name}: {satz}");
        } else {
            let s = Stand::von(&basis3);
            maengel.push(format!("{name}: {fehler:?}, Bedingung {gut}, {s:?}"));
        }
    };
    let start = json!({"prozess": "proxy-goose"});
    let frage = json!({"warte": "\\([1-5]/5\\)", "ruhe": 1500});
    let tippen = |t: &str| json!({ "sende": t });
    let schritt8 = block(8);
    let leer = Stand::von(&basis3);
    assert_eq!(leer.journal, None);
    for (name, eingaben) in [
        (
            "strg-c-an-der-frage",
            vec![
                start.clone(),
                tippen("\r"),
                frage.clone(),
                tippen("{FALSCH}\r"),
                frage.clone(),
                tippen("\u{3}"),
            ],
        ),
        (
            "strg-c-beim-start-des-brokers",
            vec![start.clone(), tippen("\u{3}")],
        ),
        (
            "fuenfmal-falsch",
            [tippen("\r"), frage.clone()]
                .into_iter()
                .chain((0..5).flat_map(|_| [json!({"ruhe": 500, "sende": "{FALSCH}\r"})]))
                .collect(),
        ),
    ] {
        let (t, fehler) = fenster(name, schritt8, eingaben);
        let gut = !t.contains("Exit: 0") && !t.contains("approval ") && Stand::von(&basis3) == leer;
        werten(
            name,
            fehler,
            gut,
            "kein Journal, kein Ereignis, kein Programm übrig",
        );
    }
    // Ursache auf dem Messrechner: beim direkten Befehl zählt ein Enter während des Starts als Antwort
    let name = "enter-vor-der-frage-direkt";
    let (t, fehler) = fenster(
        name,
        direkt,
        vec![
            start.clone(),
            tippen("\r"),
            json!({"warte": "withdrawn, nothing created"}),
        ],
    );
    let s = Stand::von(&basis3);
    let gut = t.contains("does not match the finding")
        && s.journal.is_none()
        && s.zahl("approval.cancelled") == 1
        && s.zahl("approval.decided") == 0;
    werten(
        name,
        fehler,
        gut,
        "Ursache nachgestellt, die Freigabe ist zurückgezogen",
    );
    // Deutsche Codepage; über die Standardeingabe (K2-23) steht die Konsole der CI auf UTF-8
    let name = "leer-falsch-richtig";
    let (_, fehler) = fenster(
        name,
        &format!("chcp.com 850\n{schritt8}"),
        vec![
            start,
            tippen("\r"),
            frage.clone(),
            tippen("{FALSCH}\r"),
            frage,
            tippen("{HASH16}\r"),
            json!({"warte": "Exit: 0"}),
        ],
    );
    werten(name, fehler, true, "bestätigt, Exit: 0");
    assert!(maengel.is_empty(), "{}", maengel.join("\n"));
    Stand::von(&basis3).eingerichtet();
    let aus = ohne_fehler("9 (Konsole)", mit("k9", &kopf3, block(9)));
    assert_eq!(json_von(&aus)["lage"], "bereit", "{aus}");
    println!(
        "K2-22 ok: im Konsolenfenster bestätigt, genau eine Freigabe von alice, Broker bereit"
    );
}
