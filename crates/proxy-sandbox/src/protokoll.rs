//! psb/1: Nachrichten zwischen Harness und Sandbox-Broker.
//!
//! Verbindlich ist `broker/protocol/PROTOCOL.md`; die Tests pruefen gegen die gemeinsamen
//! Beispieldateien unter `broker/protocol/beispiele/`.
//!
//! Antworten werden streng gelesen: typisierte Strukturen mit `deny_unknown_fields` (doppelte
//! Schluessel lehnt serde dabei ebenfalls ab), `null` wird nirgends angenommen, Ganzzahlen ohne
//! Bruchteil, jeder Text gegen sein Format geprueft (dadurch auch kein `\u0000`).

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};

/// Protokollversion.
pub const VERSION: u32 = 1;
/// Kleinste und groesste Laenge eines Rahmeninhalts.
pub const MIN_NACHRICHT: usize = 2;
pub const MAX_NACHRICHT: usize = 65536;
/// Hoechstens so viele Argumente und Bytes je Argument.
pub const MAX_ARGV: usize = 24;
pub const MAX_ARG_BYTES: usize = 4096;
/// Groesstes Stueck bei `output`, groesste gespeicherte Ausgabe.
pub const MAX_STUECK: u32 = 32768;
pub const MAX_AUSGABE: u32 = 65536;
/// Laengste Wartezeit je `wait`.
pub const MAX_WARTEN_MS: u32 = 30000;

/// Fehler beim Lesen einer Antwort: der Broker verhaelt sich nicht nach psb/1.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("psb/1 verletzt: {0}")]
pub struct ProtokollFehler(pub String);

fn fehler(s: impl Into<String>) -> ProtokollFehler {
    ProtokollFehler(s.into())
}

// ---------------------------------------------------------------------------------------------
// Formate

fn hex_klein(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Auftragskennung: UUID in Kleinbuchstaben.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct JobId(String);

impl JobId {
    pub fn neu(s: &str) -> Result<Self, ProtokollFehler> {
        let ok = s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
            });
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(fehler("job_id ist keine UUID in Kleinbuchstaben"))
        }
    }

    /// Neue zufaellige UUID (Version 4) aus dem Zufallsgenerator des Betriebssystems.
    pub fn zufaellig() -> Result<Self, getrandom::Error> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h = hex(&b);
        Ok(Self(format!(
            "{}-{}-{}-{}-{}",
            &h[0..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..32]
        )))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for JobId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        JobId::neu(&s).map_err(D::Error::custom)
    }
}

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// SHA-256 als 64 Hex-Zeichen (klein).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Sha256Hex(String);

impl Sha256Hex {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn von_bytes(daten: &[u8]) -> Self {
        use sha2::Digest;
        Self(hex(&sha2::Sha256::digest(daten)))
    }
}

impl<'de> Deserialize<'de> for Sha256Hex {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s.len() == 64 && hex_klein(&s) {
            Ok(Self(s))
        } else {
            Err(D::Error::custom("kein SHA-256 in Hex"))
        }
    }
}

/// Name eines Programms der Allowlist (`[a-z0-9_-]`, 1..32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Programmname(String);

impl Programmname {
    pub fn neu(s: &str) -> Result<Self, ProtokollFehler> {
        let ok = !s.is_empty()
            && s.len() <= 32
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(fehler("Programmname nur [a-z0-9_-], 1..32 Zeichen"))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Programmname {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Programmname::neu(&s).map_err(D::Error::custom)
    }
}

/// Text nur aus druckbarem ASCII, hoechstens `max` Zeichen.
fn druckbar(s: &str, max: usize) -> bool {
    s.len() <= max && s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

pub(crate) fn hex(b: &[u8]) -> String {
    const Z: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(Z[(x >> 4) as usize] as char);
        s.push(Z[(x & 15) as usize] as char);
    }
    s
}

/// Liest ein Feld, das fehlen darf, aber nie `null` sein darf.
fn ohne_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

// ---------------------------------------------------------------------------------------------
// Anfragen

/// Wartemodus eines Auftrags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Warten {
    /// Ende des Hauptprozesses; Restprozesse werden beendet.
    Hauptprozess,
    /// Bis kein Prozess des Jobs mehr laeuft.
    Job,
}

