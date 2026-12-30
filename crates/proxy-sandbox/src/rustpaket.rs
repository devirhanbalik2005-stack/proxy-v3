//! T-1b Schritt 2 (ADR-047): das **Rust-Paket**, die fremden Pakete eines Projekts, von der CI einmal
//! vorab übersetzt (`rustprobe/paket.py`, Versionen aus `Cargo.lock`).
//!
//! `cargo` und Bauskripte laufen beim Prüfen nie. Damit `rustc` trotzdem `serde` und andere Pakete
//! findet, liegen ihre Metadaten (`.rmeta`) und Makros fertig in einem Ordner neben der Toolchain:
//! `<rust-ordner>/rust-pakete/<sha256>/`. Der Container darf dort nur lesen, wie in der Toolchain.
//!
//! - **Der Name des Ordners ist der Hash seiner Liste** ([`LISTE`]), und denselben Hash nennt der
//!   freigegebene Prüfplan. Die Liste nennt jede Datei mit SHA-256.
//! - [`oeffnen`] prüft vor jeder Kette alles: Liste, jede Datei, und dass nichts Weiteres im Ordner
//!   liegt. Makros sind Programmcode, den `rustc` lädt; eine ausgetauschte oder zusätzliche Datei hält
//!   die Kette an, bevor etwas startet.
//! - [`Paketliste::finden`] vergleicht, was eine `Cargo.toml` verlangt, mit dem, was da ist. Eine andere
//!   Version oder eine fehlende Zusatzfunktion ist kein Fehler im Quelltext: Das Paket gilt dann als
//!   nicht geprüft.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::protokoll::{hex, Sha256Hex};

/// Datei mit der Liste im Ordner eines Rust-Pakets.
pub const LISTE: &str = "rust-paket.json";
/// Ordner der Rust-Pakete im Rust-Ordner.
pub const ORDNER: &str = "rust-pakete";
/// Version der Liste.
pub const LISTE_VERSION: u32 = 1;
const MAX_LISTE_BYTES: u64 = 1024 * 1024;
const MAX_DATEIEN: usize = 2048;

/// Der Rust-Ordner, wie ihn der Broker kennt: die Toolchain mit `bin/rustc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustOrt {
    ordner: String,
    windows: bool,
}

impl RustOrt {
    /// Aus dem Pfad des Compilers: `<rust-ordner>/bin/rustc` oder `...\bin\rustc.exe`.
    pub fn aus_rustc(rustc: &str) -> Result<RustOrt, String> {
        let trenner = ['/', '\\'];
        let teile = rustc.rsplit_once(trenner).and_then(|(o, datei)| {
            o.rsplit_once(trenner)
                .map(|(basis, bin)| (basis, bin, datei))
        });
        let Some((basis, bin, datei)) = teile else {
            return Err(format!(
                "programm.rustc {rustc:?} ist kein vollstaendiger Pfad"
            ));
        };
        let windows = datei.eq_ignore_ascii_case("rustc.exe");
        if basis.is_empty() || !bin.eq_ignore_ascii_case("bin") || !(windows || datei == "rustc") {
            return Err(format!(
                "programm.rustc {rustc:?} liegt nicht als bin/rustc in einem Rust-Ordner"
            ));
        }
        Ok(RustOrt {
            ordner: basis.to_owned(),
            windows,
        })
    }

    /// Aus der Konfiguration des Brokers (`programm.rustc`). `konfig_sha256` nennt der Broker in
    /// `hello`: Gelesen wird damit genau die Datei, mit der er läuft. `None`: ohne `rustc`.
    pub fn aus_konfig(inhalt: &[u8], konfig_sha256: &str) -> Result<Option<RustOrt>, String> {
        if Sha256Hex::von_bytes(inhalt).as_str() != konfig_sha256 {
            return Err("Broker-Konfiguration seit dem Start des Brokers geaendert".into());
        }
        let text = std::str::from_utf8(inhalt)
            .map_err(|_| "Broker-Konfiguration ist kein UTF-8".to_owned())?;
        text.lines()
            .filter_map(|z| z.split_once('='))
            .find(|(name, _)| name.trim() == "programm.rustc")
            .map(|(_, pfad)| RustOrt::aus_rustc(pfad.trim()))
            .transpose()
    }

