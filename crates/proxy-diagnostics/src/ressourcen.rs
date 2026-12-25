//! Messreihe des Programms `proxy-ressourcen` (L-3, `ressourcen/` im Repository): eine JSON-Zeile je
//! Messung, davor ein Kopf, der jeden nicht verfügbaren Wert mit Grund nennt.
//!
//! Beide Dateien tragen UTC-Zeiten derselben Uhr, wenn sie auf demselben Rechner entstanden. Ein
//! Vorgang bekommt die Messungen aus seinem Zeitraum. War er kürzer als der Messabstand, bekommt er
//! die nächstliegende Messung, und die Angabe gilt als abgeleitet.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::eintrag::Kennzeichen;

/// Version des Formats.
pub const VERSION: u32 = 1;

/// Größte Datei, die gelesen wird.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Warum ein Wert fehlt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fehlt {
    pub wert: String,
    pub grund: String,
}

/// Eine Grafikkarte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Karte {
    pub nr: u32,
    pub name: String,
    pub vram_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kopf {
    pub v: u32,
    pub art: String,
    pub programm: String,
    pub version: String,
    pub os: String,
    pub utc_us: i64,
    pub intervall_ms: u32,
    pub kerne: u32,
    pub ram_bytes: Option<u64>,
    #[serde(default)]
    pub gpus: Vec<Karte>,
    #[serde(default)]
    pub nv: Vec<Fehlt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gpuwert {
    pub nr: u32,
    /// Auslastung in Prozent.
    pub last: Option<f64>,
    pub vram_bytes: Option<u64>,
    pub temperatur_c: Option<f64>,
    pub leistung_w: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prozess {
    pub pid: u32,
    pub name: String,
    pub ram_bytes: Option<u64>,
    /// Anteil eines Kerns in Prozent (100 = ein Kern voll).
    pub cpu: Option<f64>,
}

/// Eine Messung. `None`: hier nicht verfügbar (Grund im Kopf oder einmaliger Lesefehler).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Messung {
    /// Mikrosekunden seit dem Kopf (monotone Uhr).
    pub t_us: u64,
    /// CPU gesamt in Prozent aller Kerne, gemittelt seit der vorigen Messung.
    pub cpu: Option<f64>,
    #[serde(default)]
    pub kerne: Vec<Option<f64>>,
    pub ram_belegt_bytes: Option<u64>,
    pub ram_frei_bytes: Option<u64>,
    #[serde(default)]
    pub gpu: Vec<Gpuwert>,
    #[serde(default)]
    pub prozesse: Vec<Prozess>,
}

impl Messung {
    /// RAM und CPU aller Prozesse dieses Namens zusammen; fehlt einer der Werte, fehlt die Summe.
    pub fn prozess(&self, name: &str) -> (Option<u64>, Option<f64>) {
        let p = || self.prozesse.iter().filter(|p| p.name == name);
        if p().next().is_none() {
            return (None, None);
        }
        (p().map(|p| p.ram_bytes).sum(), p().map(|p| p.cpu).sum())
    }
}

/// Namen der gemessenen Prozesse, sortiert.
pub fn prozessnamen(messungen: &[Messung]) -> Vec<&str> {
    let namen: std::collections::BTreeSet<&str> = messungen
        .iter()
        .flat_map(|m| m.prozesse.iter().map(|p| p.name.as_str()))
        .collect();
    namen.into_iter().collect()
}

/// Letzte Zeile: Eigenverbrauch des Messprogramms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schluss {
    pub t_us: u64,
    pub messungen: u64,
    /// Messungen, die später als ein halber Messabstand kamen.
    pub verspaetet: u64,
    pub eigen_cpu_us: Option<u64>,
    pub eigen_ram_bytes: Option<u64>,
}

/// Eine gelesene Messreihe.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reihe {
    pub datei: String,
    pub kopf: Kopf,
    /// Fehlt er, endete das Programm ungeordnet.
    pub schluss: Option<Schluss>,
    pub unlesbar: u64,
    #[serde(skip)]
    pub messungen: Vec<Messung>,
}

/// Mittel und Höchstwert eines Vorgangs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spanne {
    pub mittel: f64,
    pub hoechst: f64,
}

/// Ressourcen während eines Vorgangs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Auslastung {
    pub kennzeichen: Kennzeichen,
    pub messungen: usize,
    pub cpu: Option<Spanne>,
    pub ram_belegt_bytes: Option<Spanne>,
    pub gpu: Vec<GpuAuslastung>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GpuAuslastung {
    pub nr: u32,
    pub last: Option<Spanne>,
    pub vram_bytes: Option<Spanne>,
    pub temperatur_c: Option<Spanne>,
    pub leistung_w: Option<Spanne>,
}

