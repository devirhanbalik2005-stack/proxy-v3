//! psb/3: Nachrichten zwischen Harness und Sandbox-Broker.
//!
//! psb/3 (ADR-048) ersetzt psb/2 vollstaendig: jeder Startauftrag nennt sein Profil, `nachweis` oder
//! `shell`. Das Journal behaelt sein Format ([`JOURNAL_FORMAT`]).
//!
//! psb/2 ersetzte psb/1 vollstaendig (kein Downgrade): jede Antwort traegt die Journal-Position
//! `journal {n, sha256}`, `hello` kann den Anker des Harness mitgeben, und Genesis, Recovery und
//! das Aufheben des Integritaetsmodus brauchen eine an den Befund gebundene Freigabe (AP 3, S3-1).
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
pub const VERSION: u32 = 3;
/// Format des Broker-Journals (`genesis.proto`), unveraendert seit psb/2.
pub const JOURNAL_FORMAT: u32 = 2;
/// Laengste Journalzeile (wie im Broker).
pub const MAX_JOURNAL_ZEILE: usize = 4096;
/// Hoechstens so viele Zeilen je `journal_lesen`.
pub const MAX_ZEILEN_JE_LESEN: usize = 256;
/// SHA-256 aus Nullen: Position eines leeren Journals.
pub const NULL_SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// Kleinste und groesste Laenge eines Rahmeninhalts.
pub const MIN_NACHRICHT: usize = 2;
pub const MAX_NACHRICHT: usize = 65536;
/// Hoechstens so viele Argumente und Bytes je Argument.
pub const MAX_ARGV: usize = 128;
pub const MAX_ARG_BYTES: usize = 4096;
/// Groesstes Stueck bei `output`, groesste gespeicherte Ausgabe.
pub const MAX_STUECK: u32 = 32768;
pub const MAX_AUSGABE: u32 = 65536;
/// Groesste gespeicherte Ausgabe im Profil `shell` (ADR-048).
pub const MAX_AUSGABE_SHELL: u32 = 1024 * 1024;
/// Laengstes Skript eines Auftrags im Profil `shell`.
pub const MAX_SKRIPT: usize = 32768;
/// Programm in der Journalzeile eines Auftrags im Profil `shell`.
pub const PROGRAMM_SHELL: &str = "cmd";
/// Laengste Wartezeit je `wait`.
pub const MAX_WARTEN_MS: u32 = 30000;
/// AP 4: Dateiname in einer Kette (Bytes), Segmente, Bytes je Segment.
pub const MAX_NAME: usize = 128;
pub const MAX_NAME_SEGMENTE: usize = 4;
pub const MAX_NAME_SEGMENT: usize = 64;
/// AP 4: Grenzen einer Kette (Dateien, Bytes, Bytes je Datei).
pub const MAX_KETTE_DATEIEN: usize = 256;
pub const MAX_KETTE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_DATEI_BYTES: u64 = 64 * 1024 * 1024;

/// Fehler beim Lesen einer Antwort: der Broker verhaelt sich nicht nach psb/3.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("psb/3 verletzt: {0}")]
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
    pub fn neu(s: &str) -> Result<Self, ProtokollFehler> {
        if s.len() == 64 && hex_klein(s) {
            Ok(Self(s.to_owned()))
        } else {
            Err(fehler("kein SHA-256 in Hex"))
        }
    }
    pub fn null() -> Self {
        Self(NULL_SHA.to_owned())
    }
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

impl std::fmt::Display for Sha256Hex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Kennung eines Brokers bzw. Nonce: 32 Hex-Zeichen (128 Bit, klein).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Hex32(String);

impl Hex32 {
    pub fn neu(s: &str) -> Result<Self, ProtokollFehler> {
        if s.len() == 32 && hex_klein(s) {
            Ok(Self(s.to_owned()))
        } else {
            Err(fehler("keine 32 Hex-Zeichen"))
        }
    }
    /// 128 Bit aus dem Zufallsgenerator des Betriebssystems.
    pub fn zufaellig() -> Result<Self, getrandom::Error> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)?;
        Ok(Self(hex(&b)))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Hex32 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Hex32::neu(&s).map_err(D::Error::custom)
    }
}

impl std::fmt::Display for Hex32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Position im Journal des Brokers: Zeilenzahl und SHA-256 der letzten Zeile (Nullen bei n = 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalPos {
    pub n: u64,
    pub sha256: Sha256Hex,
}

impl JournalPos {
    pub fn leer() -> Self {
        Self {
            n: 0,
            sha256: Sha256Hex::null(),
        }
    }
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if (self.n == 0) != (self.sha256.as_str() == NULL_SHA) {
            return Err(fehler("journal: n = 0 genau dann, wenn sha256 aus Nullen"));
        }
        Ok(())
    }
}

/// Befund des Brokers (S3-1 F). `befund_sha256` ist der SHA-256 von [`Befund::text`]; eine
/// Freigabe bindet sich an genau diesen Wert.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Befund {
    pub zustand: String,
    pub grund: String,
    pub konfig_sha256: Sha256Hex,
    pub ort: String,
    pub broker_id: String,
    pub journal_n: u64,
    pub journal_sha256: Sha256Hex,
    pub anker_broker_id: String,
    pub anker_n: u64,
    pub anker_sha256: String,
    pub offener_job: String,
}

impl Befund {
    /// Kanonischer Text (identisch mit `psb_befund_text` im Broker).
    pub fn text(&self) -> String {
        format!(
            "psb-befund/2\nzustand={}\ngrund={}\nkonfig_sha256={}\nort={}\nbroker_id={}\njournal_n={}\n\
             journal_sha256={}\nanker_broker_id={}\nanker_n={}\nanker_sha256={}\noffener_job={}\n",
            self.zustand,
            self.grund,
            self.konfig_sha256,
            self.ort,
            self.broker_id,
            self.journal_n,
            self.journal_sha256,
            self.anker_broker_id,
            self.anker_n,
            self.anker_sha256,
            self.offener_job
        )
    }

