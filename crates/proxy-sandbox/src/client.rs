//! Client fuer psb/1: Rahmen, id-Folge, Antworten pruefen.
//!
//! Der Client ist vom Transport getrennt, damit er ohne Windows getestet werden kann. Er haelt
//! sich an die Regel "eine Anfrage, eine Antwort": die naechste Anfrage geht erst nach der Antwort
//! auf die vorige hinaus. Jede Verletzung von psb/1 durch den Broker beendet die Verbindung im
//! Client (danach nur noch [`SandboxFehler::Getrennt`]).

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::protokoll::{
    self, antwort_lesen, base64_lesen, BrokerFehler, FehlerCode, HelloArgs, HelloErgebnis, JobArgs,
    JobId, OutputArgs, OutputErgebnis, ProtokollFehler, Pruefen, RecoverArgs, RecoverErgebnis,
    Sha256Hex, StartAuftrag, WaitArgs, ZustandErgebnis, MAX_NACHRICHT, MAX_STUECK, MAX_WARTEN_MS,
    MIN_NACHRICHT,
};

/// Fehler eines Transports.
#[derive(Debug, thiserror::Error)]
pub enum TransportFehler {
    #[error("keine Antwort innerhalb der Frist")]
    Frist,
    #[error("Verbindung getrennt: {0}")]
    Getrennt(String),
}

/// Ein Rahmen-Transport (Named Pipe unter Windows, Attrappe in Tests).
pub trait Transport {
    /// Sendet einen Rahmen (Laengenkopf + Inhalt).
    fn senden(&mut self, rahmen: &[u8]) -> Result<(), TransportFehler>;
    /// Liest genau `n` Bytes; wartet hoechstens `frist`.
    fn lesen(&mut self, n: usize, frist: Duration) -> Result<Vec<u8>, TransportFehler>;
}

/// Fehler bei der Arbeit mit dem Broker.
#[derive(Debug, thiserror::Error)]
pub enum SandboxFehler {
    /// Der Broker hat die Anfrage mit einem Fehlercode abgelehnt.
    #[error("Broker: {} ({}, win32 {})", code_text(.0.code), .0.detail, .0.win32)]
    Broker(BrokerFehler),
    /// Der Broker hat gegen psb/1 verstossen (Verbindung beendet).
    #[error(transparent)]
    Protokoll(#[from] ProtokollFehler),
    /// Keine Antwort in der Frist (Verbindung beendet).
    #[error("Zeitueberschreitung")]
    Frist,
    /// Verbindung oder Broker verloren.
    #[error("Broker verloren: {0}")]
    BrokerVerloren(String),
    /// Die Verbindung wurde vorher beendet.
    #[error("Verbindung bereits beendet")]
    Getrennt,
    /// Fehler ausserhalb des Protokolls (Start des Brokers, Zufall, Ausgabe pruefen ...).
    #[error("{0}")]
    Lokal(String),
}

fn code_text(c: FehlerCode) -> &'static str {
    match c {
        FehlerCode::Frame => "E_FRAME",
        FehlerCode::Schema => "E_SCHEMA",
        FehlerCode::Sequence => "E_SEQUENCE",
        FehlerCode::Version => "E_VERSION",
        FehlerCode::Auth => "E_AUTH",
        FehlerCode::Busy => "BUSY",
        FehlerCode::Duplicate => "E_DUPLICATE",
        FehlerCode::UnknownJob => "E_UNKNOWN_JOB",
        FehlerCode::State => "E_STATE",
        FehlerCode::Limit => "E_LIMIT",
        FehlerCode::Path => "E_PATH",
        FehlerCode::Start => "E_START",
        FehlerCode::Recovery => "E_RECOVERY",
        FehlerCode::Setup => "E_SETUP",
        FehlerCode::Internal => "E_INTERNAL",
    }
}

impl SandboxFehler {
    /// Code des Brokers, falls es eine Ablehnung des Brokers ist.
    pub fn broker_code(&self) -> Option<FehlerCode> {
        match self {
            SandboxFehler::Broker(b) => Some(b.code),
            _ => None,
        }
    }
}

/// Frist fuer eine Antwort, die nicht auf das Ende eines Auftrags wartet.
pub const ANTWORT_FRIST: Duration = Duration::from_secs(10);

/// Vollstaendige, gepruefte Ausgabe eines Auftrags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ausgabe {
    pub daten: Vec<u8>,
    pub gekuerzt: bool,
    pub sha256: Sha256Hex,
}

/// psb/1-Client ueber einem Transport.
pub struct Client<T: Transport> {
    transport: Option<T>,
    naechste_id: u64,
}

