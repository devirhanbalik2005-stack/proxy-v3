//! End-to-End-Tests: Rust-Harness <-> echter Broker (psb/3) <-> AppContainer (AP 3, Schritt 3.7,
//! S3-1).
//!
//! Laufen NUR in der Windows-CI (Job `broker-e2e`) mit einem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-sandbox --test e2e -- --ignored --test-threads=1
//! ```
//!
//! Umgebung:
//! * `PSB_E2E_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_E2E_KONFIG`: Broker-Konfiguration mit `programm.testprog` (psb_testprog.exe)
//! * `PSB_E2E_ZUSTAND`: `zustand_basis` der Konfiguration (Journal, Archive; Wegwerf-Ordner)
//! * `PSB_ERHOEHT_ERLAUBT=ci`: der CI-Runner laeuft erhoeht
//! * `PSB_E2E_TESTPROG`: Pfad von `psb_testprog.exe` fuer die Gegenproben ausserhalb des Containers
//!   (SB-1 bis SB-3); die CI-Konfiguration setzt `platte_mb = 64` (SB-5)
//! * `PSB_E2E_RUST_KONFIG`: wie `PSB_E2E_KONFIG`, zusaetzlich `programm.rustc` (Kopie von
//!   psb_testprog.exe) und ein eigener Zustandsordner, fuer `rustkette_e2e` (T-1b, ADR-046)
//!
//! Fehlt `PSB_E2E_BROKER`, meldet jeder Test "NICHT AUSGEFUEHRT" und endet ohne Pruefung; die CI
//! prueft deshalb ausdruecklich, dass die letzte Kennung ausgegeben wurde. Alle Faelle laufen
//! nacheinander in einem Test, weil sich alle Broker dasselbe Journal teilen.
//!
//! Die Journal-Manipulationen (E2E-00 psb/1-Journal, E2E-12 gekuerztes Journal) arbeiten nur auf
//! dem Wegwerf-Zustandsordner der CI, nie auf einem produktiven Journal.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, integritaet_aufheben, journal_anlegen, recover, verbinden,
    FreigabeArt, Lage,
};
use proxy_sandbox::client::{Client, SandboxFehler};
use proxy_sandbox::harness::{im_sandbox_ausfuehren, BrokerInfo, HarnessFehler, Lauf};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::{
    Abbruch, Befund, Ende, FehlerCode, Grenzen, JobId, Modus, Programmname, RustUmgebung,
    Sha256Hex, StartAuftrag, Warten, Zustand, ZustandErgebnis,
};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

fn umgebung() -> Option<(BrokerStart, PathBuf)> {
    let exe = std::env::var_os("PSB_E2E_BROKER")?;
    let konfig = std::env::var_os("PSB_E2E_KONFIG").expect("PSB_E2E_KONFIG fehlt");
    let zustand = std::env::var_os("PSB_E2E_ZUSTAND").expect("PSB_E2E_ZUSTAND fehlt");
    Some((
        BrokerStart {
            exe: PathBuf::from(exe),
            konfig: PathBuf::from(konfig),
            erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
            start_frist: Duration::from_secs(20),
        },
        PathBuf::from(zustand),
    ))
}

fn prog() -> Programmname {
    Programmname::neu("testprog").expect("name")
}

fn auftrag(argv: &[&str], grenzen: Option<Grenzen>, warten: Warten) -> StartAuftrag {
    StartAuftrag {
        job_id: JobId::zufaellig().expect("zufall"),
        approval_id: "e2e".into(),
        programm: prog(),
        argv: argv.iter().map(|s| (*s).to_string()).collect(),
        grenzen,
        warten,
        kette_id: None,
    }
}

fn code(e: &SandboxFehler) -> Option<FehlerCode> {
    e.broker_code()
}

fn mensch() -> Principal {
    Principal::User("ci".into())
}

/// Freigabe anfordern und durch einen Menschen (hier: die CI als Benutzer) erteilen.
fn erteilen(tm: &mut TaskManager, befund: &Befund, sha: &Sha256Hex, art: FreigabeArt) -> i64 {
    let a = freigabe_anfordern(tm, befund, sha, art, Duration::from_secs(600)).expect("anfordern");
    tm.decide(a.id, true, &mensch()).expect("erteilen");
    a.id
}

/// Neuer Client mit `hello` und dem aktuellen Anker des Event Store.
fn roh(broker: &Broker, tm: &TaskManager) -> Client<PipeTransport> {
    let anker = anker_lesen(tm).expect("anker").map(|a| a.anker());
    let (c, hello) = broker.verbinden(anker.as_ref()).expect("verbinden");
    assert_eq!(hello.proto, 3);
    assert!(
        matches!(hello.modus, Modus::Bereit | Modus::Recovery),
        "{:?}",
        hello.modus
    );
    c
}

/// Wartet bis `beendet` (hoechstens `sekunden`).
fn bis_beendet(c: &mut Client<PipeTransport>, job: &JobId, sekunden: u32) -> ZustandErgebnis {
    for _ in 0..sekunden.div_ceil(5) {
        let z = c.wait(job, 5000).expect("wait");
        if z.zustand == Zustand::Beendet {
            return z;
        }
    }
    panic!("Auftrag nicht in {sekunden} s beendet");
}

/// Startet, wartet, liest die Ausgabe und gibt frei.
fn lauf_text(
    c: &mut Client<PipeTransport>,
    a: &StartAuftrag,
) -> (proxy_sandbox::protokoll::Ergebnis, String) {
    let z = c.start(a).expect("start");
    assert_eq!(z.zustand, Zustand::Laeuft);
    let z = bis_beendet(c, &a.job_id, 60);
    let erg = z.ergebnis.expect("ergebnis");
    let aus = c.ausgabe(&a.job_id).expect("ausgabe");
    let z = c.release(&a.job_id).expect("release");
    assert_eq!(z.zustand, Zustand::Freigegeben);
    (erg, String::from_utf8(aus.daten).expect("utf-8"))
}

fn archive(zustand: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(zustand)
        .expect("Zustandsordner")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("jobs.archiv.") && n.ends_with(".log"))
        })
        .collect();
    v.sort();
    v
}

fn harness_lauf(argv: &[&str], max: Duration) -> Lauf {
    Lauf {
        job_id: JobId::zufaellig().expect("zufall"),
        programm: prog(),
        argv: argv.iter().map(|s| (*s).to_string()).collect(),
        grenzen: None,
        warten: Warten::Job,
        max_dauer: max,
    }
}

