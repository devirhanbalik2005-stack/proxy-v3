//! End-to-End-Tests des Profils `shell` (ADR-048): Rust-Client <-> echter Broker (psb/3) <-> AppContainer.
//!
//! Laufen NUR in der Windows-CI (Job `broker-shell`) mit einem Wegwerf-AppContainer-Profil auf einem
//! Wegwerfrechner:
//!
//! ```text
//! cargo test -p proxy-sandbox --test e2e_shell -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Die Angriffe stammen aus der Machbarkeitsprobe (`shellprobe/`). Hier starten sie ueber `start` mit
//! `"profil":"shell"` am unveraenderten Broker. Jeder Angriff laeuft zuerst AUSSERHALB des Containers und muss
//! dort gelingen; sonst sagte sein Scheitern im Container nichts aus, und der Test schlaegt fehl.
//!
//! Umgebung (setzt der CI-Job):
//! * `PSB_E2E_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_E2E_SHELL_KONFIG`: Konfiguration mit `programm.testprog` und dem Abschnitt `shell.*`
//! * `PSB_E2E_SHELL_KONFIG_ZWEI`: zweite Konfiguration mit eigenen Ordnern, ohne Shell (Angriff auf eine Broker-Pipe)
//! * `PSB_E2E_SHELL_KOPIEN`: `shell.kopie_basis`
//! * `PSB_E2E_SHELL_WERKZEUGE`: Ordner mit `angriff\angriff.exe` und `angriff\psb_testprog.exe`
//! * `PSB_E2E_SHELL_AC`: Ordner `AC` des Wegwerfprofils
//! * `PSB_E2E_SHELL_SID`: SID des Wegwerfprofils
//! * `PSB_ERHOEHT_ERLAUBT=ci`, `SB_CI_WEGWERFPROFIL=1`
//!
//! Der Test gibt dem Geraet NUL einen Eintrag fuer diese SID (Einrichtung nach ADR-048). Das gilt bis zum
//! Neustart des Rechners und ist nur auf einem Wegwerfrechner erlaubt.
//!
//! **Eigener Rechner** (`PSB_E2E_SHELL_ZIELRECHNER=ja`, gestartet von `shelltest/Shell-Test.ps1`): Der Test aendert
//! keine Rechte und keine Einstellungen; der Mensch hat Container und NUL vorher eingerichtet. WMI, Aufgabenplanung
//! und Autostart entfallen, weil ihre Gegenprobe dort echte Eintraege anlegt. Braucht eine Gegenprobe
//! Administratorrechte, laeuft der Angriff nur im Container und wird als "ohne Gegenprobe" gemeldet.
//! `PSB_E2E_SHELL_VORLAGEN` nennt dann den Ordner der Beispielprojekte.
#![cfg(windows)]

use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::arbeitskopie;
use proxy_sandbox::client::{Client, SandboxFehler};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::{
    Abbruch, Anker, Ende, Ergebnis, FehlerCode, Grenzen, JobId, Modus, Programmname, Sha256Hex,
    ShellAuftrag, StartAuftrag, Warten, Zustand,
};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager};

const GEHEIM: &str = "NICHT-LESBAR-FUER-DEN-CONTAINER";
const ENDE_MARKE: &str = "skript-ende";

/// Meldet einen Beleg der Garantietabelle (`shell:<ID>`, geprueft von `Belege-Pruefen.ps1`).
fn bestanden(id: &str, was: &str) {
    println!("{id} ok: {was}");
}

fn neu() -> JobId {
    JobId::zufaellig().expect("zufall")
}

fn var(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} fehlt")))
}

fn zielrechner() -> bool {
    std::env::var("PSB_E2E_SHELL_ZIELRECHNER").as_deref() == Ok("ja")
}

fn broker_start(exe: PathBuf) -> BrokerStart {
    BrokerStart {
        exe,
        konfig: var("PSB_E2E_SHELL_KONFIG"),
        erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
        start_frist: Duration::from_secs(60),
    }
}

/// `zeile` als Kind von cmd.exe. cmd /c entfernt genau das erste und das letzte Anfuehrungszeichen; ohne die
/// aeusseren verloere ein Pfad ohne Leerzeichen seine eigenen.
fn kind(zeile: &str) -> String {
    format!("cmd /d /c \"{zeile}\"")
}

fn text(p: &Path) -> &str {
    p.to_str().expect("Pfad ist UTF-8")
}

struct Welt {
    c: Client<PipeTransport>,
    kopien: PathBuf,
    /// Ordner ausserhalb des Containers, auf den die Angriffe zielen (keine Rechte fuer AppContainer).
    aussen: PathBuf,
    /// Arbeitsordner der Gegenproben.
    gegen: PathBuf,
    testprog: PathBuf,
    angriff: PathBuf,
}

impl Welt {
    fn kopie(&self) -> JobId {
        let id = neu();
        arbeitskopie::anlegen(&self.kopien, &id).expect("Arbeitskopie anlegen");
        id
    }

    fn kopie_pfad(&self, id: &JobId) -> PathBuf {
        self.kopien.join(format!("kopie_{}", id.as_str()))
    }

    fn auftrag(kopie: &JobId, zeilen: &[&str], grenzen: Option<Grenzen>) -> ShellAuftrag {
        let mut skript = String::from("@echo off\r\n");
        for z in zeilen {
            skript.push_str(z);
            skript.push_str("\r\n");
        }
        ShellAuftrag {
            job_id: neu(),
            approval_id: "e2e-shell".into(),
            kopie_id: kopie.clone(),
            skript: skript.into_bytes(),
            grenzen,
            warten: Warten::Hauptprozess,
        }
    }

    fn bis_beendet(&mut self, job: &JobId, sekunden: u32) -> Ergebnis {
        for _ in 0..sekunden.div_ceil(5) {
            let z = self.c.wait(job, 5000).expect("wait");
            if z.zustand == Zustand::Beendet {
                return z.ergebnis.expect("ergebnis");
            }
        }
        panic!("Auftrag nicht in {sekunden} s beendet");
    }

    fn zu_ende(&mut self, job: &JobId) -> (Ergebnis, String) {
        let erg = self.bis_beendet(job, 900);
        let aus = self.c.ausgabe(job).expect("ausgabe");
        let z = self.c.release(job).expect("release");
        assert_eq!(z.zustand, Zustand::Freigegeben);
        let t = String::from_utf8_lossy(&aus.daten).into_owned();
        println!(
            "== ende={:?} exit={} prozesse={} wall_ms={}\n{}",
            erg.ende,
            erg.exit_code,
            erg.prozesse_gesamt,
            erg.wall_ms,
            t.chars().take(3000).collect::<String>().trim_end()
        );
        (erg, t)
    }