    pub fn sha256(&self) -> Sha256Hex {
        Sha256Hex::von_bytes(self.text().as_bytes())
    }

    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        let strich_oder = |s: &str, ok: fn(&str) -> bool| s == "-" || ok(s);
        let id_ok = |s: &str| Hex32::neu(s).is_ok();
        let sha_ok = |s: &str| Sha256Hex::neu(s).is_ok();
        let job_ok = |s: &str| JobId::neu(s).is_ok();
        let grund_ok = |s: &str| {
            !s.is_empty()
                && s.len() <= 40
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        let ok = Modus::aus_text(&self.zustand).is_some()
            && strich_oder(&self.grund, grund_ok)
            && !self.ort.is_empty()
            && druckbar(&self.ort, 80)
            && strich_oder(&self.broker_id, id_ok)
            && strich_oder(&self.anker_broker_id, id_ok)
            && strich_oder(&self.anker_sha256, sha_ok)
            && strich_oder(&self.offener_job, job_ok)
            && (self.journal_n == 0) == (self.journal_sha256.as_str() == NULL_SHA)
            && ((self.anker_broker_id == "-") == (self.anker_sha256 == "-"))
            && (self.anker_broker_id != "-" || self.anker_n == 0);
        if ok {
            Ok(())
        } else {
            Err(fehler("befund ungueltig"))
        }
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
    /// `max_prozesse`: 64 im Profil `nachweis`, 256 im Profil `shell`.
    fn pruefen(&self, max_prozesse: u32) -> Result<(), ProtokollFehler> {
        let bereich = |v: Option<u32>, max: u32, name: &str| match v {
            Some(x) if x == 0 || x > max => {
                Err(fehler(format!("grenzen.{name} ausserhalb 1..{max}")))
            }
            _ => Ok(()),
        };
        bereich(self.wandzeit_ms, 3_600_000, "wandzeit_ms")?;
        bereich(self.cpu_ms, 3_600_000, "cpu_ms")?;
        bereich(self.prozesse, max_prozesse, "prozesse")?;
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
    /// AP 4: Schritt der offenen Kette (Broker 0.5.0).
    pub kette_id: Option<JobId>,
}

/// Ein Auftrag im Profil `shell` (ADR-048): ein Skript fuer `cmd.exe` in einer Arbeitskopie. Programm und
/// Argumente bestimmt der Broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellAuftrag {
    pub job_id: JobId,
    pub approval_id: String,
    /// Arbeitskopie `<shell.kopie_basis>\kopie_<id>`; das Harness legt sie vorher an
    /// (`arbeitskopie::anlegen`), denn der Broker verlangt die Rechte der Kennung.
    pub kopie_id: JobId,
    /// Inhalt der Skriptdatei, 1 bis [`MAX_SKRIPT`] Bytes ohne Nullbyte.
    pub skript: Vec<u8>,
    pub grenzen: Option<Grenzen>,
    pub warten: Warten,
}

/// Profil eines Startauftrags (psb/3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profil {
    /// Kindprozesse gesperrt, Allowlist, Einzelschritte.
    Nachweis,
    /// Kindprozesse erlaubt (ADR-048).
    Shell,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anker: Option<&'a Anker>,
}

/// Anker des Harness: letzte Journalzeile, die das Harness im Event Store festgehalten hat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Anker {
    pub broker_id: Hex32,
    pub n: u64,
    pub sha256: Sha256Hex,
}

/// Bindung einer Freigabe an den Befund (S3-1 F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bindung {
    pub approval_id: String,
    pub nonce: Hex32,
    pub befund_sha256: Sha256Hex,
}

#[derive(Serialize)]
pub(crate) struct JournalLesenArgs {
    pub ab: u64,
}

#[derive(Serialize)]
pub(crate) struct AbgleichEndeArgs<'a> {
    pub n: u64,
    pub sha256: &'a Sha256Hex,
}

#[derive(Serialize)]
pub(crate) struct IntegritaetMeldenArgs<'a> {
    pub befund_sha256: &'a Sha256Hex,
}

/// Umgebungswerte fuer `rustc` in der Rust-Kette (Broker ab 0.6.0, ADR-046). Es gibt nur diese zwei
/// Namen, und nur zusammen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RustUmgebung {
    #[serde(rename = "CARGO_MANIFEST_DIR")]
    cargo_manifest_dir: String,
    #[serde(rename = "CARGO_PKG_VERSION")]
    cargo_pkg_version: String,
}

impl RustUmgebung {
    /// `cargo_manifest_dir`: Ordner des Pakets, relativ zum Kettenordner.
    pub fn neu(cargo_manifest_dir: &str, cargo_pkg_version: &str) -> Result<Self, ProtokollFehler> {
        for (name, wert) in [
            ("CARGO_MANIFEST_DIR", cargo_manifest_dir),
            ("CARGO_PKG_VERSION", cargo_pkg_version),
        ] {
            if !umgebungswert_gueltig(wert) {
                return Err(fehler(format!("{name}: Wert unzulaessig")));
            }
        }
        Ok(Self {
            cargo_manifest_dir: cargo_manifest_dir.into(),
            cargo_pkg_version: cargo_pkg_version.into(),
        })
    }