    /// Der Rust-Ordner als Text für `--sysroot`.
    pub fn ordner(&self) -> &str {
        &self.ordner
    }

    /// Übersetzt dieses `rustc` für Windows?
    pub fn windows(&self) -> bool {
        self.windows
    }

    /// Ordner des Rust-Pakets mit diesem Hash, als Text für `rustc`.
    pub fn paketordner(&self, sha256: &str) -> String {
        let t = if self.windows { '\\' } else { '/' };
        format!("{}{t}{ORDNER}{t}{sha256}", self.ordner)
    }
}

/// Eine Datei des Rust-Pakets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paketdatei {
    pub name: String,
    pub groesse: u64,
    pub sha256: String,
}

/// Ein fremdes Paket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fremdpaket {
    /// Name in `Cargo.toml` (`windows-sys`).
    pub name: String,
    pub version: String,
    /// Name im Quelltext (`windows_sys`).
    pub krate: String,
    /// Eingeschaltete Zusatzfunktionen.
    pub features: Vec<String>,
    /// Die Zusatzfunktionen der Vorgabe sind eingeschaltet, oder das Paket hat keine Vorgabe.
    pub vorgabe: bool,
    /// Lizenz nach den Angaben des Pakets.
    pub lizenz: String,
    /// Datei für `--extern`.
    pub datei: String,
}

/// Die Liste eines Rust-Pakets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paketliste {
    pub version: u32,
    /// `release`, `commit-hash` und `host` aus `rustc -vV`: Nur dieser Compiler kann die Dateien lesen.
    pub rustc: String,
    pub commit: String,
    pub ziel: String,
    pub dateien: Vec<Paketdatei>,
    pub pakete: Vec<Fremdpaket>,
}

/// Ein geprüftes Rust-Paket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustPaket {
    pub ordner: String,
    pub liste: Paketliste,
}

/// Ein Name ohne Ordner, wie Cargo ihn vergibt (`libserde-0123456789abcdef.rmeta`, für Makros
/// `.dll`, `.so` oder `.dylib`).
fn dateiname_gueltig(n: &str) -> bool {
    let Some((stamm, endung)) = n.rsplit_once('.') else {
        return false;
    };
    n.len() <= 200
        && matches!(endung, "rmeta" | "dll" | "so" | "dylib")
        && !stamm.is_empty()
        && stamm
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn hash_der_datei(pfad: &Path) -> Result<(u64, Sha256Hex), String> {
    let mut f = std::fs::File::open(pfad).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut puffer = vec![0u8; 256 * 1024];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut puffer).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        n += k as u64;
        h.update(&puffer[..k]);
    }
    let h = Sha256Hex::neu(&hex(&h.finalize())).map_err(|e| e.to_string())?;
    Ok((n, h))
}

/// Eine reguläre Datei, kein Link.
fn regulaer(pfad: &Path) -> Result<(), String> {
    let md = std::fs::symlink_metadata(pfad).map_err(|e| e.to_string())?;
    if md.file_type().is_symlink() || !md.is_file() {
        return Err("ist ein Link oder keine Datei".into());
    }
    Ok(())
}