impl<T: Transport> Client<T> {
    /// Neuer Client; die erste Anfrage muss [`Client::hello`] sein.
    pub fn neu(transport: T) -> Self {
        Self {
            transport: Some(transport),
            naechste_id: 1,
        }
    }

    /// Ist die Verbindung noch nutzbar?
    pub fn verbunden(&self) -> bool {
        self.transport.is_some()
    }

    fn trennen(&mut self) {
        self.transport = None;
    }

    fn austausch<R: DeserializeOwned + Pruefen>(
        &mut self,
        inhalt: Result<Vec<u8>, ProtokollFehler>,
        id: u64,
        frist: Duration,
    ) -> Result<R, SandboxFehler> {
        let inhalt = inhalt?;
        let Some(t) = self.transport.as_mut() else {
            return Err(SandboxFehler::Getrennt);
        };
        let mut rahmen = Vec::with_capacity(inhalt.len() + 4);
        rahmen.extend_from_slice(&(inhalt.len() as u32).to_le_bytes());
        rahmen.extend_from_slice(&inhalt);
        let ergebnis = (|| {
            t.senden(&rahmen)?;
            let kopf = t.lesen(4, frist)?;
            let n = u32::from_le_bytes([kopf[0], kopf[1], kopf[2], kopf[3]]) as usize;
            if !(MIN_NACHRICHT..=MAX_NACHRICHT).contains(&n) {
                return Ok(Err(ProtokollFehler(
                    "Rahmenlaenge ausserhalb 2..65536".into(),
                )));
            }
            Ok(Ok(t.lesen(n, frist)?))
        })();
        let daten = match ergebnis {
            Ok(Ok(d)) => d,
            Ok(Err(p)) => {
                self.trennen();
                return Err(p.into());
            }
            Err(TransportFehler::Frist) => {
                self.trennen();
                return Err(SandboxFehler::Frist);
            }
            Err(TransportFehler::Getrennt(g)) => {
                self.trennen();
                return Err(SandboxFehler::BrokerVerloren(g));
            }
        };
        match antwort_lesen::<R>(&daten, id) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(b)) => {
                if b.code.trennt() {
                    self.trennen();
                }
                Err(SandboxFehler::Broker(b))
            }
            Err(p) => {
                self.trennen();
                Err(p.into())
            }
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.naechste_id;
        self.naechste_id += 1;
        id
    }

    /// Begruessung mit dem Token aus dem Start des Brokers.
    pub fn hello(&mut self, token_hex: &str) -> Result<HelloErgebnis, SandboxFehler> {
        let id = self.id();
        let a = protokoll::anfrage(
            id,
            "hello",
            HelloArgs {
                proto_min: protokoll::VERSION,
                proto_max: protokoll::VERSION,
                client: concat!("proxy-sandbox/", env!("CARGO_PKG_VERSION")),
                token: token_hex,
            },
        );
        self.austausch(a, id, ANTWORT_FRIST)
    }

    pub fn start(&mut self, auftrag: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        let id = self.id();
        let r: ZustandErgebnis =
            self.austausch(protokoll::start_anfrage(id, auftrag), id, ANTWORT_FRIST)?;
        self.gleicher_job(&r.job_id, &auftrag.job_id)?;
        Ok(r)
    }

    fn gleicher_job(&mut self, ist: &JobId, soll: &JobId) -> Result<(), SandboxFehler> {
        if ist != soll {
            self.trennen();
            return Err(ProtokollFehler("Antwort nennt einen anderen Auftrag".into()).into());
        }
        Ok(())
    }

    fn job_op(&mut self, op: &str, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        let id = self.id();
        let r: ZustandErgebnis = self.austausch(
            protokoll::anfrage(id, op, JobArgs { job_id: job }),
            id,
            ANTWORT_FRIST,
        )?;
        self.gleicher_job(&r.job_id, job)?;
        Ok(r)
    }

    pub fn status(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        self.job_op("status", job)
    }

    pub fn cancel(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        self.job_op("cancel", job)
    }

    pub fn release(&mut self, job: &JobId) -> Result<ZustandErgebnis, SandboxFehler> {
        self.job_op("release", job)
    }

    /// Wartet hoechstens `timeout_ms` (1..30000) auf das Ende.
    pub fn wait(&mut self, job: &JobId, timeout_ms: u32) -> Result<ZustandErgebnis, SandboxFehler> {
        let timeout_ms = timeout_ms.clamp(1, MAX_WARTEN_MS);
        let id = self.id();
        let r: ZustandErgebnis = self.austausch(
            protokoll::anfrage(
                id,
                "wait",
                WaitArgs {
                    job_id: job,
                    timeout_ms,
                },
            ),
            id,
            ANTWORT_FRIST + Duration::from_millis(u64::from(timeout_ms)),
        )?;
        self.gleicher_job(&r.job_id, job)?;
        Ok(r)
    }

    /// Liest die ganze gespeicherte Ausgabe in Stuecken und prueft Laenge und SHA-256.
    pub fn ausgabe(&mut self, job: &JobId) -> Result<Ausgabe, SandboxFehler> {
        let mut daten = Vec::new();
        let mut erwartet: Option<(u32, bool, Sha256Hex)> = None;
        loop {
            let id = self.id();
            let r: OutputErgebnis = self.austausch(
                protokoll::anfrage(
                    id,
                    "output",
                    OutputArgs {
                        job_id: job,
                        offset: daten.len() as u32,
                        laenge: MAX_STUECK,
                    },
                ),
                id,
                ANTWORT_FRIST,
            )?;
            self.gleicher_job(&r.job_id, job)?;
            let stueck = base64_lesen(&r.daten_b64)?;
            let kopf = (r.gespeichert, r.gekuerzt, r.sha256.clone());
            if r.offset as usize != daten.len() || erwartet.as_ref().is_some_and(|e| *e != kopf) {
                self.trennen();
                return Err(ProtokollFehler("output: Stuecke passen nicht zusammen".into()).into());
            }
            erwartet = Some(kopf);
            daten.extend_from_slice(&stueck);
            if daten.len() >= r.gespeichert as usize || stueck.is_empty() {
                break;
            }
        }
        let Some((gespeichert, gekuerzt, sha256)) = erwartet else {
            return Err(SandboxFehler::Lokal("keine Ausgabe gelesen".into()));
        };
        if daten.len() != gespeichert as usize || Sha256Hex::von_bytes(&daten) != sha256 {
            self.trennen();
            return Err(ProtokollFehler("output: Laenge oder SHA-256 stimmt nicht".into()).into());
        }
        Ok(Ausgabe {
            daten,
            gekuerzt,
            sha256,
        })
    }

    pub fn recover(&mut self, job: &JobId, grund: &str) -> Result<RecoverErgebnis, SandboxFehler> {
        if grund.is_empty()
            || grund.len() > 256
            || grund.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}')
        {
            return Err(SandboxFehler::Lokal(
                "grund: 1..256 Bytes ohne Steuerzeichen".into(),
            ));
        }
        let id = self.id();
        let r: RecoverErgebnis = self.austausch(
            protokoll::anfrage(id, "recover", RecoverArgs { job_id: job, grund }),
            id,
            ANTWORT_FRIST,
        )?;
        self.gleicher_job(&r.job_id, job)?;
        Ok(r)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protokoll::{Programmname, Warten, Zustand};
    use std::collections::VecDeque;

    /// Attrappe: gibt vorbereitete Antworten zurueck und merkt sich die Anfragen.
    pub(crate) struct Attrappe {
        pub antworten: VecDeque<Vec<u8>>,
        pub gesendet: Vec<Vec<u8>>,
        puffer: Vec<u8>,
    }

    impl Attrappe {
        pub(crate) fn neu(antworten: &[&str]) -> Self {
            Self {
                antworten: antworten.iter().map(|a| a.as_bytes().to_vec()).collect(),
                gesendet: vec![],
                puffer: vec![],
            }
        }
    }

    impl Transport for Attrappe {
        fn senden(&mut self, rahmen: &[u8]) -> Result<(), TransportFehler> {
            self.gesendet.push(rahmen[4..].to_vec());
            match self.antworten.pop_front() {
                Some(a) => {
                    self.puffer
                        .extend_from_slice(&(a.len() as u32).to_le_bytes());
                    self.puffer.extend_from_slice(&a);
                    Ok(())
                }
                None => Err(TransportFehler::Getrennt("keine Antwort mehr".into())),
            }
        }
        fn lesen(&mut self, n: usize, _frist: Duration) -> Result<Vec<u8>, TransportFehler> {
            if self.puffer.len() < n {
                return Err(TransportFehler::Frist);
            }
            Ok(self.puffer.drain(..n).collect())
        }
    }

    const JOB: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    const HELLO: &str = r#"{"v":1,"id":1,"ok":true,"result":{"proto":1,"broker":"0.3.0","konfig_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","modus":"bereit","programme":["hallo"]}}"#;

    fn auftrag() -> StartAuftrag {
        StartAuftrag {
            job_id: JobId::neu(JOB).expect("ok"),
            approval_id: "1".into(),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec![],
            grenzen: None,
            warten: Warten::Hauptprozess,
        }
    }

    #[test]
    fn ablauf_mit_ausgabe_in_stuecken() {
        let t = Attrappe::neu(&[
            HELLO,
            &format!(
                r#"{{"v":1,"id":2,"ok":true,"result":{{"job_id":"{JOB}","zustand":"laeuft"}}}}"#
            ),
            &format!(
                r#"{{"v":1,"id":3,"ok":true,"result":{{"job_id":"{JOB}","offset":0,"daten_b64":"SGFs","gespeichert":5,"gekuerzt":false,"sha256":"753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"}}}}"#
            ),
            &format!(
                r#"{{"v":1,"id":4,"ok":true,"result":{{"job_id":"{JOB}","offset":3,"daten_b64":"bG8=","gespeichert":5,"gekuerzt":false,"sha256":"753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"}}}}"#
            ),
        ]);
        let mut c = Client::neu(t);
        let h = c.hello("00").expect("hello");
        assert_eq!(h.programme.len(), 1);
        let r = c.start(&auftrag()).expect("start");
        assert_eq!(r.zustand, Zustand::Laeuft);
        let a = c.ausgabe(&r.job_id).expect("ausgabe");
        assert_eq!(a.daten, b"Hallo");
        assert!(c.verbunden());
    }

    #[test]
    fn falsche_sha_trennt() {
        let t = Attrappe::neu(&[&format!(
            r#"{{"v":1,"id":1,"ok":true,"result":{{"job_id":"{JOB}","offset":0,"daten_b64":"SGFsbG8=","gespeichert":5,"gekuerzt":false,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}}}}"#
        )]);
        let mut c = Client::neu(t);
        let job = JobId::neu(JOB).expect("ok");
        assert!(matches!(c.ausgabe(&job), Err(SandboxFehler::Protokoll(_))));
        assert!(!c.verbunden());
        assert!(matches!(c.status(&job), Err(SandboxFehler::Getrennt)));
    }

    #[test]
    fn busy_trennt_nicht_schema_schon() {
        let t = Attrappe::neu(&[
            r#"{"v":1,"id":1,"ok":false,"error":{"code":"BUSY","detail":"Slot belegt","win32":0}}"#,
            r#"{"v":1,"id":0,"ok":false,"error":{"code":"E_SCHEMA","detail":"x","win32":0}}"#,
        ]);
        let mut c = Client::neu(t);
        let e = c.start(&auftrag()).expect_err("busy");
        assert_eq!(e.broker_code(), Some(FehlerCode::Busy));
        assert!(c.verbunden());
        let e = c.start(&auftrag()).expect_err("schema");
        assert_eq!(e.broker_code(), Some(FehlerCode::Schema));
        assert!(!c.verbunden());
    }

    #[test]
    fn anderer_job_in_antwort_trennt() {
        let t = Attrappe::neu(&[
            r#"{"v":1,"id":1,"ok":true,"result":{"job_id":"11111111-2222-4333-8444-555555555555","zustand":"laeuft"}}"#,
        ]);
        let mut c = Client::neu(t);
        assert!(matches!(
            c.start(&auftrag()),
            Err(SandboxFehler::Protokoll(_))
        ));
        assert!(!c.verbunden());
    }

    #[test]
    fn keine_antwort_ist_frist() {
        let mut t = Attrappe::neu(&[HELLO]);
        t.antworten.clear();
        t.antworten.push_back(Vec::new());
        let mut c = Client::neu(t);
        // leere Antwort: Rahmenlaenge 0
        assert!(matches!(c.hello("00"), Err(SandboxFehler::Protokoll(_))));
    }

    #[test]
    fn ids_laufen_lueckenlos() {
        let t = Attrappe::neu(&[
            HELLO,
            &format!(
                r#"{{"v":1,"id":2,"ok":true,"result":{{"job_id":"{JOB}","zustand":"laeuft"}}}}"#
            ),
        ]);
        let mut c = Client::neu(t);
        c.hello("00").expect("hello");
        c.status(&JobId::neu(JOB).expect("ok")).expect("status");
        let t = c.transport.as_ref().expect("verbunden");
        assert!(t.gesendet[0].starts_with(br#"{"v":1,"id":1,"op":"hello""#));
        assert!(t.gesendet[1].starts_with(br#"{"v":1,"id":2,"op":"status""#));
    }
}