    /// Namen und Werte, wie `rustc` sie bekommt.
    pub fn werte(&self) -> [(&'static str, &str); 2] {
        [
            ("CARGO_MANIFEST_DIR", &self.cargo_manifest_dir),
            ("CARGO_PKG_VERSION", &self.cargo_pkg_version),
        ]
    }
}

/// Wie `psb_umgebungswert_gueltig` im Broker: 1..128 Zeichen `[A-Za-z0-9._+/-]`, ohne `..`, nicht
/// mit `/` am Anfang.
fn umgebungswert_gueltig(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('/')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'/' | b'-'))
}

#[derive(Serialize)]
struct StartArgs<'a> {
    job_id: &'a JobId,
    approval_id: &'a str,
    profil: Profil,
    programm: &'a Programmname,
    argv: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    grenzen: Option<&'a Grenzen>,
    warten: Warten,
    #[serde(skip_serializing_if = "Option::is_none")]
    kette_id: Option<&'a JobId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    umgebung: Option<&'a RustUmgebung>,
}

#[derive(Serialize)]
struct ShellArgs<'a> {
    job_id: &'a JobId,
    approval_id: &'a str,
    profil: Profil,
    kopie_id: &'a JobId,
    skript_b64: String,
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
    pub approval_id: &'a str,
    pub nonce: &'a Hex32,
    pub befund_sha256: &'a Sha256Hex,
}

/// Prueft eine approval_id wie der Broker (`[A-Za-z0-9._:-]`, 1..64).
pub fn approval_id_gueltig(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 64
        && a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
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
    start_anfrage_rust(id, a, None)
}

/// `start` mit den Umgebungswerten der Rust-Kette (ADR-046).
pub(crate) fn start_anfrage_rust(
    id: u64,
    a: &StartAuftrag,
    umgebung: Option<&RustUmgebung>,
) -> Result<Vec<u8>, ProtokollFehler> {
    if a.argv.len() > MAX_ARGV {
        return Err(fehler(format!("mehr als {MAX_ARGV} Argumente")));
    }
    if a.argv
        .iter()
        .any(|x| x.len() > MAX_ARG_BYTES || x.contains('\0'))
    {
        return Err(fehler("Argument zu lang oder mit Nullzeichen"));
    }
    if !approval_id_gueltig(&a.approval_id) {
        return Err(fehler("approval_id ungueltig"));
    }
    if let Some(g) = &a.grenzen {
        g.pruefen(64)?;
    }
    anfrage(
        id,
        "start",
        StartArgs {
            job_id: &a.job_id,
            approval_id: &a.approval_id,
            profil: Profil::Nachweis,
            programm: &a.programm,
            argv: &a.argv,
            grenzen: a.grenzen.as_ref(),
            warten: a.warten,
            kette_id: a.kette_id.as_ref(),
            umgebung,
        },
    )
}

/// `start` im Profil `shell` (ADR-048).
pub(crate) fn shell_anfrage(id: u64, a: &ShellAuftrag) -> Result<Vec<u8>, ProtokollFehler> {
    if a.skript.is_empty() || a.skript.len() > MAX_SKRIPT || a.skript.contains(&0) {
        return Err(fehler("Skript leer, zu lang oder mit Nullbyte"));
    }
    if !approval_id_gueltig(&a.approval_id) {
        return Err(fehler("approval_id ungueltig"));
    }
    if let Some(g) = &a.grenzen {
        g.pruefen(256)?;
    }
    anfrage(
        id,
        "start",
        ShellArgs {
            job_id: &a.job_id,
            approval_id: &a.approval_id,
            profil: Profil::Shell,
            kopie_id: &a.kopie_id,
            skript_b64: base64_schreiben(&a.skript),
            grenzen: a.grenzen.as_ref(),
            warten: a.warten,
        },
    )
}

/// AP 4: Dateiname einer Kette wie im Broker (`psb_dateiname_gueltig`): 1..`segmente` Segmente
/// `[A-Za-z0-9_][A-Za-z0-9._+-]{0,63}` mit `/`, bis 128 Bytes, kein Segment endet auf `.`, keine
/// Geraetenamen von Windows.
pub fn dateiname_gueltig(name: &str, segmente: usize) -> bool {
    fn geraet(seg: &str) -> bool {
        let stamm = seg
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        matches!(
            stamm.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
        ) || (stamm.len() == 4
            && (stamm.starts_with("com") || stamm.starts_with("lpt"))
            && stamm.as_bytes()[3].is_ascii_digit())
    }
    if name.is_empty() || name.len() > MAX_NAME || !(1..=MAX_NAME_SEGMENTE).contains(&segmente) {
        return false;
    }
    let teile: Vec<&str> = name.split('/').collect();
    teile.len() <= segmente
        && teile.iter().all(|seg| {
            let b = seg.as_bytes();
            !b.is_empty()
                && b.len() <= MAX_NAME_SEGMENT
                && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
                && b[1..]
                    .iter()
                    .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'+' | b'-'))
                && b[b.len() - 1] != b'.'
                && !geraet(seg)
        })
}

/// Endungen fuer Eingaben einer Kette (P-1, wie `psb_endung_eingabe`): nur Quellen und Header. `cc1`
/// sucht DLLs im aktuellen Verzeichnis (Kettenordner) vor `PATH`; `.dll`, `.exe` u. a. sind deshalb
/// als Eingabe verboten.
pub const ENDUNGEN_EINGABE: &[&str] = &[
    ".c", ".h", ".cc", ".cpp", ".cxx", ".hh", ".hpp", ".hxx", ".inc",
];

/// Name einer Eingabedatei (wie `psb_eingabename_gueltig`): [`dateiname_gueltig`], Zwischenordner
/// ohne `.`, Endung aus [`ENDUNGEN_EINGABE`] (Gross-/Kleinschreibung egal).
pub fn eingabename_gueltig(name: &str) -> bool {
    eingabename_mit(name, ENDUNGEN_EINGABE)
}