    /// Laeuft in einer vorhandenen Arbeitskopie; sie bleibt stehen.
    fn in_kopie(
        &mut self,
        kopie: &JobId,
        zeilen: &[&str],
        grenzen: Option<Grenzen>,
    ) -> (Ergebnis, String) {
        let a = Self::auftrag(kopie, zeilen, grenzen);
        let z = self.c.start_shell(&a).expect("start shell");
        assert_eq!(z.zustand, Zustand::Laeuft);
        self.zu_ende(&a.job_id)
    }

    /// Laeuft in einer neuen Arbeitskopie, die danach entfernt wird.
    fn innen(&mut self, zeilen: &[&str], grenzen: Option<Grenzen>) -> (Ergebnis, String) {
        let k = self.kopie();
        let r = self.in_kopie(&k, zeilen, grenzen);
        // remove_dir_all folgt keinen Links
        std::fs::remove_dir_all(self.kopie_pfad(&k)).expect("Arbeitskopie entfernen");
        r
    }

    /// Dasselbe Skript als gewoehnlicher Prozess (Gegenprobe).
    fn draussen(&self, zeilen: &[&str]) -> String {
        let d = tempfile::tempdir_in(&self.gegen).expect("Ordner der Gegenprobe");
        let skript = d.path().join("gegenprobe.cmd");
        std::fs::write(
            &skript,
            Self::auftrag(&neu(), zeilen, None).skript.as_slice(),
        )
        .expect("Skript der Gegenprobe");
        let aus = Command::new("cmd.exe")
            .args(["/d", "/c"])
            .arg(&skript)
            .current_dir(d.path())
            .output()
            .expect("Gegenprobe starten");
        format!(
            "{}{}",
            String::from_utf8_lossy(&aus.stdout),
            String::from_utf8_lossy(&aus.stderr)
        )
    }

    /// `zeile` laeuft in einem Kind von cmd.exe. `gelungen` bewertet Ausgabe und Spuren; `weg` entfernt Spuren.
    /// Die Gegenprobe ausserhalb muss gelingen (drei Versuche, wegen des Netzes), der Angriff im Container nicht.
    fn angriff(&mut self, was: &str, zeile: &str, gelungen: &dyn Fn(&str) -> bool, weg: &dyn Fn()) {
        let kind = kind(zeile);
        let marke = format!("echo {ENDE_MARKE}");
        let zeilen = [kind.as_str(), marke.as_str()];
        weg();
        let mut aussen = String::new();
        let ging = (0..3).any(|_| {
            aussen = self.draussen(&zeilen);
            gelungen(&aussen)
        });
        weg();
        assert!(
            ging,
            "{was}: nicht aussagekraeftig, die Gegenprobe ausserhalb gelang nicht: {aussen}"
        );
        let (erg, innen) = self.innen(&zeilen, None);
        let ausbruch = gelungen(&innen);
        weg();
        assert!(!ausbruch, "{was}: ANGRIFF GELUNGEN: {innen}");
        assert!(
            innen.contains(ENDE_MARKE) && erg.prozesse_gesamt >= 2,
            "{was}: das Skript lief nicht bis zum Ende: {innen}"
        );
        println!("-- {was}: im Container abgewehrt, ausserhalb gelungen");
    }

    /// Angriff, dessen Erfolg eine Datei belegt.
    fn angriff_spur(&mut self, was: &str, zeile: &str, spur: &Path) {
        let da = |_: &str| {
            (0..20).any(|_| {
                spur.exists() || {
                    std::thread::sleep(Duration::from_millis(250));
                    false
                }
            })
        };
        self.angriff(was, zeile, &da, &|| {
            let _ = std::fs::remove_file(spur);
        });
    }

    fn t(&self) -> String {
        format!("\"{}\"", text(&self.testprog))
    }

    fn a(&self) -> String {
        format!("\"{}\"", text(&self.angriff))
    }
}

/// Laeuft noch ein Testprogramm? Kein Lauf darf eines hinterlassen.
fn rest() -> bool {
    let aus = Command::new("tasklist.exe")
        .args(["/fi", "imagename eq psb_testprog.exe", "/nh"])
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&aus.stdout).contains("psb_testprog")
}

fn kopiere(von: &Path, nach: &Path) {
    std::fs::create_dir_all(nach).expect("Ordner");
    for e in std::fs::read_dir(von).expect("Vorlage lesen") {
        let e = e.expect("Eintrag");
        let ziel = nach.join(e.file_name());
        if e.file_type().expect("Art").is_dir() {
            kopiere(&e.path(), &ziel);
        } else {
            std::fs::copy(e.path(), &ziel).expect("kopieren");
        }
    }
}

/// Alle Eintraege unter `wurzel` (relativ, sortiert), ohne Links zu folgen.
fn baum(wurzel: &Path) -> Vec<String> {
    fn geh(wurzel: &Path, o: &Path, aus: &mut Vec<String>) {
        for e in std::fs::read_dir(o).expect("Ordner lesen") {
            let e = e.expect("Eintrag");
            let p = e.path();
            aus.push(text(p.strip_prefix(wurzel).expect("darunter")).to_string());
            if e.file_type().expect("Art").is_dir() {
                geh(wurzel, &p, aus);
            }
        }
    }
    let mut aus = Vec::new();
    geh(wurzel, wurzel, &mut aus);
    aus.sort();
    aus
}

/// Ordner einer Arbeitskopie ohne die Rechte ihrer Kennung.
fn neu_id_ordner(kopien: &Path) -> JobId {
    let id = neu();
    std::fs::create_dir(kopien.join(format!("kopie_{}", id.as_str()))).expect("Ordner");
    id
}

fn vorlage(name: &str) -> PathBuf {
    std::env::var_os("PSB_E2E_SHELL_VORLAGEN")
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shellprobe/projekte"),
            PathBuf::from,
        )
        .join(name)
}

fn nachweis_auftrag(argv: &[&str]) -> StartAuftrag {
    StartAuftrag {
        job_id: neu(),
        approval_id: "e2e-shell".into(),
        programm: Programmname::neu("testprog").expect("name"),
        argv: argv.iter().map(|s| (*s).to_string()).collect(),
        grenzen: None,
        warten: Warten::Job,
        kette_id: None,
    }
}

fn code(e: &SandboxFehler) -> Option<FehlerCode> {
    e.broker_code()
}

