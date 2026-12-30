//! Arbeitsordner einer Sitzung und Pfadangaben des Modells (D-F5, IK-5).
//!
//! Das Modell gibt Pfade relativ zum Arbeitsordner an. Angenommen werden auch `/` und `\` als
//! Trenner, ein absoluter Pfad im Arbeitsordner und ein Pfad mit führendem Trenner (`/libs/core`,
//! häufig bei kleinen Modellen): Er wird relativ gelesen, und die Antwort sagt das (Hinweis).
//! Abgelehnt werden `..`, Pfade außerhalb und alles, was [`proxy_policy::path::canonicalize`]
//! ablehnt (Gerätepfade, UNC, Datenströme, reservierte Namen, 8.3-Namen, Punkt oder Leerzeichen am
//! Ende). Die Prüfung ist lexikalisch; Links prüft [`Arbeitsordner::ohne_links`] am Dateisystem.
//!
//! Darf eine Sitzung auch außerhalb lesen (Schritt 6b, ADR-038), löst [`Arbeitsordner::absolut`] den
//! vollständigen Pfad auf. Ob er erlaubt ist, entscheidet wie immer die Richtlinie.

use proxy_policy::path::{canonicalize, CanonPath, PathFlavor};

/// Fehler der lesenden Werkzeuge. Der Text geht an das Modell (Englisch wie bei `build`);
/// Pfade stehen darin relativ zum Arbeitsordner.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexFehler {
    #[error("invalid path {pfad:?}: {grund}")]
    Pfad { pfad: String, grund: String },
    #[error("{pfad:?} is outside the working directory; only files inside it can be read")]
    Ausserhalb { pfad: String },
    #[error("{pfad:?} does not exist in the working directory")]
    Fehlt { pfad: String },
    #[error("{pfad:?} is not spelled as on disk; use {echt:?} (names must match exactly, including upper and lower case)")]
    Schreibweise { pfad: String, echt: String },
    #[error("{pfad:?} is a link or reparse point; links are not followed")]
    Link { pfad: String },
    #[error(
        "{pfad:?} is not a C or C++ file (.c, .h, .cpp, .hpp and similar); use read or search"
    )]
    KeinC { pfad: String },
    #[error(
        "{pfad:?} is not a C or C++ file (.c, .h, .cpp, .hpp and similar) and not a Rust file \
         (.rs); use read or search"
    )]
    KeineQuelle { pfad: String },
    #[error("{pfad:?} is a directory; use search to find text in it")]
    Ordner { pfad: String },
    #[error("{pfad:?} is not a directory")]
    KeinOrdner { pfad: String },
    #[error("{pfad:?} is a binary file and is not shown")]
    Binaer { pfad: String },
    #[error("{pfad:?} is larger than {max} bytes and is not read")]
    ZuGross { pfad: String, max: u64 },
    #[error("{pfad:?} cannot be read: {grund}")]
    NichtLesbar { pfad: String, grund: String },
    #[error("more than {max} files below {pfad:?}; narrow the search with a path")]
    ZuVieleDateien { pfad: String, max: usize },
    #[error("the files below {pfad:?} exceed {max} bytes in total; narrow the search with a path")]
    ZuVielText { pfad: String, max: u64 },
    #[error("invalid argument: {0}")]
    Argument(String),
}

/// Anzeige eines relativen Pfades: leer ist der Arbeitsordner selbst.
pub(crate) fn anzeige(relativ: &str) -> String {
    if relativ.is_empty() {
        ".".to_owned()
    } else {
        relativ.to_owned()
    }
}

/// Der Arbeitsordner einer Sitzung: absolut und lexikalisch kanonisch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arbeitsordner {
    wurzel: CanonPath,
    /// Pfade darin heißen vollständig statt relativ ([`Arbeitsordner::absolut`]).
    vollstaendig: bool,
}

/// Ein aufgelöster Pfad des Modells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModellPfad {
    /// Relativ zum Arbeitsordner, Trenner `/`; leer für den Arbeitsordner selbst. Außerhalb
    /// ([`Arbeitsordner::absolut`]) der vollständige Pfad, auch mit `/`.
    pub relativ: String,
    /// Absolut in der Schreibweise des Systems (für Richtlinie und Dateisystem).
    pub absolut: String,
    /// Komponenten unterhalb des Arbeitsordners.
    pub komponenten: Vec<String>,
    /// Hinweis an das Modell, wenn die Angabe umgedeutet wurde (`/libs/x` → `libs/x`).
    pub hinweis: Option<String>,
}