/// Grenzen eines Auftrags; jeder Wert hoechstens die Obergrenze der Broker-Konfiguration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Grenzen {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wandzeit_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prozesse: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speicher_prozess_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speicher_job_mb: Option<u32>,
}

impl Grenzen {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        let bereich = |v: Option<u32>, max: u32, name: &str| match v {
            Some(x) if x == 0 || x > max => {
                Err(fehler(format!("grenzen.{name} ausserhalb 1..{max}")))
            }
            _ => Ok(()),
        };
        bereich(self.wandzeit_ms, 3_600_000, "wandzeit_ms")?;
        bereich(self.cpu_ms, 3_600_000, "cpu_ms")?;
        bereich(self.prozesse, 64, "prozesse")?;
        bereich(self.speicher_prozess_mb, 65536, "speicher_prozess_mb")?;
        bereich(self.speicher_job_mb, 262_144, "speicher_job_mb")
    }
}

/// Ein Startauftrag, wie ihn das Harness bildet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartAuftrag {
    pub job_id: JobId,
    /// Kennung der Freigabe im Task-Manager.
    pub approval_id: String,
    pub programm: Programmname,
    pub argv: Vec<String>,
    pub grenzen: Option<Grenzen>,
    pub warten: Warten,
}

#[derive(Serialize)]
struct Anfrage<'a, A: Serialize> {
    v: u32,
    id: u64,
    op: &'a str,
    args: A,
}

#[derive(Serialize)]
pub(crate) struct HelloArgs<'a> {
    pub proto_min: u32,
    pub proto_max: u32,
    pub client: &'a str,
    pub token: &'a str,
}

#[derive(Serialize)]
struct StartArgs<'a> {
    job_id: &'a JobId,
    approval_id: &'a str,
    programm: &'a Programmname,
    argv: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    grenzen: Option<&'a Grenzen>,
    warten: Warten,
}

#[derive(Serialize)]
pub(crate) struct JobArgs<'a> {
    pub job_id: &'a JobId,
}

#[derive(Serialize)]
pub(crate) struct WaitArgs<'a> {
    pub job_id: &'a JobId,
    pub timeout_ms: u32,
}

#[derive(Serialize)]
pub(crate) struct OutputArgs<'a> {
    pub job_id: &'a JobId,
    pub offset: u32,
    pub laenge: u32,
}

#[derive(Serialize)]
pub(crate) struct RecoverArgs<'a> {
    pub job_id: &'a JobId,
    pub grund: &'a str,
}

/// Baut den Inhalt eines Anfragerahmens.
pub(crate) fn anfrage<A: Serialize>(
    id: u64,
    op: &str,
    args: A,
) -> Result<Vec<u8>, ProtokollFehler> {
    let v = serde_json::to_vec(&Anfrage {
        v: VERSION,
        id,
        op,
        args,
    })
    .map_err(|e| fehler(format!("Anfrage nicht serialisierbar: {e}")))?;
    if v.len() < MIN_NACHRICHT || v.len() > MAX_NACHRICHT {
        return Err(fehler("Anfrage groesser als 64 KiB"));
    }
    Ok(v)
}

pub(crate) fn start_anfrage(id: u64, a: &StartAuftrag) -> Result<Vec<u8>, ProtokollFehler> {
    if a.argv.len() > MAX_ARGV {
        return Err(fehler(format!("mehr als {MAX_ARGV} Argumente")));
    }
    if a.argv
        .iter()
        .any(|x| x.len() > MAX_ARG_BYTES || x.contains('\0'))
    {
        return Err(fehler("Argument zu lang oder mit Nullzeichen"));
    }
    let ok_approval = !a.approval_id.is_empty()
        && a.approval_id.len() <= 64
        && a.approval_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'));
    if !ok_approval {
        return Err(fehler("approval_id ungueltig"));
    }
    if let Some(g) = &a.grenzen {
        g.pruefen()?;
    }
    anfrage(
        id,
        "start",
        StartArgs {
            job_id: &a.job_id,
            approval_id: &a.approval_id,
            programm: &a.programm,
            argv: &a.argv,
            grenzen: a.grenzen.as_ref(),
            warten: a.warten,
        },
    )
}