/// Öffnet das Rust-Paket mit dem Hash `sha256` und prüft es vollständig (siehe Modul).
pub fn oeffnen(ort: &RustOrt, sha256: &str) -> Result<RustPaket, String> {
    Sha256Hex::neu(sha256).map_err(|_| "Hash des Rust-Pakets ungueltig".to_owned())?;
    let ordner = ort.paketordner(sha256);
    let basis = PathBuf::from(&ordner);
    let was = |t: String| format!("Rust-Paket {sha256}: {t}");
    let md = std::fs::symlink_metadata(&basis)
        .map_err(|e| was(format!("Ordner {ordner} nicht lesbar ({e})")))?;
    if md.file_type().is_symlink() || !md.is_dir() {
        return Err(was(format!("{ordner} ist ein Link oder kein Ordner")));
    }
    let listenpfad = basis.join(LISTE);
    regulaer(&listenpfad).map_err(|e| was(format!("{LISTE} {e}")))?;
    let mut text = Vec::new();
    std::fs::File::open(&listenpfad)
        .and_then(|f| f.take(MAX_LISTE_BYTES + 1).read_to_end(&mut text))
        .map_err(|e| was(format!("{LISTE}: {e}")))?;
    if Sha256Hex::von_bytes(&text).as_str() != sha256 {
        return Err(was(format!(
            "{LISTE} hat einen anderen Hash als der Pruefplan"
        )));
    }
    let liste: Paketliste =
        serde_json::from_slice(&text).map_err(|e| was(format!("{LISTE} ungueltig: {e}")))?;
    liste.pruefen().map_err(was)?;
    let mut erwartet: BTreeSet<&str> = liste.dateien.iter().map(|d| d.name.as_str()).collect();
    erwartet.insert(LISTE);
    for e in std::fs::read_dir(&basis).map_err(|e| was(e.to_string()))? {
        let e = e.map_err(|e| was(e.to_string()))?;
        let name = e.file_name();
        if !name.to_str().is_some_and(|n| erwartet.contains(n)) {
            return Err(was(format!("unerwartete Datei {name:?} im Ordner")));
        }
    }
    for d in &liste.dateien {
        let p = basis.join(&d.name);
        regulaer(&p).map_err(|e| was(format!("{} {e}", d.name)))?;
        let (n, h) = hash_der_datei(&p).map_err(|e| was(format!("{}: {e}", d.name)))?;
        if n != d.groesse || h.as_str() != d.sha256 {
            return Err(was(format!("{} passt nicht zur Liste", d.name)));
        }
    }
    Ok(RustPaket { ordner, liste })
}

impl Paketliste {
    fn pruefen(&self) -> Result<(), String> {
        if self.version != LISTE_VERSION {
            return Err(format!("Version {} der Liste unbekannt", self.version));
        }
        if self.dateien.len() > MAX_DATEIEN {
            return Err(format!("mehr als {MAX_DATEIEN} Dateien"));
        }
        let mut namen = BTreeSet::new();
        for d in &self.dateien {
            if !dateiname_gueltig(&d.name) || !namen.insert(d.name.to_ascii_lowercase()) {
                return Err(format!("Dateiname {:?} ungueltig oder doppelt", d.name));
            }
        }
        for p in &self.pakete {
            if !self.dateien.iter().any(|d| d.name == p.datei) {
                return Err(format!("Eintrag {} {} ungueltig", p.name, p.version));
            }
        }
        Ok(())
    }

    /// Das Paket, das eine Angabe in `Cargo.toml` meint: gleicher Name, passende Version (die höchste),
    /// alle verlangten Zusatzfunktionen. `Err`: der Grund, für das Modell und den Menschen.
    pub fn finden(
        &self,
        name: &str,
        version: &str,
        features: &[String],
        vorgabe: bool,
    ) -> Result<&Fremdpaket, String> {
        let mut da: Vec<&Fremdpaket> = self.pakete.iter().filter(|p| p.name == name).collect();
        if da.is_empty() {
            return Err(format!(
                "external package `{name}` is not in the approved Rust package"
            ));
        }
        da.retain(|p| version_passt(version, &p.version));
        let Some(p) = da.into_iter().max_by_key(|p| zahlen(&p.version)) else {
            return Err(format!(
                "external package `{name}` is not in the approved Rust package in version \
                 `{version}`"
            ));
        };
        let fehlt = features
            .iter()
            .find(|f| !p.features.contains(f))
            .map(String::as_str)
            .or((vorgabe && !p.vorgabe).then_some("default"));
        match fehlt {
            None => Ok(p),
            Some(f) => Err(format!(
                "external package `{name}` is in the approved Rust package without the feature `{f}`"
            )),
        }
    }
}

fn zahl(t: &str) -> Option<u64> {
    t.parse::<u32>().ok().map(u64::from)
}

/// `1.2.3` aus `1.2.3+wasi`; Vorabversionen (`1.0.0-rc.1`) kennt der Vergleich nicht.
fn zahlen(v: &str) -> Option<(u64, u64, u64)> {
    let mut t = v.split('+').next()?.split('.').map(zahl);
    let r = (t.next()??, t.next()??, t.next()??);
    t.next().is_none().then_some(r)
}

