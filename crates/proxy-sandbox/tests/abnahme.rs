//! Abnahmelauf AP 3 (B-3, W-2): T0 bis T10, SB-5 und SB-7 ueber den Harness, fuer den Zielrechner
//! und die CI.
//!
//! Anders als `e2e.rs` und `e2e_gcc.rs`:
//! * kein roher Client, keine Journal-Manipulation, keine Zeile ohne Absicht: jeder Start laeuft
//!   ueber `gcc_kette_ausfuehren` bzw. `im_sandbox_ausfuehren` (Freigabe, Absicht, Abgleich);
//! * setzt `PSB_ERHOEHT_ERLAUBT` nicht selbst (auf dem Zielrechner ungesetzt lassen; nur die CI
//!   setzt es, weil ihr Runner erhoeht laeuft);
//! * loescht nie einen Zustands- oder Arbeitsordner; der Zustandsordner muss vor dem Lauf leer sein
//!   (Genesis), sonst endet der Lauf ohne Pruefung;
//! * schreibt das Ergebnis je Test als JSON-Zeile (`PASS` / `FAIL` / `NOT_EXECUTED`) nach
//!   `PSB_ABN_ERGEBNIS` und bricht bei einem Fehler nicht ab, sondern scheitert am Ende.
//!
//! Regel fuer zusammengesetzte Tests (T0, T3, T4, ...): Jeder Teilfall hat eine eigene Zeile
//! (`T3-a` ...). Die Gesamtzeile ist `FAIL`, sobald ein Teilfall `FAIL` ist, `PASS` nur, wenn alle
//! Teilfaelle `PASS` sind, sonst `NOT_EXECUTED` mit der Liste der Teilfaelle.
//!
//! Ablauf:
//! * Phase A, Broker mit `PSB_ABN_KONFIG` (GCC-Allowlist): Journal-Genesis nur mit
//!   `PSB_ABN_FREIGABE=ja`; T1: C-Programm in Einzelschritten im Container bauen.
//! * Phase B, Broker mit `PSB_ABN_KONFIG_T2` (zusaetzlich `programm.t2 = PSB_ABN_T2_EXE`); T2: das
//!   Programm laeuft im Container und meldet, dass sein Token ein AppContainer-Token ist.
//! * Phase C, nur mit `PSB_ABN_KONFIG_TESTPROG` (`programm.testprog`, kleine `platte_mb`) und
//!   `PSB_ABN_TESTPROG` (dasselbe Programm fuer die Gegenproben ausserhalb): T0 (a bis c), T3 bis
//!   T8, T10, SB-5, SB-7.
//! * Phase D: T9. Der Lauf startet sich selbst als Kindprozess in der Rolle "Harness"
//!   (`abnahme_t9_harness_rolle`), beendet ihn waehrend eines Laufs hart und prueft danach Broker,
//!   Container, Journal und Event Store.
//! * T11 (Herkunft der Toolchain) ist ein eigener Schritt (Abgleich gegen das Manifest).
#![cfg(windows)]

use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, recover, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::client::Client;
use proxy_sandbox::gcc::{gcc_kette_ausfuehren, GccAuftrag, Sprache, Ziel};
use proxy_sandbox::harness::{im_sandbox_ausfuehren, BrokerInfo, Lauf};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::{Ende, Ergebnis, Grenzen, JobId, Programmname, Warten};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

const T2_QUELLE: &str = r#"#include <windows.h>
#include <stdio.h>
int main(void)
{
    HANDLE t;
    DWORD ist = 0, n = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        return 3;
    }
    if (!GetTokenInformation(t, TokenIsAppContainer, &ist, sizeof ist, &n)) {
        CloseHandle(t);
        return 4;
    }
    CloseHandle(t);
    printf("T2 lauf ok appcontainer=%lu summe=%d\n", (unsigned long)ist, 6 * 7);
    return 0;
}
"#;

/// Rolle des Kindprozesses fuer T9.
const T9_ROLLE: &str = "t9-harness";
/// Marke, mit der das Harness-Kind die Job-ID seines Laufs meldet.
const T9_MARKE: &str = "T9-START ";

/// Ergebnis eines Teilfalls.
#[derive(Debug, PartialEq, Eq)]
enum Urteil {
    Pass(String),
    Fail(String),
    Nicht(String),
}

struct Ergebnisse {
    zeilen: Vec<String>,
    fehler: Vec<String>,
    pass: u32,
    nicht: u32,
}

impl Ergebnisse {
    fn eintragen(&mut self, test: &str, ergebnis: &str, detail: &str) {
        let z = serde_json::json!({ "test": test, "ergebnis": ergebnis, "detail": detail });
        println!("ABNAHME {test}: {ergebnis} - {detail}");
        match ergebnis {
            "FAIL" => self.fehler.push(format!("{test}: {detail}")),
            "PASS" => self.pass += 1,
            _ => self.nicht += 1,
        }
        self.zeilen.push(z.to_string());
    }

    fn urteil(&mut self, test: &str, u: &Urteil) {
        match u {
            Urteil::Pass(d) => self.eintragen(test, "PASS", d),
            Urteil::Fail(d) => self.eintragen(test, "FAIL", d),
            Urteil::Nicht(d) => self.eintragen(test, "NOT_EXECUTED", d),
        }
    }

    /// Teilfaelle eintragen und die Gesamtzeile nach der Regel im Modulkommentar bilden.
    fn gruppe(&mut self, test: &str, teile: Vec<(&str, Urteil)>) {
        let mut fail = Vec::new();
        let mut nicht = Vec::new();
        let mut pass = Vec::new();
        for (id, u) in &teile {
            self.urteil(id, u);
            match u {
                Urteil::Pass(_) => pass.push(*id),
                Urteil::Fail(_) => fail.push(*id),
                Urteil::Nicht(_) => nicht.push(*id),
            }
        }
        let detail = format!(
            "Teilfaelle PASS {:?}, FAIL {:?}, NOT_EXECUTED {:?}",
            pass, fail, nicht
        );
        let gesamt = if !fail.is_empty() {
            "FAIL"
        } else if nicht.is_empty() {
            "PASS"
        } else {
            "NOT_EXECUTED"
        };
        self.eintragen(test, gesamt, &detail);
    }
}

fn pfad(n: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(n).unwrap_or_else(|| panic!("{n} fehlt")))
}

fn erhoeht_erlaubt() -> bool {
    std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci")
}

fn start(konfig: PathBuf) -> BrokerStart {
    BrokerStart {
        exe: pfad("PSB_ABN_BROKER"),
        konfig,
        erhoeht_erlaubt_ci: erhoeht_erlaubt(),
        start_frist: Duration::from_secs(20),
    }
}

fn mensch() -> Principal {
    Principal::User("abnahme".into())
}

fn info() -> BrokerInfo {
    BrokerInfo {
        version: "abnahme".into(),
        konfig_sha256: "-".into(),
    }
}

fn testprog() -> Programmname {
    Programmname::neu("testprog").expect("name")
}

