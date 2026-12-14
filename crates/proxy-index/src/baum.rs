//! Dateien unterhalb eines Pfades im Arbeitsordner (D-F4): sortiert, ohne Links, mit Grenzen.
//!
//! Ausgelassen beim Durchlauf: Links und Reparse Points (Datei und Ordner), versteckte Einträge
//! (Name mit `.` am Anfang, z. B. `.git`), die Ordner `target` und `build`, alles, was keine
//! normale Datei und kein Ordner ist. Eine Datei mit ausdrücklichem Pfad kann [`crate::lesen()`]
//! trotzdem lesen, solange sie kein Link ist.
//!
//! [`dateien_mit`] fragt vor jedem Ordner (vor dem Auflisten) und jeder Datei unterhalb des
//! Startpfades einen Filter (Richtlinie der Bridge, D-F5). Ein nicht erlaubter Ordner wird weder
//! aufgelistet noch betreten: Eine Verbotsregel für einen Ordner gilt für alles darunter
//! (`proxy-policy`: Regeln gelten für ihren Pfad und alles darunter, `deny` geht vor).

use crate::ordner::{anzeige, Arbeitsordner, IndexFehler, ModellPfad};

/// Grenzen eines Durchlaufs (D-F4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grenzen {
    /// Höchstens so viele Dateien unterhalb des Startpfades.
    pub max_dateien: usize,
    /// Größere Dateien werden nicht gelesen.
    pub max_datei_bytes: u64,
    /// Summe der Größen aller gelesenen Dateien.
    pub max_gesamt_bytes: u64,
}

impl Default for Grenzen {
    fn default() -> Self {
        Grenzen {
            max_dateien: 20_000,
            max_datei_bytes: 2 * 1024 * 1024,
            max_gesamt_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Ordnernamen, die der Durchlauf auslässt (neben versteckten Einträgen).
pub const AUSGELASSENE_ORDNER: [&str; 2] = ["target", "build"];

/// Eine Datei des Durchlaufs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eintrag {
    pub pfad: ModellPfad,
    pub groesse: u64,
    /// Änderungszeit, wenn das System sie liefert (Nachführen des Index, D-F4).
    pub geaendert: Option<std::time::SystemTime>,
}

/// Ergebnis eines Durchlaufs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bestand {
    /// Lesbare Dateien, nach relativem Pfad sortiert.
    pub dateien: Vec<Eintrag>,
    /// Links und Reparse Points (relativ), nicht verfolgt.
    pub links: Vec<String>,
    /// Dateien über [`Grenzen::max_datei_bytes`] (relativ).
    pub zu_gross: Vec<String>,
    /// Ordner und Dateien, die der Filter von [`dateien_mit`] nicht erlaubt (relativ).
    pub verweigert: Vec<String>,
}

fn ausgelassen(name: &str) -> bool {
    name.starts_with('.')
        || AUSGELASSENE_ORDNER
            .iter()
            .any(|a| a.eq_ignore_ascii_case(name))
}

/// Alle Dateien unterhalb von `start` (eine Datei: nur sie).
pub fn dateien(
    ao: &Arbeitsordner,
    start: &ModellPfad,
    g: &Grenzen,
) -> Result<Bestand, IndexFehler> {
    dateien_mit(ao, start, g, &mut |_| true)
}

/// Wie [`dateien`]; `erlaubt` entscheidet über jeden Ordner und jede Datei unterhalb von `start`
/// (nicht über `start` selbst). Nicht Erlaubtes steht in [`Bestand::verweigert`], zählt nicht zu
/// den Grenzen, und ein nicht erlaubter Ordner wird nicht aufgelistet.
pub fn dateien_mit(
    ao: &Arbeitsordner,
    start: &ModellPfad,
    g: &Grenzen,
    erlaubt: &mut dyn FnMut(&ModellPfad) -> bool,
) -> Result<Bestand, IndexFehler> {
    let md = ao.ohne_links(start)?;
    ao.wie_auf_platte(start)?;
    let mut b = Bestand::default();
    if md.is_file() {
        if md.len() > g.max_datei_bytes {
            b.zu_gross.push(start.relativ.clone());
        } else {
            b.dateien.push(Eintrag {
                pfad: start.clone(),
                groesse: md.len(),
                geaendert: md.modified().ok(),
            });
        }
        return Ok(b);
    }
    if !md.is_dir() {
        return Err(IndexFehler::NichtLesbar {
            pfad: anzeige(&start.relativ),
            grund: "neither a file nor a directory".into(),
        });
    }
    let mut gesamt = 0u64;
    let mut stapel = vec![start.clone()];
    while let Some(ordner) = stapel.pop() {
        let lesen = std::fs::read_dir(&ordner.absolut).map_err(|e| IndexFehler::NichtLesbar {
            pfad: anzeige(&ordner.relativ),
            grund: e.to_string(),
        })?;
        let mut namen = Vec::new();
        for e in lesen {
            let e = e.map_err(|e| IndexFehler::NichtLesbar {
                pfad: anzeige(&ordner.relativ),
                grund: e.to_string(),
            })?;
            // nicht darstellbare Namen kann das Modell nicht angeben: auslassen
            if let Some(n) = e.file_name().to_str() {
                namen.push(n.to_owned());
            }
        }
        namen.sort();
        let mut unterordner = Vec::new();
        for name in namen {
            if ausgelassen(&name) {
                continue;
            }
            let kind = ao.kind(&ordner, &name);
            let md = match std::fs::symlink_metadata(&kind.absolut) {
                Ok(md) => md,
                // zwischen Auflisten und Prüfen verschwunden
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(IndexFehler::NichtLesbar {
                        pfad: kind.relativ,
                        grund: e.to_string(),
                    })
                }
            };
            if proxy_policy::fs::is_link(&md) {
                b.links.push(kind.relativ);
            } else if !(md.is_dir() || md.is_file()) {
                continue;
            } else if !erlaubt(&kind) {
                b.verweigert.push(kind.relativ);
            } else if md.is_dir() {
                unterordner.push(kind);
            } else {
                if md.len() > g.max_datei_bytes {
                    b.zu_gross.push(kind.relativ);
                    continue;
                }
                gesamt += md.len();
                if gesamt > g.max_gesamt_bytes {
                    return Err(IndexFehler::ZuVielText {
                        pfad: anzeige(&start.relativ),
                        max: g.max_gesamt_bytes,
                    });
                }
                b.dateien.push(Eintrag {
                    pfad: kind,
                    groesse: md.len(),
                    geaendert: md.modified().ok(),
                });
                if b.dateien.len() > g.max_dateien {
                    return Err(IndexFehler::ZuVieleDateien {
                        pfad: anzeige(&start.relativ),
                        max: g.max_dateien,
                    });
                }
            }
        }
        // Tiefe zuerst, in Namensreihenfolge
        stapel.extend(unterordner.into_iter().rev());
    }
    b.dateien
        .sort_by(|a, c| a.pfad.relativ.cmp(&c.pfad.relativ));
    b.links.sort();
    b.zu_gross.sort();
    b.verweigert.sort();
    Ok(b)
}