impl Arbeitsordner {
    /// Arbeitsordner aus einem absoluten Pfad dieses Systems. Prüft nur die Schreibweise;
    /// [`Arbeitsordner::pruefen`] prüft den Ordner am Dateisystem.
    pub fn neu(pfad: &str) -> Result<Self, IndexFehler> {
        Self::mit_schreibweise(pfad, PathFlavor::native())
    }

    /// Wie [`Arbeitsordner::neu`], mit fester Schreibweise (Tests der Windows-Regeln auf jedem
    /// System; nur die Auflösung, kein Dateizugriff).
    pub fn mit_schreibweise(pfad: &str, schreibweise: PathFlavor) -> Result<Self, IndexFehler> {
        let wurzel = canonicalize(pfad, schreibweise).map_err(|e| IndexFehler::Pfad {
            pfad: pfad.to_owned(),
            grund: e.to_string(),
        })?;
        Ok(Arbeitsordner {
            wurzel,
            vollstaendig: false,
        })
    }

    /// Löst einen vollständigen Pfad dieses Systems auf. Der Ordner dazu ist das Laufwerk (`E:\`) oder
    /// `/`; alles darin heißt mit vollem Pfad, damit das Modell den Namen weiterverwenden kann.
    pub fn absolut(roh: &str) -> Result<(Self, ModellPfad), IndexFehler> {
        Self::absolut_mit(roh, PathFlavor::native())
    }

    fn absolut_mit(roh: &str, schreibweise: PathFlavor) -> Result<(Self, ModellPfad), IndexFehler> {
        let fehler = |e: proxy_policy::path::PathError| IndexFehler::Pfad {
            pfad: roh.to_owned(),
            grund: e.to_string(),
        };
        let ziel = canonicalize(roh.trim(), schreibweise).map_err(fehler)?;
        let oben = ziel.prefixes().into_iter().next().unwrap_or_default();
        let ordner = Arbeitsordner {
            wurzel: canonicalize(&oben, schreibweise).map_err(fehler)?,
            vollstaendig: true,
        };
        let p = ordner.pfad_aus(ziel.components().to_vec(), None);
        Ok((ordner, p))
    }

    /// Der Ordner existiert, ist ein Ordner und selbst kein Link.
    pub fn pruefen(&self) -> Result<(), IndexFehler> {
        let w = self.wurzel.to_string();
        let md = std::fs::symlink_metadata(&w).map_err(|e| IndexFehler::NichtLesbar {
            pfad: ".".into(),
            grund: e.to_string(),
        })?;
        if proxy_policy::fs::is_link(&md) {
            return Err(IndexFehler::Link { pfad: ".".into() });
        }
        if !md.is_dir() {
            return Err(IndexFehler::KeinOrdner { pfad: ".".into() });
        }
        Ok(())
    }

    /// Absoluter Pfad des Arbeitsordners.
    pub fn wurzel(&self) -> String {
        self.wurzel.to_string()
    }

    fn trenner(&self) -> char {
        match self.wurzel.flavor() {
            PathFlavor::Windows => '\\',
            PathFlavor::Posix => '/',
        }
    }

    fn pfad_aus(&self, komponenten: Vec<String>, hinweis: Option<String>) -> ModellPfad {
        let mut absolut = self.wurzel.to_string();
        for k in &komponenten {
            if !absolut.ends_with(self.trenner()) {
                absolut.push(self.trenner());
            }
            absolut.push_str(k);
        }
        ModellPfad {
            relativ: if self.vollstaendig {
                absolut.replace(self.trenner(), "/")
            } else {
                komponenten.join("/")
            },
            absolut,
            komponenten,
            hinweis,
        }
    }