pub fn spanne(werte: impl Iterator<Item = Option<f64>>) -> Option<Spanne> {
    let w: Vec<f64> = werte.flatten().collect();
    let n = w.len();
    (n > 0).then(|| Spanne {
        mittel: w.iter().sum::<f64>() / n as f64,
        hoechst: w.iter().copied().fold(f64::MIN, f64::max),
    })
}

impl Reihe {
    /// UTC einer Messung.
    pub fn zeit_us(&self, m: &Messung) -> i64 {
        self.kopf.utc_us.saturating_add_unsigned(m.t_us)
    }

    /// Was zwischen `von` und `bis` (UTC) gemessen wurde.
    pub fn waehrend(&self, von: i64, bis: i64) -> Option<Auslastung> {
        let ab = self.messungen.partition_point(|m| self.zeit_us(m) < von);
        let mut treffer: Vec<&Messung> = self.messungen[ab..]
            .iter()
            .take_while(|m| self.zeit_us(m) <= bis)
            .collect();
        let mut kennzeichen = Kennzeichen::Gemessen;
        if treffer.is_empty() {
            // Jede Messung gilt für den Abschnitt seit der vorigen; die nächste danach zuerst
            let grenze = i64::from(self.kopf.intervall_ms) * 1000;
            let m = self
                .messungen
                .get(ab)
                .filter(|m| self.zeit_us(m) - bis <= grenze)
                .or_else(|| {
                    self.messungen
                        .get(ab.checked_sub(1)?)
                        .filter(|m| von - self.zeit_us(m) <= grenze)
                })?;
            treffer.push(m);
            kennzeichen = Kennzeichen::Abgeleitet;
        }
        let z = |f: &dyn Fn(&Messung) -> Option<f64>| spanne(treffer.iter().map(|m| f(m)));
        let gpu = self
            .kopf
            .gpus
            .iter()
            .map(|k| {
                let g = |f: &dyn Fn(&Gpuwert) -> Option<f64>| {
                    z(&|m| m.gpu.iter().find(|g| g.nr == k.nr).and_then(f))
                };
                GpuAuslastung {
                    nr: k.nr,
                    last: g(&|g| g.last),
                    vram_bytes: g(&|g| g.vram_bytes.map(|b| b as f64)),
                    temperatur_c: g(&|g| g.temperatur_c),
                    leistung_w: g(&|g| g.leistung_w),
                }
            })
            .collect();
        Some(Auslastung {
            kennzeichen,
            messungen: treffer.len(),
            cpu: z(&|m| m.cpu),
            ram_belegt_bytes: z(&|m| m.ram_belegt_bytes.map(|b| b as f64)),
            gpu,
        })
    }
}

/// Liest den Text einer Messreihe.
pub fn text(name: &str, inhalt: &str) -> Result<Reihe, String> {
    let mut zeilen = inhalt.lines().filter(|z| !z.trim().is_empty());
    let kopf: Kopf = zeilen
        .next()
        .ok_or("empty file".to_owned())
        .and_then(|z| serde_json::from_str(z).map_err(|e| e.to_string()))
        .map_err(|e| format!("{name}: no header of proxy-ressourcen ({e})"))?;
    if kopf.v != VERSION || kopf.art != "kopf" {
        return Err(format!("{name}: format {} is not supported", kopf.v));
    }
    let mut aus = Reihe {
        datei: name.to_owned(),
        kopf,
        schluss: None,
        unlesbar: 0,
        messungen: Vec::new(),
    };
    for z in zeilen {
        let v: Value = serde_json::from_str(z).unwrap_or_default();
        match v["art"].as_str() {
            Some("messung") => match serde_json::from_value(v) {
                Ok(m) => aus.messungen.push(m),
                Err(_) => aus.unlesbar += 1,
            },
            Some("schluss") => match serde_json::from_value(v) {
                Ok(s) => aus.schluss = Some(s),
                Err(_) => aus.unlesbar += 1,
            },
            _ => aus.unlesbar += 1,
        }
    }
    aus.messungen.sort_by_key(|m| m.t_us);
    Ok(aus)
}