// ---------------------------------------------------------------------------------------------
// Antworten

/// Fehlercodes des Brokers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum FehlerCode {
    #[serde(rename = "E_FRAME")]
    Frame,
    #[serde(rename = "E_SCHEMA")]
    Schema,
    #[serde(rename = "E_SEQUENCE")]
    Sequence,
    #[serde(rename = "E_VERSION")]
    Version,
    #[serde(rename = "E_AUTH")]
    Auth,
    #[serde(rename = "BUSY")]
    Busy,
    #[serde(rename = "E_DUPLICATE")]
    Duplicate,
    #[serde(rename = "E_UNKNOWN_JOB")]
    UnknownJob,
    #[serde(rename = "E_STATE")]
    State,
    #[serde(rename = "E_LIMIT")]
    Limit,
    #[serde(rename = "E_PATH")]
    Path,
    #[serde(rename = "E_START")]
    Start,
    #[serde(rename = "E_RECOVERY")]
    Recovery,
    #[serde(rename = "E_SETUP")]
    Setup,
    #[serde(rename = "E_INTERNAL")]
    Internal,
}

impl FehlerCode {
    /// Trennt der Broker nach dieser Antwort die Verbindung?
    pub fn trennt(self) -> bool {
        matches!(
            self,
            FehlerCode::Frame
                | FehlerCode::Schema
                | FehlerCode::Sequence
                | FehlerCode::Version
                | FehlerCode::Auth
                | FehlerCode::Internal
        )
    }
}

/// Fehlerantwort des Brokers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerFehler {
    pub code: FehlerCode,
    pub detail: String,
    pub win32: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modus {
    Bereit,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffenerZustand {
    Gestartet,
    Beendet,
}

/// Antwort auf `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloErgebnis {
    pub proto: u32,
    pub broker: String,
    pub konfig_sha256: Sha256Hex,
    pub modus: Modus,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_job: Option<JobId>,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_zustand: Option<OffenerZustand>,
    pub programme: Vec<Programmname>,
}

/// Zustand des Slots aus Sicht eines Auftrags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zustand {
    Laeuft,
    BrichtAb,
    Beendet,
    Freigegeben,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ende {
    Normal,
    Wandzeit,
    Cpuzeit,
    Abbruch,
    Fehler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Abbruch {
    Keiner,
    Auftrag,
    Verbindung,
    Beenden,
}

/// Ergebnis eines beendeten Auftrags.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ergebnis {
    pub ende: Ende,
    pub abbruch: Abbruch,
    pub exit_code: u32,
    pub wall_ms: u64,
    pub user_ms: u64,
    pub kernel_ms: u64,
    pub prozesse_gesamt: u32,
    pub cpu_grenze: bool,
    pub prozess_grenze: bool,
    pub speicher_grenze: bool,
    pub abnormale_enden: u32,
    pub restprozesse_beendet: bool,
    pub alle_beendet: bool,
    pub wartefehler: u32,
    pub ausgabe_erzeugt: u64,
    pub ausgabe_gespeichert: u32,
    pub ausgabe_gekuerzt: bool,
    pub ausgabe_sha256: Sha256Hex,
}

/// Antwort auf `start`, `status`, `wait`, `cancel`, `release`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZustandErgebnis {
    pub job_id: JobId,
    pub zustand: Zustand,
    #[serde(default, deserialize_with = "ohne_null")]
    pub ergebnis: Option<Ergebnis>,
}

/// Antwort auf `output`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputErgebnis {
    pub job_id: JobId,
    pub offset: u32,
    pub daten_b64: String,
    pub gespeichert: u32,
    pub gekuerzt: bool,
    pub sha256: Sha256Hex,
}

