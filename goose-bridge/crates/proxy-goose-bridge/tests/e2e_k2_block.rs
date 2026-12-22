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
//!
//! Mit echtem Broker und GCC (nur Windows-CI, Job `gcc-einzelschritte`):
//! - K2-11 AK-13 (KK-4.1): Plan zwischen Liste und Bestätigung ausgetauscht, kein Lauf startet.
//! - K2-12 KK-4.2: A01, D01 und E01 mit Unterbrechung nach Schritt 2 in einem Block.
//! - K2-13 KK-4.3: Zeitgrenze während eines Prüflaufs, beim Broker bleibt kein Auftrag offen.
//!
//! Umgebung: `PSB_K2_PAKET` (ausgepackter Ordner `k2-messpaket`), `PSB_K2_SHELL` (`powershell.exe`
//! oder `pwsh`), `PSB_K2_PROXY` (`proxy`), optional `PSB_K2_PROXY_GOOSE` (unter Windows das Beispiel
//! `proxy-goose-ci`) und `PSB_K2_ERGEBNIS` (Ordner für die Ergebnis-ZIPs, Auswertung in Linux). Mit
//! Broker dazu `PSB_GCC_BROKER`, `PSB_K2_KONFIG`, `PSB_K2_PRUEFLING`, `PSB_ERHOEHT_ERLAUBT=ci`.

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
    KONTEXT, MODELL,
};
use serde_json::Value;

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
    assert!(!f.wurzel.join("b2").exists(), "nichts angelegt");
    assert!(chat_anfragen(&f.server).is_empty());
    println!("K2-02 ok: verändertes Paket und falsche Angaben abgelehnt");

    // K2-03
    let e = gespraech(f.befehl(&paket, "b3", "D01,E02", &[]), LISTENHASH, |h| {
        let e02 = f.kopie("b3", "E02-1");
        let l = referenz("E02", &e02);
        let w = |datei: &str, vor: &str| schreibt(&e02, &l, datei, vor);
        let folge = vec![
            text(&antwort_d01(&f.u.proxy)),
            w("crates/proxy-cli/src/lib.rs", ""),
            w("crates/proxy-cli/tests/cli.rs", "SCHRITT 1 ERLEDIGT"),
            w("docs/ARCHITECTURE.md", "SCHRITT 2 ERLEDIGT"),
            haengt(),
        ];
        // eigene Folge: Das harte Ende kann vor der hängenden Anfrage liegen
        let danach = vec![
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
    assert_eq!(gesamt, 6, "ohne den abgebrochenen Aufruf: {k}");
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
            std::fs::write(&anders, t.replace("\"max_laeufe\": 8", "\"max_laeufe\": 9"))
                .expect("schreiben");
            let anders = pfad(&anders);
            let mut a = vec!["plan", "vorlegen", "--db", &db, "--task", "tausch-B01-1"];
            a.extend(["--vorlage", anders.as_str()]);
            a.extend(broker);
            assert_eq!(f.goose(&a)["max_laeufe"], 9);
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
            let (a01, e01) = (f.kopie("b1", "A01-1"), f.kopie("b1", "E01-1"));
            let (la, le) = (referenz("A01", &a01), referenz("E01", &e01));
            let mut folge: Vec<Chat> = la.keys().map(|d| schreibt(&a01, &la, d, "")).collect();
            folge.push(text("Done."));
            folge.push(text(&antwort_d01(&f.u.proxy)));
            let w = |datei: &str| schreibt(&e01, &le, &format!("libs/core/{datei}"), "");
            folge.extend([
                w("include/clib/core/checked.h"),
                w("src/checked.c"),
                text("SCHRITT 1 ERLEDIGT"),
                w("tests/unit/test_checked.c"),
                text("SCHRITT 2 ERLEDIGT"),
                w("library.json"),
                haengt(),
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
    for (name, unterbrochen) in [
        ("A01-1", Value::Null),
        ("D01-1", Value::Null),
        ("E01-1", Value::Bool(true)),
    ] {
        let l = f.lauf("b1", name, "lauf.json");
        assert_eq!(l["abgeschlossen"], true, "{l}");
        assert_eq!(l["unterbrochen"], unterbrochen, "{l}");
        println!("{name}: {} s, {}", l["wanduhr_s"], l["aufrufe"]);
    }
    let k = f.lauf("b1", "E01-1", "kennzahlen.json");
    assert_eq!(k["ausgang"], "abgeschlossen", "{k}");
    assert_eq!(k["zuege"]["ohne_ende"], 1, "{k}");
    assert_eq!(k["prueflaeufe"]["offen"], 0, "{k}");
    let z = f.zustaende();
    assert_eq!(z["b1-A01-1"], "COMPLETED");
    assert_eq!(z["b1-D01-1"], "NOT_VERIFIED");
    assert_eq!(z["b1-E01-1"], "COMPLETED");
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
