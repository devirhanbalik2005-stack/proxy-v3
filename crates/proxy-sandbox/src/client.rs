//! Client fuer psb/3: Rahmen, id-Folge, Antworten und Journal-Positionen pruefen.
//!
//! Der Client ist vom Transport getrennt, damit er ohne Windows getestet werden kann. Er haelt
//! sich an die Regel "eine Anfrage, eine Antwort": die naechste Anfrage geht erst nach der Antwort
//! auf die vorige hinaus. Jede Verletzung von psb/3 durch den Broker beendet die Verbindung im
//! Client (danach nur noch [`SandboxFehler::Getrennt`]).

use std::time::Duration;

use serde::{de::DeserializeOwned, Serialize};

use crate::protokoll::{
    self, antwort_lesen_pos, approval_id_gueltig, base64_lesen, base64_schreiben,
    dateiname_gueltig, eingabename_gueltig, eingabename_rust_gueltig, AbgleichEndeArgs, Anker,
    Bindung, BrokerFehler, DateiErgebnis, DateiLesenArgs, DateiSchreibenArgs, FehlerCode,
    GeschriebenErgebnis, HelloArgs, HelloErgebnis, IntegritaetMeldenArgs, JobArgs, JobId,
    JournalLesenArgs, JournalPos, KetteArgs, KetteArtArgs, KetteErgebnis, KettenArt, KettenPhase,
    ModusErgebnis, OutputArgs, OutputErgebnis, ProtokollFehler, Pruefen, RecoverArgs,
    RecoverErgebnis, RustUmgebung, Sha256Hex, ShellAuftrag, StartAuftrag, WaitArgs, ZeilenErgebnis,
    ZustandErgebnis, MAX_AUSGABE, MAX_AUSGABE_SHELL, MAX_DATEI_BYTES, MAX_NACHRICHT, MAX_STUECK,
    MAX_WARTEN_MS, MIN_NACHRICHT,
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
    /// Der Broker hat gegen psb/3 verstossen (Verbindung beendet).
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
        FehlerCode::Modus => "E_MODUS",
        FehlerCode::Integritaet => "E_INTEGRITAET",
        FehlerCode::Freigabe => "E_FREIGABE",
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

/// psb/3-Client ueber einem Transport.
pub struct Client<T: Transport> {
    transport: Option<T>,
    naechste_id: u64,
    position: Option<JournalPos>,
    /// Protokoll- und Broker-Version aus dem letzten erfolgreichen `hello` (B-2).
    gegenstelle: Option<(u32, String)>,
    /// Obergrenze der Ausgabe nach dem Profil des zuletzt gestarteten Auftrags.
    max_ausgabe: u32,
}

impl<T: Transport> Client<T> {
    /// Neuer Client; die erste Anfrage muss [`Client::hello`] sein.
    pub fn neu(transport: T) -> Self {
        Self {
            transport: Some(transport),
            naechste_id: 1,
            position: None,
            gegenstelle: None,
            max_ausgabe: MAX_AUSGABE,
        }
    }

    /// Protokoll- und Broker-Version der Gegenstelle aus dem letzten erfolgreichen
    /// [`Client::hello`]; `None` vor dem ersten `hello` oder nach Verbindungsverlust.
    pub fn gegenstelle(&self) -> Option<(u32, &str)> {
        if !self.verbunden() {
            return None;
        }
        self.gegenstelle.as_ref().map(|(p, b)| (*p, b.as_str()))
    }

    /// Journal-Position aus der letzten Antwort des Brokers.
    pub fn position(&self) -> Option<&JournalPos> {
        self.position.as_ref()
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
        self.austausch_mit(inhalt, id, frist, false)
    }

    /// `neues_journal`: nur `journal_anlegen` darf die Position zuruecksetzen (Genesis).
    fn austausch_mit<R: DeserializeOwned + Pruefen>(
        &mut self,
        inhalt: Result<Vec<u8>, ProtokollFehler>,
        id: u64,
        frist: Duration,
        neues_journal: bool,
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
        let antwort = match antwort_lesen_pos::<R>(&daten, id) {
            Ok(a) => a,
            Err(p) => {
                self.trennen();
                return Err(p.into());
            }
        };
        // Innerhalb einer Verbindung waechst das Journal nur (ausser bei einer Genesis).
        let rueckwaerts = self.position.as_ref().is_some_and(|alt| {
            antwort.journal.n < alt.n
                || (antwort.journal.n == alt.n && antwort.journal.sha256 != alt.sha256)
        });
        if rueckwaerts && !(neues_journal && antwort.inhalt.is_ok()) {
            self.trennen();
            return Err(ProtokollFehler("Journal-Position laeuft rueckwaerts".into()).into());
        }
        self.position = Some(antwort.journal);
        match antwort.inhalt {
            Ok(r) => Ok(r),
            Err(b) => {
                if b.code.trennt() {
                    self.trennen();
                }
                Err(SandboxFehler::Broker(b))
            }
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.naechste_id;
        self.naechste_id += 1;
        id
    }

    /// Begruessung mit dem Token aus dem Start des Brokers und dem Anker des Harness.
    pub fn hello(
        &mut self,
        token_hex: &str,
        anker: Option<&Anker>,
    ) -> Result<HelloErgebnis, SandboxFehler> {
        let id = self.id();
        let a = protokoll::anfrage(
            id,
            "hello",
            HelloArgs {
                proto_min: protokoll::VERSION,
                proto_max: protokoll::VERSION,
                client: concat!("proxy-sandbox/", env!("CARGO_PKG_VERSION")),
                token: token_hex,
                anker,
            },
        );
        let r: HelloErgebnis = self.austausch(a, id, ANTWORT_FRIST)?;
        self.gegenstelle = Some((r.proto, r.broker.clone()));
        Ok(r)
    }

    /// Ein Stueck des Journals ab Zeile `ab`.
    pub fn journal_lesen(&mut self, ab: u64) -> Result<ZeilenErgebnis, SandboxFehler> {
        let id = self.id();
        let r: ZeilenErgebnis = self.austausch(
            protokoll::anfrage(id, "journal_lesen", JournalLesenArgs { ab }),
            id,
            ANTWORT_FRIST,
        )?;
        if r.ab != ab {
            self.trennen();
            return Err(ProtokollFehler("journal_lesen: falscher Anfang".into()).into());
        }
        Ok(r)
    }

    /// Alle Zeilen `ab..=bis` (in Stuecken).
    pub fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler> {
        let mut zeilen = Vec::new();
        let mut naechste = ab;
        while naechste <= bis {
            let r = self.journal_lesen(naechste)?;
            if r.zeilen.is_empty() {
                self.trennen();
                return Err(ProtokollFehler("journal_lesen: Zeilen fehlen".into()).into());
            }
            naechste += r.zeilen.len() as u64;
            zeilen.extend(r.zeilen);
        }
        zeilen.truncate(usize::try_from(bis + 1 - ab.min(bis + 1)).unwrap_or(usize::MAX));
        Ok(zeilen)
    }

    /// Abgleich beenden: `ziel` ist das Ende des Journals, wie das Harness es verankert hat.
    pub fn abgleich_ende(&mut self, ziel: &JournalPos) -> Result<ModusErgebnis, SandboxFehler> {
        let id = self.id();
        self.austausch(
            protokoll::anfrage(
                id,
                "abgleich_ende",
                AbgleichEndeArgs {
                    n: ziel.n,
                    sha256: &ziel.sha256,
                },
            ),
            id,
            ANTWORT_FRIST,
        )
    }

    /// Das Harness meldet einen Befund, den es nicht abgleichen kann: Integritaetsmodus.
    pub fn integritaet_melden(
        &mut self,
        befund_sha256: &Sha256Hex,
    ) -> Result<ModusErgebnis, SandboxFehler> {
        let id = self.id();
        self.austausch(
            protokoll::anfrage(
                id,
                "integritaet_melden",
                IntegritaetMeldenArgs { befund_sha256 },
            ),
            id,
            ANTWORT_FRIST,
        )
    }

    fn bindung_pruefen(b: &Bindung) -> Result<(), SandboxFehler> {
        if approval_id_gueltig(&b.approval_id) {
            Ok(())
        } else {
            Err(SandboxFehler::Lokal("approval_id ungueltig".into()))
        }
    }

    /// Genesis mit gebundener Freigabe (neues Journal; ein vorhandenes wird archiviert).
    pub fn journal_anlegen(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        Self::bindung_pruefen(b)?;
        let id = self.id();
        self.austausch_mit(
            protokoll::anfrage(id, "journal_anlegen", b),
            id,
            ANTWORT_FRIST,
            true,
        )
    }

    /// Integritaetsmodus mit gebundener Freigabe aufheben (aktuellen Stand uebernehmen).
    pub fn integritaet_aufheben(&mut self, b: &Bindung) -> Result<ModusErgebnis, SandboxFehler> {
        Self::bindung_pruefen(b)?;
        let id = self.id();
        self.austausch(
            protokoll::anfrage(id, "integritaet_aufheben", b),
            id,
            ANTWORT_FRIST,
        )
    }

    pub fn start(&mut self, auftrag: &StartAuftrag) -> Result<ZustandErgebnis, SandboxFehler> {
        let id = self.id();
        self.max_ausgabe = MAX_AUSGABE;
        self.gestartet(protokoll::start_anfrage(id, auftrag), id, &auftrag.job_id)
    }

    /// Auftrag im Profil `shell` (ADR-048). Freigabe, Arbeitskopie und Garantien prueft der Aufrufer; an den
    /// Task-Manager ist dieses Profil noch nicht angebunden.
    pub fn start_shell(
        &mut self,
        auftrag: &ShellAuftrag,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        let id = self.id();
        self.max_ausgabe = MAX_AUSGABE_SHELL;
        self.gestartet(protokoll::shell_anfrage(id, auftrag), id, &auftrag.job_id)
    }

    /// Schritt einer Rust-Kette mit den zwei Umgebungswerten (Broker ab 0.6.0, ADR-046).
    pub fn start_rust(
        &mut self,
        auftrag: &StartAuftrag,
        umgebung: &RustUmgebung,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        let id = self.id();
        let anfrage = protokoll::start_anfrage_rust(id, auftrag, Some(umgebung));
        self.max_ausgabe = MAX_AUSGABE;
        self.gestartet(anfrage, id, &auftrag.job_id)
    }

    fn gestartet(
        &mut self,
        anfrage: Result<Vec<u8>, ProtokollFehler>,
        id: u64,
        job: &JobId,
    ) -> Result<ZustandErgebnis, SandboxFehler> {
        let r: ZustandErgebnis = self.austausch(anfrage, id, ANTWORT_FRIST)?;
        self.gleicher_job(&r.job_id, job)?;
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
            if r.gespeichert > self.max_ausgabe {
                self.trennen();
                return Err(ProtokollFehler("output: mehr als das Profil erlaubt".into()).into());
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

    // ----- AP 4: Kette -----

    fn gleiche_kette(&mut self, ist: &JobId, soll: &JobId) -> Result<(), SandboxFehler> {
        if ist != soll {
            self.trennen();
            return Err(ProtokollFehler("Antwort nennt eine andere Kette".into()).into());
        }
        Ok(())
    }

    fn kette_op<A: Serialize>(
        &mut self,
        op: &str,
        kette: &JobId,
        args: A,
        phase: KettenPhase,
    ) -> Result<KetteErgebnis, SandboxFehler> {
        let id = self.id();
        let r: KetteErgebnis =
            self.austausch(protokoll::anfrage(id, op, args), id, ANTWORT_FRIST)?;
        self.gleiche_kette(&r.kette_id, kette)?;
        if r.phase != phase {
            self.trennen();
            return Err(ProtokollFehler(format!("{op}: Phase {:?}", r.phase)).into());
        }
        Ok(r)
    }

    /// Oeffnet eine Kette (Broker raeumt auf und legt den Ordner neu an).
    pub fn kette_oeffnen(&mut self, kette: &JobId) -> Result<KetteErgebnis, SandboxFehler> {
        self.kette_op(
            "kette_oeffnen",
            kette,
            KetteArgs { kette_id: kette },
            KettenPhase::Bereitstellen,
        )
    }

    /// Oeffnet eine Rust-Kette (Broker ab 0.6.0, ADR-046): nur `.rs` als Eingabe, nur `rustc` als
    /// Programm. Ein aelterer Broker lehnt die Anfrage ab.
    pub fn kette_oeffnen_rust(&mut self, kette: &JobId) -> Result<KetteErgebnis, SandboxFehler> {
        self.kette_op(
            "kette_oeffnen",
            kette,
            KetteArtArgs {
                kette_id: kette,
                art: KettenArt::Rust,
            },
            KettenPhase::Bereitstellen,
        )
    }

    /// Schliesst die Kette (Broker loescht den Ordner).
    pub fn kette_schliessen(&mut self, kette: &JobId) -> Result<KetteErgebnis, SandboxFehler> {
        self.kette_op(
            "kette_schliessen",
            kette,
            KetteArgs { kette_id: kette },
            KettenPhase::Geschlossen,
        )
    }

    /// Schreibt eine ganze Datei in Stuecken (nur vor dem ersten Schritt).
    pub fn datei_schreiben(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        self.datei_stuecke(eingabename_gueltig(name), kette, name, daten)
    }

    /// Schreibt eine Rust-Quelle in eine Rust-Kette (nur vor dem ersten Schritt).
    pub fn datei_schreiben_rust(
        &mut self,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        self.datei_stuecke(eingabename_rust_gueltig(name), kette, name, daten)
    }

    fn datei_stuecke(
        &mut self,
        name_gueltig: bool,
        kette: &JobId,
        name: &str,
        daten: &[u8],
    ) -> Result<(), SandboxFehler> {
        if !name_gueltig || daten.is_empty() || daten.len() as u64 > MAX_DATEI_BYTES {
            return Err(SandboxFehler::Lokal(format!(
                "Datei {name}: Name ungueltig, leer oder zu gross"
            )));
        }
        let mut offset = 0usize;
        for stueck in daten.chunks(MAX_STUECK as usize) {
            let b64 = base64_schreiben(stueck);
            let id = self.id();
            let r: GeschriebenErgebnis = self.austausch(
                protokoll::anfrage(
                    id,
                    "datei_schreiben",
                    DateiSchreibenArgs {
                        kette_id: kette,
                        name,
                        offset: offset as u64,
                        daten_b64: &b64,
                    },
                ),
                id,
                ANTWORT_FRIST,
            )?;
            self.gleiche_kette(&r.kette_id, kette)?;
            offset += stueck.len();
            if r.name != name || r.groesse != offset as u64 {
                self.trennen();
                return Err(ProtokollFehler("datei_schreiben: Antwort passt nicht".into()).into());
            }
        }
        Ok(())
    }

    /// Liest eine ganze Datei der Kette und prueft Groesse und SHA-256.
    pub fn datei_lesen(
        &mut self,
        kette: &JobId,
        name: &str,
    ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler> {
        if !dateiname_gueltig(name, 1) {
            return Err(SandboxFehler::Lokal(format!("Dateiname {name} ungueltig")));
        }
        let mut daten = Vec::new();
        let mut kopf: Option<(u64, Sha256Hex)> = None;
        loop {
            let id = self.id();
            let r: DateiErgebnis = self.austausch(
                protokoll::anfrage(
                    id,
                    "datei_lesen",
                    DateiLesenArgs {
                        kette_id: kette,
                        name,
                        offset: daten.len() as u64,
                        laenge: MAX_STUECK,
                    },
                ),
                id,
                ANTWORT_FRIST,
            )?;
            self.gleiche_kette(&r.kette_id, kette)?;
            let stueck = base64_lesen(&r.daten_b64)?;
            let k = (r.groesse, r.sha256.clone());
            if r.name != name
                || r.offset != daten.len() as u64
                || kopf.as_ref().is_some_and(|alt| *alt != k)
            {
                self.trennen();
                return Err(
                    ProtokollFehler("datei_lesen: Stuecke passen nicht zusammen".into()).into(),
                );
            }
            kopf = Some(k);
            daten.extend_from_slice(&stueck);
            if daten.len() as u64 >= r.groesse || stueck.is_empty() {
                break;
            }
        }
        let Some((groesse, sha256)) = kopf else {
            return Err(SandboxFehler::Lokal("keine Datei gelesen".into()));
        };
        if daten.len() as u64 != groesse || Sha256Hex::von_bytes(&daten) != sha256 {
            self.trennen();
            return Err(
                ProtokollFehler("datei_lesen: Groesse oder SHA-256 stimmt nicht".into()).into(),
            );
        }
        Ok((daten, sha256))
    }

    pub fn recover(
        &mut self,
        job: &JobId,
        grund: &str,
        b: &Bindung,
    ) -> Result<RecoverErgebnis, SandboxFehler> {
        Self::bindung_pruefen(b)?;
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
            protokoll::anfrage(
                id,
                "recover",
                RecoverArgs {
                    job_id: job,
                    grund,
                    approval_id: &b.approval_id,
                    nonce: &b.nonce,
                    befund_sha256: &b.befund_sha256,
                },
            ),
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
    const J7: &str = r#""journal":{"n":7,"sha256":"753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"}"#;
    const J8: &str = r#""journal":{"n":8,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}"#;

    fn hello_text() -> String {
        String::from_utf8(
            std::fs::read(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../broker/protocol/beispiele/antworten/gueltig/hello__bereit.json"),
            )
            .expect("Beispiel"),
        )
        .expect("utf8")
    }

    fn ok(id: u64, j: &str, result: &str) -> String {
        format!(r#"{{"v":3,"id":{id},"ok":true,{j},"result":{result}}}"#)
    }

    fn auftrag() -> StartAuftrag {
        StartAuftrag {
            job_id: JobId::neu(JOB).expect("ok"),
            approval_id: "1".into(),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec![],
            grenzen: None,
            warten: Warten::Hauptprozess,
            kette_id: None,
        }
    }

    #[test]
    fn ablauf_mit_ausgabe_in_stuecken() {
        let t = Attrappe::neu(&[
            &hello_text(),
            &ok(
                2,
                J8,
                &format!(r#"{{"job_id":"{JOB}","zustand":"laeuft"}}"#),
            ),
            &ok(
                3,
                J8,
                &format!(
                    r#"{{"job_id":"{JOB}","offset":0,"daten_b64":"SGFs","gespeichert":5,"gekuerzt":false,"sha256":"753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"}}"#
                ),
            ),
            &ok(
                4,
                J8,
                &format!(
                    r#"{{"job_id":"{JOB}","offset":3,"daten_b64":"bG8=","gespeichert":5,"gekuerzt":false,"sha256":"753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"}}"#
                ),
            ),
        ]);
        let mut c = Client::neu(t);
        let h = c.hello("00", None).expect("hello");
        assert_eq!(c.position().map(|p| p.n), Some(7));
        assert_eq!(h.programme.len(), 2);
        let r = c.start(&auftrag()).expect("start");
        assert_eq!(r.zustand, Zustand::Laeuft);
        let a = c.ausgabe(&r.job_id).expect("ausgabe");
        assert_eq!(a.daten, b"Hallo");
        assert_eq!(c.position().map(|p| p.n), Some(8));
        assert!(c.verbunden());
    }

    /// B-2: Die Gegenstelle steht erst nach einem erfolgreichen `hello` fest und verfaellt mit
    /// der Verbindung.
    #[test]
    fn gegenstelle_aus_hello() {
        let mut c = Client::neu(Attrappe::neu(&[&hello_text()]));
        assert_eq!(c.gegenstelle(), None);
        c.hello("00", None).expect("hello");
        assert_eq!(c.gegenstelle(), Some((3, "0.7.0")));
        // keine Antwort mehr: Verbindung verloren
        let job = JobId::neu(JOB).expect("ok");
        assert!(c.status(&job).is_err());
        assert!(!c.verbunden());
        assert_eq!(c.gegenstelle(), None);
    }

    #[test]
    fn falsche_sha_trennt() {
        let t = Attrappe::neu(&[&ok(
            1,
            J7,
            &format!(
                r#"{{"job_id":"{JOB}","offset":0,"daten_b64":"SGFsbG8=","gespeichert":5,"gekuerzt":false,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}}"#
            ),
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
            &format!(
                r#"{{"v":3,"id":1,"ok":false,{J7},"error":{{"code":"BUSY","detail":"Slot belegt","win32":0}}}}"#
            ),
            &format!(
                r#"{{"v":3,"id":0,"ok":false,{J7},"error":{{"code":"E_SCHEMA","detail":"x","win32":0}}}}"#
            ),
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
        let t = Attrappe::neu(&[&ok(
            1,
            J7,
            r#"{"job_id":"11111111-2222-4333-8444-555555555555","zustand":"laeuft"}"#,
        )]);
        let mut c = Client::neu(t);
        assert!(matches!(
            c.start(&auftrag()),
            Err(SandboxFehler::Protokoll(_))
        ));
        assert!(!c.verbunden());
    }

    #[test]
    fn keine_antwort_ist_frist() {
        let mut t = Attrappe::neu(&[]);
        t.antworten.push_back(Vec::new());
        let mut c = Client::neu(t);
        // leere Antwort: Rahmenlaenge 0
        assert!(matches!(
            c.hello("00", None),
            Err(SandboxFehler::Protokoll(_))
        ));
    }

    #[test]
    fn ids_laufen_lueckenlos() {
        let t = Attrappe::neu(&[
            &hello_text(),
            &ok(
                2,
                J7,
                &format!(r#"{{"job_id":"{JOB}","zustand":"laeuft"}}"#),
            ),
        ]);
        let mut c = Client::neu(t);
        c.hello("00", None).expect("hello");
        c.status(&JobId::neu(JOB).expect("ok")).expect("status");
        let t = c.transport.as_ref().expect("verbunden");
        assert!(t.gesendet[0].starts_with(br#"{"v":3,"id":1,"op":"hello""#));
        assert!(t.gesendet[1].starts_with(br#"{"v":3,"id":2,"op":"status""#));
    }

    #[test]
    fn position_laeuft_nicht_rueckwaerts() {
        let t = Attrappe::neu(&[
            &ok(
                1,
                J8,
                &format!(r#"{{"job_id":"{JOB}","zustand":"laeuft"}}"#),
            ),
            &ok(
                2,
                J7,
                &format!(r#"{{"job_id":"{JOB}","zustand":"laeuft"}}"#),
            ),
        ]);
        let mut c = Client::neu(t);
        let job = JobId::neu(JOB).expect("ok");
        c.status(&job).expect("status");
        assert!(matches!(c.status(&job), Err(SandboxFehler::Protokoll(_))));
        assert!(!c.verbunden());
    }

    #[test]
    fn journal_zeilen_in_stuecken() {
        let t = Attrappe::neu(&[
            &ok(1, J8, r#"{"ab":7,"zeilen":["{\"n\":7}"]}"#),
            &ok(2, J8, r#"{"ab":8,"zeilen":["{\"n\":8}","{\"n\":9}"]}"#),
            &ok(3, J8, r#"{"ab":5,"zeilen":["x"]}"#),
        ]);
        let mut c = Client::neu(t);
        let z = c.journal_zeilen(7, 8).expect("zeilen");
        assert_eq!(z, vec![r#"{"n":7}"#.to_string(), r#"{"n":8}"#.to_string()]);
        // falscher Anfang trennt
        assert!(matches!(
            c.journal_lesen(9),
            Err(SandboxFehler::Protokoll(_))
        ));
        assert!(!c.verbunden());
    }
}