/// Antwort auf `recover`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoverErgebnis {
    pub job_id: JobId,
    pub modus: Modus,
}

/// Inhaltliche Regeln, die das Schema allein nicht ausdrueckt.
pub trait Pruefen {
    fn pruefen(&self) -> Result<(), ProtokollFehler>;
}

impl Pruefen for HelloErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.proto != VERSION {
            return Err(fehler("hello.proto ist nicht 1"));
        }
        let version_ok = !self.broker.is_empty()
            && self.broker.len() <= 31
            && self.broker.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-')
            });
        if !version_ok {
            return Err(fehler("hello.broker ungueltig"));
        }
        if self.programme.len() > 16 {
            return Err(fehler("hello.programme: mehr als 16"));
        }
        let recovery_felder = self.offener_job.is_some() && self.offener_zustand.is_some();
        let keine_felder = self.offener_job.is_none() && self.offener_zustand.is_none();
        match self.modus {
            Modus::Recovery if !recovery_felder => Err(fehler("recovery ohne offenen Auftrag")),
            Modus::Bereit if !keine_felder => Err(fehler("bereit mit offenem Auftrag")),
            _ => Ok(()),
        }
    }
}

impl Pruefen for Ergebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.ausgabe_gespeichert > MAX_AUSGABE
            || u64::from(self.ausgabe_gespeichert) > self.ausgabe_erzeugt
        {
            return Err(fehler("ergebnis.ausgabe_gespeichert ungueltig"));
        }
        Ok(())
    }
}

impl Pruefen for ZustandErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        match (&self.zustand, &self.ergebnis) {
            (Zustand::Beendet, Some(e)) => e.pruefen(),
            (Zustand::Beendet, None) => Err(fehler("beendet ohne ergebnis")),
            (_, Some(_)) => Err(fehler("ergebnis ohne beendet")),
            _ => Ok(()),
        }
    }
}

impl Pruefen for OutputErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        let daten = base64_lesen(&self.daten_b64)?;
        if self.gespeichert > MAX_AUSGABE
            || self.offset > self.gespeichert
            || daten.len() > MAX_STUECK as usize
            || self.offset as usize + daten.len() > self.gespeichert as usize
        {
            return Err(fehler("output: Bereich ungueltig"));
        }
        Ok(())
    }
}

impl Pruefen for RecoverErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.modus != Modus::Bereit {
            return Err(fehler("recover: modus ist nicht bereit"));
        }
        Ok(())
    }
}