/// Endungen fuer Eingaben einer Rust-Kette (ADR-046): nur Rust-Quellen.
pub const ENDUNGEN_RUST: &[&str] = &[".rs"];

/// Name einer Eingabedatei der Rust-Kette: Regeln wie [`eingabename_gueltig`], Endung aus
/// [`ENDUNGEN_RUST`].
pub fn eingabename_rust_gueltig(name: &str) -> bool {
    eingabename_mit(name, ENDUNGEN_RUST)
}

fn eingabename_mit(name: &str, endungen: &[&str]) -> bool {
    if !dateiname_gueltig(name, MAX_NAME_SEGMENTE) {
        return false;
    }
    let (ordner, letztes) = name.rsplit_once('/').unwrap_or(("", name));
    let l = letztes.to_ascii_lowercase();
    !ordner.contains('.') && endungen.iter().any(|e| l.len() > e.len() && l.ends_with(e))
}

#[derive(Serialize)]
pub(crate) struct KetteArgs<'a> {
    pub kette_id: &'a JobId,
}

/// Art einer Kette; ohne Angabe im Protokoll ist es eine C-Kette.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum KettenArt {
    Rust,
}

/// `kette_oeffnen` fuer eine Rust-Kette (Broker ab 0.6.0, ADR-046).
#[derive(Serialize)]
pub(crate) struct KetteArtArgs<'a> {
    pub kette_id: &'a JobId,
    pub art: KettenArt,
}

#[derive(Serialize)]
pub(crate) struct DateiSchreibenArgs<'a> {
    pub kette_id: &'a JobId,
    pub name: &'a str,
    pub offset: u64,
    pub daten_b64: &'a str,
}

#[derive(Serialize)]
pub(crate) struct DateiLesenArgs<'a> {
    pub kette_id: &'a JobId,
    pub name: &'a str,
    pub offset: u64,
    pub laenge: u32,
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
    #[serde(rename = "E_MODUS")]
    Modus,
    #[serde(rename = "E_INTEGRITAET")]
    Integritaet,
    #[serde(rename = "E_FREIGABE")]
    Freigabe,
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

/// Modus des Brokers (S3-1, Abschnitt 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modus {
    /// Kein Journal: nur Genesis mit Freigabe.
    OhneJournal,
    /// Journal geprueft, Abgleich mit dem Harness steht aus; der Broker schreibt nichts.
    Abgleich,
    /// Journal und Anker passen nicht zusammen; nur Aufheben oder Neubeginn mit Freigabe.
    Integritaet,
    Bereit,
    Recovery,
}

impl Modus {
    pub fn aus_text(s: &str) -> Option<Self> {
        Some(match s {
            "ohne_journal" => Modus::OhneJournal,
            "abgleich" => Modus::Abgleich,
            "integritaet" => Modus::Integritaet,
            "bereit" => Modus::Bereit,
            "recovery" => Modus::Recovery,
            _ => return None,
        })
    }
    pub fn als_text(self) -> &'static str {
        match self {
            Modus::OhneJournal => "ohne_journal",
            Modus::Abgleich => "abgleich",
            Modus::Integritaet => "integritaet",
            Modus::Bereit => "bereit",
            Modus::Recovery => "recovery",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffenerZustand {
    Gestartet,
    Beendet,
}

/// Grenzen des Profils `shell` aus der Broker-Konfiguration; alle 0, wenn es keine Shell gibt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellGrenzen {
    pub wandzeit_ms: u32,
    pub cpu_ms: u32,
    pub prozesse: u32,
    pub speicher_prozess_mb: u32,
    pub speicher_job_mb: u32,
    pub platte_mb: u32,
    pub ausgabe_kb: u32,
}

/// Zustand des Profils `shell` (ADR-048). Ist es aus, nennt `grund` die Ursache.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellZustand {
    pub verfuegbar: bool,
    pub grund: String,
    pub grenzen: ShellGrenzen,
}

impl ShellZustand {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        let g = &self.grenzen;
        let ok = if self.verfuegbar {
            self.grund.is_empty()
                && ![g.wandzeit_ms, g.cpu_ms, g.prozesse, g.platte_mb].contains(&0)
                && ![g.speicher_prozess_mb, g.speicher_job_mb, g.ausgabe_kb].contains(&0)
                && g.prozesse <= 256
                && g.speicher_job_mb >= g.speicher_prozess_mb
                && g.ausgabe_kb <= MAX_AUSGABE_SHELL / 1024
        } else {
            druckbar(&self.grund, 200) && !self.grund.is_empty() && *g == ShellGrenzen::default()
        };
        if ok {
            Ok(())
        } else {
            Err(fehler("hello.shell ungueltig"))
        }
    }
}

/// Antwort auf `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloErgebnis {
    pub proto: u32,
    pub broker: String,
    pub konfig_sha256: Sha256Hex,
    pub modus: Modus,
    /// 32 Hex-Zeichen oder "-" (kein Journal).
    pub broker_id: String,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_job: Option<JobId>,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_zustand: Option<OffenerZustand>,
    pub befund: Befund,
    pub befund_sha256: Sha256Hex,
    pub shell: ShellZustand,
    pub programme: Vec<Programmname>,
}

impl HelloErgebnis {
    /// Modus-Teil der Antwort (gleich gebaut wie die Antworten der Journal-Operationen).
    pub fn modus_ergebnis(&self) -> ModusErgebnis {
        ModusErgebnis {
            modus: self.modus,
            broker_id: self.broker_id.clone(),
            offener_job: self.offener_job.clone(),
            offener_zustand: self.offener_zustand,
            befund: self.befund.clone(),
            befund_sha256: self.befund_sha256.clone(),
        }
    }
}

