//! Profildatei des Resource Manager (AP 4.G, D-G3): GPUs, Profile mit ihren Modellservern,
//! Routing von Rolle zu Stufe und von Stufe zu Profil. Die Datei liegt außerhalb des
//! Repositorys; gelesen wird sie vom Aufrufer mit `proxy_sandbox::ablage::geschuetzt_lesen`.
//!
//! ```toml
//! format = 1
//! vram_anteil_prozent = 90          # optional, Standard 90
//!
//! [[gpu]]
//! nr = 0
//! speicher_mib = 16303
//!
//! [[profil]]
//! name = "tief"
//!
//! [[profil.server]]
//! name = "k1"
//! stufen = ["S1", "S2", "S3"]
//! engine = "llama.cpp"
//! url = "http://127.0.0.1:8080"
//! modell_alias = "k1"
//! modell_datei = "/opt/k1/modelle/m.gguf"
//! modell_sha256 = "<64 Hex-Zeichen>"
//! kontext = 32768                   # Tokens je Slot
//! slots = 1
//! vram_mib = [12754]                # je GPU, Index = nr
//! server_args = ["--fit", "off"]    # optional, Allowlist
//! api_key_env = "PROXY_MODELL_SCHLUESSEL"   # optional
//!
//! [routing]
//! standard_stufe = "S2"
//! stufen = { S1 = "tief", S2 = "tief", S3 = "tief" }
//! rollen = { coder = "S2" }
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::server::{self, Adresse, Server};

/// Unterstütztes Format der Profildatei.
pub const FORMAT: i64 = 1;
/// Größte Profildatei in Bytes (für `geschuetzt_lesen`).
pub const MAX_BYTES: u64 = 64 * 1024;
/// Anteil des Grafikspeichers, den ein Profil höchstens belegen darf, wenn die Datei keinen nennt.
pub const VRAM_ANTEIL_STANDARD: u32 = 90;
/// Grenzen für Kontext (Tokens je Slot) und Slots je Server.
pub const KONTEXT_MIN: u32 = 1_024;
pub const KONTEXT_MAX: u32 = 1_048_576;
pub const SLOTS_MAX: u32 = 16;

/// Stufe nach `AP4_RESSOURCENOPTIMIERUNG.md` 3.1, soweit ein Modell nötig ist. S0
/// (deterministische Werkzeuge) braucht kein Modell; S4 (Cloud) wird nie automatisch geroutet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stufe {
    S1,
    S2,
    S3,
}

impl Stufe {
    pub const ALLE: [Stufe; 3] = [Stufe::S1, Stufe::S2, Stufe::S3];