impl Pruefen for BrokerFehler {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if !druckbar(&self.detail, 200) {
            return Err(fehler("error.detail ungueltig"));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
struct Huelle<T> {
    v: u32,
    id: u64,
    ok: bool,
    #[serde(default, deserialize_with = "ohne_null")]
    result: Option<T>,
    #[serde(default, deserialize_with = "ohne_null")]
    error: Option<BrokerFehler>,
}

/// Liest eine Antwort. Ergebnis: `Ok(Ok(T))` bei Erfolg, `Ok(Err(BrokerFehler))` bei einer
/// gueltigen Fehlerantwort, `Err` wenn die Antwort psb/1 verletzt.
pub fn antwort_lesen<T: DeserializeOwned + Pruefen>(
    daten: &[u8],
    erwartete_id: u64,
) -> Result<Result<T, BrokerFehler>, ProtokollFehler> {
    if daten.len() < MIN_NACHRICHT || daten.len() > MAX_NACHRICHT {
        return Err(fehler("Antwortlaenge ausserhalb 2..65536"));
    }
    // serde_json duldet Leerraum vor und nach dem Wert; psb/1 nicht.
    if daten.first() != Some(&b'{') || daten.last() != Some(&b'}') {
        return Err(fehler(
            "Antwort beginnt nicht mit '{' oder endet nicht mit '}'",
        ));
    }
    let h: Huelle<T> =
        serde_json::from_slice(daten).map_err(|e| fehler(format!("Antwort ungueltig: {e}")))?;
    if h.v != VERSION {
        return Err(fehler("Antwort hat eine andere Version"));
    }
    match (h.ok, h.result, h.error) {
        (true, Some(r), None) => {
            if h.id != erwartete_id {
                return Err(fehler("Antwort-id passt nicht zur Anfrage"));
            }
            r.pruefen()?;
            Ok(Ok(r))
        }
        (false, None, Some(e)) => {
            e.pruefen()?;
            if h.id != erwartete_id && !(h.id == 0 && e.code.trennt()) {
                return Err(fehler("Fehlerantwort-id passt nicht zur Anfrage"));
            }
            Ok(Err(e))
        }
        _ => Err(fehler("ok, result und error passen nicht zusammen")),
    }
}

/// Strenges Base64 (RFC 4648, mit `=`, keine Zeilenumbrueche, kanonische Fuellbits).
pub fn base64_lesen(s: &str) -> Result<Vec<u8>, ProtokollFehler> {
    fn wert(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return Err(fehler("Base64-Laenge kein Vielfaches von 4"));
    }
    let mut aus = Vec::with_capacity(b.len() / 4 * 3);
    for (i, block) in b.chunks(4).enumerate() {
        let letzter = i + 1 == b.len() / 4;
        let fuell = block.iter().rev().take_while(|&&c| c == b'=').count();
        if fuell > 2 || (fuell > 0 && !letzter) {
            return Err(fehler("Base64: '=' an falscher Stelle"));
        }
        let mut w: u32 = 0;
        for &c in &block[..4 - fuell] {
            w = (w << 6) | wert(c).ok_or_else(|| fehler("Base64: ungueltiges Zeichen"))?;
        }
        w <<= 6 * fuell as u32;
        let bytes = [(w >> 16) as u8, (w >> 8) as u8, w as u8];
        let n = 3 - fuell;
        // Fuellbits muessen null sein (sonst gaebe es mehrere Kodierungen derselben Bytes)
        if bytes[n..].iter().any(|&x| x != 0) {
            return Err(fehler("Base64: Fuellbits nicht null"));
        }
        aus.extend_from_slice(&bytes[..n]);
    }
    Ok(aus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn beispiele() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../broker/protocol/beispiele")
    }

    fn dateien(ordner: &str) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(beispiele().join(ordner))
            .expect("Beispielordner")
            .map(|e| {
                let e = e.expect("Eintrag");
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).expect("lesbar"),
                )
            })
            .filter(|(n, _)| n.ends_with(".json"))
            .collect();
        v.sort();
        v
    }

    const JOB: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    const TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn job() -> JobId {
        JobId::neu(JOB).expect("gueltig")
    }

    /// Rust erzeugt fuer jede gueltige Beispielanfrage genau die Bytes der Datei.
    #[test]
    fn anfragen_byte_gleich() {
        let j = job();
        let mut erzeugt = std::collections::BTreeMap::new();
        let hello = HelloArgs {
            proto_min: 1,
            proto_max: 1,
            client: "proxy-sandbox/0.1.0",
            token: TOKEN,
        };
        erzeugt.insert("hello.json", anfrage(1, "hello", hello));
        let mut s = StartAuftrag {
            job_id: j.clone(),
            approval_id: "17".into(),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec![],
            grenzen: None,
            warten: Warten::Hauptprozess,
        };
        erzeugt.insert("start_minimal.json", start_anfrage(2, &s));
        s.argv = vec!["x".into()];
        s.grenzen = Some(Grenzen {
            prozesse: Some(1),
            ..Grenzen::default()
        });
        erzeugt.insert("start_grenze_einzeln.json", start_anfrage(2, &s));
        let voll = StartAuftrag {
            job_id: j.clone(),
            approval_id: "task-7:approval.17".into(),
            programm: Programmname::neu("gcc_15-2").expect("ok"),
            argv: [
                "-c",
                "datei mit leerzeichen.c",
                "say \"hi\"",
                "C:\\pfad\\ende\\",
                "",
                "\u{e4}\u{20ac}",
                "a\tb\nc",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect(),
            grenzen: Some(Grenzen {
                wandzeit_ms: Some(30000),
                cpu_ms: Some(20000),
                prozesse: Some(4),
                speicher_prozess_mb: Some(256),
                speicher_job_mb: Some(512),
            }),
            warten: Warten::Job,
        };
        erzeugt.insert("start_voll.json", start_anfrage(2, &voll));
        erzeugt.insert("status.json", anfrage(2, "status", JobArgs { job_id: &j }));
        erzeugt.insert(
            "wait.json",
            anfrage(
                2,
                "wait",
                WaitArgs {
                    job_id: &j,
                    timeout_ms: 30000,
                },
            ),
        );
        erzeugt.insert("cancel.json", anfrage(2, "cancel", JobArgs { job_id: &j }));
        erzeugt.insert(
            "output.json",
            anfrage(
                2,
                "output",
                OutputArgs {
                    job_id: &j,
                    offset: 0,
                    laenge: 32768,
                },
            ),
        );
        erzeugt.insert(
            "release.json",
            anfrage(2, "release", JobArgs { job_id: &j }),
        );
        erzeugt.insert(
            "recover.json",
            anfrage(
                2,
                "recover",
                RecoverArgs {
                    job_id: &j,
                    grund: "nach Absturz gepr\u{fc}ft",
                },
            ),
        );
        let dateien = dateien("anfragen/gueltig");
        assert_eq!(
            dateien.len(),
            erzeugt.len(),
            "jede Datei hat einen Erzeuger"
        );
        for (name, soll) in dateien {
            let ist = erzeugt
                .get(name.as_str())
                .unwrap_or_else(|| panic!("kein Erzeuger fuer {name}"))
                .as_ref()
                .expect("serialisierbar");
            assert_eq!(
                String::from_utf8_lossy(ist),
                String::from_utf8_lossy(&soll),
                "{name}"
            );
        }
    }

    fn lesen_nach_name(name: &str, d: &[u8]) -> Result<(), ProtokollFehler> {
        let op = name.split("__").next().unwrap_or_default();
        let id = |n: u64| n;
        match op {
            "hello" => antwort_lesen::<HelloErgebnis>(d, id(1)).map(|_| ()),
            "start" => antwort_lesen::<ZustandErgebnis>(d, id(2)).map(|_| ()),
            "status" => antwort_lesen::<ZustandErgebnis>(d, id(3)).map(|_| ()),
            "wait" => antwort_lesen::<ZustandErgebnis>(d, id(4)).map(|_| ()),
            "cancel" => antwort_lesen::<ZustandErgebnis>(d, id(5)).map(|_| ()),
            "output" => antwort_lesen::<OutputErgebnis>(d, id(6)).map(|_| ()),
            "release" => antwort_lesen::<ZustandErgebnis>(d, id(7)).map(|_| ()),
            "recover" => antwort_lesen::<RecoverErgebnis>(d, id(2)).map(|_| ()),
            "fehler" => {
                // Fehlerantworten mit beliebigem Ergebnistyp; id 0 nur bei trennenden Codes
                let r = antwort_lesen::<ZustandErgebnis>(d, 2)
                    .or_else(|_| antwort_lesen::<ZustandErgebnis>(d, 3))?;
                match r {
                    Err(_) => Ok(()),
                    Ok(_) => Err(fehler("Fehlerantwort als Erfolg gelesen")),
                }
            }
            _ => panic!("unbekannte Operation in {name}"),
        }
    }

    #[test]
    fn gueltige_antworten_angenommen() {
        let d = dateien("antworten/gueltig");
        assert!(d.len() >= 15);
        for (name, daten) in d {
            assert_eq!(lesen_nach_name(&name, &daten), Ok(()), "{name}");
        }
    }

    #[test]
    fn ungueltige_antworten_abgelehnt() {
        let d = dateien("antworten/ungueltig");
        assert!(d.len() >= 30);
        for (name, daten) in d {
            assert!(
                lesen_nach_name(&name, &daten).is_err(),
                "{name} wurde angenommen"
            );
        }
    }

    #[test]
    fn beispiel_inhalte() {
        let d = std::fs::read(beispiele().join("antworten/gueltig/status__beendet.json"))
            .expect("Datei");
        let r = antwort_lesen::<ZustandErgebnis>(&d, 3)
            .expect("gueltig")
            .expect("ok");
        let e = r.ergebnis.expect("ergebnis");
        assert_eq!(e.ende, Ende::Normal);
        assert_eq!(e.ausgabe_sha256, Sha256Hex::von_bytes(b"Hallo"));
        // falsche id
        assert!(antwort_lesen::<ZustandErgebnis>(&d, 4).is_err());
        // id 0 nur bei trennenden Codes
        let busy0 = br#"{"v":1,"id":0,"ok":false,"error":{"code":"BUSY","detail":"","win32":0}}"#;
        assert!(antwort_lesen::<ZustandErgebnis>(busy0, 2).is_err());
        let schema0 =
            br#"{"v":1,"id":0,"ok":false,"error":{"code":"E_SCHEMA","detail":"","win32":0}}"#;
        assert!(matches!(
            antwort_lesen::<ZustandErgebnis>(schema0, 2),
            Ok(Err(BrokerFehler {
                code: FehlerCode::Schema,
                ..
            }))
        ));
        // Leerraum um den Wert
        let mut mit_leer = d.clone();
        mit_leer.push(b' ');
        assert!(antwort_lesen::<ZustandErgebnis>(&mit_leer, 3).is_err());
        // \u0000 in einem Text
        let nul =
            br#"{"v":1,"id":2,"ok":false,"error":{"code":"BUSY","detail":"a\u0000","win32":0}}"#;
        assert!(antwort_lesen::<ZustandErgebnis>(nul, 2).is_err());
    }

    #[test]
    fn base64_streng() {
        assert_eq!(base64_lesen("").expect("leer"), b"");
        assert_eq!(base64_lesen("Zg==").expect("f"), b"f");
        assert_eq!(base64_lesen("Zm9vYmFy").expect("foobar"), b"foobar");
        assert_eq!(base64_lesen("SGFsbG8=").expect("Hallo"), b"Hallo");
        for schlecht in [
            "Zg=",
            "Zg",
            "Z===",
            "Zh==",
            "Zm9=vYmFy",
            "Zm9v\nYmFy",
            "Zm9v YmFy",
            "Zm9-",
        ] {
            assert!(base64_lesen(schlecht).is_err(), "{schlecht:?}");
        }
    }

    #[test]
    fn eingaben_des_harness_geprueft() {
        assert!(JobId::neu(&JOB.to_uppercase()).is_err());
        assert!(JobId::neu("x").is_err());
        let z = JobId::zufaellig().expect("Zufall");
        assert!(JobId::neu(z.as_str()).is_ok());
        assert_eq!(&z.as_str()[14..15], "4");
        assert!(Programmname::neu("cmd.exe").is_err());
        assert!(Programmname::neu("C:\\x").is_err());
        let mut s = StartAuftrag {
            job_id: job(),
            approval_id: "17".into(),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec!["a".into(); 25],
            grenzen: None,
            warten: Warten::Job,
        };
        assert!(start_anfrage(2, &s).is_err());
        s.argv = vec!["a\0b".into()];
        assert!(start_anfrage(2, &s).is_err());
        s.argv = vec![];
        s.approval_id = "a b".into();
        assert!(start_anfrage(2, &s).is_err());
        s.approval_id = "17".into();
        s.grenzen = Some(Grenzen {
            prozesse: Some(0),
            ..Grenzen::default()
        });
        assert!(start_anfrage(2, &s).is_err());
        s.grenzen = Some(Grenzen {
            prozesse: Some(65),
            ..Grenzen::default()
        });
        assert!(start_anfrage(2, &s).is_err());
    }
}