pub fn datei(pfad: &Path) -> Result<Reihe, String> {
    let fehler = |e: std::io::Error| format!("{}: {e}", pfad.display());
    if std::fs::metadata(pfad).map_err(fehler)?.len() > MAX_BYTES {
        return Err(format!("{}: larger than {MAX_BYTES} bytes", pfad.display()));
    }
    let bytes = std::fs::read(pfad).map_err(fehler)?;
    let name = pfad
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    text(&name, &String::from_utf8_lossy(&bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Zwei Karten, Messung alle 500 ms ab UTC 1 s; Karte 0 mit `10 * n` Prozent.
    pub(crate) fn beispiel(messungen: u64) -> String {
        let mut t = String::from(
            r#"{"v":1,"art":"kopf","programm":"proxy-ressourcen","version":"1.0.0","os":"windows","utc_us":1000000,"intervall_ms":500,"kerne":2,"ram_bytes":1000,"gpus":[{"nr":0,"name":"A","vram_bytes":100},{"nr":1,"name":"B","vram_bytes":200}],"nv":[{"wert":"cpu_temperatur","grund":"no interface without administrator rights"}]}"#,
        );
        for n in 1..=messungen {
            t.push_str(&format!(
                "\n{{\"art\":\"messung\",\"t_us\":{},\"cpu\":{n},\"kerne\":[1.5,null],\"ram_belegt_bytes\":400,\"ram_frei_bytes\":600,\"gpu\":[{{\"nr\":0,\"last\":{},\"vram_bytes\":50,\"temperatur_c\":60,\"leistung_w\":null}},{{\"nr\":1,\"last\":5,\"vram_bytes\":70,\"temperatur_c\":40,\"leistung_w\":30.5}}],\"prozesse\":[{{\"pid\":7,\"name\":\"proxy-goose\",\"ram_bytes\":10,\"cpu\":2.0}}]}}",
                n * 500_000,
                n * 10
            ));
        }
        t.push_str("\n{\"art\":\"schluss\",\"t_us\":9,\"messungen\":2,\"verspaetet\":0,\"eigen_cpu_us\":100,\"eigen_ram_bytes\":5}\n");
        t
    }

    #[test]
    fn beide_karten_getrennt() {
        let r = text("r.jsonl", &beispiel(4)).expect("lesbar");
        assert_eq!((r.messungen.len(), r.unlesbar), (4, 0));
        assert_eq!(r.kopf.nv[0].wert, "cpu_temperatur");
        // Messungen 1 und 2 liegen bei UTC 1,5 s und 2,0 s
        let a = r.waehrend(1_400_000, 2_100_000).expect("Werte");
        assert_eq!((a.messungen, a.kennzeichen), (2, Kennzeichen::Gemessen));
        assert_eq!(
            a.gpu[0].last.map(|s| (s.mittel, s.hoechst)),
            Some((15.0, 20.0))
        );
        assert_eq!(a.gpu[1].last.map(|s| s.hoechst), Some(5.0));
        assert_eq!(a.gpu[0].leistung_w, None, "nicht verfügbar bleibt leer");
        assert_eq!(a.gpu[1].leistung_w.map(|s| s.mittel), Some(30.5));
    }

    #[test]
    fn kurzer_vorgang_ist_abgeleitet() {
        let r = text("r.jsonl", &beispiel(2)).expect("lesbar");
        let a = r.waehrend(1_600_000, 1_610_000).expect("nächste Messung");
        assert_eq!((a.messungen, a.kennzeichen), (1, Kennzeichen::Abgeleitet));
        assert_eq!(a.cpu.map(|s| s.mittel), Some(2.0));
        let a = r.waehrend(2_100_000, 2_110_000).expect("vorige Messung");
        assert_eq!(a.cpu.map(|s| s.mittel), Some(2.0));
        assert!(
            r.waehrend(9_000_000, 9_100_000).is_none(),
            "nichts gemessen"
        );
    }

    #[test]
    fn prozesse_eines_namens_zusammen() {
        let p = |name: &str, ram_bytes, cpu| Prozess {
            pid: 1,
            name: name.into(),
            ram_bytes,
            cpu,
        };
        let mut m = text("r.jsonl", &beispiel(1))
            .expect("lesbar")
            .messungen
            .remove(0);
        m.prozesse = vec![
            p("b", Some(5), Some(10.0)),
            p("b", Some(7), Some(2.5)),
            p("a", Some(1), None),
        ];
        assert_eq!(m.prozess("b"), (Some(12), Some(12.5)));
        assert_eq!(m.prozess("a"), (Some(1), None), "kein Zugriff bleibt leer");
        assert_eq!(m.prozess("c"), (None, None));
        assert_eq!(prozessnamen(&[m]), ["a", "b"]);
    }

    #[test]
    fn falsche_dateien() {
        assert!(text("x", "").is_err());
        assert!(text("x", "{\"v\":1}").is_err());
        let r = text("x", &format!("{}kaputt\n", beispiel(1))).expect("lesbar");
        assert_eq!(r.unlesbar, 1);
    }
}