    /// Pfadangabe des Modells auflösen (lexikalisch).
    pub fn aufloesen(&self, roh: &str) -> Result<ModellPfad, IndexFehler> {
        let t = roh.trim();
        let fehler = |grund: &str| IndexFehler::Pfad {
            pfad: roh.to_owned(),
            grund: grund.to_owned(),
        };
        if t.chars().any(char::is_control) {
            return Err(fehler("control characters are not allowed"));
        }
        if t.is_empty() || t == "." || t == "./" {
            return Ok(self.pfad_aus(Vec::new(), None));
        }
        // absoluter Pfad dieses Systems: im Arbeitsordner erlaubt, sonst abgelehnt
        let schreibweise = self.wurzel.flavor();
        if let Ok(c) = canonicalize(t, schreibweise) {
            if c.starts_with(&self.wurzel) {
                let k = c.components()[self.wurzel.components().len()..].to_vec();
                return Ok(self.pfad_aus(k, None));
            }
        }
        let fuehrend = t.starts_with('/') || t.starts_with('\\');
        let laufwerk = t.len() >= 2 && t.as_bytes()[1] == b':';
        if laufwerk || t.starts_with("//") || t.starts_with("\\\\") {
            return Err(IndexFehler::Ausserhalb { pfad: roh.into() });
        }
        let rest = t.trim_start_matches(['/', '\\']);
        let mut komponenten = Vec::new();
        for k in rest.split(['/', '\\']) {
            match k {
                "" | "." => {}
                ".." => {
                    return Err(fehler(
                        "'..' is not allowed; give the path from the working directory",
                    ))
                }
                k => komponenten.push(k.to_owned()),
            }
        }
        if komponenten.is_empty() {
            return Ok(self.pfad_aus(Vec::new(), None));
        }
        // jede Komponente nach den Regeln des Systems (reservierte Namen, Datenströme, 8.3 ...)
        let p = self.pfad_aus(komponenten, None);
        let c = canonicalize(&p.absolut, schreibweise).map_err(|e| fehler(&e.to_string()))?;
        if !c.starts_with(&self.wurzel)
            || c.components().len() != self.wurzel.components().len() + p.komponenten.len()
        {
            return Err(IndexFehler::Ausserhalb { pfad: roh.into() });
        }
        let hinweis = fuehrend.then(|| {
            format!(
                "Paths are relative to the working directory: '{}' was read as '{}'.",
                t, p.relativ
            )
        });
        Ok(ModellPfad { hinweis, ..p })
    }