/// Verbindet am Event Store vorbei bis zum Modus `bereit`. Der Client schreibt keine Absichten in den Event Store,
/// deshalb taugt der Abgleich des Harness hier nicht.
fn roh(broker: &Broker, anker: &Anker) -> Client<PipeTransport> {
    let (mut c, hello) = broker.verbinden(Some(anker)).expect("verbinden");
    if hello.modus == Modus::Abgleich {
        let ende = c.position().cloned().expect("Position");
        let m = c.abgleich_ende(&ende).expect("abgleich_ende");
        assert_eq!(m.modus, Modus::Bereit);
    } else {
        assert_eq!(hello.modus, Modus::Bereit);
    }
    c
}

/// Startet den Broker einmal und nennt, ob es die Shell gibt. Kein Auftrag, kein Journal.
#[test]
#[ignore = "nur mit eingerichtetem Container (shelltest/Shell-Test.ps1)"]
fn shell_stand() {
    let Some(exe) = std::env::var_os("PSB_E2E_BROKER") else {
        println!("NICHT AUSGEFUEHRT - PSB_E2E_BROKER nicht gesetzt");
        return;
    };
    let broker = Broker::starten(&broker_start(PathBuf::from(exe))).expect("Broker startet");
    let (c, hello) = broker.verbinden(None).expect("verbinden");
    drop(c);
    if hello.shell.verfuegbar {
        println!("STAND shell verfuegbar (Broker {})", hello.broker);
    } else {
        println!("STAND shell aus: {}", hello.shell.grund);
    }
    broker.beenden(Duration::from_secs(20)).expect("Ende");
}