    pub fn als_str(self) -> &'static str {
        match self {
            Stufe::S1 => "S1",
            Stufe::S2 => "S2",
            Stufe::S3 => "S3",
        }
    }

    pub fn lesen(s: &str) -> Result<Self, String> {
        match s {
            "S1" => Ok(Stufe::S1),
            "S2" => Ok(Stufe::S2),
            "S3" => Ok(Stufe::S3),
            "S0" => Err("stage S0 means deterministic tools and needs no model server".into()),
            "S4" => Err("stage S4 (cloud) is never routed automatically".into()),
            _ => Err(format!("unknown stage {s:?} (S1, S2 or S3)")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub nr: u32,
    pub name: Option<String>,
    pub speicher_mib: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profil {
    pub name: String,
    pub server: Vec<Server>,
}

impl Profil {
    /// Der Server dieses Profils für `stufe` (höchstens einer, siehe Prüfung).
    pub fn server_fuer(&self, stufe: Stufe) -> Option<&Server> {
        self.server.iter().find(|s| s.stufen.contains(&stufe))
    }

    /// Eingetragener Bedarf aller Server dieses Profils auf GPU `nr` in MiB.
    pub fn vram_bedarf_mib(&self, nr: u32) -> u64 {
        self.server
            .iter()
            .filter_map(|s| s.vram_mib.get(nr as usize))
            .map(|m| u64::from(*m))
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routing {
    /// Stufe, wenn weder eine Regel noch der Entscheider eine nennt.
    pub standard_stufe: Stufe,
    /// Stufe → Name des Profils.
    pub stufen: BTreeMap<Stufe, String>,
    /// Rolle (bzw. Aufgabentyp) → Stufe.
    pub rollen: BTreeMap<String, Stufe>,
}

/// Geprüfte Profildatei. Entsteht nur über [`Profile::aus_toml`]; die Felder sind deshalb privat
/// und das Routing kann sich darauf verlassen, dass jede geroutete Stufe ein Profil mit einem
/// Server für diese Stufe hat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    gpus: Vec<Gpu>,
    vram_anteil_prozent: u32,
    profile: Vec<Profil>,
    routing: Routing,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfilFehler {
    #[error("NOT_SUPPORTED: {0}")]
    NichtUnterstuetzt(String),
    #[error("profile file is not valid TOML: {0}")]
    Toml(String),
    #[error("profile file is invalid: {}", .0.join("; "))]
    Ungueltig(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DateiRoh {
    #[allow(dead_code)]
    format: i64,
    vram_anteil_prozent: Option<u32>,
    gpu: Vec<GpuRoh>,
    profil: Vec<ProfilRoh>,
    routing: RoutingRoh,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GpuRoh {
    nr: u32,
    name: Option<String>,
    speicher_mib: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfilRoh {
    name: String,
    server: Vec<ServerRoh>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerRoh {
    name: String,
    stufen: Vec<String>,
    engine: String,
    url: String,
    modell_alias: String,
    modell_datei: String,
    modell_sha256: String,
    kontext: u32,
    slots: u32,
    vram_mib: Vec<u32>,
    #[serde(default)]
    server_programm: Option<String>,
    #[serde(default)]
    server_args: Vec<String>,
    #[serde(default)]
    api_key_env: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoutingRoh {
    standard_stufe: String,
    stufen: BTreeMap<String, String>,
    #[serde(default)]
    rollen: BTreeMap<String, String>,
}

/// Name aus `[a-z][a-z0-9_-]{0,31}` (Profile, Server, Rollen).
fn name_ok(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn alias_ok(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c))
}

fn sha256_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Umgebungsvariable `[A-Z_][A-Z0-9_]{0,63}`, nicht `GOOSE_*` (die entfernt der Launcher).
fn env_ok(s: &str) -> Result<(), String> {
    let b = s.as_bytes();
    let form = (1..=64).contains(&b.len())
        && (b[0].is_ascii_uppercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_');
    if !form {
        return Err(format!(
            "api_key_env {s:?}: name of an environment variable (A-Z, 0-9, _)"
        ));
    }
    if s.starts_with("GOOSE_") {
        return Err(format!(
            "api_key_env {s:?}: GOOSE_* variables are removed before Goose starts"
        ));
    }
    Ok(())
}

impl Profile {
    /// Liest und prüft eine Profildatei. Prüft alles, was ohne laufenden Server geht: Format,
    /// Loopback-Adressen (RM-1), Pfade, Hashes, Kontext, Slots, `server_args` (Allowlist),
    /// VRAM-Budget je Profil und GPU (RM-3) und die Routing-Tabelle. Nennt alle Fehler.
    pub fn aus_toml(text: &str) -> Result<Self, ProfilFehler> {
        let tabelle: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| ProfilFehler::Toml(e.message().to_owned()))?;
        match tabelle.get("format") {
            Some(toml::Value::Integer(FORMAT)) => {}
            Some(toml::Value::Integer(n)) => {
                return Err(ProfilFehler::NichtUnterstuetzt(format!(
                    "profile file format {n} (supported: {FORMAT})"
                )))
            }
            _ => {
                return Err(ProfilFehler::Ungueltig(vec![
                    "format must be the whole number 1".into(),
                ]))
            }
        }
        let roh: DateiRoh = toml::Value::Table(tabelle)
            .try_into()
            .map_err(|e: toml::de::Error| ProfilFehler::Ungueltig(vec![e.message().to_owned()]))?;
        let mut f = Vec::new();
        let p = pruefen(roh, &mut f);
        if f.is_empty() {
            Ok(p)
        } else {
            Err(ProfilFehler::Ungueltig(f))
        }
    }

    pub fn profil(&self, name: &str) -> Option<&Profil> {
        self.profile.iter().find(|p| p.name == name)
    }

    pub fn profile(&self) -> &[Profil] {
        &self.profile
    }

    pub fn gpus(&self) -> &[Gpu] {
        &self.gpus
    }

    pub fn vram_anteil_prozent(&self) -> u32 {
        self.vram_anteil_prozent
    }

    pub fn routing(&self) -> &Routing {
        &self.routing
    }

    /// Grenze für GPU `g` in MiB: `speicher_mib × vram_anteil_prozent / 100`, abgerundet.
    pub fn vram_grenze_mib(&self, g: &Gpu) -> u64 {
        u64::from(g.speicher_mib) * u64::from(self.vram_anteil_prozent) / 100
    }
}

fn pruefen(roh: DateiRoh, f: &mut Vec<String>) -> Profile {
    let vram_anteil_prozent = roh.vram_anteil_prozent.unwrap_or(VRAM_ANTEIL_STANDARD);
    if !(1..=100).contains(&vram_anteil_prozent) {
        f.push(format!(
            "vram_anteil_prozent {vram_anteil_prozent}: between 1 and 100"
        ));
    }

    // GPUs: Nummern 0..n-1 in dieser Reihenfolge, damit vram_mib[i] eindeutig zu GPU i gehört.
    if roh.gpu.is_empty() {
        f.push("at least one [[gpu]] is required".into());
    }
    let gpus: Vec<Gpu> = roh
        .gpu
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            if g.nr as usize != i {
                f.push(format!(
                    "gpu number {} at position {i}: numbers must be 0, 1, … in order",
                    g.nr
                ));
            }
            if g.speicher_mib == 0 {
                f.push(format!("gpu {}: speicher_mib must be greater than 0", g.nr));
            }
            Gpu {
                nr: g.nr,
                name: g.name,
                speicher_mib: g.speicher_mib,
            }
        })
        .collect();

    if roh.profil.is_empty() {
        f.push("at least one [[profil]] is required".into());
    }
    let mut profile: Vec<Profil> = Vec::new();
    for p in roh.profil {
        if !name_ok(&p.name) {
            f.push(format!(
                "profile name {:?}: a-z, 0-9, _ and -, starting with a letter, at most 32",
                p.name
            ));
        }
        if profile.iter().any(|q| q.name == p.name) {
            f.push(format!("profile {:?} given twice", p.name));
        }
        if p.server.is_empty() {
            f.push(format!(
                "profile {}: at least one [[profil.server]]",
                p.name
            ));
        }
        let server: Vec<Server> = p
            .server
            .into_iter()
            .map(|s| server_pruefen(&p.name, s, gpus.len(), f))
            .collect();
        for (i, s) in server.iter().enumerate() {
            let frueher = &server[..i];
            if frueher.iter().any(|t| t.name == s.name) {
                f.push(format!(
                    "profile {}: server {:?} given twice",
                    p.name, s.name
                ));
            }
            if frueher.iter().any(|t| t.adresse.port == s.adresse.port) {
                f.push(format!(
                    "profile {}: port {} used by two servers",
                    p.name, s.adresse.port
                ));
            }
            for st in &s.stufen {
                if frueher.iter().any(|t| t.stufen.contains(st)) {
                    f.push(format!(
                        "profile {}: stage {} served by two servers",
                        p.name,
                        st.als_str()
                    ));
                }
            }
        }
        let profil = Profil {
            name: p.name,
            server,
        };
        // RM-3: VRAM-Budget je GPU
        for g in &gpus {
            let bedarf = profil.vram_bedarf_mib(g.nr);
            let grenze = u64::from(g.speicher_mib) * u64::from(vram_anteil_prozent) / 100;
            if bedarf > grenze {
                f.push(format!(
                    "profile {}: GPU {} needs {bedarf} MiB, limit {grenze} MiB \
                     ({vram_anteil_prozent} % of {} MiB)",
                    profil.name, g.nr, g.speicher_mib
                ));
            }
        }
        profile.push(profil);
    }

    let routing = routing_pruefen(roh.routing, &profile, f);
    Profile {
        gpus,
        vram_anteil_prozent,
        profile,
        routing,
    }
}

fn server_pruefen(profil: &str, s: ServerRoh, gpus: usize, f: &mut Vec<String>) -> Server {
    let wo = format!("profile {profil}, server {}", s.name);
    let mut fehler = |t: String| f.push(format!("{wo}: {t}"));
    if !name_ok(&s.name) {
        fehler(format!(
            "name {:?}: a-z, 0-9, _ and -, starting with a letter, at most 32",
            s.name
        ));
    }
    let mut stufen = Vec::new();
    for st in &s.stufen {
        match Stufe::lesen(st) {
            Ok(x) if stufen.contains(&x) => fehler(format!("stage {st} given twice")),
            Ok(x) => stufen.push(x),
            Err(e) => fehler(e),
        }
    }
    if s.stufen.is_empty() {
        fehler("stufen: at least one stage".into());
    }
    if !server::ENGINES.contains(&s.engine.as_str()) {
        fehler(format!(
            "engine {:?} is not supported in format {FORMAT} (supported: {})",
            s.engine,
            server::ENGINES.join(", ")
        ));
    }
    let adresse = Adresse::lesen(&s.url).unwrap_or_else(|e| {
        fehler(e);
        Adresse { v6: false, port: 0 }
    });
    if !alias_ok(&s.modell_alias) {
        fehler(format!(
            "modell_alias {:?}: letters, digits and . _ : -, at most 64",
            s.modell_alias
        ));
    }
    if let Err(e) = server::lokaler_pfad("modell_datei", &s.modell_datei) {
        fehler(e);
    }
    if !sha256_ok(&s.modell_sha256) {
        fehler("modell_sha256: 64 lowercase hex characters".into());
    }
    if !(KONTEXT_MIN..=KONTEXT_MAX).contains(&s.kontext) {
        fehler(format!(
            "kontext {}: tokens per slot, between {KONTEXT_MIN} and {KONTEXT_MAX}",
            s.kontext
        ));
    }
    if !(1..=SLOTS_MAX).contains(&s.slots) {
        fehler(format!("slots {}: between 1 and {SLOTS_MAX}", s.slots));
    }
    if s.vram_mib.len() != gpus {
        fehler(format!(
            "vram_mib needs one value per GPU ({gpus}), found {}",
            s.vram_mib.len()
        ));
    }
    if let Some(p) = &s.server_programm {
        if let Err(e) = server::lokaler_pfad("server_programm", p) {
            fehler(e);
        }
    }
    if let Err(e) = server::args_pruefen(&s.server_args) {
        fehler(e);
    }
    if let Some(e) = &s.api_key_env {
        if let Err(t) = env_ok(e) {
            fehler(t);
        }
    }
    Server {
        name: s.name,
        stufen,
        engine: s.engine,
        adresse,
        modell_alias: s.modell_alias,
        modell_datei: s.modell_datei,
        modell_sha256: s.modell_sha256,
        kontext: s.kontext,
        slots: s.slots,
        vram_mib: s.vram_mib,
        server_programm: s.server_programm,
        server_args: s.server_args,
        api_key_env: s.api_key_env,
    }
}

fn routing_pruefen(r: RoutingRoh, profile: &[Profil], f: &mut Vec<String>) -> Routing {
    let standard_stufe = Stufe::lesen(&r.standard_stufe).unwrap_or_else(|e| {
        f.push(format!("routing.standard_stufe: {e}"));
        Stufe::S2
    });
    let mut stufen = BTreeMap::new();
    for (st, name) in r.stufen {
        match Stufe::lesen(&st) {
            Ok(x) => {
                match profile.iter().find(|p| p.name == name) {
                    None => f.push(format!(
                        "routing.stufen.{st}: profile {name:?} does not exist"
                    )),
                    Some(p) if p.server_fuer(x).is_none() => f.push(format!(
                        "routing.stufen.{st}: profile {name} has no server for {st}"
                    )),
                    Some(_) => {}
                }
                stufen.insert(x, name);
            }
            Err(e) => f.push(format!("routing.stufen: {e}")),
        }
    }
    if !stufen.contains_key(&standard_stufe) {
        f.push(format!(
            "routing.standard_stufe {} has no profile in routing.stufen",
            standard_stufe.als_str()
        ));
    }
    let mut rollen = BTreeMap::new();
    for (rolle, st) in r.rollen {
        if !name_ok(&rolle) {
            f.push(format!(
                "routing.rollen: role {rolle:?}: a-z, 0-9, _ and -, starting with a letter, at most 32"
            ));
        }
        match Stufe::lesen(&st) {
            Ok(x) => {
                if !stufen.contains_key(&x) {
                    f.push(format!(
                        "routing.rollen.{rolle}: stage {st} has no profile in routing.stufen"
                    ));
                }
                rollen.insert(rolle, x);
            }
            Err(e) => f.push(format!("routing.rollen.{rolle}: {e}")),
        }
    }
    Routing {
        standard_stufe,
        stufen,
        rollen,
    }
}