    /// Kein Bestandteil von `p` unterhalb des Arbeitsordners ist ein Link oder Reparse Point
    /// (der Arbeitsordner selbst und alles darüber prüft die Richtlinie). Fehlt ein Bestandteil:
    /// [`IndexFehler::Fehlt`].
    pub fn ohne_links(&self, p: &ModellPfad) -> Result<std::fs::Metadata, IndexFehler> {
        let mut teil = self.pfad_aus(Vec::new(), None);
        let mut md =
            std::fs::symlink_metadata(&teil.absolut).map_err(|e| IndexFehler::NichtLesbar {
                pfad: ".".into(),
                grund: e.to_string(),
            })?;
        for k in &p.komponenten {
            let mut ks = teil.komponenten.clone();
            ks.push(k.clone());
            teil = self.pfad_aus(ks, None);
            md = match std::fs::symlink_metadata(&teil.absolut) {
                Ok(md) => md,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(IndexFehler::Fehlt {
                        pfad: p.relativ.clone(),
                    })
                }
                Err(e) => {
                    return Err(IndexFehler::NichtLesbar {
                        pfad: teil.relativ.clone(),
                        grund: e.to_string(),
                    })
                }
            };
            if proxy_policy::fs::is_link(&md) {
                return Err(IndexFehler::Link {
                    pfad: teil.relativ.clone(),
                });
            }
        }
        Ok(md)
    }

    /// Jeder Bestandteil von `p` steht genau so im Ordner darüber (Groß-/Kleinschreibung,
    /// Unicode-Form), wie das Modell ihn angibt (I-6). Unter macOS (APFS) und Windows (NTFS) findet
    /// das Dateisystem eine Datei auch in anderer Schreibweise; die Richtlinie vergleicht unter
    /// Posix aber genau. Ohne diese Prüfung könnte `GEHEIM/x` unter macOS eine Verbotsregel für
    /// `geheim` umgehen. Aufzurufen nach der Richtlinie und nach [`Arbeitsordner::ohne_links`]: Die
    /// Prüfung listet nur Ordner, deren Pfad bis dahin genau stimmt, und hört beim ersten
    /// abweichenden Bestandteil auf.
    pub fn wie_auf_platte(&self, p: &ModellPfad) -> Result<(), IndexFehler> {
        let mut teil = self.pfad_aus(Vec::new(), None);
        for k in &p.komponenten {
            let eintraege =
                std::fs::read_dir(&teil.absolut).map_err(|e| IndexFehler::NichtLesbar {
                    pfad: anzeige(&teil.relativ),
                    grund: e.to_string(),
                })?;
            let mut genau = false;
            let mut aehnlich: Vec<String> = Vec::new();
            let k_klein = k.to_lowercase();
            for e in eintraege {
                let e = e.map_err(|e| IndexFehler::NichtLesbar {
                    pfad: anzeige(&teil.relativ),
                    grund: e.to_string(),
                })?;
                let name = e.file_name();
                if name.as_os_str() == std::ffi::OsStr::new(k) {
                    genau = true;
                    break;
                }
                if let Some(n) = name.to_str() {
                    if n.to_lowercase() == k_klein {
                        aehnlich.push(n.to_owned());
                    }
                }
            }
            if !genau {
                aehnlich.sort();
                return Err(match aehnlich.into_iter().next() {
                    Some(n) => {
                        let mut ks = teil.komponenten.clone();
                        ks.push(n);
                        IndexFehler::Schreibweise {
                            pfad: p.relativ.clone(),
                            echt: self.pfad_aus(ks, None).relativ,
                        }
                    }
                    None => IndexFehler::Fehlt {
                        pfad: p.relativ.clone(),
                    },
                });
            }
            let mut ks = teil.komponenten.clone();
            ks.push(k.clone());
            teil = self.pfad_aus(ks, None);
        }
        Ok(())
    }

    /// Kind eines aufgelösten Ordners (für den Durchlauf).
    pub(crate) fn kind(&self, ordner: &ModellPfad, name: &str) -> ModellPfad {
        let mut ks = ordner.komponenten.clone();
        ks.push(name.to_owned());
        self.pfad_aus(ks, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Schritt 6b: Pfade außerhalb heißen vollständig und bleiben so verwendbar; Umwege, Netzpfade
    /// und relative Pfade nimmt die Auflösung nicht an.
    #[test]
    fn vollstaendige_pfade() {
        for (art, roh, wurzel, absolut, anzeige) in [
            (
                PathFlavor::Windows,
                r"d:/Daten\a.c",
                r"D:\",
                r"D:\Daten\a.c",
                "D:/Daten/a.c",
            ),
            (PathFlavor::Windows, r"D:\", r"D:\", r"D:\", "D:/"),
            (
                PathFlavor::Posix,
                "/daten//a.c",
                "/",
                "/daten/a.c",
                "/daten/a.c",
            ),
        ] {
            let (ao, p) = Arbeitsordner::absolut_mit(roh, art).expect(roh);
            assert_eq!(ao.wurzel(), wurzel, "{roh}");
            assert_eq!((p.absolut.as_str(), p.relativ.as_str()), (absolut, anzeige));
            let kind = ao.kind(&p, "b.h");
            assert!(kind.relativ.ends_with("/b.h") && !kind.relativ.contains('\\'));
            let (_, wieder) = Arbeitsordner::absolut_mit(&kind.relativ, art).expect("wieder");
            assert_eq!(wieder.absolut, kind.absolut, "{roh}");
        }
        for roh in [
            r"\\server\freigabe\a.c",
            r"\\?\D:\a.c",
            r"D:a.c",
            r"D:\x\..\a.c",
            r"D:\PROGRA~1\a.c",
            r"D:\a.c:strom",
            r"daten\a.c",
            "",
        ] {
            assert!(
                Arbeitsordner::absolut_mit(roh, PathFlavor::Windows).is_err(),
                "{roh}"
            );
        }
        for roh in ["daten/a.c", "/daten/../a.c"] {
            assert!(
                Arbeitsordner::absolut_mit(roh, PathFlavor::Posix).is_err(),
                "{roh}"
            );
        }
    }

    fn posix() -> Arbeitsordner {
        Arbeitsordner::mit_schreibweise("/proj/clib", PathFlavor::Posix).expect("ordner")
    }

    fn win() -> Arbeitsordner {
        Arbeitsordner::mit_schreibweise(r"C:\proj\clib", PathFlavor::Windows).expect("ordner")
    }

    #[test]
    fn relative_und_absolute_angaben() {
        let a = posix();
        let p = a.aufloesen("libs/core/src/a.c").expect("relativ");
        assert_eq!(p.relativ, "libs/core/src/a.c");
        assert_eq!(p.absolut, "/proj/clib/libs/core/src/a.c");
        assert_eq!(p.hinweis, None);
        assert_eq!(
            a.aufloesen("./libs\\core").expect("trenner").relativ,
            "libs/core"
        );
        assert_eq!(
            a.aufloesen("/proj/clib/libs").expect("absolut").relativ,
            "libs"
        );
        assert_eq!(a.aufloesen("/proj/clib").expect("wurzel").relativ, "");
        assert_eq!(a.aufloesen("").expect("leer").relativ, "");
        assert_eq!(a.aufloesen(" . ").expect("punkt").absolut, "/proj/clib");
    }

    /// IK-5: `/libs/...` wird relativ gelesen, mit Hinweis; außerhalb wird nie gelesen.
    #[test]
    fn fuehrender_trenner_wird_relativ_mit_hinweis() {
        let a = posix();
        let p = a.aufloesen("/libs/core").expect("relativ");
        assert_eq!(p.relativ, "libs/core");
        assert_eq!(p.absolut, "/proj/clib/libs/core");
        assert!(
            p.hinweis
                .as_deref()
                .is_some_and(|h| h.contains("'libs/core'")),
            "{p:?}"
        );
        // /etc/passwd ist nie die Datei des Systems, sondern etc/passwd im Arbeitsordner
        let p = a.aufloesen("/etc/passwd").expect("relativ");
        assert_eq!(p.absolut, "/proj/clib/etc/passwd");
        let w = win();
        let p = w.aufloesen("/libs/core").expect("relativ");
        assert_eq!(p.absolut, r"C:\proj\clib\libs\core");
        assert!(p.hinweis.is_some());
    }

    /// I-1: `..`, anderes Laufwerk, UNC, Gerätepfade, Steuerzeichen.
    #[test]
    fn i1_ausserhalb_und_ungueltig() {
        let a = posix();
        for roh in ["../x", "libs/../../x", "a/..", "/proj/clib/../x"] {
            assert!(
                matches!(a.aufloesen(roh), Err(IndexFehler::Pfad { .. })),
                "{roh}: {:?}",
                a.aufloesen(roh)
            );
        }
        assert!(
            matches!(a.aufloesen("/proj/clib-evil/x").map(|p| p.absolut), Ok(p) if p == "/proj/clib/proj/clib-evil/x")
        );
        assert!(a.aufloesen("a\nb").is_err());
        let w = win();
        for roh in [
            r"D:\x",
            r"C:\Windows\system.ini",
            r"\\server\share\x",
            r"\\?\C:\proj\clib\a.c",
            r"//server/share",
            "C:a.c",
        ] {
            assert!(
                matches!(w.aufloesen(roh), Err(IndexFehler::Ausserhalb { .. })),
                "{roh}: {:?}",
                w.aufloesen(roh)
            );
        }
        assert_eq!(
            w.aufloesen(r"c:\PROJ\clib\libs")
                .expect("gross/klein")
                .relativ,
            "libs"
        );
    }

    /// I-6: Windows-Regeln je Komponente (8.3, reservierte Namen, Datenströme, Punkt am Ende).
    #[test]
    fn i6_windows_komponenten() {
        let w = win();
        for roh in [
            "PROGRA~1/x",
            "libs/nul.txt",
            "a.c:stream",
            "libs./a.c",
            "CON",
        ] {
            assert!(
                matches!(w.aufloesen(roh), Err(IndexFehler::Pfad { .. })),
                "{roh}: {:?}",
                w.aufloesen(roh)
            );
        }
        assert_eq!(
            w.aufloesen("libs/core/a.c").expect("ok").absolut,
            r"C:\proj\clib\libs\core\a.c"
        );
    }
}