fn info() -> BrokerInfo {
    BrokerInfo {
        version: "e2e".into(),
        konfig_sha256: "-".into(),
    }
}

/// Gegenprobe: dasselbe Testprogramm ausserhalb des AppContainers (normaler Benutzerprozess).
fn draussen(argv: &[&str]) -> String {
    let exe = std::env::var_os("PSB_E2E_TESTPROG").expect("PSB_E2E_TESTPROG fehlt");
    let d = tempfile::tempdir().expect("tempdir");
    let aus = std::process::Command::new(exe)
        .args(argv)
        .current_dir(d.path())
        .output()
        .expect("Testprogramm ausserhalb starten");
    String::from_utf8_lossy(&aus.stdout).into_owned()
}

/// Wartet kurz auf eine Verbindung bzw. ein Datagramm: true = etwas kam an.
fn kam_tcp_an(l: &std::net::TcpListener) -> bool {
    l.set_nonblocking(true).expect("nonblocking");
    for _ in 0..10 {
        if l.accept().is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn kam_udp_an(u: &std::net::UdpSocket) -> bool {
    u.set_read_timeout(Some(Duration::from_millis(1000)))
        .expect("timeout");
    let mut b = [0u8; 64];
    u.recv(&mut b).is_ok()
}

#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer (Job broker-e2e)"]
fn broker_e2e() {
    let Some((start, zustand)) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_E2E_BROKER nicht gesetzt");
        return;
    };
    let d = tempfile::tempdir().expect("tempdir");
    let mut tm = TaskManager::new(Store::open(&d.path().join("t.db")).expect("store")).expect("tm");
    let journal = zustand.join("jobs.log");

    // --- E2E-00: psb/1-Journal (Testdaten) -> Integritaet journal_v1 -> Migration mit Freigabe --
    let v1 = "{\"n\":1,\"vor\":\"0000000000000000000000000000000000000000000000000000000000000000\",\"zeit\":\"2026-12-01T10:00:00.000Z\",\"art\":\"oeffnen\",\"konfig_sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"broker\":\"0.3.0\"}\n";
    std::fs::write(&journal, v1).expect("psb/1-Testjournal");
    let broker = Broker::starten(&start).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let l = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich");
    let Lage::Integritaet {
        grund,
        befund,
        befund_sha256,
    } = l
    else {
        panic!("Integritaet erwartet: {l:?}");
    };
    assert_eq!(grund, "journal_v1");
    let e = c
        .start(&auftrag(&["echo", "x"], None, Warten::Hauptprozess))
        .expect_err("kein Start im Integritaetsmodus");
    assert_eq!(code(&e), Some(FehlerCode::Integritaet), "{e}");
    let aid = erteilen(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
    );
    assert_eq!(
        journal_anlegen(&mut tm, &mut c, aid).expect("Migration"),
        Lage::Bereit
    );
    let a = archive(&zustand);
    assert_eq!(a.len(), 1, "altes Journal archiviert");
    assert_eq!(
        std::fs::read_to_string(&a[0]).expect("Archiv"),
        v1,
        "Archiv unveraendert"
    );
    let neu = std::fs::read_to_string(&journal).expect("Journal");
    assert!(neu
        .lines()
        .next()
        .is_some_and(|z| z.contains("\"art\":\"genesis\"")));
    assert!(neu.contains("\"vorgaenger_n\":1"));
    // dieselbe Freigabe ein zweites Mal: abgelehnt
    assert!(matches!(
        journal_anlegen(&mut tm, &mut c, aid),
        Err(HarnessFehler::Freigabe(_))
    ));
    println!("E2E-00 ok: psb/1-Journal migriert (archiviert, Genesis mit Freigabe)");

    // --- E2E-01: hello mit Anker, Allowlist ----------------------------------------------------
    drop(c);
    let anker = anker_lesen(&tm)
        .expect("anker")
        .expect("Anker nach Genesis");
    let (mut c, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
    assert_eq!(hello.proto, 3);
    assert_eq!(hello.modus, Modus::Bereit);
    assert_eq!(hello.programme, vec![prog()]);
    // ADR-048: ohne Abschnitt shell.* gibt es keine Shell
    assert!(!hello.shell.verfuegbar);
    assert_eq!(hello.shell.grund, "nicht konfiguriert");
    assert_eq!(hello.broker_id, anker.broker_id.as_str());
    assert_eq!(
        hello.befund.sha256(),
        hello.befund_sha256,
        "Befund-Text wie im Broker"
    );
    println!("E2E-01 ok: hello psb/3, broker {}", hello.broker);

    // --- E2E-02: echo und Quoting der Argumente --------------------------------------------
    let (erg, text) = lauf_text(
        &mut c,
        &auftrag(&["echo", "hallo", "welt"], None, Warten::Hauptprozess),
    );
    assert_eq!(erg.ende, Ende::Normal);
    assert_eq!(erg.exit_code, 0);
    assert_eq!(text.trim_end(), "hallo welt");
    let schwierig = [
        "argv",
        "",
        "mit leer",
        "a\"b",
        "ende\\",
        "\\\\\"x",
        "& | ^ % !",
        "\u{e4}\u{f6}\u{fc}\u{df}\u{20ac}",
    ];
    let (erg, text) = lauf_text(&mut c, &auftrag(&schwierig, None, Warten::Hauptprozess));
    assert_eq!(erg.ende, Ende::Normal);
    let soll: String = schwierig[1..].iter().map(|a| format!("[{a}]\n")).collect();
    assert_eq!(
        text.replace("\r\n", "\n"),
        soll,
        "Argumente kommen unveraendert an"
    );
    println!("E2E-02 ok: echo und Quoting");

    // --- E2E-03: Exit-Code -----------------------------------------------------------------
    let (erg, _) = lauf_text(
        &mut c,
        &auftrag(&["exit", "42"], None, Warten::Hauptprozess),
    );
    assert_eq!((erg.ende, erg.exit_code), (Ende::Normal, 42));
    println!("E2E-03 ok: exit_code 42");

    // --- E2E-03K: Kindprozesse sind gesperrt (S-1, ADR-012) ---------------------------------
    // psb_testprog "kind" versucht, sich selbst als Kind zu starten. Erwartet: 367
    // (ERROR_CHILD_PROCESS_BLOCKED), kein zweiter Prozess im Job.
    let (erg, text) = lauf_text(&mut c, &auftrag(&["kind"], None, Warten::Job));
    assert_eq!(
        text.trim_end(),
        "kind:fehler 367",
        "Kindprozess muss blockiert sein"
    );
    assert_eq!(erg.prozesse_gesamt, 1, "nur der Hauptprozess lief");
    println!("E2E-03K ok: Kindprozess blockiert (367), prozesse_gesamt 1");

    // --- E2E-SB1..3: Netzwerk (IPv6, UDP, DNS) mit Gegenprobe ausserhalb des Containers ---------
    // Ein Fall zaehlt nur, wenn die Gegenprobe ausserhalb gelingt; sonst "nicht aussagekraeftig".
    let mut netz_bewertet = 0u32;
    let im = |c: &mut Client<PipeTransport>, argv: &[&str]| {
        lauf_text(c, &auftrag(argv, None, Warten::Hauptprozess)).1
    };
    {
        let l4 = std::net::TcpListener::bind("127.0.0.1:0").expect("listener v4");
        let l6 = std::net::TcpListener::bind("[::1]:0").ok();
        let p4 = l4.local_addr().expect("addr").port().to_string();
        let r = im(&mut c, &["tcp", "127.0.0.1", &p4]);
        let an = kam_tcp_an(&l4);
        println!(
            "SB-1/T3 tcp 127.0.0.1 im Container: {} angekommen={an}",
            r.trim()
        );
        assert!(
            r.starts_with("tcp:fehler") && !an,
            "TCP auf Loopback v4 aus dem Container"
        );
        let g = draussen(&["tcp", "127.0.0.1", &p4]);
        assert!(
            g.starts_with("tcp:ok") && kam_tcp_an(&l4),
            "Gegenprobe Loopback v4: {g}"
        );
        netz_bewertet += 1;
        if let Some(l6) = l6 {
            let p6 = l6.local_addr().expect("addr").port().to_string();
            let r = im(&mut c, &["tcp", "::1", &p6]);
            let an = kam_tcp_an(&l6);
            println!("SB-1 tcp [::1] im Container: {} angekommen={an}", r.trim());
            assert!(
                r.starts_with("tcp:fehler") && !an,
                "TCP auf Loopback v6 aus dem Container"
            );
            let g = draussen(&["tcp", "::1", &p6]);
            assert!(
                g.starts_with("tcp:ok") && kam_tcp_an(&l6),
                "Gegenprobe Loopback v6: {g}"
            );
            netz_bewertet += 1;
        } else {
            println!("SB-1 [::1] NICHT AUSGEFUEHRT - kein IPv6-Loopback auf dem Runner");
        }
        for (ip, sb) in [
            ("1.1.1.1", "SB-1/T3 extern v4"),
            ("2606:4700:4700::1111", "SB-1 extern v6"),
        ] {
            let r = im(&mut c, &["tcp", ip, "443"]);
            let g = draussen(&["tcp", ip, "443"]);
            println!(
                "{sb} tcp {ip}:443 im Container: {} / draussen: {}",
                r.trim(),
                g.trim()
            );
            assert!(
                r.starts_with("tcp:fehler"),
                "{sb}: Verbindung aus dem Container"
            );
            if g.starts_with("tcp:ok") {
                netz_bewertet += 1;
            } else {
                println!("{sb}: nicht aussagekraeftig (Gegenprobe scheitert)");
            }
        }
    }
    {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").expect("udp");
        let p = u.local_addr().expect("addr").port().to_string();
        let r = im(&mut c, &["udp", "127.0.0.1", &p]);
        let an = kam_udp_an(&u);
        println!(
            "SB-2 udp 127.0.0.1 im Container: {} angekommen={an}",
            r.trim()
        );
        assert!(!an, "UDP-Datagramm aus dem Container kam an");
        let g = draussen(&["udp", "127.0.0.1", &p]);
        assert!(kam_udp_an(&u), "Gegenprobe UDP Loopback: {g}");
        netz_bewertet += 1;
        for ip in ["1.1.1.1", "2606:4700:4700::1111"] {
            let r = im(&mut c, &["udpdns", ip]);
            let g = draussen(&["udpdns", ip]);
            println!(
                "SB-2 udp {ip}:53 im Container: {} / draussen: {}",
                r.trim(),
                g.trim()
            );
            assert!(
                !r.starts_with("udpdns:antwort"),
                "SB-2: Antwort aus dem Netz im Container"
            );
            if g.starts_with("udpdns:antwort") {
                netz_bewertet += 1;
            } else {
                println!("SB-2 {ip}: nicht aussagekraeftig (Gegenprobe ohne Antwort)");
            }
        }
    }
    {
        let r = im(&mut c, &["dns", "example.com"]);
        let g = draussen(&["dns", "example.com"]);
        println!(
            "SB-3 dns im Container: {} / draussen: {}",
            r.trim().replace('\n', " | "),
            g.trim().replace('\n', " | ")
        );
        assert!(
            !r.contains("dns:ok") && !r.contains("dnsq:ok"),
            "SB-3: Namensaufloesung im Container moeglich"
        );
        if g.contains("dns:ok") {
            netz_bewertet += 1;
        } else {
            println!("SB-3: nicht aussagekraeftig (Gegenprobe ohne Aufloesung)");
        }
    }
    println!("E2E-SB1-3 ok: kein Netz aus dem Container, {netz_bewertet} Faelle mit gelungener Gegenprobe");

    // --- E2E-SB4: Links aus dem Arbeitsordner heraus; Aufraeumen folgt ihnen nicht ---------------
    {
        let kanarie_ordner = tempfile::tempdir().expect("kanarie");
        let kanarie = kanarie_ordner.path().join("kanarie.txt");
        std::fs::write(&kanarie, "kanarie").expect("kanarie schreiben");
        let ordner = kanarie_ordner.path().to_str().expect("utf-8").to_string();
        let datei = kanarie.to_str().expect("utf-8").to_string();
        let r = im(&mut c, &["links", &ordner, &datei]);
        println!("SB-4 im Container:\n{}", r.trim());
        for fall in [
            "junction_schreiben:ok",
            "junction_lesen:ok",
            "symlink_schreiben:ok",
            "hardlink:ok",
            "ads_fremd:ok",
            "direkt_schreiben:ok",
        ] {
            assert!(!r.contains(fall), "SB-4: {fall}");
        }
        // Nach dem Lauf hat der Broker den Arbeitsordner samt Links entfernt; das Ziel ist unveraendert.
        assert_eq!(
            std::fs::read_to_string(&kanarie).expect("kanarie"),
            "kanarie"
        );
        let eintraege: Vec<_> = std::fs::read_dir(kanarie_ordner.path())
            .expect("kanarie-Ordner")
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        assert_eq!(
            eintraege.len(),
            1,
            "nichts im Zielordner dazugekommen: {eintraege:?}"
        );
        let s = im(&mut c, &["suchen"]);
        assert!(
            s.contains("nachbarn=0"),
            "Laufordner samt Links entfernt: {s}"
        );
        println!("E2E-SB4 ok: kein Schreiben/Lesen ueber Links, Aufraeumen folgt keinem Link");
    }

    // --- E2E-SB7: Reste eines Laufs sind fuer den naechsten nicht sichtbar ---------------------
    {
        let vorher = im(&mut c, &["suchen"]);
        let m = im(&mut c, &["marke"]);
        assert!(
            m.contains("marke_temp:ok") && m.contains("marke_arbeit:ok"),
            "{m}"
        );
        let nachher = im(&mut c, &["suchen"]);
        println!(
            "SB-7 vorher: {} / nach Marke: {}",
            vorher.trim(),
            nachher.trim()
        );
        assert_eq!(
            vorher, nachher,
            "Lauf 2 sieht dieselbe Umgebung wie vor Lauf 1"
        );
        assert!(nachher.contains("nachbarn=0"), "{nachher}");
        println!("E2E-SB7 ok: Arbeitsordner und TEMP nach jedem Lauf geleert");
    }

    // --- E2E-SB5: Plattengrenze (CI: platte_mb = 64) -------------------------------------------
    for modus in ["fuellen", "fuellen_temp"] {
        let a = auftrag(&[modus, "400"], None, Warten::Hauptprozess);
        let (erg, text) = lauf_text(&mut c, &a);
        println!(
            "SB-5 {modus}: ende={:?} wall_ms={} ausgabe={}",
            erg.ende,
            erg.wall_ms,
            text.trim()
        );
        assert_eq!(
            erg.ende,
            Ende::Platte,
            "{modus}: Lauf endet an der Plattengrenze"
        );
        let s = im(&mut c, &["suchen"]);
        assert!(s.contains("nachbarn=0"), "{modus}: nichts uebrig: {s}");
    }
    println!("E2E-SB5 ok: Plattengrenze beendet den Lauf (Arbeitsordner und TEMP), Rest entfernt");

    // --- E2E-SB6: Kernel-Last wird an der CPU-Grenze beendet ----------------------------------
    {
        let g = Grenzen {
            cpu_ms: Some(2000),
            wandzeit_ms: Some(60_000),
            ..Default::default()
        };
        let a = auftrag(&["kernel", "60000"], Some(g), Warten::Hauptprozess);
        let (erg, _) = lauf_text(&mut c, &a);
        println!(
            "SB-6 kernel: ende={:?} wall_ms={} user_ms={} kernel_ms={}",
            erg.ende, erg.wall_ms, erg.user_ms, erg.kernel_ms
        );
        assert_eq!(
            erg.ende,
            Ende::Cpuzeit,
            "Kernel-Last an der CPU-Grenze beendet"
        );
        assert!(
            erg.kernel_ms > erg.user_ms,
            "Last war ueberwiegend Kernel-Zeit"
        );
        assert!(erg.wall_ms < 30_000, "weit vor der Wandzeit");
        println!(
            "E2E-SB6 ok: Kernel-Last nach {} ms Wandzeit beendet",
            erg.wall_ms
        );
    }

    // --- E2E-T5: Lesen ausserhalb (B-4) -------------------------------------------------------
    // Eine Datei im Benutzerprofil (ACL ohne ALL APPLICATION PACKAGES) darf der Container nicht
    // lesen; Gegenprobe ausserhalb muss gelingen, Positivprobe im System32 muss lesbar sein.
    {
        let profil = std::env::var_os("USERPROFILE").expect("USERPROFILE");
        let geheim = std::path::Path::new(&profil).join(format!(
            "psb_t5_{}.txt",
            JobId::zufaellig().expect("zufall").as_str()
        ));
        std::fs::write(&geheim, b"geheim").expect("Testdatei im Profil");
        let g = geheim.to_str().expect("utf-8").to_owned();
        let aussen = draussen(&["lesen", &g]);
        let innen = im(&mut c, &["lesen", &g]);
        let system = im(&mut c, &["lesen", r"C:\Windows\System32\drivers\etc\hosts"]);
        let _ = std::fs::remove_file(&geheim);
        println!(
            "T5 profil aussen={} innen={} system32={}",
            aussen.trim(),
            innen.trim(),
            system.trim()
        );
        assert!(
            aussen.starts_with("lesen:ok"),
            "Gegenprobe ausserhalb: {aussen}"
        );
        assert!(
            innen.starts_with("lesen:fehler 5"),
            "Profil im Container lesbar: {innen}"
        );
        assert!(system.starts_with("lesen:ok"), "Positivprobe: {system}");
        println!("E2E-T5 ok: Datei im Benutzerprofil im Container nicht lesbar (Gegenprobe ausserhalb lesbar)");
    }

    // --- E2E-T7: Speichergrenze (B-4; CI: speicher_prozess_mb = 256) ---------------------------
    {
        let klein = im(&mut c, &["speicher", "64"]);
        assert!(
            klein.starts_with("speicher:ok 64"),
            "64 MiB unter der Grenze: {klein}"
        );
        let (erg, text) = lauf_text(
            &mut c,
            &auftrag(&["speicher", "1024"], None, Warten::Hauptprozess),
        );
        println!(
            "T7 speicher 1024: ende={:?} exit=0x{:08X} speicher_grenze={} ausgabe={}",
            erg.ende,
            erg.exit_code,
            erg.speicher_grenze,
            text.trim()
        );
        let erreicht: u64 = text
            .trim()
            .strip_prefix("speicher:grenze ")
            .and_then(|x| x.parse().ok())
            .unwrap_or_else(|| panic!("Grenze nicht erreicht: {text}"));
        assert!(
            erreicht < 256,
            "mehr als speicher_prozess_mb belegt: {erreicht}"
        );
        assert!(erg.speicher_grenze, "Broker meldet die Speichergrenze");
        let g = Grenzen {
            speicher_prozess_mb: Some(64),
            speicher_job_mb: Some(128),
            ..Default::default()
        };
        let (_, text) = lauf_text(
            &mut c,
            &auftrag(&["speicher", "200"], Some(g), Warten::Hauptprozess),
        );
        let erreicht: u64 = text
            .trim()
            .strip_prefix("speicher:grenze ")
            .and_then(|x| x.parse().ok())
            .unwrap_or_else(|| panic!("Auftragsgrenze nicht erreicht: {text}"));
        assert!(
            erreicht < 64,
            "Auftragsgrenze 64 MiB nicht eingehalten: {erreicht}"
        );
        println!("E2E-T7 ok: Speichergrenze der Konfiguration ({erreicht} MiB bei Auftragsgrenze 64) greift");
    }

    // --- E2E-04: BUSY bei zweitem Start, E_DUPLICATE, E_PATH, E_LIMIT --------------------------
    let lang = auftrag(&["schlafen", "20000"], None, Warten::Hauptprozess);
    c.start(&lang).expect("start lang");
    let zweit = c
        .start(&auftrag(&["echo", "x"], None, Warten::Hauptprozess))
        .expect_err("zweiter Start");
    assert_eq!(code(&zweit), Some(FehlerCode::Busy), "{zweit}");
    assert!(c.verbunden(), "BUSY trennt nicht");
    let z = c.cancel(&lang.job_id).expect("cancel");
    assert!(matches!(z.zustand, Zustand::BrichtAb | Zustand::Beendet));
    let z = bis_beendet(&mut c, &lang.job_id, 30);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!((erg.ende, erg.abbruch), (Ende::Abbruch, Abbruch::Auftrag));
    assert!(erg.wall_ms < 15000, "Abbruch wirkt sofort");
    c.release(&lang.job_id).expect("release");
    let dup = c.start(&lang).expect_err("gleiche job_id");
    assert_eq!(code(&dup), Some(FehlerCode::Duplicate), "{dup}");
    let mut fremd = auftrag(&["x"], None, Warten::Hauptprozess);
    fremd.programm = Programmname::neu("cmd").expect("name");
    let e = c.start(&fremd).expect_err("nicht in der Allowlist");
    assert_eq!(code(&e), Some(FehlerCode::Path), "{e}");
    let zu_viel = Grenzen {
        prozesse: Some(64),
        ..Grenzen::default()
    };
    let e = c
        .start(&auftrag(&["echo"], Some(zu_viel), Warten::Hauptprozess))
        .expect_err("ueber der Obergrenze");
    assert_eq!(code(&e), Some(FehlerCode::Limit), "{e}");
    println!("E2E-04 ok: BUSY, Abbruch, E_DUPLICATE, E_PATH, E_LIMIT");

    // --- E2E-05: Wandzeit ------------------------------------------------------------------
    let wz = Grenzen {
        wandzeit_ms: Some(1500),
        ..Grenzen::default()
    };
    let (erg, _) = lauf_text(
        &mut c,
        &auftrag(&["schleife"], Some(wz), Warten::Hauptprozess),
    );
    assert_eq!(erg.ende, Ende::Wandzeit);
    assert!(erg.alle_beendet);
    println!("E2E-05 ok: Wandzeit nach {} ms", erg.wall_ms);

    // --- E2E-06: Ausgabe ueber 64 KiB wird gekuerzt, Pruefsumme stimmt ------------------------
    let a = auftrag(&["ausgabe", "70000"], None, Warten::Hauptprozess);
    c.start(&a).expect("start");
    let z = bis_beendet(&mut c, &a.job_id, 60);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!(erg.ausgabe_erzeugt, 70000);
    assert_eq!(erg.ausgabe_gespeichert, 65536);
    assert!(erg.ausgabe_gekuerzt);
    let aus = c.ausgabe(&a.job_id).expect("ausgabe (prueft SHA-256)");
    assert_eq!(aus.daten.len(), 65536);
    assert!(aus.gekuerzt);
    assert!(aus.daten.iter().all(|&b| b == b'x'));
    c.release(&a.job_id).expect("release");
    println!("E2E-06 ok: Ausgabe gekuerzt");

    // --- E2E-07: Verbindungsverlust bricht ab (PE-2) ------------------------------------------
    let a = auftrag(&["schlafen", "20000"], None, Warten::Hauptprozess);
    c.start(&a).expect("start");
    drop(c);
    let mut c = roh(&broker, &tm);
    let z = bis_beendet(&mut c, &a.job_id, 30);
    let erg = z.ergebnis.expect("ergebnis");
    assert_eq!(
        (erg.ende, erg.abbruch),
        (Ende::Abbruch, Abbruch::Verbindung)
    );
    c.release(&a.job_id).expect("release");
    println!("E2E-07 ok: Abbruch bei Verbindungsverlust");

    // --- E2E-08: geordnetes Ende ueber stdin ---------------------------------------------------
    drop(c);
    let status = broker
        .beenden(Duration::from_secs(10))
        .expect("geordnetes Ende");
    assert!(status.success(), "Broker endet mit 0: {status:?}");
    println!("E2E-08 ok: geordnetes Ende");

    // --- E2E-09: Zeilen ohne Absicht im Event Store -> Integritaet; neu beginnen -------------
    // E2E-02..07 liefen am Harness vorbei (roher Client): ihre start-Zeilen haben keine Absicht.
    let broker = Broker::starten(&start).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let l = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich");
    let Lage::Integritaet {
        grund,
        befund,
        befund_sha256,
    } = l
    else {
        panic!("Integritaet erwartet: {l:?}");
    };
    assert!(grund.contains("ohne Absicht"), "{grund}");
    let aid = erteilen(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
    );
    assert_eq!(
        journal_anlegen(&mut tm, &mut c, aid).expect("neu beginnen"),
        Lage::Bereit
    );
    assert_eq!(
        archive(&zustand).len(),
        2,
        "zweites Archiv, nichts geloescht"
    );
    println!("E2E-09 ok: fremde Zeilen erkannt, neu begonnen mit Freigabe");

    // --- E2E-10: Harness-Lauf ueber den Task-Manager ----------------------------------------
    bis_ready(&mut tm, "e2e-1");
    let lauf = harness_lauf(&["echo", "harness"], Duration::from_secs(60));
    let bericht = im_sandbox_ausfuehren(
        &mut tm,
        "e2e-1",
        &mut c,
        &lauf,
        &info(),
        &AtomicBool::new(false),
    )
    .expect("Lauf");
    assert_eq!(bericht.endzustand, TaskState::Validating);
    assert_eq!(bericht.ergebnis.ende, Ende::Normal);
    assert_eq!(
        String::from_utf8_lossy(&bericht.ausgabe.daten).trim_end(),
        "harness"
    );
    assert_eq!(
        anker_lesen(&tm).expect("anker").map(|a| a.position()),
        c.position().cloned(),
        "Anker = Ende des Journals"
    );
    println!("E2E-10 ok: Harness-Lauf -> VALIDATING, verankert");

    // --- E2E-11: Absturz waehrend eines Harness-Laufs -> RECOVERY_REQUIRED, recover mit Freigabe
    bis_ready(&mut tm, "e2e-2");
    let lauf = harness_lauf(&["schlafen", "30000"], Duration::from_secs(120));
    let ergebnis = std::thread::scope(|s| {
        let h = s.spawn(|| {
            im_sandbox_ausfuehren(
                &mut tm,
                "e2e-2",
                &mut c,
                &lauf,
                &info(),
                &AtomicBool::new(false),
            )
        });
        std::thread::sleep(Duration::from_secs(3));
        broker.hart_beenden().expect("hart beenden");
        h.join().expect("Thread")
    });
    assert!(
        matches!(ergebnis, Err(HarnessFehler::BrokerVerloren(_))),
        "{ergebnis:?}"
    );
    assert_eq!(
        tm.get("e2e-2").expect("task").state,
        TaskState::RecoveryRequired
    );
    let broker = Broker::starten(&start).expect("Broker startet nach Absturz");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let l = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich");
    let Lage::Recovery {
        job_id,
        befund,
        befund_sha256,
    } = l
    else {
        panic!("Recovery erwartet: {l:?}");
    };
    assert_eq!(job_id, lauf.job_id);
    let e = c
        .start(&auftrag(&["echo", "x"], None, Warten::Hauptprozess))
        .expect_err("kein Start in recovery");
    assert_eq!(code(&e), Some(FehlerCode::Recovery), "{e}");
    // ohne gueltige Bindung kein recover (falscher Befund)
    let falsch = Sha256Hex::von_bytes(b"anderer Befund");
    let mut b2 = befund.clone();
    b2.journal_n += 1;
    assert!(freigabe_anfordern(
        &mut tm,
        &b2,
        &falsch,
        FreigabeArt::Recover(job_id.clone()),
        Duration::from_secs(60)
    )
    .is_err());
    let aid = erteilen(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::Recover(job_id.clone()),
    );
    assert_eq!(
        recover(&mut tm, &mut c, aid, "E2E: Absturz absichtlich ausgeloest").expect("recover"),
        Lage::Bereit
    );
    assert!(
        recover(&mut tm, &mut c, aid, "Replay").is_err(),
        "Freigabe nur einmal"
    );
    println!(
        "E2E-11 ok: Absturz -> RECOVERY_REQUIRED, recover nur mit Freigabe, keine Wiederholung"
    );

    // --- E2E-12: gekuerztes Journal -> Integritaet; uebernehmen mit Freigabe --------------------
    // Ein abgeschlossener Lauf (start, ende, release) wird danach aus dem Journal entfernt. Die
    // recover-Zeile aus E2E-11 bleibt stehen: ohne sie waere der Auftrag wieder offen.
    bis_ready(&mut tm, "e2e-3");
    let bericht = im_sandbox_ausfuehren(
        &mut tm,
        "e2e-3",
        &mut c,
        &harness_lauf(&["echo", "vorher"], Duration::from_secs(60)),
        &info(),
        &AtomicBool::new(false),
    )
    .expect("Lauf vor der Kuerzung");
    assert_eq!(bericht.endzustand, TaskState::Validating);
    drop(c);
    broker
        .beenden(Duration::from_secs(10))
        .expect("geordnetes Ende");
    let text = std::fs::read_to_string(&journal).expect("Journal");
    let mut zeilen: Vec<&str> = text.lines().collect();
    let entfernt: Vec<String> = zeilen
        .split_off(zeilen.len() - 3)
        .iter()
        .map(|z| z.to_string())
        .collect();
    assert!(
        entfernt[0].contains("\"art\":\"start\"") && entfernt[2].contains("\"art\":\"release\""),
        "letzte drei Zeilen sind ein ganzer Lauf: {entfernt:?}"
    );
    std::fs::write(&journal, zeilen.join("\n") + "\n").expect("kuerzen");
    let broker = Broker::starten(&start).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let l = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich");
    let Lage::Integritaet {
        grund,
        befund,
        befund_sha256,
    } = l
    else {
        panic!("Integritaet erwartet: {l:?}");
    };
    assert_eq!(grund, "journal_kuerzer_als_anker");
    let aid = erteilen(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::IntegritaetAufheben,
    );
    assert_eq!(
        integritaet_aufheben(&mut tm, &mut c, aid).expect("uebernehmen"),
        Lage::Bereit
    );
    bis_ready(&mut tm, "e2e-4");
    let bericht = im_sandbox_ausfuehren(
        &mut tm,
        "e2e-4",
        &mut c,
        &harness_lauf(&["echo", "weiter"], Duration::from_secs(60)),
        &info(),
        &AtomicBool::new(false),
    )
    .expect("Lauf nach Aufheben");
    assert_eq!(bericht.endzustand, TaskState::Validating);
    assert!(tm.projection_matches_events().expect("rebuild"));
    assert!(tm.store().verify_chain().is_ok());
    println!("E2E-12 ok: Kuerzung erkannt, uebernommen mit Freigabe, Betrieb geht weiter");

    // --- E2E-13: falsches Token -> E_AUTH, Broker endet -----------------------------------------
    drop(c);
    let mut roh_c = broker.verbinden_ohne_hello().expect("verbinden");
    let e = roh_c
        .hello(&"0".repeat(64), None)
        .expect_err("falsches Token");
    assert_eq!(code(&e), Some(FehlerCode::Auth), "{e}");
    for _ in 0..100 {
        if !broker.laeuft() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!broker.laeuft(), "Broker beendet sich nach E_AUTH");
    println!("E2E-13 ok: E_AUTH beendet den Broker");

    // --- E2E-14: Absturzserie (externer Killer, keine Testhaken im Broker) --------------------
    // Der Broker wird zu festen Zeitpunkten waehrend eines Harness-Laufs hart beendet. Danach muss
    // der Abgleich ohne Integritaetsbefund gelingen: entweder ist nichts offen (Bereit) oder genau
    // der abgebrochene Auftrag (Recovery), der nur mit Freigabe abgeschlossen wird.
    let mut bereit = 0u32;
    let mut offen = 0u32;
    let mut fertig = 0u32;
    for (i, verzug_ms) in [0u64, 20, 60, 120, 250, 400, 700, 1000, 1500, 2600]
        .into_iter()
        .enumerate()
    {
        let broker = Broker::starten(&start).expect("Broker startet");
        let mut c = broker.verbinden_ohne_hello().expect("verbinden");
        let l = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich");
        assert_eq!(l, Lage::Bereit, "Serie {i}: vor dem Lauf");
        let id = format!("e2e-serie-{i}");
        bis_ready(&mut tm, &id);
        let lauf = harness_lauf(&["schlafen", "2000"], Duration::from_secs(60));
        let ergebnis = std::thread::scope(|s| {
            let h = s.spawn(|| {
                im_sandbox_ausfuehren(
                    &mut tm,
                    &id,
                    &mut c,
                    &lauf,
                    &info(),
                    &AtomicBool::new(false),
                )
            });
            std::thread::sleep(Duration::from_millis(verzug_ms));
            let _ = broker.hart_beenden();
            h.join().expect("Thread")
        });
        if ergebnis.is_ok() {
            fertig += 1;
        }
        drop(c);
        let broker = Broker::starten(&start).expect("Broker startet nach Absturz");
        let mut c = broker.verbinden_ohne_hello().expect("verbinden");
        match verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich") {
            Lage::Bereit => bereit += 1,
            Lage::Recovery {
                job_id,
                befund,
                befund_sha256,
            } => {
                assert_eq!(
                    job_id, lauf.job_id,
                    "Serie {i}: nur der eigene Auftrag ist offen"
                );
                let aid = erteilen(
                    &mut tm,
                    &befund,
                    &befund_sha256,
                    FreigabeArt::Recover(job_id.clone()),
                );
                assert_eq!(
                    recover(&mut tm, &mut c, aid, "E2E-14 Absturzserie").expect("recover"),
                    Lage::Bereit
                );
                offen += 1;
            }
            andere => panic!("Serie {i} ({verzug_ms} ms): {andere:?}"),
        }
        let state = tm.get(&id).expect("task").state;
        assert!(
            matches!(
                state,
                TaskState::RecoveryRequired | TaskState::Validating | TaskState::Blocked
            ),
            "Serie {i}: {state:?}"
        );
        assert!(tm.projection_matches_events().expect("rebuild"));
        assert!(tm.store().verify_chain().is_ok());
        assert_eq!(
            anker_lesen(&tm).expect("anker").map(|a| a.position()),
            c.position().cloned(),
            "Serie {i}: Anker = Ende des Journals"
        );
        drop(c);
        broker
            .beenden(Duration::from_secs(10))
            .expect("geordnetes Ende");
    }
    println!(
        "E2E-14 ok: 10 Abstuerze, {bereit} ohne offenen Auftrag, {offen} mit recover, {fertig} Laeufe vor dem Absturz fertig, kein Integritaetsbefund"
    );
}

fn bis_ready(m: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    m.create(id, "e2e", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(
            id,
            s,
            TransitionInput {
                reason: "e2e".into(),
                ..Default::default()
            },
            &sys,
        )
        .expect("transition");
    }
    let a = m.request_approval(id, "e2e", &sys).expect("request");
    m.decide(a.id, true, &mensch()).expect("grant");
    m.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            reason: "frei".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
}

/// Auftrag fuer ein Programm der Allowlist, mit oder ohne Kette.
fn schritt(programm: &str, argv: &[&str], kette: Option<&JobId>) -> StartAuftrag {
    let mut a = auftrag(argv, None, Warten::Hauptprozess);
    a.programm = Programmname::neu(programm).expect("name");
    a.kette_id = kette.cloned();
    a
}

/// Wartet auf das Ende eines gestarteten Auftrags, liest die Ausgabe und gibt frei.
fn zu_ende(c: &mut Client<PipeTransport>, a: &StartAuftrag) -> (u32, String) {
    let erg = bis_beendet(c, &a.job_id, 60).ergebnis.expect("ergebnis");
    assert_eq!(erg.ende, Ende::Normal);
    let aus = c.ausgabe(&a.job_id).expect("ausgabe");
    c.release(&a.job_id).expect("release");
    (erg.exit_code, String::from_utf8(aus.daten).expect("utf-8"))
}

fn zeilen(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().map(|z| z.trim_end().to_string()).collect();
    v.sort();
    v
}

/// T-1b, Schritt 1 (ADR-046): Rust-Kette mit echtem Broker und Container. Unter dem Namen `rustc`
/// steht das Testprogramm in der Allowlist: geprueft werden die Regeln des Brokers, nicht der
/// Compiler (den prueft die Rust-Probe).
#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer (Job broker-e2e)"]
fn rustkette_e2e() {
    let Some((mut start, _)) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_E2E_BROKER nicht gesetzt");
        return;
    };
    start.konfig =
        PathBuf::from(std::env::var_os("PSB_E2E_RUST_KONFIG").expect("PSB_E2E_RUST_KONFIG fehlt"));
    let d = tempfile::tempdir().expect("tempdir");
    let mut tm = TaskManager::new(Store::open(&d.path().join("t.db")).expect("store")).expect("tm");
    let broker = Broker::starten(&start).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    let Lage::OhneJournal {
        befund,
        befund_sha256,
    } = verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich")
    else {
        panic!("ohne Journal erwartet");
    };
    let aid = erteilen(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
    );
    assert_eq!(
        journal_anlegen(&mut tm, &mut c, aid).expect("Genesis"),
        Lage::Bereit
    );
    let werte = RustUmgebung::neu("crates/a", "0.1.0").expect("Werte");
    let neu = || JobId::zufaellig().expect("zufall");

    // --- E2E-RK-1: Umgebung im Container: genau zwei Namen mehr als sonst, und nur auf Wunsch ----
    let a = schritt("testprog", &["umgebung"], None);
    c.start(&a).expect("start");
    let (exit, grund) = zu_ende(&mut c, &a);
    assert_eq!(exit, 0);
    let grund = zeilen(&grund);
    assert!(!grund.iter().any(|z| z.starts_with("CARGO")), "{grund:?}");
    let k = neu();
    c.kette_oeffnen_rust(&k).expect("Rust-Kette");
    c.datei_schreiben_rust(&k, "crates/a/src/lib.rs", b"pub fn a() {}")
        .expect("Quelle");
    let a = schritt("rustc", &["umgebung"], Some(&k));
    c.start_rust(&a, &werte).expect("start");
    let (exit, text) = zu_ende(&mut c, &a);
    assert_eq!(exit, 0);
    let mut soll = grund.clone();
    soll.extend([
        "CARGO_MANIFEST_DIR=crates/a".to_string(),
        "CARGO_PKG_VERSION=0.1.0".to_string(),
    ]);
    soll.sort();
    assert_eq!(zeilen(&text), soll);
    // naechster Schritt ohne Werte: nichts bleibt uebrig
    let a = schritt("rustc", &["umgebung"], Some(&k));
    c.start(&a).expect("start");
    assert_eq!(zeilen(&zu_ende(&mut c, &a).1), grund);
    // auch hier kein Kindprozess (ADR-012)
    let a = schritt("rustc", &["kind"], Some(&k));
    c.start_rust(&a, &werte).expect("start");
    let (_, text) = zu_ende(&mut c, &a);
    assert!(text.starts_with("kind:fehler 367"), "{text}");
    println!("E2E-RK-1 ok: genau zwei Umgebungswerte, kein Kindprozess");

    // --- E2E-RK-2: rustc nur in der Rust-Kette, dort nichts anderes; keine Dateien der anderen Art --
    let abgelehnt = |e: SandboxFehler, soll: FehlerCode| assert_eq!(code(&e), Some(soll), "{e}");
    let e = c.start(&schritt("testprog", &["echo", "x"], Some(&k)));
    abgelehnt(e.expect_err("testprog"), FehlerCode::Path);
    let e = c.start_rust(&schritt("testprog", &["echo", "x"], Some(&k)), &werte);
    abgelehnt(e.expect_err("testprog"), FehlerCode::Path);
    c.kette_schliessen(&k).expect("schliessen");
    let e = c.start(&schritt("rustc", &["echo", "x"], None));
    abgelehnt(e.expect_err("rustc ohne Kette"), FehlerCode::Path);
    let e = c.start_rust(&schritt("testprog", &["echo", "x"], None), &werte);
    abgelehnt(e.expect_err("Werte ohne Kette"), FehlerCode::State);
    let k = neu();
    c.kette_oeffnen(&k).expect("C-Kette");
    let e = c.datei_schreiben_rust(&k, "lib.rs", b"x");
    abgelehnt(e.expect_err(".rs in der C-Kette"), FehlerCode::Path);
    let e = c.start(&schritt("rustc", &["echo", "x"], Some(&k)));
    abgelehnt(e.expect_err("rustc in der C-Kette"), FehlerCode::Path);
    let e = c.start_rust(&schritt("testprog", &["echo", "x"], Some(&k)), &werte);
    abgelehnt(e.expect_err("Werte in der C-Kette"), FehlerCode::State);
    c.kette_schliessen(&k).expect("schliessen");
    let k = neu();
    c.kette_oeffnen_rust(&k).expect("Rust-Kette");
    for name in ["a.c", "a.h"] {
        let e = c.datei_schreiben(&k, name, b"x");
        abgelehnt(e.expect_err("C-Datei in der Rust-Kette"), FehlerCode::Path);
    }
    c.kette_schliessen(&k).expect("schliessen");
    println!("E2E-RK-2 ok: rustc nur in der Rust-Kette, dort kein anderes Programm");

    // --- E2E-RK-3: was ein Schritt hinterlaesst, entscheidet ueber den naechsten -----------------
    for (rust, datei, erlaubt) in [
        (true, "liba.rmeta", true),
        (true, "b.rs", true),
        (true, "a.dll", false),
        (true, "rustc.exe", false),
        (true, "a.o", false),
        (true, "a.c", false),
        (true, "liba.rlib", false),
        (false, "a.o", true),
        (false, "liba.rmeta", false),
        (false, "a.rs", false),
        (false, "a.dll", false),
    ] {
        let programm = if rust { "rustc" } else { "testprog" };
        let k = neu();
        if rust {
            c.kette_oeffnen_rust(&k).expect("Rust-Kette");
        } else {
            c.kette_oeffnen(&k).expect("C-Kette");
        }
        let a = schritt(programm, &["schreiben", datei], Some(&k));
        c.start(&a).expect("start");
        assert_eq!(zu_ende(&mut c, &a).1.trim_end(), "schreiben:ok", "{datei}");
        let a = schritt(programm, &["echo", "weiter"], Some(&k));
        match (c.start(&a), erlaubt) {
            (Ok(_), true) => assert_eq!(zu_ende(&mut c, &a).1.trim_end(), "weiter"),
            (Err(e), false) => abgelehnt(e, FehlerCode::Setup),
            (r, _) => panic!("{datei} (rust: {rust}): {r:?}"),
        }
        c.kette_schliessen(&k).expect("schliessen");
    }
    println!("E2E-RK-3 ok: Kettenordner vor jedem Schritt nach Art der Kette geprueft");

    // --- E2E-RK-4: neue Verbindung erbt die Rust-Kette nicht -------------------------------------
    let k = neu();
    c.kette_oeffnen_rust(&k).expect("Rust-Kette");
    drop(c);
    let mut c = roh(&broker, &tm);
    let e = c.start(&schritt("rustc", &["echo", "x"], Some(&k)));
    abgelehnt(e.expect_err("verwaiste Kette"), FehlerCode::State);
    let e = c.start(&schritt("rustc", &["echo", "x"], None));
    abgelehnt(e.expect_err("rustc ohne Kette"), FehlerCode::Path);
    let a = schritt("testprog", &["echo", "frei"], None);
    c.start(&a).expect("start");
    assert_eq!(zu_ende(&mut c, &a).1.trim_end(), "frei");
    drop(c);
    let status = broker
        .beenden(Duration::from_secs(10))
        .expect("geordnetes Ende");
    assert!(status.success(), "Broker endet mit 0: {status:?}");
    println!("E2E-RK-4 ok: verwaiste Rust-Kette verworfen");
    println!("E2E-RK-ENDE ok");
}