/// Passt `version` zur Angabe `soll` in `Cargo.toml`? `1`, `1.2`, `1.2.3` und `^…` wie bei Cargo, `=1.2.3`
/// genau, `*` immer. Andere Angaben (`~`, Bereiche, Vorabversionen) passen nie.
fn version_passt(soll: &str, version: &str) -> bool {
    let Some(ist) = zahlen(version) else {
        return false;
    };
    let soll = soll.trim();
    if soll == "*" {
        return true;
    }
    if let Some(genau) = soll.strip_prefix('=') {
        return zahlen(genau.trim()) == Some(ist);
    }
    let teile: Option<Vec<u64>> = soll
        .strip_prefix('^')
        .unwrap_or(soll)
        .trim()
        .split('.')
        .map(zahl)
        .collect();
    let (unten, oben) = match teile.as_deref() {
        Some([a]) => ((*a, 0, 0), (a + 1, 0, 0)),
        Some([0, b]) => ((0, *b, 0), (0, b + 1, 0)),
        Some([0, 0, c]) => ((0, 0, *c), (0, 0, c + 1)),
        Some([0, b, c]) => ((0, *b, *c), (0, b + 1, 0)),
        Some([a, b]) => ((*a, *b, 0), (a + 1, 0, 0)),
        Some([a, b, c]) => ((*a, *b, *c), (a + 1, 0, 0)),
        _ => return false,
    };
    unten <= ist && ist < oben
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_ordner_aus_dem_pfad_des_compilers() {
        let o = RustOrt::aus_rustc(r"C:\Program Files\proxy-rust\bin\rustc.exe").expect("windows");
        assert_eq!(o.ordner(), r"C:\Program Files\proxy-rust");
        assert!(o.windows());
        assert_eq!(
            o.paketordner("ab"),
            r"C:\Program Files\proxy-rust\rust-pakete\ab"
        );
        let o = RustOrt::aus_rustc("/opt/rust/bin/rustc").expect("linux");
        assert_eq!((o.ordner(), o.windows()), ("/opt/rust", false));
        assert_eq!(o.paketordner("ab"), "/opt/rust/rust-pakete/ab");
        for p in [
            "rustc",
            "bin/rustc",
            "/bin/rustc",
            "/opt/rust/rustc",
            "/opt/rust/bin/cargo",
            "/opt/rust/bin/rustc.cmd",
            "",
        ] {
            assert!(RustOrt::aus_rustc(p).is_err(), "{p}");
        }
    }

    /// Der Ordner kommt nur aus genau der Konfiguration, mit der der Broker läuft.
    #[test]
    fn rust_ordner_aus_der_konfiguration_des_brokers() {
        let k = b"version = 1\r\nprogramm.cc1 = C:\\g\\cc1.exe\r\nprogramm.rustc = C:\\r\\bin\\rustc.exe\r\n";
        let h = Sha256Hex::von_bytes(k);
        let o = RustOrt::aus_konfig(k, h.as_str()).expect("lesbar");
        assert_eq!(o.expect("rustc").ordner(), "C:\\r");
        let anders = RustOrt::aus_konfig(&k[..k.len() - 2], h.as_str());
        assert!(anders.expect_err("anderer Hash").contains("geaendert"));

        let ohne = b"# programm.rustc = C:\\r\\bin\\rustc.exe\nprogramm.cc1 = x\n";
        let h = Sha256Hex::von_bytes(ohne);
        assert_eq!(RustOrt::aus_konfig(ohne, h.as_str()), Ok(None));
        let falsch = b"programm.rustc = C:\\r\\cargo.exe\n";
        let h = Sha256Hex::von_bytes(falsch);
        assert!(RustOrt::aus_konfig(falsch, h.as_str()).is_err());
    }

    #[test]
    fn versionen_wie_bei_cargo() {
        for (soll, passt, nicht) in [
            ("1", "1.0.0 1.99.3", "0.9.0 2.0.0"),
            ("1.2", "1.2.0 1.9.0", "1.1.9 2.0.0"),
            ("1.2.3", "1.2.3 1.3.0", "1.2.2 2.0.0"),
            ("^1.2.3", "1.2.3", "2.0.0"),
            ("0.3", "0.3.0 0.3.9", "0.2.9 0.4.0"),
            ("0.3.4", "0.3.4 0.3.5", "0.3.3 0.4.0"),
            ("0.0.3", "0.0.3", "0.0.4 0.0.2"),
            ("0", "0.0.1 0.9.0", "1.0.0"),
            ("= 1.2.3", "1.2.3 1.2.3+wasi", "1.2.4"),
            ("*", "0.1.0 7.0.0", "1.0.0-rc.1"),
            // Was der Vergleich nicht kennt, passt nie
            ("~1.2", "", "1.2.0"),
            (">=1, <2", "", "1.5.0"),
            ("1.*", "", "1.5.0"),
            ("", "", "1.0.0"),
            ("99999999999", "", "1.0.0"),
        ] {
            for v in passt.split_whitespace() {
                assert!(version_passt(soll, v), "{soll} sollte zu {v} passen");
            }
            for v in nicht.split_whitespace() {
                assert!(!version_passt(soll, v), "{soll} sollte nicht zu {v} passen");
            }
        }
    }

    fn fremd(version: &str, features: &[&str], vorgabe: bool) -> Fremdpaket {
        Fremdpaket {
            name: "serde".into(),
            version: version.into(),
            krate: "serde".into(),
            features: features.iter().map(|f| (*f).to_owned()).collect(),
            vorgabe,
            lizenz: "MIT OR Apache-2.0".into(),
            datei: format!("libserde-{}.rmeta", version.replace('.', "")),
        }
    }

    fn liste(pakete: Vec<Fremdpaket>) -> Paketliste {
        Paketliste {
            version: LISTE_VERSION,
            rustc: "1.95.0".into(),
            commit: "c".into(),
            ziel: "z".into(),
            dateien: pakete
                .iter()
                .map(|p| Paketdatei {
                    name: p.datei.clone(),
                    groesse: 1,
                    sha256: "0".repeat(64),
                })
                .collect(),
            pakete,
        }
    }

    #[test]
    fn fremdes_paket_mit_version_und_zusatzfunktionen() {
        let l = liste(vec![
            fremd("1.0.9", &["derive"], true),
            fremd("1.0.100", &["derive"], false),
            fremd("2.0.0", &[], true),
        ]);
        l.pruefen().expect("Liste");
        let f = |v: &str, features: &[&str], vorgabe| {
            let features: Vec<String> = features.iter().map(|f| (*f).to_owned()).collect();
            l.finden("serde", v, &features, vorgabe)
                .map(|p| p.version.clone())
        };
        // Die höchste passende, nach Zahlen und nicht nach Text
        assert_eq!(f("1", &["derive"], false), Ok("1.0.100".into()));
        assert_eq!(f("2", &[], true), Ok("2.0.0".into()));
        for (e, teil) in [
            (f("1", &[], true), "without the feature `default`"),
            (f("1", &["rc"], false), "without the feature `rc`"),
            (f("3", &[], false), "in version `3`"),
        ] {
            let g = e.expect_err(teil);
            assert!(g.contains(teil), "{g}");
        }
        let g = l.finden("serde_json", "1", &[], false).expect_err("fehlt");
        assert!(g.contains("`serde_json` is not in the approved"), "{g}");
    }

    #[test]
    fn liste_nennt_nur_dateien_im_ordner() {
        for name in [
            "../x.rmeta",
            "a/x.rmeta",
            r"a\x.rmeta",
            "x.exe",
            "x",
            ".rmeta",
            "x.dll.",
            "x:y.dll",
            "\u{fc}.dll",
        ] {
            let mut l = liste(vec![fremd("1.0.0", &[], true)]);
            l.dateien[0].name = name.into();
            l.pakete[0].datei = name.into();
            assert!(l.pruefen().is_err(), "{name}");
        }
        let mut l = liste(vec![fremd("1.0.0", &[], true)]);
        l.dateien.push(Paketdatei {
            name: l.dateien[0]
                .name
                .to_ascii_uppercase()
                .replace("RMETA", "rmeta"),
            ..l.dateien[0].clone()
        });
        assert!(l.pruefen().expect_err("doppelt").contains("doppelt"));
        let mut l = liste(vec![fremd("1.0.0", &[], true)]);
        l.pakete[0].datei = "fehlt.rmeta".into();
        assert!(l.pruefen().is_err());
        let mut l = liste(Vec::new());
        l.version = 2;
        assert!(l.pruefen().expect_err("version").contains("unbekannt"));
    }
}