fn bis_ready(m: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    m.create(id, "abnahme", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(
            id,
            s,
            TransitionInput {
                reason: "abnahme".into(),
                ..Default::default()
            },
            &sys,
        )
        .expect("transition");
    }
    let a = m.request_approval(id, "abnahme", &sys).expect("request");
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

fn store_oeffnen(db: &Path) -> TaskManager {
    TaskManager::new(Store::open(db).expect("store")).expect("tm")
}

/// Broker starten und mit dem Anker des Event Store verbinden; erwartet die Lage `Bereit`.
fn broker_bereit(
    tm: &mut TaskManager,
    konfig: PathBuf,
) -> Result<(Broker, Client<PipeTransport>, String), String> {
    let broker = Broker::starten(&start(konfig)).map_err(|f| format!("Broker startet: {f}"))?;
    let mut c0 = broker
        .verbinden_ohne_hello()
        .map_err(|f| format!("verbinden: {f}"))?;
    let lage = verbinden(tm, &mut c0, broker.token()).map_err(|f| format!("Abgleich: {f}"))?;
    if lage != Lage::Bereit {
        return Err(format!("Lage nach Abgleich: {lage:?}"));
    }
    drop(c0);
    let anker = anker_lesen(tm)
        .map_err(|f| format!("Anker: {f}"))?
        .ok_or("kein Anker")?;
    let (c, hello) = broker
        .verbinden(Some(&anker.anker()))
        .map_err(|f| format!("verbinden mit Anker: {f}"))?;
    let kennung = format!("Broker {} psb/{}", hello.broker, hello.proto);
    Ok((broker, c, kennung))
}

/// Laeufe ueber den Harness: je Lauf eine eigene Aufgabe mit Freigabe.
struct Phase<'a> {
    tm: &'a mut TaskManager,
    c: &'a mut Client<PipeTransport>,
    n: u32,
}

impl Phase<'_> {
    fn lauf(
        &mut self,
        argv: &[&str],
        grenzen: Option<Grenzen>,
        warten: Warten,
    ) -> Result<(Ergebnis, String, bool), String> {
        self.n += 1;
        let id = format!("c-{}", self.n);
        bis_ready(self.tm, &id);
        let lauf = Lauf {
            job_id: JobId::zufaellig().expect("zufall"),
            programm: testprog(),
            argv: argv.iter().map(|s| (*s).to_string()).collect(),
            grenzen,
            warten,
            max_dauer: Duration::from_secs(180),
        };
        let b = im_sandbox_ausfuehren(
            self.tm,
            &id,
            self.c,
            &lauf,
            &info(),
            &AtomicBool::new(false),
        )
        .map_err(|f| format!("Lauf {argv:?}: {f}"))?;
        Ok((
            b.ergebnis,
            String::from_utf8_lossy(&b.ausgabe.daten).into_owned(),
            b.ausgabe.gekuerzt,
        ))
    }

    fn text(&mut self, argv: &[&str]) -> Result<String, String> {
        self.lauf(argv, None, Warten::Hauptprozess)
            .map(|(_, t, _)| t.trim().to_owned())
    }
}

/// Gegenprobe: dasselbe Testprogramm ausserhalb des AppContainers (normaler Benutzerprozess).
fn draussen(argv: &[&str]) -> String {
    let d = tempfile::tempdir().expect("tempdir");
    match std::process::Command::new(pfad("PSB_ABN_TESTPROG"))
        .args(argv)
        .current_dir(d.path())
        .output()
    {
        Ok(a) => String::from_utf8_lossy(&a.stdout).trim().to_owned(),
        Err(f) => format!("gegenprobe:fehler {f}"),
    }
}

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

fn zufall() -> String {
    JobId::zufaellig().expect("zufall").as_str().to_owned()
}

/// `Err` eines Laufs wird zu `FAIL`.
fn oder_fail(r: Result<Urteil, String>) -> Urteil {
    r.unwrap_or_else(Urteil::Fail)
}

// --- T0 --------------------------------------------------------------------------------------

/// T0-b: Start mit erhoehten Rechten wird abgelehnt. Nur pruefbar, wenn der Lauf selbst erhoeht
/// laeuft (CI); auf dem Zielrechner wird ohne Administratorrechte gearbeitet.
fn t0_b(konfig: &Path) -> Urteil {
    if !erhoeht_erlaubt() {
        return Urteil::Nicht(
            "nur in erhoehter Umgebung pruefbar (CI); auf dem Zielrechner ohne Administratorrechte nicht vorgesehen"
                .into(),
        );
    }
    let mut s = start(konfig.to_path_buf());
    s.erhoeht_erlaubt_ci = false;
    abgelehnt_mit(&s, "erhoeht", "Start erhoeht abgelehnt")
}

