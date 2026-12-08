//! Start des Brokers als Kindprozess (PE-1) und Verbindung ueber die Named Pipe (nur Windows).
//!
//! Einzige Stelle im Workspace, die `std::process::Command` verwendet (geprueft in
//! `tests/architektur.rs`).
//!
//! Ablauf
//! 1. Zufaelliges Token (256 Bit) und zufaelliger Pipe-Name (128 Bit) aus dem Betriebssystem.
//! 2. Broker starten: `--konfig`, `--pipe`, `--eltern <eigene PID>`; stdin/stdout/stderr als Pipes.
//! 3. Broker einem Job Object mit `KILL_ON_JOB_CLOSE` zuordnen, BEVOR er das Token erhaelt
//!    (vorher tut er nichts ausser auf stdin zu warten).
//! 4. Token + `\n` auf stdin schreiben; stdin bleibt offen. Schliessen von stdin = geordnetes Ende.
//! 5. Auf `BEREIT\n` auf stdout warten.
//! 6. Pipe mit `SECURITY_IDENTIFICATION` oeffnen (der Server darf uns nicht als uns ausgeben) und
//!    pruefen, dass der Server-Prozess genau der gestartete Broker ist; dann `hello` mit Token.
//!
//! Jede Antwort hat eine Frist. Laeuft sie ab, beendet ein Waechter-Thread den Broker; dessen
//! Sandbox-Prozesse beendet dann `KILL_ON_JOB_CLOSE` im Broker, das Journal fuehrt beim naechsten
//! Start in den Modus recovery.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::client::{Client, SandboxFehler, Transport, TransportFehler};
use crate::protokoll::{hex, Anker, HelloErgebnis};
use crate::win::{pipe_server_pid, JobObjekt};

/// `SECURITY_IDENTIFICATION` aus winbase.h (`SecurityIdentification << 16`). Die Standardbibliothek
/// setzt `SECURITY_SQOS_PRESENT` selbst dazu.
const SECURITY_IDENTIFICATION: u32 = 1 << 16;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ERROR_PIPE_BUSY: i32 = 231;
const STDERR_GRENZE: usize = 64 * 1024;

/// Wie der Broker gestartet wird.
#[derive(Debug, Clone)]
pub struct BrokerStart {
    /// Pfad von `proxy-sandbox-broker.exe`.
    pub exe: PathBuf,
    /// Pfad der lokalen Broker-Konfiguration (nie im Repository).
    pub konfig: PathBuf,
    /// Nur in der CI: der Runner laeuft erhoeht; der Broker lehnt das sonst ab.
    pub erhoeht_erlaubt_ci: bool,
    /// Frist bis `BEREIT`.
    pub start_frist: Duration,
}

/// Ein laufender Broker.
pub struct Broker {
    kind: Arc<Mutex<Child>>,
    job: Option<JobObjekt>,
    stdin: Option<ChildStdin>,
    stderr: Arc<Mutex<Vec<u8>>>,
    pid: u32,
    pipe_name: String,
    token_hex: String,
}

fn lokal(s: impl Into<String>) -> SandboxFehler {
    SandboxFehler::Lokal(s.into())
}

fn zufall_hex(n: usize) -> Result<String, SandboxFehler> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| lokal(format!("Zufall nicht verfuegbar: {e}")))?;
    Ok(hex(&b))
}