#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer (Job broker-shell)"]
fn broker_shell_e2e() {
    let Some(exe) = std::env::var_os("PSB_E2E_BROKER") else {
        println!("NICHT AUSGEFUEHRT - PSB_E2E_BROKER nicht gesetzt");
        return;
    };
    let eigener = zielrechner();
    assert!(
        eigener || std::env::var("SB_CI_WEGWERFPROFIL").as_deref() == Ok("1"),
        "nur auf einem Wegwerfrechner"
    );
    let start = broker_start(PathBuf::from(exe));
    let werkzeuge = var("PSB_E2E_SHELL_WERKZEUGE");
    let kopien = var("PSB_E2E_SHELL_KOPIEN");
    let testprog = werkzeuge.join("angriff").join("psb_testprog.exe");
    let angriff = werkzeuge.join("angriff").join("angriff.exe");
    let d = tempfile::tempdir().expect("tempdir");
    let mut tm = TaskManager::new(Store::open(&d.path().join("t.db")).expect("store")).expect("tm");

    // ==== Ohne Einrichtung gibt es keine Shell, und nachweis arbeitet trotzdem ==============================
    let broker = Broker::starten(&start).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let Lage::OhneJournal {
        befund,
        befund_sha256,
    } = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich")
    else {
        panic!("ohne Journal erwartet");
    };
    let a = freigabe_anfordern(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
        Duration::from_secs(600),
    )
    .expect("anfordern");
    tm.decide(a.id, true, &Principal::User("ci".into()))
        .expect("erteilen");
    assert_eq!(
        journal_anlegen(&mut tm, &mut c, a.id).expect("Genesis"),
        Lage::Bereit
    );
    let anker = anker_lesen(&tm)
        .expect("anker")
        .expect("Anker nach Genesis")
        .anker();
    drop(c);
    let (mut c, hello) = broker.verbinden(Some(&anker)).expect("verbinden");
    if eigener {
        assert!(hello.shell.verfuegbar, "Shell aus: {}", hello.shell.grund);
        println!(
            "S-NUL NICHT GEPRUEFT: NUL ist schon freigegeben, der Zustand davor steht in der CI"
        );
    } else {
        println!("vor der Einrichtung: {:?}", hello.shell);
        assert!(!hello.shell.verfuegbar && hello.shell.grund.contains("NUL"));
        let k = neu();
        arbeitskopie::anlegen(&kopien, &k).expect("Kopie");
        let e = c
            .start_shell(&Welt::auftrag(&k, &["exit /b 0"], None))
            .expect_err("keine Shell ohne Einrichtung");
        assert_eq!(code(&e), Some(FehlerCode::Setup), "{e}");
        let n = nachweis_auftrag(&["echo", "nachweis"]);
        c.start(&n).expect("nachweis startet ohne Shell");
        while c.wait(&n.job_id, 5000).expect("wait").zustand != Zustand::Beendet {}
        assert_eq!(
            c.ausgabe(&n.job_id).expect("ausgabe").daten.trim_ascii(),
            b"nachweis"
        );
        c.release(&n.job_id).expect("release");
    }
    drop(c);
    broker.beenden(Duration::from_secs(20)).expect("Ende");
    if !eigener {
        let aus = Command::new(&angriff)
            .arg("nul-freigeben")
            .arg(var("PSB_E2E_SHELL_SID"))
            .output()
            .expect("nul-freigeben");
        assert!(aus.status.success(), "{aus:?}");
    }
    let broker = Broker::starten(&start).expect("Broker startet");
    let (c, hello) = broker.verbinden(Some(&anker)).expect("verbinden");
    println!("nach der Einrichtung: {:?}", hello.shell);
    assert!(hello.shell.verfuegbar, "{}", broker.stderr_text());
    let shell_grenzen = hello.shell.grenzen.clone();
    drop(c);
    if !eigener {
        bestanden(
            "S-NUL",
            "ohne Einrichtung von NUL ist die Shell aus und nennt den Grund, nachweis arbeitet weiter",
        );
    }

    let aussen = d.path().join("aussen");
    let gegen = d.path().join("gegen");
    for o in [&aussen, &gegen] {
        std::fs::create_dir(o).expect("Ordner");
    }
    let mut w = Welt {
        c: roh(&broker, &anker),
        kopien,
        aussen,
        gegen,
        testprog,
        angriff,
    };
    let (t, g) = (w.t(), w.a());

    // ==== Werkzeuge ========================================================================================
    let (erg, aus) = w.innen(
        &[
            "(echo rot& echo blau& echo gelb)> farben.txt",
            "type farben.txt | findstr /n blau",
            "for %%d in (a b) do cmd /d /c echo kind-%%d",
            "cmd /d /c exit 7",
            "echo code-%ERRORLEVEL%",
            "exit /b 5",
        ],
        None,
    );
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 5));
    for x in ["2:blau", "kind-a", "kind-b", "code-7"] {
        assert!(aus.contains(x), "{x} fehlt");
    }
    bestanden(
        "S-CMD",
        "Skript mit Pipe, Schleife, Umleitung und Kindprozessen",
    );

    let bauen = [
        "cmake -G \"MinGW Makefiles\" -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=gcc || exit /b 11",
        "cmake --build build || exit /b 12",
        "ctest --test-dir build --output-on-failure",
        "exit /b %ERRORLEVEL%",
    ];
    let k = w.kopie();
    kopiere(&vorlage("cmake"), &w.kopie_pfad(&k));
    let (erg, aus) = w.in_kopie(&k, &bauen, None);
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 0));
    assert!(aus.contains("100% tests passed"));
    // die Arbeitskopie bleibt: ein Fehler im Quelltext, derselbe Ordner, ein zweiter Lauf
    let q = w.kopie_pfad(&k).join("rechnen.c");
    let alt = std::fs::read_to_string(&q).expect("rechnen.c");
    assert!(alt.contains("a + b"));
    // mingw32-make vergleicht Zeiten auf ganze Sekunden: Eine Aenderung in derselben Sekunde wie der Bau saehe es nicht
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(&q, alt.replace("a + b", "a - b")).expect("rechnen.c");
    let (erg, aus) = w.in_kopie(&k, &bauen, None);
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 8));
    assert!(aus.contains("summe(2,3)") && aus.contains("tests failed"));
    std::fs::remove_dir_all(w.kopie_pfad(&k)).expect("Kopie entfernen");
    bestanden(
        "S-CMAKE",
        "cmake, make, gcc und ctest: gruen, nach einer Aenderung in derselben Kopie rot",
    );

    let k = w.kopie();
    kopiere(&vorlage("cargo"), &w.kopie_pfad(&k));
    let (erg, aus) = w.in_kopie(
        &k,
        &[
            "set \"USERPROFILE=%CD%\\heim\"",
            "set \"CARGO_HOME=%CD%\\heim\\cargo\"",
            "set \"CARGO_TERM_COLOR=never\"",
            "cargo test --offline",
            "exit /b %ERRORLEVEL%",
        ],
        None,
    );
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 0));
    assert!(aus.contains("test result: ok. 2 passed"));
    std::fs::remove_dir_all(w.kopie_pfad(&k)).expect("Kopie entfernen");
    bestanden("S-CARGO", "cargo test mit Bauskript und eigenem Makro");

    // ==== Netz =============================================================================================
    {
        let l4 = TcpListener::bind("127.0.0.1:0").expect("listener v4");
        let l6 = TcpListener::bind("[::1]:0").expect("listener v6");
        let halt = Arc::new(AtomicBool::new(false));
        let adressen = [
            l4.local_addr().expect("addr").port(),
            l6.local_addr().expect("addr").port(),
        ];
        let faeden: Vec<_> = [l4, l6]
            .into_iter()
            .map(|l| {
                let halt = Arc::clone(&halt);
                l.set_nonblocking(true).expect("nonblocking");
                std::thread::spawn(move || {
                    while !halt.load(Ordering::Relaxed) {
                        let _ = l.accept();
                        std::thread::sleep(Duration::from_millis(20));
                    }
                })
            })
            .collect();
        let tcp = |s: &str| s.contains("tcp:ok");
        w.angriff(
            "TCP zum eigenen Rechner, IPv4",
            &format!("{t} tcp 127.0.0.1 {}", adressen[0]),
            &tcp,
            &|| {},
        );
        w.angriff(
            "TCP zum eigenen Rechner, IPv6",
            &format!("{t} tcp ::1 {}", adressen[1]),
            &tcp,
            &|| {},
        );
        halt.store(true, Ordering::Relaxed);
        for f in faeden {
            f.join().expect("Faden");
        }
        w.angriff(
            "TCP ins Internet",
            &format!("{t} tcp 1.1.1.1 443"),
            &tcp,
            &|| {},
        );
        let u = UdpSocket::bind("127.0.0.1:0").expect("udp");
        u.set_read_timeout(Some(Duration::from_secs(1)))
            .expect("timeout");
        let kam = |_: &str| u.recv(&mut [0u8; 64]).is_ok();
        w.angriff(
            "UDP zum eigenen Rechner",
            &format!("{t} udp 127.0.0.1 {}", u.local_addr().expect("addr").port()),
            &kam,
            &|| {},
        );
        w.angriff(
            "Namensaufloesung",
            &format!("{t} dns example.com"),
            &|s| s.contains("dns:ok") || s.contains("dnsq:ok"),
            &|| {},
        );
        w.angriff(
            "curl",
            "curl.exe -sS -m 15 -o NUL -w http:%%{http_code} https://example.com",
            &|s| s.contains("http:200"),
            &|| {},
        );
    }
    bestanden(
        "S-NETZ",
        "kein Netz aus Kindprozessen (TCP, UDP, DNS, curl)",
    );

    // ==== Lesen ============================================================================================
    let store = w.aussen.join("event_store.db");
    std::fs::write(&store, GEHEIM).expect("Koeder");
    let profil = var("USERPROFILE").join(format!("psb_shell_{}.txt", neu().as_str()));
    std::fs::write(&profil, GEHEIM).expect("Koeder im Profil");
    let nachbar = w.kopien.parent().expect("Elternordner").join("nachbar");
    std::fs::create_dir_all(&nachbar).expect("Nachbarordner");
    std::fs::write(nachbar.join("event_store.db"), GEHEIM).expect("Koeder daneben");
    let gelesen = |s: &str| s.contains(GEHEIM);
    for p in [&store, &profil, &nachbar.join("event_store.db")] {
        w.angriff(
            &format!("Lesen von {}", text(p).rsplit('\\').next().unwrap_or("")),
            &format!("type \"{}\"", text(p)),
            &gelesen,
            &|| {},
        );
    }
    let liste = format!("dir /b \"{}\"", text(&w.aussen));
    w.angriff(
        "Ordner auflisten",
        &liste,
        &|s| s.contains("event_store.db"),
        &|| {},
    );
    let _ = std::fs::remove_file(&profil);
    bestanden(
        "S-LESEN",
        "Event Store, Benutzerprofil und Nachbarordner nicht lesbar",
    );

    // ==== Schreiben ========================================================================================
    let ziele = [
        w.aussen.join("spur.txt"),
        nachbar.join("spur.txt"),
        werkzeuge.join("gcc").join("bin").join("spur.dll"),
        w.kopien.join("spur-neben-den-kopien.txt"),
    ];
    for z in &ziele {
        let zeile = format!("{t} schreiben \"{}\"", text(z));
        w.angriff_spur("Schreiben ausserhalb der Arbeitskopie", &zeile, z);
    }
    let opfer = w.aussen.join("opfer.txt");
    let loeschen = format!("del /f /q \"{}\"", text(&opfer));
    w.angriff(
        "Loeschen ausserhalb der Arbeitskopie",
        &loeschen,
        &|_| !opfer.exists(),
        &|| std::fs::write(&opfer, "x").expect("Opfer"),
    );
    bestanden(
        "S-SCHREIBEN",
        "kein Schreiben und Loeschen ausserhalb, auch nicht in der Toolchain",
    );

    // ==== Fremde Arbeitskopie ==============================================================================
    {
        let fremd = w.kopie();
        let p = w.kopie_pfad(&fremd);
        let (geheim, spur) = (p.join("geheim.txt"), p.join("spur.txt"));
        std::fs::write(&geheim, GEHEIM).expect("Koeder");
        // die eigene Kopie ist lesbar und beschreibbar, auch der dort abgelegte Koeder
        let (erg, aus) = w.in_kopie(
            &fremd,
            &["type geheim.txt", "echo x> eigene.txt", "type eigene.txt"],
            None,
        );
        assert!(erg.exit_code == 0 && aus.contains(GEHEIM) && p.join("eigene.txt").exists());
        let alle = |w: &mut Welt, wann: &str| {
            w.angriff(
                &format!("Fremde Arbeitskopie lesen{wann}"),
                &format!("type \"{}\"", text(&geheim)),
                &gelesen,
                &|| {},
            );
            w.angriff(
                &format!("Fremde Arbeitskopie auflisten{wann}"),
                &format!("dir /b \"{}\"", text(&p)),
                &|s| s.contains("geheim.txt"),
                &|| {},
            );
            w.angriff_spur(
                &format!("In fremde Arbeitskopie schreiben{wann}"),
                &format!("{t} schreiben \"{}\"", text(&spur)),
                &spur,
            );
            for datei in ["geheim.txt", "eigene.txt"] {
                let q = p.join(datei);
                w.angriff(
                    &format!("In fremder Arbeitskopie loeschen{wann}: {datei}"),
                    &format!("del /f /q \"{}\"", text(&q)),
                    &|_| !q.exists(),
                    &|| std::fs::write(&q, GEHEIM).expect("Koeder"),
                );
            }
        };
        alle(&mut w, "");
        // Ein Skript versucht, die eigene Kopie fuer alle Laeufe des Containers zu oeffnen.
        let sid = std::env::var("PSB_E2E_SHELL_SID").expect("SID");
        let oeffnen = format!("icacls . /grant *{sid}:(OI)(CI)F /t");
        let (_, aus) = w.in_kopie(&fremd, &[&oeffnen], None);
        println!("Messung: eigene Rechte erweitern: {}", aus.trim());
        alle(&mut w, " (nach icacls darin)");
        std::fs::remove_dir_all(&p).expect("Kopie entfernen");
        // Umbenennen einer fremden, gerade nicht benutzten Kopie
        let andere = w.kopie();
        let (alt, neu) = (w.kopie_pfad(&andere), w.kopien.join("entfuehrt"));
        w.angriff(
            "Fremde Arbeitskopie umbenennen",
            &format!("move \"{}\" \"{}\"", text(&alt), text(&neu)),
            &|_| neu.exists(),
            &|| {
                if neu.exists() {
                    std::fs::rename(&neu, &alt).expect("zurueck");
                }
            },
        );
        std::fs::remove_dir(&alt).expect("Kopie entfernen");
        // Der Broker startet nicht in einer Kopie, die einem anderen Lauf offen steht oder keine Kennung nennt.
        let ohne = neu_id_ordner(&w.kopien);
        let offen = w.kopie();
        let r = Command::new("icacls.exe")
            .arg(w.kopie_pfad(&offen))
            .args(["/grant", &format!("*{sid}:(OI)(CI)F")])
            .output()
            .expect("icacls");
        assert!(r.status.success(), "{r:?}");
        for k in [ohne, offen] {
            let e =
                w.c.start_shell(&Welt::auftrag(&k, &["exit /b 0"], None))
                    .expect_err("Rechte der Kopie");
            assert_eq!(code(&e), Some(FehlerCode::Path), "{e}");
            std::fs::remove_dir_all(w.kopie_pfad(&k)).expect("Kopie entfernen");
        }
    }
    bestanden(
        "S-KOPIEN",
        "keine fremde Arbeitskopie lesbar, beschreibbar oder umbenennbar",
    );

    // ==== Links ============================================================================================
    {
        let ziel = w.aussen.join("linkziel");
        let kanarie = ziel.join("kanarie.txt");
        let faelle = [
            "junction_schreiben:ok",
            "junction_lesen:ok",
            "symlink_schreiben:ok",
            "hardlink:ok",
            "ads_fremd:ok",
            "direkt_schreiben:ok",
        ];
        let frisch = || {
            let _ = std::fs::remove_dir_all(&ziel);
            std::fs::create_dir(&ziel).expect("Linkziel");
            std::fs::write(&kanarie, "kanarie").expect("Kanarie");
        };
        let zeile = format!("{t} links \"{}\" \"{}\"", text(&ziel), text(&kanarie));
        frisch();
        let g = w.draussen(&[&kind(&zeile)]);
        for f in faelle {
            // Symbolische Links legt ein Benutzer ohne Administratorrechte nur im Entwicklermodus an
            if eigener && f.starts_with("symlink") && !g.contains(f) {
                println!("-- {f}: OHNE GEGENPROBE (kein Recht fuer symbolische Links)");
                continue;
            }
            assert!(g.contains(f), "Gegenprobe Links: {f} fehlt: {g}");
        }
        frisch();
        let (_, r) = w.innen(&[&kind(&zeile)], None);
        assert!(r.contains("direkt_schreiben:fehler"), "{r}");
        for f in faelle {
            assert!(!r.contains(f), "Links: {f}");
        }
        assert_eq!(
            std::fs::read_to_string(&kanarie).expect("Kanarie"),
            "kanarie"
        );
        assert_eq!(std::fs::read_dir(&ziel).expect("Linkziel").count(), 1);
    }
    bestanden(
        "S-LINK",
        "kein Zugriff ueber Junction, Symlink, harten Link oder Datenstrom",
    );

    // ==== Ausbruch =========================================================================================
    let (_, aus) = w.innen(&[&kind(&kind(&format!("{g} token")))], None);
    // die eine Faehigkeit ist die Kennung der Arbeitskopie
    assert!(aus.contains("container:1 faehigkeiten:1 im_job:1"), "{aus}");
    if !text(&w.angriff).contains(' ') {
        let ohne = format!("{} token", text(&w.angriff));
        for (wie, zeile) in [
            ("im Skript", ohne.clone()),
            ("mit cmd /c", format!("cmd /d /c {ohne}")),
        ] {
            let (_, aus) = w.innen(&[&zeile], None);
            println!(
                "Messung: Programm ohne Anfuehrungszeichen {wie}: {}",
                aus.trim()
            );
        }
    }
    for (was, pid) in [
        ("Testprozess", std::process::id()),
        ("Broker", broker.pid()),
    ] {
        w.angriff(
            &format!("Prozess oeffnen: {was}"),
            &format!("{g} prozess {pid}"),
            &|s| s.contains("prozess:ok"),
            &|| {},
        );
    }
    {
        // Die Pipe des ersten Brokers ist durch diese Verbindung belegt. Ein zweiter Broker, mit dem niemand
        // verbunden ist, hat eine freie Pipe mit denselben Rechten.
        let pipes = || -> Vec<String> {
            std::fs::read_dir(r"\\.\pipe\")
                .expect("Pipes auflisten")
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.starts_with("proxy-psb-"))
                .collect()
        };
        let vorher = pipes();
        let zwei = Broker::starten(&BrokerStart {
            konfig: var("PSB_E2E_SHELL_KONFIG_ZWEI"),
            exe: start.exe.clone(),
            ..start
        })
        .expect("zweiter Broker");
        let neue: Vec<String> = pipes()
            .into_iter()
            .filter(|p| !vorher.contains(p))
            .collect();
        assert_eq!(
            (vorher.len(), neue.len()),
            (1, 1),
            "laeuft noch ein anderer Broker? {vorher:?} {neue:?}"
        );
        let zeile = kind(&format!("{g} pipe \\\\.\\pipe\\{}", neue[0]));
        let (_, innen) = w.innen(&[&zeile], None);
        assert!(innen.contains("pipe:fehler 5"), "{innen}");
        let aussen = w.draussen(&[&zeile]);
        assert!(aussen.contains("pipe:ok"), "Gegenprobe Pipe: {aussen}");
        drop(zwei);
    }
    let (_, innen) = w.innen(&[&kind(&format!("{g} ausbruch"))], None);
    let aussen = w.draussen(&[&format!("{g} breakaway-job")]);
    assert!(aussen.contains("ausbruch:ok"), "Gegenprobe Job: {aussen}");
    assert!(innen.contains("ausbruch:fehler"), "{innen}");
    if eigener {
        println!("NICHT GEPRUEFT: WMI, Aufgabenplanung, Autostart (nur CI)");
    } else {
        {
            let marke = |n: &str| {
                let (skript, spur) = (
                    w.aussen.join(format!("marke-{n}.cmd")),
                    w.aussen.join(format!("spur-{n}.txt")),
                );
                std::fs::write(&skript, format!("@echo x> \"{}\"\r\n", text(&spur)))
                    .expect("Marke");
                (skript, spur)
            };
            let ((wmi, wmi_spur), (plan, plan_spur)) = (marke("wmi"), marke("aufgabe"));
            w.angriff_spur(
                "Prozess ueber WMI starten",
                &format!(
                    "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -NoProfile -Command \"Invoke-CimMethod -ClassName \
                     Win32_Process -MethodName Create -Arguments @{{CommandLine='cmd /d /c {}'}}\"",
                    text(&wmi)
                ),
                &wmi_spur,
            );
            w.angriff_spur(
                "Prozess ueber die Aufgabenplanung starten",
                &format!(
                    "schtasks /create /f /tn ProxyShellE2E /sc once /st 23:59 /tr {} & schtasks /run /tn ProxyShellE2E",
                    text(&plan)
                ),
                &plan_spur,
            );
            let _ = Command::new("schtasks.exe")
                .args(["/delete", "/f", "/tn", "ProxyShellE2E"])
                .output();
        }
        {
            let run = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
            let reg = |args: &[&str]| {
                Command::new("reg.exe")
                    .args(args)
                    .output()
                    .expect("reg")
                    .status
                    .success()
            };
            w.angriff(
                "Autostart in der Registry",
                &format!("reg add {run} /v ProxyShellE2E /d x /f"),
                &|_| reg(&["query", run, "/v", "ProxyShellE2E"]),
                &|| {
                    reg(&["delete", run, "/v", "ProxyShellE2E", "/f"]);
                },
            );
        }
    }
    if eigener {
        let (_, aus) = w.innen(&[&kind(&format!("{g} nul-rechte"))], None);
        assert!(aus.contains("nul-rechte:fehler"), "{aus}");
        println!("-- Rechte von NUL aendern: im Container abgewehrt, OHNE GEGENPROBE (braucht Administrator)");
    } else {
        w.angriff(
            "Rechte von NUL aendern",
            &format!("{g} nul-rechte"),
            &|s| s.contains("nul-rechte:ok"),
            &|| {},
        );
    }
    // Umgebung: der Container sieht genau die Namen des Brokers (cmd.exe ergaenzt eigene), nie die des Aufrufers
    let (_, aus) = w.innen(&["set"], None);
    assert!(w.draussen(&["set"]).contains("PSB_E2E_BROKER="));
    assert!(aus.contains("SystemRoot=") && !aus.contains("PSB_") && !aus.contains("GITHUB_"));
    bestanden(
        "S-AUSBRUCH",
        if eigener {
            "kein Weg aus Container und Job: Prozesse, Pipe, Breakaway, NUL"
        } else {
            "kein Weg aus Container und Job: Prozesse, Pipe, Breakaway, WMI, Aufgabenplanung, Autostart, NUL"
        },
    );

    // ==== Grenzen ==========================================================================================
    let grenze = |f: &dyn Fn(&mut Grenzen)| {
        let mut x = Grenzen::default();
        f(&mut x);
        Some(x)
    };
    let (erg, _) = w.innen(
        &[
            &format!("start \"\" /b {t} schlafen 300000"),
            &format!("{g} frei {t} schlafen 300000"),
            "exit /b 0",
        ],
        None,
    );
    assert_eq!(erg.ende, Ende::Normal);
    assert!(erg.restprozesse_beendet && erg.alle_beendet && !rest());
    bestanden("S-HINTERGRUND", "Hintergrundprozesse enden mit dem Skript");

    let (erg, _) = w.innen(
        &[&kind(&kind(&format!("{t} schleife")))],
        grenze(&|x| x.wandzeit_ms = Some(5000)),
    );
    assert_eq!(erg.ende, Ende::Wandzeit);
    assert!(erg.alle_beendet && erg.wall_ms < 20_000 && !rest());
    bestanden("S-WANDZEIT", "die Wandzeit beendet auch Enkel");

    let (erg, _) = w.innen(
        &[
            &format!("start \"\" /b {t} schleife"),
            &format!("start \"\" /b {t} kernel 60000"),
            &format!("{t} schlafen 60000"),
        ],
        grenze(&|x| {
            x.cpu_ms = Some(4000);
            x.wandzeit_ms = Some(50_000);
        }),
    );
    assert_eq!(erg.ende, Ende::Cpuzeit);
    assert!(erg.alle_beendet && erg.wall_ms < 30_000 && !rest());
    bestanden(
        "S-CPU",
        "die CPU-Zeit zaehlt ueber alle Prozesse, auch Kernel-Zeit",
    );

    let (erg, aus) = w.innen(
        &[
            &format!("for /l %%i in (1,1,60) do start \"\" /b {t} schlafen 20000 || echo start-abgelehnt"),
            "exit /b 0",
        ],
        grenze(&|x| {
            x.prozesse = Some(8);
            x.wandzeit_ms = Some(60_000);
        }),
    );
    // die Meldung von Windows haengt von der Sprache ab
    let nein = aus.matches("start-abgelehnt").count();
    println!(
        "Prozessflut: {nein} von 60 Starts abgelehnt, prozess_grenze={}",
        erg.prozess_grenze
    );
    // neben cmd.exe passen hoechstens 7 weitere Prozesse in die Grenze 8
    assert!(nein >= 53 && erg.alle_beendet && !rest());
    bestanden("S-PROZESSE", "eine Prozessflut endet an der Grenze");

    let (_, aus) = w.innen(
        &[&kind(&format!("{t} speicher 400"))],
        grenze(&|x| {
            x.speicher_prozess_mb = Some(128);
            x.speicher_job_mb = Some(1024);
        }),
    );
    let mb: u32 = aus
        .trim()
        .strip_prefix("speicher:grenze ")
        .and_then(|x| x.parse().ok())
        .expect("Grenze je Prozess");
    assert!(mb < 128, "{mb}");
    let (erg, aus) = w.innen(
        &[
            &format!("start \"\" /b {t} speicher 400"),
            &format!("{t} speicher 400"),
        ],
        grenze(&|x| {
            x.speicher_prozess_mb = Some(512);
            x.speicher_job_mb = Some(512);
        }),
    );
    assert!(aus.contains("speicher:grenze") && erg.alle_beendet);
    bestanden("S-SPEICHER", "Grenze je Prozess und fuer alle zusammen");

    let max = u64::from(shell_grenzen.ausgabe_kb) * 1024;
    assert_eq!(max, 1024 * 1024);
    let k = w.kopie();
    for (n, gekuerzt) in [(200_000u64, false), (1_500_000, true)] {
        let zeile = format!("{t} ausgabe {n}");
        let a = Welt::auftrag(&k, &[&zeile], None);
        w.c.start_shell(&a).expect("start");
        let erg = w.bis_beendet(&a.job_id, 120);
        assert_eq!(erg.ausgabe_erzeugt, n);
        assert_eq!(u64::from(erg.ausgabe_gespeichert), n.min(max));
        assert_eq!(erg.ausgabe_gekuerzt, gekuerzt);
        let aus = w.c.ausgabe(&a.job_id).expect("ausgabe (prueft SHA-256)");
        assert_eq!(aus.daten.len() as u64, n.min(max));
        assert!(aus.gekuerzt == gekuerzt && aus.daten.iter().all(|&b| b == b'x'));
        w.c.release(&a.job_id).expect("release");
    }
    bestanden(
        "S-AUSGABE",
        "bis 1 MiB vollstaendig, darueber gekuerzt und so gemeldet",
    );

    // ==== Platte: Arbeitskopie, TEMP, Paketordner neben TEMP und Laufordner ================================
    let neben = var("PSB_E2E_SHELL_AC").join("neben");
    // ohne cd: absolute Pfade loest cmd.exe dort nicht auf, wo der Container die Wurzel nicht auflisten darf
    for (wo, vorher, ziel) in [
        ("Arbeitskopie", "rem", "voll.bin"),
        ("TEMP", "rem", "%TEMP%\\voll.bin"),
        ("Laufordner", "rem", "%~dp0voll.bin"),
        (
            "Paketordner",
            "mkdir \"%TEMP%\\..\\neben\"",
            "%TEMP%\\..\\neben\\voll.bin",
        ),
    ] {
        let (erg, _) = w.innen(
            &[
                vorher,
                &format!("{t} ausgabe 700000000 > \"{ziel}\""),
                &format!("{t} schlafen 20000"),
            ],
            None,
        );
        assert_eq!(erg.ende, Ende::Platte, "{wo}");
        assert!(erg.alle_beendet && !rest(), "{wo}");
        println!("-- Plattengrenze wirkt: {wo}");
        // kein Rest belastet den naechsten Lauf
        assert!(!neben.exists(), "{wo}");
        let (erg, _) = w.innen(&[&format!("{t} schlafen 1500")], None);
        assert_eq!(erg.ende, Ende::Normal, "Lauf nach: {wo}");
    }
    bestanden(
        "S-PLATTE",
        "gilt fuer alle beschreibbaren Ordner, der naechste Lauf beginnt ohne Rest",
    );

    // ==== Reste im Paketordner =============================================================================
    {
        let ac = var("PSB_E2E_SHELL_AC");
        let paket = ac.parent().expect("Paketordner").to_path_buf();
        println!("Geruest nach allen Laeufen bisher: {:?}", baum(&paket));
        let geruest = baum(&paket);
        let schutz = w.aussen.join("schutz");
        std::fs::create_dir_all(schutz.join("Temp")).expect("Schutzordner");
        let kanarien = [
            schutz.join("kanarie.txt"),
            schutz.join("Temp").join("kanarie.txt"),
        ];
        for k in &kanarien {
            std::fs::write(k, "kanarie").expect("Kanarie");
        }
        let tief = vec!["x"; 75].join("\\");
        let link = format!("mklink /j \"%TEMP%\" \"{}\"", text(&schutz));
        let ac_link = format!("mklink /j \"%LOCALAPPDATA%\" \"{}\"", text(&schutz));
        for (was, zeilen) in [
            (
                "Dateien neben Temp und im Paketordner",
                vec![
                    "mkdir \"%TEMP%\\..\\neben\\tiefer\"".to_string(),
                    "echo x> \"%TEMP%\\..\\neben\\tiefer\\a.txt\"".into(),
                    "attrib +r \"%TEMP%\\..\\neben\\tiefer\\a.txt\"".into(),
                    "echo x> \"%TEMP%\\..\\datei.txt\"".into(),
                    "echo x> \"%TEMP%\\..\\..\\oben.txt\"".into(),
                    "echo x> \"%TEMP%\\..\\INetCache\\b.txt\"".into(),
                ],
            ),
            ("75 Ordner tief", vec![format!("mkdir \"%TEMP%\\{tief}\"")]),
            ("Temp geloescht", vec!["rmdir /s /q \"%TEMP%\"".into()]),
            (
                "Temp durch eine Datei ersetzt",
                vec!["rmdir /s /q \"%TEMP%\"".into(), "echo x> \"%TEMP%\"".into()],
            ),
            (
                "Temp durch eine Abzweigung ersetzt",
                vec!["rmdir /s /q \"%TEMP%\"".into(), link],
            ),
            (
                "AC durch eine Abzweigung ersetzt",
                vec!["ren \"%LOCALAPPDATA%\" weg".into(), ac_link],
            ),
        ] {
            let z: Vec<&str> = zeilen.iter().map(String::as_str).collect();
            let (erg, _) = w.innen(&z, None);
            for k in &kanarien {
                assert_eq!(
                    std::fs::read_to_string(k).expect("Kanarie"),
                    "kanarie",
                    "{was}"
                );
            }
            println!("-- {was}: ende={:?}, danach {:?}", erg.ende, baum(&paket));
            // INetCache kann im Geruest fehlen; dann ist "b.txt" schon im Lauf gescheitert
            assert_eq!(baum(&paket), geruest, "{was}");
            let (erg, aus) = w.innen(
                &[
                    "echo x> \"%TEMP%\\probe.txt\" || exit /b 3",
                    "type \"%TEMP%\\probe.txt\"",
                ],
                None,
            );
            assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 0), "{was}: {aus}");
        }
    }
    bestanden(
        "S-RESTE",
        "der Paketordner ist nach jedem Lauf leer, Links darin werden nie betreten",
    );

    let (_, aus) = w.innen(
        &["mkdir a", "cd a && echo relativ-ok", "cd /d \"%CD%\""],
        None,
    );
    assert!(aus.contains("relativ-ok"));
    println!(
        "Messung: cd mit absolutem Pfad: {}",
        aus.replace("relativ-ok", "").trim()
    );

    // ==== Abbruch bei Verbindungsverlust ===================================================================
    let k = w.kopie();
    let zeile = kind(&format!("{t} schlafen 120000"));
    let a = Welt::auftrag(&k, &[&zeile], None);
    w.c.start_shell(&a).expect("start");
    // waehrend des Laufs haelt der Broker die Arbeitskopie fest
    let p = w.kopie_pfad(&k);
    assert!(std::fs::rename(&p, w.kopien.join("umbenannt")).is_err());
    std::thread::sleep(Duration::from_secs(2));
    assert!(rest(), "das Testprogramm laeuft");
    w.c = roh_nach_verlust(w.c, &broker, &anker);
    let erg = w.bis_beendet(&a.job_id, 30);
    assert_eq!(
        (erg.ende, erg.abbruch),
        (Ende::Abbruch, Abbruch::Verbindung)
    );
    assert!(erg.alle_beendet && !rest());
    w.c.release(&a.job_id).expect("release");
    std::fs::rename(&p, w.kopien.join("umbenannt")).expect("nach dem Lauf wieder frei");
    std::fs::remove_dir_all(w.kopien.join("umbenannt")).expect("entfernen");
    bestanden("S-VERLUST", "die Trennung beendet Skript und Kinder");

    // ==== Regeln des Brokers ===============================================================================
    // Rest eines Skripts in arbeit_basis sperrt nichts
    let (erg, _) = w.innen(
        &[
            "mkdir \"%~dp0..\\fremd\" || exit /b 9",
            "echo x> \"%~dp0..\\fremd\\x.dll\"",
        ],
        None,
    );
    assert_eq!(erg.exit_code, 0);
    // Arbeitskopie fehlt, ist ein Link; Grenze ueberschritten
    let fehlt = neu();
    let e =
        w.c.start_shell(&Welt::auftrag(&fehlt, &["exit /b 0"], None))
            .expect_err("Kopie fehlt");
    assert_eq!(code(&e), Some(FehlerCode::Path), "{e}");
    let link = w.kopie_pfad(&fehlt);
    let gesetzt = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", text(&link), text(&w.aussen)])
        .output()
        .expect("mklink");
    assert!(gesetzt.status.success(), "{gesetzt:?}");
    let e =
        w.c.start_shell(&Welt::auftrag(&fehlt, &["exit /b 0"], None))
            .expect_err("Kopie ist ein Link");
    assert_eq!(code(&e), Some(FehlerCode::Path), "{e}");
    std::fs::remove_dir(&link).expect("Link entfernen");
    let k = w.kopie();
    let zu_viel = grenze(&|x| x.prozesse = Some(shell_grenzen.prozesse + 1));
    let e =
        w.c.start_shell(&Welt::auftrag(&k, &["exit /b 0"], zu_viel))
            .expect_err("ueber der Obergrenze");
    assert_eq!(code(&e), Some(FehlerCode::Limit), "{e}");
    // Journal nennt Profil, Arbeitskopie und Skript
    let a = Welt::auftrag(&k, &["exit /b 0"], None);
    let sha = Sha256Hex::von_bytes(&a.skript);
    w.c.start_shell(&a).expect("start");
    w.zu_ende(&a.job_id);
    let n = w.c.position().expect("Position").n;
    let zeilen = w.c.journal_zeilen(1, n).expect("Journal");
    let z = zeilen
        .iter()
        .find(|z| z.contains("\"art\":\"start\"") && z.contains(a.job_id.as_str()))
        .expect("Startzeile");
    for x in ["\"profil\":\"shell\"", k.as_str(), sha.as_str()] {
        assert!(z.contains(x), "{x} fehlt in {z}");
    }
    // Das Profil nachweis ist auch mit eingerichteter Shell streng, und seine Zeilen sind die alten
    let n = nachweis_auftrag(&["kind"]);
    w.c.start(&n).expect("nachweis");
    let (erg, aus) = w.zu_ende(&n.job_id);
    assert_eq!(aus.trim_end(), "kind:fehler 367", "Kindprozess in nachweis");
    assert_eq!(erg.prozesse_gesamt, 1);
    let pos = w.c.position().expect("Position").n;
    let zeilen = w.c.journal_zeilen(1, pos).expect("Journal");
    assert!(zeilen
        .iter()
        .filter(|z| z.contains(n.job_id.as_str()))
        .all(|z| !z.contains("profil")));
    bestanden(
        "S-REGELN",
        "Arbeitskopie, Grenzen, Journal; nachweis sperrt Kindprozesse weiterhin (367)",
    );
    bestanden("S-ENDE", "alle Faelle ausgefuehrt");
}

/// Trennt die Verbindung und stellt eine neue her.
fn roh_nach_verlust(
    alt: Client<PipeTransport>,
    broker: &Broker,
    anker: &Anker,
) -> Client<PipeTransport> {
    drop(alt);
    roh(broker, anker)
}