/// Antwort auf `abgleich_ende`, `integritaet_melden`, `journal_anlegen`, `integritaet_aufheben`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModusErgebnis {
    pub modus: Modus,
    pub broker_id: String,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_job: Option<JobId>,
    #[serde(default, deserialize_with = "ohne_null")]
    pub offener_zustand: Option<OffenerZustand>,
    pub befund: Befund,
    pub befund_sha256: Sha256Hex,
}

impl ModusErgebnis {
    /// Broker-ID, falls der Broker ein Journal hat.
    pub fn broker_id(&self) -> Option<Hex32> {
        Hex32::neu(&self.broker_id).ok()
    }
}

/// Antwort auf `journal_lesen`: Zeilen ab Nummer `ab` (ohne Zeilenende).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZeilenErgebnis {
    pub ab: u64,
    pub zeilen: Vec<String>,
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
    /// Plattengrenze ueberschritten (SB-5).
    Platte,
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

/// Phase einer Kette in den Antworten (AP 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KettenPhase {
    Bereitstellen,
    Geschlossen,
}

/// Antwort auf `kette_oeffnen` und `kette_schliessen`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KetteErgebnis {
    pub kette_id: JobId,
    pub phase: KettenPhase,
}

/// Antwort auf `datei_schreiben`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeschriebenErgebnis {
    pub kette_id: JobId,
    pub name: String,
    pub groesse: u64,
}

/// Antwort auf `datei_lesen`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateiErgebnis {
    pub kette_id: JobId,
    pub name: String,
    pub offset: u64,
    pub daten_b64: String,
    pub groesse: u64,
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

impl Pruefen for ModusErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        self.befund.pruefen()?;
        let id_ok = self.broker_id == "-" || Hex32::neu(&self.broker_id).is_ok();
        if !id_ok || self.befund.broker_id != self.broker_id {
            return Err(fehler("broker_id ungueltig oder anders als im Befund"));
        }
        if self.befund.zustand != self.modus.als_text() {
            return Err(fehler("befund.zustand passt nicht zum modus"));
        }
        let recovery_felder = self.offener_job.is_some() && self.offener_zustand.is_some();
        let keine_felder = self.offener_job.is_none() && self.offener_zustand.is_none();
        let job_text = self.offener_job.as_ref().map_or("-", JobId::as_str);
        match self.modus {
            Modus::Recovery if !recovery_felder => Err(fehler("recovery ohne offenen Auftrag")),
            Modus::Recovery if self.befund.offener_job != job_text => {
                Err(fehler("befund.offener_job passt nicht"))
            }
            Modus::Recovery => Ok(()),
            _ if !keine_felder => Err(fehler("offener Auftrag ausserhalb von recovery")),
            _ => Ok(()),
        }
    }
}

impl Pruefen for ZeilenErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.ab == 0 || self.zeilen.len() > MAX_ZEILEN_JE_LESEN {
            return Err(fehler("journal_lesen: ab oder Anzahl ungueltig"));
        }
        if self
            .zeilen
            .iter()
            .any(|z| z.is_empty() || z.len() > MAX_JOURNAL_ZEILE || !druckbar(z, MAX_JOURNAL_ZEILE))
        {
            return Err(fehler("journal_lesen: Zeile ungueltig"));
        }
        Ok(())
    }
}

impl Pruefen for HelloErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.proto != VERSION {
            return Err(fehler("hello.proto ist nicht 3"));
        }
        if self.befund.konfig_sha256 != self.konfig_sha256 {
            return Err(fehler("befund.konfig_sha256 passt nicht"));
        }
        self.modus_ergebnis().pruefen()?;
        self.shell.pruefen()?;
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
        Ok(())
    }
}

impl Pruefen for Ergebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if self.ausgabe_gespeichert > MAX_AUSGABE_SHELL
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
        if self.gespeichert > MAX_AUSGABE_SHELL
            || self.offset > self.gespeichert
            || daten.len() > MAX_STUECK as usize
            || self.offset as usize + daten.len() > self.gespeichert as usize
        {
            return Err(fehler("output: Bereich ungueltig"));
        }
        Ok(())
    }
}

impl Pruefen for KetteErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        Ok(())
    }
}

impl Pruefen for GeschriebenErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        if !dateiname_gueltig(&self.name, MAX_NAME_SEGMENTE)
            || self.groesse == 0
            || self.groesse > MAX_DATEI_BYTES
        {
            return Err(fehler("datei_schreiben: Name oder Groesse ungueltig"));
        }
        Ok(())
    }
}