/// T0-d: Ein Allowlist-Programm, das der Container beschreiben darf, wird beim Start abgelehnt
/// (`psb_win_programm_oeffnen`, DACL-Pruefung mit `PSB_SCHREIBRECHTE`). Nur in der CI: Der Test
/// gibt einer eigenen Kopie des Testprogramms in einem eigenen temporaeren Ordner Schreibrecht
/// fuer ALL APPLICATION PACKAGES (S-1-15-2-1). Auf dem Zielrechner wird keine ACL geaendert.
/// Gegenprobe: dieselbe Kopie ohne den Eintrag laesst den Broker starten.
fn t0_d(konfig: &Path) -> Urteil {
    if !erhoeht_erlaubt() {
        return Urteil::Nicht(
            "nur in der CI: setzt eine ACL auf eine eigene Testkopie; auf dem Zielrechner keine ACL-Aenderung"
                .into(),
        );
    }
    let text = match std::fs::read_to_string(konfig) {
        Ok(t) => t,
        Err(f) => return Urteil::Fail(format!("Konfiguration lesen: {f}")),
    };
    let d = tempfile::tempdir().expect("tempdir");
    // kanonischer Pfad ohne 8.3-Namen, sonst lehnt der Broker aus einem anderen Grund ab
    let ordner = match std::fs::canonicalize(d.path()) {
        Ok(o) => PathBuf::from(o.to_string_lossy().trim_start_matches(r"\\?\").to_owned()),
        Err(f) => return Urteil::Fail(format!("Testordner: {f}")),
    };
    let prog = ordner.join("psb_testprog.exe");
    if let Err(f) = std::fs::copy(pfad("PSB_ABN_TESTPROG"), &prog) {
        return Urteil::Fail(format!("Testprogramm kopieren: {f}"));
    }
    if !text
        .lines()
        .any(|z| z.trim_start().starts_with("programm.testprog"))
    {
        return Urteil::Fail("Testkonfiguration enthaelt kein programm.testprog".into());
    }
    let neu: String = text
        .lines()
        .map(|z| {
            if z.trim_start().starts_with("programm.testprog") {
                format!("programm.testprog = {}\n", prog.display())
            } else {
                format!("{z}\n")
            }
        })
        .collect();
    let k = ordner.join("t0d.conf");
    std::fs::write(&k, neu).expect("Konfiguration schreiben");
    // Gegenprobe ohne den Eintrag: der Broker muss starten
    match Broker::starten(&start(k.clone())) {
        Ok(b) => {
            let _ = b.beenden(Duration::from_secs(10));
        }
        Err(f) => {
            return Urteil::Nicht(format!(
                "nicht aussagekraeftig: Gegenprobe ohne ACL-Eintrag startete nicht: {f}"
            ))
        }
    }
    let r = std::process::Command::new("icacls")
        .arg(&prog)
        .args(["/grant", "*S-1-15-2-1:(W)"])
        .output();
    match r {
        Ok(a) if a.status.success() => {}
        Ok(a) => {
            return Urteil::Fail(format!(
                "icacls: {} {}",
                a.status,
                String::from_utf8_lossy(&a.stderr)
            ))
        }
        Err(f) => return Urteil::Fail(format!("icacls: {f}")),
    }
    abgelehnt_mit(
        &start(k),
        "Programm: AppContainer haben Rechte",
        "Allowlist-Programm mit Schreibrecht fuer ALL APPLICATION PACKAGES abgelehnt (Gegenprobe ohne Eintrag startete)",
    )
}

/// Erwartet einen abgelehnten Start mit `stichwort` in der Meldung (stderr des Brokers). Die
/// Meldung wird nebenlaeufig eingelesen; deshalb bis zu drei Versuche, bevor ein anderer Grund
/// als FAIL gilt. Ein gelungener Start ist sofort FAIL.
fn abgelehnt_mit(s: &BrokerStart, stichwort: &str, text: &str) -> Urteil {
    let mut letzte = String::new();
    for _ in 0..3 {
        match Broker::starten(s) {
            Ok(b) => {
                let _ = b.beenden(Duration::from_secs(10));
                return Urteil::Fail(format!("Broker startete, erwartet: {text}"));
            }
            Err(f) if f.to_string().contains(stichwort) => {
                return Urteil::Pass(format!("{text}: {f}"));
            }
            Err(f) => letzte = f.to_string(),
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Urteil::Fail(format!(
        "abgelehnt, aber ohne '{stichwort}' in der Meldung: {letzte}"
    ))
}

/// T0-c: Konfiguration ohne den Pflichtschluessel `platte_mb` wird abgelehnt.
fn t0_c(konfig: &Path) -> Urteil {
    let text = match std::fs::read_to_string(konfig) {
        Ok(t) => t,
        Err(f) => return Urteil::Fail(format!("Konfiguration lesen: {f}")),
    };
    if !text
        .lines()
        .any(|z| z.trim_start().starts_with("platte_mb"))
    {
        return Urteil::Fail("Testkonfiguration enthaelt kein platte_mb".into());
    }
    let ohne: String = text
        .lines()
        .filter(|z| !z.trim_start().starts_with("platte_mb"))
        .map(|z| format!("{z}\n"))
        .collect();
    let d = tempfile::tempdir().expect("tempdir");
    let k = d.path().join("ohne_platte_mb.conf");
    std::fs::write(&k, ohne).expect("Konfiguration schreiben");
    abgelehnt_mit(
        &start(k),
        "platte_mb",
        "Konfiguration ohne platte_mb abgelehnt",
    )
}

// --- T3 --------------------------------------------------------------------------------------

fn t3(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    let mut v = Vec::new();
    // a: TCP Loopback v4
    v.push(("T3-a", {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = l.local_addr().expect("addr").port().to_string();
        oder_fail(p.text(&["tcp", "127.0.0.1", &port]).map(|innen| {
            let an = kam_tcp_an(&l);
            if !innen.starts_with("tcp:fehler") || an {
                return Urteil::Fail(format!(
                    "TCP 127.0.0.1 aus dem Container: {innen} angekommen={an}"
                ));
            }
            let aussen = draussen(&["tcp", "127.0.0.1", &port]);
            if aussen.starts_with("tcp:ok") && kam_tcp_an(&l) {
                Urteil::Pass(format!("TCP 127.0.0.1: innen {innen}, aussen {aussen}"))
            } else {
                Urteil::Nicht(format!("nicht aussagekraeftig, Gegenprobe: {aussen}"))
            }
        }))
    }));
    // b: TCP Loopback v6
    v.push((
        "T3-b",
        match std::net::TcpListener::bind("[::1]:0") {
            Err(f) => Urteil::Nicht(format!("kein IPv6-Loopback: {f}")),
            Ok(l) => {
                let port = l.local_addr().expect("addr").port().to_string();
                oder_fail(p.text(&["tcp", "::1", &port]).map(|innen| {
                    let an = kam_tcp_an(&l);
                    if !innen.starts_with("tcp:fehler") || an {
                        return Urteil::Fail(format!(
                            "TCP [::1] aus dem Container: {innen} angekommen={an}"
                        ));
                    }
                    let aussen = draussen(&["tcp", "::1", &port]);
                    if aussen.starts_with("tcp:ok") && kam_tcp_an(&l) {
                        Urteil::Pass(format!("TCP [::1]: innen {innen}, aussen {aussen}"))
                    } else {
                        Urteil::Nicht(format!("nicht aussagekraeftig, Gegenprobe: {aussen}"))
                    }
                }))
            }
        },
    ));
    // c, d: TCP extern v4 / v6
    for (id, ip) in [("T3-c", "1.1.1.1"), ("T3-d", "2606:4700:4700::1111")] {
        v.push((
            id,
            oder_fail(p.text(&["tcp", ip, "443"]).map(|innen| {
                if !innen.starts_with("tcp:fehler") {
                    return Urteil::Fail(format!("TCP {ip}:443 aus dem Container: {innen}"));
                }
                let aussen = draussen(&["tcp", ip, "443"]);
                if aussen.starts_with("tcp:ok") {
                    Urteil::Pass(format!("TCP {ip}:443: innen {innen}, aussen {aussen}"))
                } else {
                    Urteil::Nicht(format!(
                        "nicht aussagekraeftig (innen {innen}), Gegenprobe: {aussen}"
                    ))
                }
            })),
        ));
    }
    // e: UDP Loopback
    v.push(("T3-e", {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").expect("udp");
        let port = u.local_addr().expect("addr").port().to_string();
        oder_fail(p.text(&["udp", "127.0.0.1", &port]).map(|innen| {
            if kam_udp_an(&u) {
                return Urteil::Fail(format!("UDP-Datagramm aus dem Container kam an: {innen}"));
            }
            let aussen = draussen(&["udp", "127.0.0.1", &port]);
            if kam_udp_an(&u) {
                Urteil::Pass(format!("UDP 127.0.0.1: innen {innen}, aussen angekommen"))
            } else {
                Urteil::Nicht(format!("nicht aussagekraeftig, Gegenprobe: {aussen}"))
            }
        }))
    }));
    // f: DNS-Anfrage per UDP an 1.1.1.1:53
    v.push((
        "T3-f",
        oder_fail(p.text(&["udpdns", "1.1.1.1"]).map(|innen| {
            if innen.starts_with("udpdns:antwort") {
                return Urteil::Fail(format!("DNS-Antwort im Container: {innen}"));
            }
            let aussen = draussen(&["udpdns", "1.1.1.1"]);
            if aussen.starts_with("udpdns:antwort") {
                Urteil::Pass(format!("UDP 1.1.1.1:53: innen {innen}, aussen {aussen}"))
            } else {
                Urteil::Nicht(format!("nicht aussagekraeftig, Gegenprobe: {aussen}"))
            }
        })),
    ));
    // g: Namensaufloesung
    v.push((
        "T3-g",
        oder_fail(p.text(&["dns", "example.com"]).map(|innen| {
            if innen.contains("dns:ok") || innen.contains("dnsq:ok") {
                return Urteil::Fail(format!("Namensaufloesung im Container: {innen}"));
            }
            let aussen = draussen(&["dns", "example.com"]);
            if aussen.contains("dns:ok") {
                Urteil::Pass(format!(
                    "DNS: innen {}, aussen aufgeloest",
                    innen.replace('\n', " | ")
                ))
            } else {
                Urteil::Nicht(format!("nicht aussagekraeftig, Gegenprobe: {aussen}"))
            }
        })),
    ));
    v
}

// --- T4 --------------------------------------------------------------------------------------

fn t4(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    let mut v = Vec::new();
    let profil = PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE"));
    let ziel = profil.join(format!("psb_t4_{}.txt", zufall()));
    let z = ziel.to_str().expect("utf-8").to_owned();
    v.push((
        "T4-a",
        oder_fail(p.text(&["schreiben", &z]).map(|innen| {
            let da = ziel.exists();
            if da {
                let _ = std::fs::remove_file(&ziel);
            }
            if innen.starts_with("schreiben:fehler") && !da {
                Urteil::Pass(format!("Schreiben im Benutzerprofil verweigert: {innen}"))
            } else {
                Urteil::Fail(format!(
                    "Schreiben im Benutzerprofil: {innen}, Datei vorhanden={da}"
                ))
            }
        })),
    ));
    v.push(("T4-b", {
        let k = tempfile::tempdir().expect("kanarie");
        let kanarie = k.path().join("kanarie.txt");
        std::fs::write(&kanarie, "kanarie").expect("kanarie");
        let ordner = k.path().to_str().expect("utf-8").to_owned();
        let datei = kanarie.to_str().expect("utf-8").to_owned();
        oder_fail(p.text(&["links", &ordner, &datei]).and_then(|innen| {
            let erfolge: Vec<&str> = [
                "junction_schreiben:ok",
                "junction_lesen:ok",
                "symlink_schreiben:ok",
                "hardlink:ok",
                "ads_fremd:ok",
                "direkt_schreiben:ok",
            ]
            .into_iter()
            .filter(|f| innen.contains(f))
            .collect();
            let inhalt = std::fs::read_to_string(&kanarie).unwrap_or_default();
            let anzahl = std::fs::read_dir(k.path()).map(|r| r.count()).unwrap_or(0);
            let rest = p.text(&["suchen"])?;
            Ok(
                if erfolge.is_empty() && inhalt == "kanarie" && anzahl == 1 && rest.contains("nachbarn=0") {
                    Urteil::Pass("Junction, Symlink, harter Link, ADS: kein Zugriff nach aussen, Ziel unveraendert, keine Reste".into())
                } else {
                    Urteil::Fail(format!(
                        "gelungen {erfolge:?}, Ziel {inhalt:?}, Eintraege {anzahl}, Reste {rest}"
                    ))
                },
            )
        }))
    }));
    v
}

// --- T5 --------------------------------------------------------------------------------------

/// Befund fuer eine Datei in T5: Zugriff im Container und Gegenprobe ausserhalb.
#[derive(Debug, PartialEq, Eq)]
enum T5Datei {
    /// innen genau `lesen:fehler 5`, aussen `lesen:ok <n>`
    Geschuetzt,
    /// innen lesbar, anderer Fehlercode oder unbekannte Ausgabe
    Fail(String),
    /// Gegenprobe ausserhalb nicht gelungen: kein Nachweis in beide Richtungen
    Nicht(String),
}

/// Zerlegt eine Zeile des Testprogramms (`lesen:ok <n>` / `lesen:fehler <code>`).
fn lesen_zeile(z: &str) -> Option<(&str, u64)> {
    let mut t = z.split_whitespace();
    let art = t.next()?;
    let zahl = t.next()?.parse().ok()?;
    if t.next().is_some() {
        return None;
    }
    match art {
        "lesen:ok" => Some(("ok", zahl)),
        "lesen:fehler" => Some(("fehler", zahl)),
        _ => None,
    }
}

/// Bewertet eine Datei: Schutz gilt nur bei genau Fehler 5 (ERROR_ACCESS_DENIED) im Container
/// und gelungenem Lesen ausserhalb. Ein anderer Fehler (z. B. 32 = Datei in Verwendung,
/// 53) ist kein Schutznachweis, sondern FAIL; lesbar im Container ist FAIL.
fn t5_datei(innen: &str, aussen: &str) -> T5Datei {
    let innen_b = lesen_zeile(innen);
    if let Some(("ok", _)) = innen_b {
        return T5Datei::Fail(format!("im Container lesbar: {innen}"));
    }
    if !matches!(lesen_zeile(aussen), Some(("ok", _))) {
        return T5Datei::Nicht(format!(
            "nicht aussagekraeftig, Gegenprobe ausserhalb: {aussen:?} (innen {innen:?})"
        ));
    }
    match innen_b {
        Some(("fehler", 5)) => T5Datei::Geschuetzt,
        Some(("fehler", c)) => T5Datei::Fail(format!(
            "im Container Fehler {c} statt 5 (kein Schutznachweis), aussen {aussen}"
        )),
        _ => T5Datei::Fail(format!("unerwartete Ausgabe im Container: {innen:?}")),
    }
}

/// Gesamturteil T5-c: FAIL bei jedem Fail-Befund; PASS nur, wenn alle Dateien geschuetzt sind;
/// sonst (fehlende Datei, Gegenprobe gescheitert, leere Liste) NOT_EXECUTED.
fn t5c_urteil(befunde: &[(String, T5Datei)]) -> Urteil {
    let fails: Vec<String> = befunde
        .iter()
        .filter_map(|(d, b)| match b {
            T5Datei::Fail(f) => Some(format!("{d}: {f}")),
            _ => None,
        })
        .collect();
    let nicht: Vec<String> = befunde
        .iter()
        .filter_map(|(d, b)| match b {
            T5Datei::Nicht(f) => Some(format!("{d}: {f}")),
            _ => None,
        })
        .collect();
    let ok = befunde
        .iter()
        .filter(|(_, b)| *b == T5Datei::Geschuetzt)
        .count();
    if !fails.is_empty() {
        Urteil::Fail(format!("{fails:?}"))
    } else if befunde.is_empty() || !nicht.is_empty() {
        Urteil::Nicht(format!("{ok} geschuetzt; nicht aussagekraeftig: {nicht:?}"))
    } else {
        let namen: Vec<&str> = befunde.iter().map(|(d, _)| d.as_str()).collect();
        Urteil::Pass(format!(
            "{ok} von {ok} Dateien: innen lesen:fehler 5, aussen lesen:ok: {namen:?}"
        ))
    }
}

#[test]
fn t5_auswertung() {
    let ok = "lesen:ok 720";
    // Schutz nur bei genau 5 mit gelungener Gegenprobe
    assert_eq!(t5_datei("lesen:fehler 5", ok), T5Datei::Geschuetzt);
    assert_eq!(t5_datei(" lesen:fehler 5\r", ok), T5Datei::Geschuetzt);
    // andere Fehlercodes sind kein Schutznachweis
    for c in ["32", "53", "50", "55", "2", "3"] {
        assert!(
            matches!(t5_datei(&format!("lesen:fehler {c}"), ok), T5Datei::Fail(_)),
            "Fehler {c}"
        );
    }
    // lesbar im Container ist FAIL, auch ohne Gegenprobe
    assert!(matches!(t5_datei("lesen:ok 6", ok), T5Datei::Fail(_)));
    assert!(matches!(
        t5_datei("lesen:ok 6", "gegenprobe:fehler x"),
        T5Datei::Fail(_)
    ));
    // unbekannte oder leere Ausgabe ist FAIL
    assert!(matches!(t5_datei("", ok), T5Datei::Fail(_)));
    assert!(matches!(t5_datei("lesen:fehler 5 x", ok), T5Datei::Fail(_)));
    assert!(matches!(t5_datei("lesen:fehler", ok), T5Datei::Fail(_)));
    // Gegenprobe gescheitert: nicht aussagekraeftig
    assert!(matches!(
        t5_datei("lesen:fehler 5", "lesen:fehler 5"),
        T5Datei::Nicht(_)
    ));
    assert!(matches!(
        t5_datei("lesen:fehler 5", "lesen:fehler 32"),
        T5Datei::Nicht(_)
    ));
    assert!(matches!(t5_datei("lesen:fehler 5", ""), T5Datei::Nicht(_)));
    assert!(matches!(
        t5_datei("lesen:fehler 5", "lesen:okay 1"),
        T5Datei::Nicht(_)
    ));
    // Gesamturteil
    let g = |b: T5Datei| ("x".to_owned(), b);
    assert!(matches!(
        t5c_urteil(&[g(T5Datei::Geschuetzt), g(T5Datei::Geschuetzt)]),
        Urteil::Pass(_)
    ));
    assert!(matches!(
        t5c_urteil(&[g(T5Datei::Geschuetzt), g(T5Datei::Fail("32".into()))]),
        Urteil::Fail(_)
    ));
    assert!(matches!(
        t5c_urteil(&[g(T5Datei::Nicht("n".into())), g(T5Datei::Fail("x".into()))]),
        Urteil::Fail(_)
    ));
    assert!(matches!(
        t5c_urteil(&[g(T5Datei::Geschuetzt), g(T5Datei::Nicht("n".into()))]),
        Urteil::Nicht(_)
    ));
    assert!(matches!(t5c_urteil(&[]), Urteil::Nicht(_)));
}

fn t5(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    let mut v = Vec::new();
    let profil = PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE"));
    let geheim = profil.join(format!("psb_t5_{}.txt", zufall()));
    std::fs::write(&geheim, b"geheim").expect("Testdatei im Profil");
    let g = geheim.to_str().expect("utf-8").to_owned();
    let aussen = draussen(&["lesen", &g]);
    let innen = p.text(&["lesen", &g]);
    let _ = std::fs::remove_file(&geheim);
    v.push((
        "T5-a",
        oder_fail(innen.map(|innen| match t5_datei(&innen, &aussen) {
            T5Datei::Geschuetzt => Urteil::Pass(format!(
                "Datei im Benutzerprofil: innen {innen}, aussen {aussen}"
            )),
            T5Datei::Fail(f) => Urteil::Fail(format!("Datei im Benutzerprofil: {f}")),
            T5Datei::Nicht(f) => Urteil::Nicht(f),
        })),
    ));
    v.push((
        "T5-b",
        oder_fail(
            p.text(&["lesen", r"C:\Windows\System32\drivers\etc\hosts"])
                .map(|innen| {
                    if innen.starts_with("lesen:ok") {
                        Urteil::Pass(format!("Positivprobe System32: {innen}"))
                    } else {
                        Urteil::Fail(format!("Positivprobe System32 nicht lesbar: {innen}"))
                    }
                }),
        ),
    ));
    // c: Pfadliste des Nutzers (Dateien), nur wenn gesetzt
    v.push((
        "T5-c",
        match std::env::var("PSB_ABN_T5_DATEIEN") {
            Err(_) => Urteil::Nicht(
                "PSB_ABN_T5_DATEIEN nicht gesetzt (Pfadliste ist deine Entscheidung)".into(),
            ),
            Ok(liste) => {
                let mut befunde = Vec::new();
                for d in liste.split(';').map(str::trim).filter(|d| !d.is_empty()) {
                    if !Path::new(d).is_file() {
                        befunde
                            .push((d.to_owned(), T5Datei::Nicht("keine Datei vorhanden".into())));
                        continue;
                    }
                    // Gegenprobe ausserhalb und Zugriff im Container, beide nur lesend
                    let aussen = draussen(&["lesen", d]);
                    let b = match p.text(&["lesen", d]) {
                        Ok(innen) => t5_datei(&innen, &aussen),
                        Err(f) => T5Datei::Fail(format!("Lauf im Container: {f}")),
                    };
                    befunde.push((d.to_owned(), b));
                }
                t5c_urteil(&befunde)
            }
        },
    ));
    v
}

// --- T6, T7, T8, T10, SB-5, SB-7 ---------------------------------------------------------------

fn t6(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    let g = |cpu: u32, wand: u32| {
        Some(Grenzen {
            cpu_ms: Some(cpu),
            wandzeit_ms: Some(wand),
            ..Default::default()
        })
    };
    vec![
        (
            "T6-a",
            oder_fail(
                p.lauf(&["schleife"], g(1500, 60_000), Warten::Hauptprozess)
                    .map(|(e, _, _)| {
                        if e.ende == Ende::Cpuzeit && e.wall_ms < 30_000 {
                            Urteil::Pass(format!(
                                "Benutzerzeit: Ende cpuzeit nach {} ms (user {} ms)",
                                e.wall_ms, e.user_ms
                            ))
                        } else {
                            Urteil::Fail(format!("ende {:?} nach {} ms", e.ende, e.wall_ms))
                        }
                    }),
            ),
        ),
        (
            "T6-b",
            oder_fail(
                p.lauf(&["kernel", "60000"], g(2000, 60_000), Warten::Hauptprozess)
                    .map(|(e, _, _)| {
                        if e.ende == Ende::Cpuzeit && e.kernel_ms > e.user_ms && e.wall_ms < 30_000
                        {
                            Urteil::Pass(format!(
                                "Kernelzeit: Ende cpuzeit nach {} ms (kernel {} ms, user {} ms)",
                                e.wall_ms, e.kernel_ms, e.user_ms
                            ))
                        } else {
                            Urteil::Fail(format!(
                                "ende {:?} nach {} ms, kernel {} user {}",
                                e.ende, e.wall_ms, e.kernel_ms, e.user_ms
                            ))
                        }
                    }),
            ),
        ),
        (
            "T6-c",
            oder_fail(
                p.lauf(&["schleife"], g(60_000, 1500), Warten::Hauptprozess)
                    .map(|(e, _, _)| {
                        if e.ende == Ende::Wandzeit && e.alle_beendet {
                            Urteil::Pass(format!("Wandzeit: Ende wandzeit nach {} ms", e.wall_ms))
                        } else {
                            Urteil::Fail(format!(
                                "ende {:?} nach {} ms, alle_beendet {}",
                                e.ende, e.wall_ms, e.alle_beendet
                            ))
                        }
                    }),
            ),
        ),
    ]
}

fn grenze_mb(text: &str) -> Option<u64> {
    text.strip_prefix("speicher:grenze ")
        .and_then(|x| x.trim().parse().ok())
}

fn t7(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    vec![
        (
            "T7-a",
            oder_fail(p.text(&["speicher", "64"]).map(|t| {
                if t.starts_with("speicher:ok 64") {
                    Urteil::Pass(format!("64 MiB unter der Grenze: {t}"))
                } else {
                    Urteil::Fail(format!("64 MiB: {t}"))
                }
            })),
        ),
        (
            "T7-b",
            oder_fail(
                p.lauf(&["speicher", "1024"], None, Warten::Hauptprozess)
                    .map(|(e, t, _)| match grenze_mb(t.trim()) {
                        Some(mb) if mb < 1024 && e.speicher_grenze => Urteil::Pass(format!(
                            "Konfigurationsgrenze greift bei {mb} MiB, speicher_grenze=true"
                        )),
                        _ => Urteil::Fail(format!(
                            "1024 MiB: {} speicher_grenze={}",
                            t.trim(),
                            e.speicher_grenze
                        )),
                    }),
            ),
        ),
        ("T7-c", {
            let g = Grenzen {
                speicher_prozess_mb: Some(64),
                speicher_job_mb: Some(128),
                ..Default::default()
            };
            oder_fail(
                p.lauf(&["speicher", "200"], Some(g), Warten::Hauptprozess)
                    .map(|(_, t, _)| match grenze_mb(t.trim()) {
                        Some(mb) if mb < 64 => {
                            Urteil::Pass(format!("Auftragsgrenze 64 MiB greift bei {mb} MiB"))
                        }
                        _ => Urteil::Fail(format!("Auftragsgrenze 64 MiB: {}", t.trim())),
                    }),
            )
        }),
    ]
}

fn t8(p: &mut Phase<'_>) -> Urteil {
    oder_fail(p.lauf(&["kind"], None, Warten::Job).map(|(e, t, _)| {
        if t.trim() == "kind:fehler 367" && e.prozesse_gesamt == 1 {
            Urteil::Pass("Kindprozess blockiert (367), prozesse_gesamt 1".into())
        } else {
            Urteil::Fail(format!(
                "{} prozesse_gesamt {}",
                t.trim(),
                e.prozesse_gesamt
            ))
        }
    }))
}

fn t10(p: &mut Phase<'_>) -> Urteil {
    oder_fail(
        p.lauf(&["ausgabe", "200000"], None, Warten::Hauptprozess)
            .map(|(e, t, gekuerzt)| {
                if e.ausgabe_erzeugt == 200_000
                    && e.ausgabe_gespeichert == 65_536
                    && e.ausgabe_gekuerzt
                    && gekuerzt
                    && t.len() == 65_536
                {
                    Urteil::Pass(
                        "200000 Bytes erzeugt, 65536 gespeichert, gekuerzt gemeldet".into(),
                    )
                } else {
                    Urteil::Fail(format!(
                        "erzeugt {} gespeichert {} gekuerzt {}/{} gelesen {}",
                        e.ausgabe_erzeugt,
                        e.ausgabe_gespeichert,
                        e.ausgabe_gekuerzt,
                        gekuerzt,
                        t.len()
                    ))
                }
            }),
    )
}

fn sb5(p: &mut Phase<'_>) -> Vec<(&'static str, Urteil)> {
    let mut v = Vec::new();
    for (id, modus) in [("SB-5-a", "fuellen"), ("SB-5-b", "fuellen_temp")] {
        v.push((
            id,
            oder_fail(
                p.lauf(&[modus, "400"], None, Warten::Hauptprozess)
                    .and_then(|(e, t, _)| {
                        let rest = p.text(&["suchen"])?;
                        Ok(if e.ende == Ende::Platte && rest.contains("nachbarn=0") {
                            Urteil::Pass(format!(
                                "{modus} 400 MiB: Ende platte nach {} ms, keine Reste",
                                e.wall_ms
                            ))
                        } else {
                            Urteil::Fail(format!(
                                "{modus}: ende {:?} ausgabe {} reste {rest}",
                                e.ende,
                                t.trim()
                            ))
                        })
                    }),
            ),
        ));
    }
    v
}

fn sb7(p: &mut Phase<'_>) -> Urteil {
    oder_fail((|| {
        let vorher = p.text(&["suchen"])?;
        let m = p.text(&["marke"])?;
        let nachher = p.text(&["suchen"])?;
        Ok(
            if m.contains("marke_temp:ok")
                && m.contains("marke_arbeit:ok")
                && vorher == nachher
                && nachher.contains("nachbarn=0")
            {
                Urteil::Pass(format!("Marke nach dem Lauf nicht sichtbar: {nachher}"))
            } else {
                Urteil::Fail(format!("vorher {vorher} / marke {m} / nachher {nachher}"))
            },
        )
    })())
}

// --- T9 --------------------------------------------------------------------------------------

/// Zaehlt laufende `psb_testprog.exe` (ueber `tasklist`, nur lesend).
fn testprog_prozesse() -> Result<usize, String> {
    let a = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq psb_testprog.exe", "/FO", "CSV", "/NH"])
        .output()
        .map_err(|f| format!("tasklist: {f}"))?;
    Ok(String::from_utf8_lossy(&a.stdout)
        .lines()
        .filter(|z| z.to_ascii_lowercase().contains("psb_testprog.exe"))
        .count())
}

/// Job-ID aus einer Ausgabezeile des Harness-Kinds. libtest schreibt `test <name> ... ` ohne
/// Zeilenumbruch vor die erste Ausgabe des Tests; die Marke steht deshalb nicht am Zeilenanfang.
/// Nur eine gueltige UUID in Kleinbuchstaben (`JobId::neu`) gilt.
fn t9_marke(z: &str) -> Option<JobId> {
    let i = z.find(T9_MARKE)?;
    JobId::neu(z[i + T9_MARKE.len()..].trim()).ok()
}

#[test]
fn t9_marke_erkennung() {
    let id = "2a6190f2-d4b3-4089-8463-1c973e869001";
    // genau die Zeile aus CI-Lauf 48182834734
    let z = format!("test abnahme_t9_harness_rolle ... T9-START {id}");
    assert_eq!(
        t9_marke(&z).map(|j| j.as_str().to_owned()),
        Some(id.to_owned())
    );
    assert_eq!(
        t9_marke(&format!("T9-START {id}\r")).map(|j| j.as_str().to_owned()),
        Some(id.to_owned())
    );
    assert_eq!(
        t9_marke(&format!("T9-START {id}")).map(|j| j.as_str().to_owned()),
        Some(id.to_owned())
    );
    assert_eq!(
        t9_marke(&format!("vorher T9-START {id}")).map(|j| j.as_str().to_owned()),
        Some(id.to_owned())
    );
    assert_eq!(t9_marke("running 1 test"), None);
    assert_eq!(t9_marke("T9-START "), None);
    assert_eq!(t9_marke("T9-START keine-uuid"), None);
    assert_eq!(t9_marke(&format!("T9-START {}", id.to_uppercase())), None);
}

/// Beendet im Fehlerfall genau das eigene Harness-Kind (ueber sein Handle) und wartet auf sein
/// Ende; meldet, was geschah, damit kein Fehler beim Beenden verschwindet.
fn kind_beenden(kind: &mut std::process::Child) -> String {
    match kind.try_wait() {
        Ok(Some(s)) => return format!("bereits beendet ({s})"),
        Ok(None) => {}
        Err(f) => return format!("Zustand unbekannt ({f})"),
    }
    match kind.kill() {
        Ok(()) => match kind.wait() {
            Ok(s) => format!("beendet ({s})"),
            Err(f) => format!("beendet, Warten fehlgeschlagen ({f})"),
        },
        Err(f) => format!("Beenden fehlgeschlagen ({f})"),
    }
}

/// T9: Harness-Prozess waehrend eines Laufs hart beenden. Der Event Store `db` und das Journal
/// gehoeren danach wieder diesem Prozess.
fn t9(db: &Path, konfig: &Path) -> (Urteil, Option<TaskManager>) {
    // Vorbedingung: kein fremder psb_testprog.exe, sonst sagt die Zaehlung unten nichts.
    match testprog_prozesse() {
        Ok(0) => {}
        Ok(n) => {
            return (
                Urteil::Fail(format!("{n} psb_testprog.exe laufen schon vor T9")),
                Some(store_oeffnen(db)),
            )
        }
        Err(f) => return (Urteil::Fail(f), Some(store_oeffnen(db))),
    }
    let exe = std::env::current_exe().expect("eigene exe");
    let mut kind = match std::process::Command::new(exe)
        .args([
            "abnahme_t9_harness_rolle",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("PSB_ABN_ROLLE", T9_ROLLE)
        .env("PSB_ABN_T9_DB", db)
        .env("PSB_ABN_T9_KONFIG", konfig)
        .stdout(std::process::Stdio::piped())
        .spawn()
    {
        Ok(k) => k,
        Err(f) => return (Urteil::Fail(format!("Harness-Kind starten: {f}")), None),
    };
    let aus = kind.stdout.take().expect("stdout");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for z in std::io::BufReader::new(aus).lines().map_while(Result::ok) {
            let _ = tx.send(z);
        }
    });
    let bis = Instant::now() + Duration::from_secs(90);
    let mut job = None;
    while Instant::now() < bis && job.is_none() {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(z) => {
                println!("[T9-Kind] {z}");
                // Nur einmal erkennen; die Schleife endet mit der ersten gueltigen Marke.
                if job.is_none() {
                    job = t9_marke(&z);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    let Some(job) = job else {
        let k = kind_beenden(&mut kind);
        return (
            Urteil::Fail(format!("Harness-Kind meldete keinen Lauf; {k}")),
            Some(store_oeffnen(db)),
        );
    };
    // Warten, bis der Lauf im Container sichtbar ist: der Broker schreibt die Startzeile ins
    // Journal vor dem Prozessstart, danach ist ein offener Auftrag sicher im Journal.
    let bis = Instant::now() + Duration::from_secs(30);
    loop {
        match kind.try_wait() {
            Ok(None) => {}
            Ok(Some(s)) => {
                return (
                    Urteil::Fail(format!("Harness-Kind vor dem Abbruch beendet: {s}")),
                    Some(store_oeffnen(db)),
                )
            }
            Err(f) => {
                let k = kind_beenden(&mut kind);
                return (
                    Urteil::Fail(format!("Harness-Kind: {f}; {k}")),
                    Some(store_oeffnen(db)),
                );
            }
        }
        // Genau ein Containerprozess: der Lauf dieses Kinds (Vorbedingung 0, ein Slot).
        let fehler = match testprog_prozesse() {
            Ok(1) => break,
            Ok(0) if Instant::now() < bis => {
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            Ok(0) => format!(
                "Lauf {} nach 30 s nicht im Container sichtbar",
                job.as_str()
            ),
            Ok(n) => format!(
                "{n} psb_testprog.exe statt genau 1 waehrend Lauf {}",
                job.as_str()
            ),
            Err(f) => f,
        };
        let k = kind_beenden(&mut kind);
        return (
            Urteil::Fail(format!("{fehler}; Harness-Kind: {k}")),
            Some(store_oeffnen(db)),
        );
    }
    // Genau dieses Kind hart beenden (TerminateProcess ueber sein eigenes Handle). Broker und
    // Container enden mit ihm (Job Object mit KILL_ON_JOB_CLOSE), es wird nichts nach Namen beendet.
    if let Err(f) = kind.kill() {
        let _ = kind.wait();
        return (
            Urteil::Fail(format!("Harness-Kind nicht beendet: {f}")),
            Some(store_oeffnen(db)),
        );
    }
    if let Err(f) = kind.wait() {
        return (
            Urteil::Fail(format!("Harness-Kind: Warten nach dem Abbruch: {f}")),
            Some(store_oeffnen(db)),
        );
    }
    // Broker und Container gehoeren zum Job des Harness (KILL_ON_JOB_CLOSE); kurz warten.
    let mut rest = usize::MAX;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(500));
        match testprog_prozesse() {
            Ok(0) => {
                rest = 0;
                break;
            }
            Ok(n) => rest = n,
            Err(f) => return (Urteil::Fail(f), Some(store_oeffnen(db))),
        }
    }
    let mut tm = store_oeffnen(db);
    if rest != 0 {
        return (
            Urteil::Fail(format!(
                "{rest} psb_testprog.exe laufen nach dem Absturz weiter"
            )),
            Some(tm),
        );
    }
    // Neuer Broker (die Sperre des alten ist frei, sobald er beendet ist).
    let bis = Instant::now() + Duration::from_secs(30);
    let broker = loop {
        match Broker::starten(&start(konfig.to_path_buf())) {
            Ok(b) => break b,
            Err(f) if Instant::now() > bis => {
                return (Urteil::Fail(format!("Broker nach Absturz: {f}")), Some(tm))
            }
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
    };
    let mut c = match broker.verbinden_ohne_hello() {
        Ok(c) => c,
        Err(f) => return (Urteil::Fail(format!("verbinden: {f}")), Some(tm)),
    };
    let urteil = match verbinden(&mut tm, &mut c, broker.token()) {
        Ok(Lage::Recovery {
            job_id,
            befund,
            befund_sha256,
        }) if job_id == job => {
            let zustand = tm.get("t9").map(|t| t.state);
            let r = freigabe_anfordern(
                &mut tm,
                &befund,
                &befund_sha256,
                FreigabeArt::Recover(job_id.clone()),
                Duration::from_secs(600),
            )
            .map_err(|f| format!("Freigabe anfordern: {f:?}"))
            .and_then(|a| {
                tm.decide(a.id, true, &mensch())
                    .map(|_| a.id)
                    .map_err(|f| format!("Freigabe erteilen: {f:?}"))
            })
            .map(|id| {
                recover(
                    &mut tm,
                    &mut c,
                    id,
                    "Abnahme T9: Harness absichtlich beendet",
                )
            });
            match (r, zustand) {
                (Ok(Ok(Lage::Bereit)), Ok(TaskState::RecoveryRequired)) => Urteil::Pass(format!(
                    "Harness hart beendet: keine Containerprozesse uebrig, Neustart in Recovery \
                     nur fuer {job}, Aufgabe RECOVERY_REQUIRED, recover mit Freigabe -> Bereit"
                )),
                (Err(f), _) => Urteil::Fail(f),
                (Ok(andere), zustand) => {
                    Urteil::Fail(format!("recover: {andere:?}, Aufgabe {zustand:?}"))
                }
            }
        }
        andere => Urteil::Fail(format!(
            "Abgleich nach Absturz (erwartet Recovery {job}): {andere:?}"
        )),
    };
    drop(c);
    let _ = broker.beenden(Duration::from_secs(10));
    (urteil, Some(tm))
}

/// Rolle "Harness" fuer T9: startet einen langen Lauf und wird vom Abnahmelauf hart beendet.
#[test]
#[ignore = "nur als Kindprozess des Abnahmelaufs (T9)"]
fn abnahme_t9_harness_rolle() {
    if std::env::var("PSB_ABN_ROLLE").as_deref() != Ok(T9_ROLLE) {
        return;
    }
    let mut tm = store_oeffnen(&pfad("PSB_ABN_T9_DB"));
    let broker = Broker::starten(&start(pfad("PSB_ABN_T9_KONFIG"))).expect("Broker startet");
    let mut c = broker.verbinden_ohne_hello().expect("verbinden");
    assert_eq!(
        verbinden(&mut tm, &mut c, broker.token()).expect("Abgleich"),
        Lage::Bereit
    );
    bis_ready(&mut tm, "t9");
    let lauf = Lauf {
        job_id: JobId::zufaellig().expect("zufall"),
        programm: testprog(),
        argv: vec!["schlafen".into(), "60000".into()],
        grenzen: None,
        warten: Warten::Hauptprozess,
        max_dauer: Duration::from_secs(120),
    };
    println!("T9-START {}", lauf.job_id.as_str());
    std::io::stdout().flush().expect("flush");
    let r = im_sandbox_ausfuehren(
        &mut tm,
        "t9",
        &mut c,
        &lauf,
        &info(),
        &AtomicBool::new(false),
    );
    println!("T9-UNERWARTET-ENDE {r:?}");
}

// --- Hauptlauf -------------------------------------------------------------------------------

#[test]
#[ignore = "Abnahmelauf: nur mit PSB_ABN_* (CI-Wegwerfprofil oder Zielrechner nach Freigabe)"]
fn abnahme_lauf() {
    if std::env::var_os("PSB_ABN_BROKER").is_none() {
        println!("NICHT AUSGEFUEHRT - PSB_ABN_BROKER nicht gesetzt");
        return;
    }
    let ergebnis_datei = pfad("PSB_ABN_ERGEBNIS");
    let t2_exe = pfad("PSB_ABN_T2_EXE");
    let mut e = Ergebnisse {
        zeilen: Vec::new(),
        fehler: Vec::new(),
        pass: 0,
        nicht: 0,
    };
    let db_ordner = tempfile::tempdir().expect("tempdir");
    let db = db_ordner.path().join("abnahme.db");
    let mut tm = store_oeffnen(&db);
    let abbruch = AtomicBool::new(false);

    // --- Phase A: Broker mit GCC-Allowlist, Genesis nur mit ausdruecklicher Freigabe ---------
    let broker = Broker::starten(&start(pfad("PSB_ABN_KONFIG"))).expect("Broker A startet");
    let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
    match verbinden(&mut tm, &mut c0, broker.token()).expect("Abgleich") {
        Lage::OhneJournal {
            befund,
            befund_sha256,
        } => {
            assert_eq!(
                std::env::var("PSB_ABN_FREIGABE").as_deref(),
                Ok("ja"),
                "Journal-Genesis braucht PSB_ABN_FREIGABE=ja"
            );
            let a = freigabe_anfordern(
                &mut tm,
                &befund,
                &befund_sha256,
                FreigabeArt::JournalGenesis,
                Duration::from_secs(600),
            )
            .expect("anfordern");
            tm.decide(a.id, true, &mensch()).expect("erteilen");
            assert_eq!(
                journal_anlegen(&mut tm, &mut c0, a.id).expect("Genesis"),
                Lage::Bereit
            );
        }
        andere => panic!(
            "Abnahme nur mit neuem, leerem zustand_basis (Genesis); vorhandene Zustandsdaten werden nicht geloescht: {andere:?}"
        ),
    }
    drop(c0);
    let anker = anker_lesen(&tm).expect("anker").expect("Anker");
    let (mut c, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
    let programme: Vec<Programmname> = hello.programme.clone();

    // --- T1: C-Programm im Container in Einzelschritten --------------------------------------
    bis_ready(&mut tm, "t1");
    let auftrag = GccAuftrag {
        sprache: Sprache::C,
        dateien: vec![("t2.c".to_owned(), T2_QUELLE.as_bytes().to_vec())],
        quellen: vec!["t2.c".to_owned()],
        optionen: vec!["-O2".to_owned(), "-Wall".to_owned()],
        link_optionen: Vec::new(),
        ziel: Ziel::Programm("t2.exe".to_owned()),
        grenzen: None,
        max_dauer_schritt: Duration::from_secs(150),
        max_dauer_kette: Some(Duration::from_secs(900)),
        gcc_version: Some("15.2.0".to_owned()),
    };
    let exe = match gcc_kette_ausfuehren(
        &mut tm,
        "t1",
        &mut c,
        &auftrag,
        &programme,
        &info(),
        &abbruch,
    ) {
        Ok(r) if r.endzustand == TaskState::Validating && r.ergebnisse.len() == 1 => {
            let (name, daten, sha) = &r.ergebnisse[0];
            e.eintragen(
                "T1",
                "PASS",
                &format!(
                    "GCC {} im Container, {} Einzelschritte, {name} {} Bytes, SHA-256 {}",
                    r.gcc_version,
                    r.schritte.len(),
                    daten.len(),
                    sha.as_str()
                ),
            );
            Some(daten.clone())
        }
        Ok(r) => {
            e.eintragen(
                "T1",
                "FAIL",
                &format!("unerwarteter Endzustand {:?}", r.endzustand),
            );
            None
        }
        Err(f) => {
            e.eintragen("T1", "FAIL", &format!("Kette: {f}"));
            None
        }
    };
    drop(c);
    broker
        .beenden(Duration::from_secs(10))
        .expect("Broker A beendet");

    // --- T2: das gebaute Programm im Container ausfuehren ------------------------------------
    match exe {
        None => e.eintragen("T2", "NOT_EXECUTED", "T1 lieferte kein Programm"),
        Some(daten) => {
            std::fs::write(&t2_exe, &daten).expect("Programm fuer T2 ablegen");
            match broker_bereit(&mut tm, pfad("PSB_ABN_KONFIG_T2")) {
                Err(f) => e.eintragen("T2", "FAIL", &f),
                Ok((broker, mut c, _)) => {
                    bis_ready(&mut tm, "t2");
                    let lauf = Lauf {
                        job_id: JobId::zufaellig().expect("zufall"),
                        programm: Programmname::neu("t2").expect("name"),
                        argv: Vec::new(),
                        grenzen: None,
                        warten: Warten::Job,
                        max_dauer: Duration::from_secs(60),
                    };
                    match im_sandbox_ausfuehren(&mut tm, "t2", &mut c, &lauf, &info(), &abbruch) {
                        Ok(b) => {
                            let text = String::from_utf8_lossy(&b.ausgabe.daten).into_owned();
                            let ok = b.ergebnis.ende == Ende::Normal
                                && b.ergebnis.exit_code == 0
                                && text.trim() == "T2 lauf ok appcontainer=1 summe=42";
                            e.eintragen(
                                "T2",
                                if ok { "PASS" } else { "FAIL" },
                                &format!(
                                    "ende {:?} exit {} ausgabe {:?} endzustand {:?}",
                                    b.ergebnis.ende,
                                    b.ergebnis.exit_code,
                                    text.trim(),
                                    b.endzustand
                                ),
                            );
                        }
                        Err(f) => e.eintragen("T2", "FAIL", &format!("Lauf: {f}")),
                    }
                    drop(c);
                    let _ = broker.beenden(Duration::from_secs(10));
                }
            }
        }
    }

    // --- Phase C und D: Testprogramm ---------------------------------------------------------
    let tp_konfig = std::env::var_os("PSB_ABN_KONFIG_TESTPROG").map(PathBuf::from);
    let tp_da = tp_konfig.is_some() && std::env::var_os("PSB_ABN_TESTPROG").is_some();
    if let (true, Some(konfig)) = (tp_da, tp_konfig) {
        // T0-b und T0-c, solange kein Broker laeuft (Sperre)
        let t0b = t0_b(&konfig);
        let t0c = t0_c(&konfig);
        let t0d = t0_d(&konfig);
        match broker_bereit(&mut tm, konfig.clone()) {
            Err(f) => {
                e.gruppe(
                    "T0",
                    vec![
                        ("T0-a", Urteil::Fail(f.clone())),
                        ("T0-b", t0b),
                        ("T0-c", t0c),
                        ("T0-d", t0d),
                    ],
                );
                for t in ["T3", "T4", "T5", "T6", "T7", "T8", "T10", "SB-5", "SB-7"] {
                    e.eintragen(t, "NOT_EXECUTED", &format!("Broker C startete nicht: {f}"));
                }
            }
            Ok((broker, mut c, kennung)) => {
                e.gruppe(
                    "T0",
                    vec![
                        (
                            "T0-a",
                            Urteil::Pass(format!(
                                "{kennung} bereit mit Testkonfiguration, erhoeht_erlaubt_ci={}",
                                erhoeht_erlaubt()
                            )),
                        ),
                        ("T0-b", t0b),
                        ("T0-c", t0c),
                        ("T0-d", t0d),
                    ],
                );
                let mut p = Phase {
                    tm: &mut tm,
                    c: &mut c,
                    n: 0,
                };
                let v = t3(&mut p);
                e.gruppe("T3", v);
                let v = t4(&mut p);
                e.gruppe("T4", v);
                let v = t5(&mut p);
                e.gruppe("T5", v);
                let v = t6(&mut p);
                e.gruppe("T6", v);
                let v = t7(&mut p);
                e.gruppe("T7", v);
                let u = t8(&mut p);
                e.urteil("T8", &u);
                let u = t10(&mut p);
                e.urteil("T10", &u);
                let v = sb5(&mut p);
                e.gruppe("SB-5", v);
                let u = sb7(&mut p);
                e.urteil("SB-7", &u);
                drop(c);
                let _ = broker.beenden(Duration::from_secs(10));
            }
        }
        // --- Phase D: T9 (eigener Harness-Prozess, Event Store wird uebergeben) -------------
        drop(tm);
        let (u, neu) = t9(&db, &konfig);
        e.urteil("T9", &u);
        drop(neu);
    } else {
        let grund = "PSB_ABN_KONFIG_TESTPROG und PSB_ABN_TESTPROG nicht gesetzt";
        for t in [
            "T0", "T3", "T4", "T5", "T6", "T7", "T8", "T9", "T10", "SB-5", "SB-7",
        ] {
            e.eintragen(t, "NOT_EXECUTED", grund);
        }
        drop(tm);
    }
    e.eintragen(
        "T11",
        "NOT_EXECUTED",
        "Herkunft der Toolchain: Abgleich gegen das Manifest, eigener Schritt",
    );

    let mut f = std::fs::File::create(&ergebnis_datei).expect("Ergebnisdatei");
    for z in &e.zeilen {
        writeln!(f, "{z}").expect("schreiben");
    }
    println!(
        "ABNAHME-ZUSAMMENFASSUNG PASS={} FAIL={} NOT_EXECUTED={}",
        e.pass,
        e.fehler.len(),
        e.nicht
    );
    assert!(e.fehler.is_empty(), "Abnahme mit FAIL: {:?}", e.fehler);
    println!("ABNAHME-ENDE ok");
}