impl Broker {
    /// Startet den Broker und wartet auf `BEREIT`.
    pub fn starten(s: &BrokerStart) -> Result<Self, SandboxFehler> {
        let token_hex = zufall_hex(32)?;
        let pipe_name = format!(r"\\.\pipe\proxy-psb-{}", zufall_hex(16)?);
        let mut cmd = Command::new(&s.exe);
        cmd.arg("--konfig")
            .arg(&s.konfig)
            .arg("--pipe")
            .arg(&pipe_name)
            .arg("--eltern")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        if s.erhoeht_erlaubt_ci {
            cmd.env("PSB_ERHOEHT_ERLAUBT", "ci");
        } else {
            cmd.env_remove("PSB_ERHOEHT_ERLAUBT");
        }
        let mut kind = cmd
            .spawn()
            .map_err(|e| lokal(format!("Broker nicht startbar: {e}")))?;
        let pid = kind.id();
        // Zuerst in den Job: stirbt das Harness, stirbt der Broker mit.
        let job = match JobObjekt::neu().and_then(|j| j.zuordnen(&kind).map(|()| j)) {
            Ok(j) => j,
            Err(e) => {
                let _ = kind.kill();
                let _ = kind.wait();
                return Err(lokal(format!("Job Object fuer den Broker: {e}")));
            }
        };
        let mut stdin = kind.stdin.take().ok_or_else(|| lokal("stdin fehlt"))?;
        let mut stdout = kind.stdout.take().ok_or_else(|| lokal("stdout fehlt"))?;
        let mut fehler = kind.stderr.take().ok_or_else(|| lokal("stderr fehlt"))?;
        let stderr = Arc::new(Mutex::new(Vec::new()));
        {
            let ziel = Arc::clone(&stderr);
            std::thread::spawn(move || {
                let mut b = [0u8; 4096];
                while let Ok(n) = fehler.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut v) = ziel.lock() {
                        let platz = STDERR_GRENZE.saturating_sub(v.len());
                        v.extend_from_slice(&b[..n.min(platz)]);
                    }
                }
            });
        }
        let mut broker = Self {
            kind: Arc::new(Mutex::new(kind)),
            job: Some(job),
            stdin: None,
            stderr,
            pid,
            pipe_name,
            token_hex,
        };
        let mut zeile = broker.token_hex.clone().into_bytes();
        zeile.push(b'\n');
        stdin
            .write_all(&zeile)
            .and_then(|()| stdin.flush())
            .map_err(|e| broker.fehler_mit_stderr(&format!("Token nicht uebergeben: {e}")))?;
        broker.stdin = Some(stdin);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let mut eins = [0u8; 1];
            while b.len() < 7 {
                match stdout.read(&mut eins) {
                    Ok(1) => b.push(eins[0]),
                    _ => break,
                }
            }
            let _ = tx.send(b);
        });
        match rx.recv_timeout(s.start_frist) {
            Ok(b) if b == b"BEREIT\n" => Ok(broker),
            Ok(_) => Err(broker.fehler_mit_stderr("Broker meldet nicht BEREIT")),
            Err(_) => Err(broker.fehler_mit_stderr("Broker nicht in der Frist bereit")),
        }
    }

    fn fehler_mit_stderr(&self, was: &str) -> SandboxFehler {
        std::thread::sleep(Duration::from_millis(200));
        lokal(format!(
            "{was}; stderr des Brokers: {}",
            self.stderr_text().trim()
        ))
    }

    /// Bisherige Meldungen des Brokers (hoechstens 64 KiB).
    pub fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default()
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Laeuft der Broker noch?
    pub fn laeuft(&self) -> bool {
        self.kind
            .lock()
            .map(|mut k| matches!(k.try_wait(), Ok(None)))
            .unwrap_or(false)
    }

    /// Verbindet sich, prueft den Server-Prozess und begruesst den Broker mit dem Anker des
    /// Harness. Fuer den Betrieb: [`crate::abgleich::verbinden`] mit [`Broker::verbinden_ohne_hello`]
    /// und [`Broker::token`] (Abgleich der Journalzeilen gegen den Event Store).
    pub fn verbinden(
        &self,
        anker: Option<&Anker>,
    ) -> Result<(Client<PipeTransport>, HelloErgebnis), SandboxFehler> {
        let mut client = self.verbinden_ohne_hello()?;
        let hello = client.hello(&self.token_hex, anker)?;
        Ok((client, hello))
    }

    /// Token fuer `hello` (nur im Speicher von Harness und Broker).
    pub fn token(&self) -> &str {
        &self.token_hex
    }

    /// Wie [`Broker::verbinden`], aber ohne `hello` (fuer [`crate::abgleich::verbinden`] und fuer
    /// Tests der Authentisierung: falsches Token muss `E_AUTH` ergeben und den Broker beenden).
    pub fn verbinden_ohne_hello(&self) -> Result<Client<PipeTransport>, SandboxFehler> {
        let bis = Instant::now() + Duration::from_secs(5);
        let pipe = loop {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .security_qos_flags(SECURITY_IDENTIFICATION)
                .open(&self.pipe_name)
            {
                Ok(p) => break p,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < bis => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(self.fehler_mit_stderr(&format!("Pipe nicht oeffenbar: {e}"))),
            }
        };
        let server = pipe_server_pid(&pipe).map_err(|e| lokal(format!("Server-PID: {e}")))?;
        if server != self.pid {
            return Err(lokal(format!(
                "Pipe gehoert Prozess {server}, nicht dem gestarteten Broker {}",
                self.pid
            )));
        }
        Ok(Client::neu(PipeTransport::neu(
            pipe,
            Arc::clone(&self.kind),
        )))
    }

    /// Beendet den Broker sofort (ohne Journal-Eintrag des Brokers). Seine Sandbox-Prozesse beendet
    /// `KILL_ON_JOB_CLOSE`; ein laufender Auftrag fuehrt beim naechsten Start in den Modus recovery.
    pub fn hart_beenden(mut self) -> Result<ExitStatus, SandboxFehler> {
        self.stdin = None;
        self.job = None; // KILL_ON_JOB_CLOSE
        let mut k = self
            .kind
            .lock()
            .map_err(|_| lokal("Broker-Zustand vergiftet"))?;
        k.wait().map_err(|e| lokal(format!("Broker-Ende: {e}")))
    }

    /// Geordnetes Ende: stdin schliessen, der Broker bricht einen laufenden Auftrag ab und schreibt
    /// das Journal. Nach `frist` wird er hart beendet.
    pub fn beenden(mut self, frist: Duration) -> Result<ExitStatus, SandboxFehler> {
        self.stdin = None;
        let bis = Instant::now() + frist;
        loop {
            let status = self
                .kind
                .lock()
                .map_err(|_| lokal("Broker-Zustand vergiftet"))?
                .try_wait()
                .map_err(|e| lokal(format!("Broker-Status: {e}")))?;
            if let Some(s) = status {
                return Ok(s);
            }
            if Instant::now() >= bis {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.job = None; // KILL_ON_JOB_CLOSE
        let mut k = self
            .kind
            .lock()
            .map_err(|_| lokal("Broker-Zustand vergiftet"))?;
        k.wait().map_err(|e| lokal(format!("Broker-Ende: {e}")))
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        // stdin zu: geordnetes Ende anstossen; das Job Object beendet den Rest beim Schliessen.
        self.stdin = None;
        let bis = Instant::now() + Duration::from_secs(2);
        while Instant::now() < bis && self.laeuft() {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.job = None;
    }
}

// ---------------------------------------------------------------------------------------------
// Transport mit Waechter

struct WaechterZustand {
    frist: Option<Instant>,
    ende: bool,
    ausgeloest: bool,
}

struct Waechter {
    zustand: Arc<(Mutex<WaechterZustand>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Waechter {
    fn neu(kind: Arc<Mutex<Child>>) -> Self {
        let zustand = Arc::new((
            Mutex::new(WaechterZustand {
                frist: None,
                ende: false,
                ausgeloest: false,
            }),
            Condvar::new(),
        ));
        let z = Arc::clone(&zustand);
        let thread = std::thread::spawn(move || {
            let (m, cv) = &*z;
            let Ok(mut g) = m.lock() else { return };
            loop {
                if g.ende {
                    return;
                }
                match g.frist {
                    None => match cv.wait(g) {
                        Ok(n) => g = n,
                        Err(_) => return,
                    },
                    Some(t) => {
                        let jetzt = Instant::now();
                        if jetzt >= t {
                            g.ausgeloest = true;
                            g.frist = None;
                            if let Ok(mut k) = kind.lock() {
                                let _ = k.kill();
                            }
                        } else {
                            match cv.wait_timeout(g, t - jetzt) {
                                Ok((n, _)) => g = n,
                                Err(_) => return,
                            }
                        }
                    }
                }
            }
        });
        Self {
            zustand,
            thread: Some(thread),
        }
    }

    fn setzen(&self, frist: Option<Instant>) -> bool {
        let (m, cv) = &*self.zustand;
        let Ok(mut g) = m.lock() else { return false };
        g.frist = frist;
        cv.notify_all();
        g.ausgeloest
    }
}

impl Drop for Waechter {
    fn drop(&mut self) {
        {
            let (m, cv) = &*self.zustand;
            if let Ok(mut g) = m.lock() {
                g.ende = true;
                cv.notify_all();
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Named-Pipe-Transport mit Frist je Lesevorgang.
pub struct PipeTransport {
    pipe: File,
    waechter: Waechter,
}

impl PipeTransport {
    fn neu(pipe: File, kind: Arc<Mutex<Child>>) -> Self {
        Self {
            pipe,
            waechter: Waechter::neu(kind),
        }
    }
}

impl Transport for PipeTransport {
    fn senden(&mut self, rahmen: &[u8]) -> Result<(), TransportFehler> {
        self.waechter
            .setzen(Some(Instant::now() + Duration::from_secs(10)));
        let r = self.pipe.write_all(rahmen).and_then(|()| self.pipe.flush());
        let ausgeloest = self.waechter.setzen(None);
        match r {
            Ok(()) => Ok(()),
            Err(_) if ausgeloest => Err(TransportFehler::Frist),
            Err(e) => Err(TransportFehler::Getrennt(e.to_string())),
        }
    }

    fn lesen(&mut self, n: usize, frist: Duration) -> Result<Vec<u8>, TransportFehler> {
        let mut b = vec![0u8; n];
        self.waechter.setzen(Some(Instant::now() + frist));
        let r = self.pipe.read_exact(&mut b);
        let ausgeloest = self.waechter.setzen(None);
        match r {
            Ok(()) => Ok(b),
            Err(_) if ausgeloest => Err(TransportFehler::Frist),
            Err(e) => Err(TransportFehler::Getrennt(e.to_string())),
        }
    }
}