impl Pruefen for DateiErgebnis {
    fn pruefen(&self) -> Result<(), ProtokollFehler> {
        let daten = base64_lesen(&self.daten_b64)?;
        if !dateiname_gueltig(&self.name, 1)
            || self.groesse > MAX_DATEI_BYTES
            || daten.len() > MAX_STUECK as usize
            || self.offset + daten.len() as u64 > self.groesse
        {
            return Err(fehler("datei_lesen: Name oder Bereich ungueltig"));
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
    journal: JournalPos,
    #[serde(default, deserialize_with = "ohne_null")]
    result: Option<T>,
    #[serde(default, deserialize_with = "ohne_null")]
    error: Option<BrokerFehler>,
}

/// Eine gelesene Antwort: Journal-Position und Ergebnis oder Fehler des Brokers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Antwort<T> {
    pub journal: JournalPos,
    pub inhalt: Result<T, BrokerFehler>,
}

/// Liest eine Antwort samt Journal-Position. `Err`, wenn die Antwort psb/3 verletzt.
pub fn antwort_lesen_pos<T: DeserializeOwned + Pruefen>(
    daten: &[u8],
    erwartete_id: u64,
) -> Result<Antwort<T>, ProtokollFehler> {
    if daten.len() < MIN_NACHRICHT || daten.len() > MAX_NACHRICHT {
        return Err(fehler("Antwortlaenge ausserhalb 2..65536"));
    }
    // serde_json duldet Leerraum vor und nach dem Wert; psb/3 nicht.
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
    h.journal.pruefen()?;
    let inhalt = match (h.ok, h.result, h.error) {
        (true, Some(r), None) => {
            if h.id != erwartete_id {
                return Err(fehler("Antwort-id passt nicht zur Anfrage"));
            }
            r.pruefen()?;
            Ok(r)
        }
        (false, None, Some(e)) => {
            e.pruefen()?;
            if h.id != erwartete_id && !(h.id == 0 && e.code.trennt()) {
                return Err(fehler("Fehlerantwort-id passt nicht zur Anfrage"));
            }
            Err(e)
        }
        _ => return Err(fehler("ok, result und error passen nicht zusammen")),
    };
    Ok(Antwort {
        journal: h.journal,
        inhalt,
    })
}

/// Wie [`antwort_lesen_pos`], ohne Journal-Position.
pub fn antwort_lesen<T: DeserializeOwned + Pruefen>(
    daten: &[u8],
    erwartete_id: u64,
) -> Result<Result<T, BrokerFehler>, ProtokollFehler> {
    antwort_lesen_pos(daten, erwartete_id).map(|a| a.inhalt)
}

/// Base64 nach RFC 4648 mit `=` (kanonisch, wie der Broker).
pub fn base64_schreiben(d: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut aus = String::with_capacity(d.len().div_ceil(3) * 4);
    for block in d.chunks(3) {
        let w = (u32::from(block[0]) << 16)
            | (u32::from(*block.get(1).unwrap_or(&0)) << 8)
            | u32::from(*block.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= block.len() {
                aus.push(ABC[((w >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                aus.push('=');
            }
        }
    }
    aus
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
    const KETTE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const BROKER_ID: &str = "0123456789abcdef0123456789abcdef";
    const NONCE: &str = "fedcba9876543210fedcba9876543210";
    const SHA_HALLO: &str = "753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e";

    fn job() -> JobId {
        JobId::neu(JOB).expect("gueltig")
    }

    /// Rust erzeugt fuer jede gueltige Beispielanfrage genau die Bytes der Datei.
    #[test]
    fn anfragen_byte_gleich() {
        let j = job();
        let mut erzeugt = std::collections::BTreeMap::new();
        let hello = HelloArgs {
            proto_min: 3,
            proto_max: 3,
            client: "proxy-sandbox/0.2.0",
            token: TOKEN,
            anker: None,
        };
        erzeugt.insert("hello.json", anfrage(1, "hello", hello));
        let anker = Anker {
            broker_id: Hex32::neu(BROKER_ID).expect("id"),
            n: 7,
            sha256: Sha256Hex::neu(SHA_HALLO).expect("sha"),
        };
        let hello_anker = HelloArgs {
            proto_min: 3,
            proto_max: 3,
            client: "proxy-sandbox/0.2.0",
            token: TOKEN,
            anker: Some(&anker),
        };
        erzeugt.insert("hello_anker.json", anfrage(1, "hello", hello_anker));
        let bindung = Bindung {
            approval_id: "9".into(),
            nonce: Hex32::neu(NONCE).expect("nonce"),
            befund_sha256: Sha256Hex::neu(SHA_HALLO).expect("sha"),
        };
        erzeugt.insert(
            "journal_anlegen.json",
            anfrage(2, "journal_anlegen", &bindung),
        );
        erzeugt.insert(
            "integritaet_aufheben.json",
            anfrage(2, "integritaet_aufheben", &bindung),
        );
        erzeugt.insert(
            "journal_lesen.json",
            anfrage(2, "journal_lesen", JournalLesenArgs { ab: 1 }),
        );
        let sha = Sha256Hex::neu(SHA_HALLO).expect("sha");
        erzeugt.insert(
            "abgleich_ende.json",
            anfrage(2, "abgleich_ende", AbgleichEndeArgs { n: 7, sha256: &sha }),
        );
        erzeugt.insert(
            "integritaet_melden.json",
            anfrage(
                2,
                "integritaet_melden",
                IntegritaetMeldenArgs {
                    befund_sha256: &sha,
                },
            ),
        );
        let mut s = StartAuftrag {
            job_id: j.clone(),
            approval_id: "17".into(),
            programm: Programmname::neu("hallo").expect("ok"),
            argv: vec![],
            grenzen: None,
            warten: Warten::Hauptprozess,
            kette_id: None,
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
            kette_id: None,
        };
        erzeugt.insert("start_voll.json", start_anfrage(2, &voll));
        // ADR-048: Profil shell
        let shell = ShellAuftrag {
            job_id: j.clone(),
            approval_id: "17".into(),
            kopie_id: JobId::neu("cccccccc-dddd-4eee-8fff-000000000000").expect("kopie"),
            skript: b"@echo off\r\necho hallo\r\n".to_vec(),
            grenzen: None,
            warten: Warten::Hauptprozess,
        };
        erzeugt.insert("start_shell.json", shell_anfrage(2, &shell));
        let grenzen = ShellAuftrag {
            approval_id: "task-7:approval.17".into(),
            grenzen: Some(Grenzen {
                wandzeit_ms: Some(600_000),
                cpu_ms: Some(1_200_000),
                prozesse: Some(256),
                speicher_prozess_mb: Some(2048),
                speicher_job_mb: Some(4096),
            }),
            warten: Warten::Job,
            ..shell.clone()
        };
        erzeugt.insert("start_shell_grenzen.json", shell_anfrage(2, &grenzen));
        for skript in [Vec::new(), vec![b'a'; MAX_SKRIPT + 1], b"a\0b".to_vec()] {
            assert!(shell_anfrage(
                2,
                &ShellAuftrag {
                    skript,
                    ..shell.clone()
                }
            )
            .is_err());
        }
        assert!(start_anfrage(
            2,
            &StartAuftrag {
                grenzen: grenzen.grenzen.clone(),
                ..voll.clone()
            }
        )
        .is_err());
        erzeugt.insert(
            "output_spaet.json",
            anfrage(
                2,
                "output",
                OutputArgs {
                    job_id: &j,
                    offset: 1_048_576,
                    laenge: 1,
                },
            ),
        );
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
                    approval_id: &bindung.approval_id,
                    nonce: &bindung.nonce,
                    befund_sha256: &bindung.befund_sha256,
                },
            ),
        );
        // AP 4: Kette
        let kette = JobId::neu(KETTE).expect("kette");
        let schritt = StartAuftrag {
            job_id: j.clone(),
            approval_id: "17".into(),
            programm: Programmname::neu("cc1").expect("ok"),
            argv: ["-quiet", "a.c", "-o", "a.s"]
                .iter()
                .map(|x| x.to_string())
                .collect(),
            grenzen: None,
            warten: Warten::Hauptprozess,
            kette_id: Some(kette.clone()),
        };
        erzeugt.insert("start_kette.json", start_anfrage(2, &schritt));
        erzeugt.insert(
            "kette_oeffnen.json",
            anfrage(2, "kette_oeffnen", KetteArgs { kette_id: &kette }),
        );
        erzeugt.insert(
            "kette_schliessen.json",
            anfrage(2, "kette_schliessen", KetteArgs { kette_id: &kette }),
        );
        erzeugt.insert(
            "datei_schreiben.json",
            anfrage(
                2,
                "datei_schreiben",
                DateiSchreibenArgs {
                    kette_id: &kette,
                    name: "src/a.c",
                    offset: 0,
                    daten_b64: "SGFsbG8=",
                },
            ),
        );
        erzeugt.insert(
            "datei_lesen.json",
            anfrage(
                2,
                "datei_lesen",
                DateiLesenArgs {
                    kette_id: &kette,
                    name: "a.o",
                    offset: 0,
                    laenge: 32768,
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

    /// Dasselbe fuer die Rust-Kette (Broker ab 0.6.0, ADR-046): eigener Ordner, eigene Erzeuger.
    #[test]
    fn anfragen_der_rust_kette_byte_gleich() {
        let kette = JobId::neu(KETTE).expect("kette");
        let rustc = StartAuftrag {
            job_id: job(),
            approval_id: "17".into(),
            programm: Programmname::neu("rustc").expect("ok"),
            argv: [
                "--crate-name",
                "proxy_index",
                "--edition=2021",
                "crates/proxy-index/src/lib.rs",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect(),
            grenzen: None,
            warten: Warten::Hauptprozess,
            kette_id: Some(kette.clone()),
        };
        let u = RustUmgebung::neu("crates/proxy-index", "0.1.0").expect("Werte");
        let grenze = RustUmgebung::neu(&"a".repeat(128), "1.2.3-rc.1+Build_7").expect("Werte");
        let erzeugt = std::collections::BTreeMap::from([
            (
                "datei_schreiben.json",
                anfrage(
                    2,
                    "datei_schreiben",
                    DateiSchreibenArgs {
                        kette_id: &kette,
                        name: "crates/proxy-index/src/lib.rs",
                        offset: 0,
                        daten_b64: "SGFsbG8=",
                    },
                ),
            ),
            (
                "kette_oeffnen.json",
                anfrage(
                    2,
                    "kette_oeffnen",
                    KetteArtArgs {
                        kette_id: &kette,
                        art: KettenArt::Rust,
                    },
                ),
            ),
            ("start.json", start_anfrage_rust(2, &rustc, None)),
            (
                "start_umgebung.json",
                start_anfrage_rust(2, &rustc, Some(&u)),
            ),
            (
                "start_umgebung_grenze.json",
                start_anfrage_rust(2, &rustc, Some(&grenze)),
            ),
        ]);
        let dateien = dateien("anfragen/gueltig_rust");
        assert_eq!(
            dateien.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            erzeugt.keys().copied().collect::<Vec<_>>(),
            "jede Datei hat einen Erzeuger"
        );
        for (name, soll) in dateien {
            let ist = erzeugt[name.as_str()].as_ref().expect("serialisierbar");
            assert_eq!(
                String::from_utf8_lossy(ist),
                String::from_utf8_lossy(&soll),
                "{name}"
            );
        }
    }

    /// Dieselben Regeln wie im Broker (`psb_umgebungswert_gueltig`, `psb_eingabename_art`).
    #[test]
    fn werte_und_namen_der_rust_kette() {
        for gut in [
            "0.1.0",
            "1.2.3-rc.1+Build_7",
            "crates/proxy-index",
            ".",
            "a",
            "a.b/c.d",
        ] {
            assert!(RustUmgebung::neu(gut, "1").is_ok(), "{gut:?}");
            assert!(RustUmgebung::neu("a", gut).is_ok(), "{gut:?}");
        }
        let lang = "a".repeat(129);
        for schlecht in [
            "",
            "..",
            "a/..",
            "../a",
            "1..2",
            "/",
            "/a",
            "//server/x",
            "C:",
            "C:/x",
            "a\\b",
            "a b",
            "a=b",
            "a;b",
            "%A%",
            "a\"b",
            "a\nb",
            "a\0b",
            "\u{e4}",
            &lang,
        ] {
            assert!(RustUmgebung::neu(schlecht, "1").is_err(), "{schlecht:?}");
            assert!(RustUmgebung::neu("a", schlecht).is_err(), "{schlecht:?}");
        }
        for gut in ["lib.rs", "crates/a/src/lib.rs", "X.RS"] {
            assert!(eingabename_rust_gueltig(gut), "{gut}");
            assert!(!eingabename_gueltig(gut), "{gut}");
        }
        for schlecht in [
            "a.c",
            "a.h",
            "a.o",
            "liba.rmeta",
            "liba.rlib",
            "a.dll",
            "a.rs.dll",
            "Cargo.toml",
            "x.dll/a.rs",
            "../a.rs",
            "a/b/c/d/e.rs",
            "NUL.rs",
            ".rs",
            "rs",
        ] {
            assert!(!eingabename_rust_gueltig(schlecht), "{schlecht}");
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
            "abgleich_ende" | "integritaet_melden" => {
                antwort_lesen::<ModusErgebnis>(d, id(3)).map(|_| ())
            }
            "journal_lesen" => antwort_lesen::<ZeilenErgebnis>(d, id(2)).map(|_| ()),
            "kette_oeffnen" | "kette_schliessen" => {
                antwort_lesen::<KetteErgebnis>(d, id(2)).map(|_| ())
            }
            "datei_schreiben" => antwort_lesen::<GeschriebenErgebnis>(d, id(2)).map(|_| ()),
            "datei_lesen" => antwort_lesen::<DateiErgebnis>(d, id(2)).map(|_| ()),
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
        let busy0 = br#"{"v":3,"id":0,"ok":false,"journal":{"n":0,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"error":{"code":"BUSY","detail":"","win32":0}}"#;
        assert!(antwort_lesen::<ZustandErgebnis>(busy0, 2).is_err());
        let schema0 = br#"{"v":3,"id":0,"ok":false,"journal":{"n":0,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"error":{"code":"E_SCHEMA","detail":"","win32":0}}"#;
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
        let nul = br#"{"v":3,"id":2,"ok":false,"journal":{"n":0,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"error":{"code":"BUSY","detail":"a\u0000","win32":0}}"#;
        assert!(antwort_lesen::<ZustandErgebnis>(nul, 2).is_err());
    }

    #[test]
    fn befund_text_und_position() {
        let d =
            std::fs::read(beispiele().join("antworten/gueltig/hello__bereit.json")).expect("Datei");
        let a = antwort_lesen_pos::<HelloErgebnis>(&d, 1).expect("gueltig");
        let h = a.inhalt.expect("ok");
        assert_eq!(a.journal.n, 7);
        let t = h.befund.text();
        assert!(t.starts_with("psb-befund/2\nzustand=bereit\ngrund=-\n"));
        assert!(t.ends_with("anker_n=6\nanker_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\noffener_job=-\n"));
        assert_eq!(t.lines().count(), 12);
        // n = 0 nur mit Null-Hash und umgekehrt
        let falsch = String::from_utf8(d).expect("utf8").replacen(
            "\"journal\":{\"n\":7",
            "\"journal\":{\"n\":0",
            1,
        );
        assert!(antwort_lesen_pos::<HelloErgebnis>(falsch.as_bytes(), 1).is_err());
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
            argv: vec!["a".into(); 129],
            grenzen: None,
            warten: Warten::Job,
            kette_id: None,
        };
        assert!(start_anfrage(2, &s).is_err());
        s.argv = vec!["a".into(); 128];
        assert!(start_anfrage(2, &s).is_ok());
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

    #[test]
    fn base64_hin_und_zurueck() {
        for (ein, aus) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64_schreiben(ein.as_bytes()), aus);
            assert_eq!(base64_lesen(aus).expect("gueltig"), ein.as_bytes());
        }
        let alle: Vec<u8> = (0..=255u8).collect();
        assert_eq!(base64_lesen(&base64_schreiben(&alle)).expect("ok"), alle);
    }

    #[test]
    fn eingabenamen_wie_broker() {
        for n in ["a.c", "src/inc/x.HPP", "x.inc", "y.cpp"] {
            assert!(eingabename_gueltig(n), "{n}");
        }
        for n in [
            "zlib1.dll",
            "ZLIB1.DLL",
            "cc1.exe",
            "cc1.exe.local",
            "a.c.dll",
            "a.s",
            "a.o",
            "Makefile",
            "x.dll/a.c",
            "v1.2/a.c",
            "c",
            "../a.c",
        ] {
            assert!(!eingabename_gueltig(n), "{n}");
        }
    }

    #[test]
    fn dateinamen_wie_broker() {
        for ok in [
            "a.c",
            "src/inc/x_y-1.h",
            "console.c",
            "a+b.cpp",
            "_x",
            "a/b/c/d",
        ] {
            assert!(dateiname_gueltig(ok, 4), "{ok}");
        }
        for nein in [
            "",
            "../a.c",
            "a/../b",
            ".a",
            "a.",
            "a//b",
            "a/",
            "/a",
            "c:a",
            "a\\b",
            "NUL",
            "con.txt",
            "Com7.c",
            "lpt1",
            "a b",
            "a.c:x",
            "a/b/c/d/e",
        ] {
            assert!(!dateiname_gueltig(nein, 4), "{nein}");
        }
        assert!(!dateiname_gueltig("src/a.c", 1));
        assert!(!dateiname_gueltig(&"a".repeat(65), 4));
        assert!(dateiname_gueltig(&"a".repeat(64), 4));
    }
}
