//! AE-10 (ADR-035): Was `tree` von Goose zeigen würde, prüft Proxy vorher.
//!
//! `tree` (Goose `developer`) läuft selbst durch die Unterordner und zeigt Namen und Zeilenzahl.
//! Die Richtlinie sieht nur den genannten Pfad. Darum geht [`Baumregeln::pruefen`] vor einem erlaubten `tree`
//! dieselben Ordner durch, so tief wie das Werkzeug, und fragt die Regeln nach jedem Eintrag. Ist
//! einer gesperrt, lehnt der Inspector den Aufruf ab.
//!
//! Im Zweifel gilt ein Eintrag als sichtbar:
//! - Goose lässt weg, was in `.gitignore` oder `.ignore` steht. Das wertet diese Prüfung nicht aus:
//!   Auch ein ignorierter gesperrter Ordner führt zur Ablehnung.
//! - Namen mit einem Punkt am Anfang zeigt Goose nur, wenn eine dieser Dateien sie mit `!`
//!   zurückholt. Hier zählen sie, sobald ein solches Muster passen könnte.
//!
//! Links zeigt und verfolgt Goose nicht. Grenze: ein Muster mit `!` in der Git-Konfiguration des
//! Benutzers (`core.excludesFile`) liest diese Prüfung nicht.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use proxy_policy::fs::{FsCheck, FsInfo};
use proxy_policy::path::{canonicalize, PathFlavor};
use proxy_policy::{Action, Decision, Effect, Engine, Policy};
use serde_json::{Map, Value};

use crate::startwirkung::{entscheiden, Schutz};

/// So viele Einträge prüft ein Aufruf höchstens; darüber wird er abgelehnt.
pub const MAX_EINTRAEGE: usize = 200_000;

/// Vorgabe von Goose für `depth`.
const TIEFE_VORGABE: u64 = 2;

/// Nur die Regeln zählen, keine Befunde am Dateisystem: Ein harter Verweis oder eine Datei, die
/// gerade verschwindet, sperrt `tree` nicht. Der Pfad des Aufrufs selbst ist schon ganz geprüft.
struct NurRegeln;

impl FsCheck for NurRegeln {
    fn inspect(&self, _: &[String]) -> io::Result<FsInfo> {
        Ok(FsInfo::default())
    }
}

/// Die Regeln für die Einträge eines Ordners.
pub(crate) struct Baumregeln {
    engine: Engine<NurRegeln>,
    /// Eine Regel sperrt etwas oder verlangt eine Freigabe. Sonst gibt es außerhalb eigener Projekte
    /// nichts zu prüfen.
    sperrt: bool,
}

/// Warum `tree` nicht laufen darf.
#[derive(Debug)]
pub(crate) enum Befund {
    /// Der erste Eintrag, den die Regeln nicht erlauben.
    Gesperrt(Box<Gesperrt>),
    /// Mehr als [`MAX_EINTRAEGE`].
    ZuGross,
}

/// Ein gesperrter Eintrag mit der Entscheidung der Regeln.
#[derive(Debug)]
pub(crate) struct Gesperrt {
    pub(crate) aktion: Action,
    pub(crate) entscheidung: Decision,
    /// Pfad unter dem des Aufrufs, mit `/`.
    pub(crate) rel: String,
}

/// Ein Ordner, der noch zu lesen ist.
struct Ordner {
    pfad: PathBuf,
    rel: String,
    ebene: u64,
    /// Muster mit `!` aus diesem Ordner und denen darüber.
    zurueckgeholt: Rc<Vec<String>>,
}

impl Baumregeln {
    pub(crate) fn neu(policy: &Policy) -> Self {
        Baumregeln {
            engine: Engine::new(policy.clone(), NurRegeln),
            sperrt: policy.rules().iter().any(|r| r.effect != Effect::Allow),
        }
    }

    /// Prüft, was `tree` mit `argumente` unter dem Pfad von `aktion` zeigen würde. `physisch`:
    /// der Ordner auf der Platte, wenn er ein anderer ist (Arbeitskopie). `mit_schreiben`: In
    /// derselben Nachricht steht ein Schreibaufruf. Er könnte Namen mit Punkt erst zurückholen,
    /// darum zählen dann alle. `schutz`: die Sperre für eigene Projekte (ADR-037).
    pub(crate) fn pruefen_mit(
        &self,
        schutz: &Schutz,
        aktion: &Action,
        physisch: Option<&str>,
        argumente: Option<&Map<String, Value>>,
        mit_schreiben: bool,
    ) -> Option<Befund> {
        self.durchgehen(
            schutz,
            aktion,
            physisch,
            argumente,
            mit_schreiben,
            MAX_EINTRAEGE,
        )
    }

    fn durchgehen(
        &self,
        schutz: &Schutz,
        aktion: &Action,
        physisch: Option<&str>,
        argumente: Option<&Map<String, Value>>,
        mit_schreiben: bool,
        max: usize,
    ) -> Option<Befund> {
        if !self.sperrt && *schutz == Schutz::Keiner {
            return None;
        }
        let engine = &self.engine;
        let flavor = engine.policy().flavor();
        let genannt = aktion.path.as_deref()?;
        // Beide Pfade hat die Richtlinie schon angenommen.
        let logisch = canonicalize(genannt, flavor).ok()?.to_string();
        let wurzel = PathBuf::from(
            canonicalize(physisch.unwrap_or(genannt), flavor)
                .ok()?
                .to_string(),
        );
        let ebenen = ebenen(argumente);
        let mut anzahl = 0usize;
        let mut offen = vec![Ordner {
            zurueckgeholt: Rc::new(
                wurzel
                    .ancestors()
                    .skip(1)
                    .flat_map(zurueckgeholt_in)
                    .collect(),
            ),
            pfad: wurzel,
            rel: String::new(),
            ebene: 0,
        }];
        while let Some(o) = offen.pop() {
            // Was hier nicht lesbar ist, kann auch `tree` nicht lesen.
            let Ok(liste) = std::fs::read_dir(&o.pfad) else {
                continue;
            };
            let eintraege: Vec<_> = liste.flatten().collect();
            let mut zurueckgeholt = o.zurueckgeholt;
            if eintraege.iter().any(|e| punktname(&e.file_name())) {
                let hier = zurueckgeholt_in(&o.pfad);
                if !hier.is_empty() {
                    zurueckgeholt = Rc::new([zurueckgeholt.as_slice(), &hier].concat());
                }
            }
            for e in eintraege {
                let art = e.file_type();
                if art.as_ref().is_ok_and(|a| a.is_symlink()) {
                    continue;
                }
                let roh = e.file_name();
                let name = roh.to_string_lossy();
                if punktname(&roh) && !mit_schreiben && !koennte_passen(&zurueckgeholt, &name) {
                    continue;
                }
                anzahl += 1;
                if anzahl > max {
                    return Some(Befund::ZuGross);
                }
                let rel = if o.rel.is_empty() {
                    name.into_owned()
                } else {
                    format!("{}/{name}", o.rel)
                };
                let pfad = anhaengen(&logisch, &rel, flavor);
                // Einen Namen, den die Richtlinie als Pfad ablehnt, kann auch keine Regel nennen.
                if canonicalize(&pfad, flavor).is_err() {
                    continue;
                }
                let aktion = Action {
                    path: Some(pfad),
                    ..aktion.clone()
                };
                let entscheidung = entscheiden(engine, schutz, &aktion, None, false);
                if entscheidung.effect != Effect::Allow {
                    return Some(Befund::Gesperrt(Box::new(Gesperrt {
                        aktion,
                        entscheidung,
                        rel,
                    })));
                }
                let ebene = o.ebene + 1;
                if ebenen.is_none_or(|n| ebene < n) && art.is_ok_and(|a| a.is_dir()) {
                    offen.push(Ordner {
                        pfad: e.path(),
                        rel,
                        ebene,
                        zurueckgeholt: Rc::clone(&zurueckgeholt),
                    });
                }
            }
        }
        None
    }
}

/// Zahl der Ebenen, die `tree` zeigt: `depth` + 1, ohne Grenze bei 0. Ein Wert, den Goose nicht
/// annimmt, zählt auch als ohne Grenze.
fn ebenen(argumente: Option<&Map<String, Value>>) -> Option<u64> {
    let tiefe = match argumente.and_then(|a| a.get("depth")) {
        None => TIEFE_VORGABE,
        Some(v) => v.as_u64().unwrap_or(0),
    };
    (tiefe > 0).then(|| tiefe.saturating_add(1))
}

/// `wurzel` und `rel` (mit `/`) in der Schreibweise der Regeln.
fn anhaengen(wurzel: &str, rel: &str, flavor: PathFlavor) -> String {
    let (trenner, rel) = match flavor {
        PathFlavor::Windows => ('\\', rel.replace('/', "\\")),
        PathFlavor::Posix => ('/', rel.to_owned()),
    };
    format!("{}{trenner}{rel}", wurzel.trim_end_matches(trenner))
}

fn punktname(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// Die Muster mit `!` (klein, ohne `!`) aus den Dateien, die `tree` in `ordner` beachtet.
fn zurueckgeholt_in(ordner: &Path) -> Vec<String> {
    let git = ordner.join(".git");
    let exclude = if git.is_file() {
        git_datei(&git)
    } else {
        Some(git)
    }
    .map(|g| g.join("info").join("exclude"));
    [
        Some(ordner.join(".gitignore")),
        Some(ordner.join(".ignore")),
        exclude,
    ]
    .into_iter()
    .flatten()
    .filter_map(|p| std::fs::read(p).ok())
    .flat_map(|inhalt| {
        String::from_utf8_lossy(&inhalt)
            .lines()
            .filter_map(|z| z.trim_start_matches('\u{feff}').strip_prefix('!'))
            .map(|m| m.trim_end().to_lowercase())
            .collect::<Vec<_>>()
    })
    .collect()
}

/// Der gemeinsame Git-Ordner, auf den eine Datei `.git` zeigt (weiterer Arbeitsbaum).
fn git_datei(datei: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(datei).ok()?;
    let ordner = PathBuf::from(text.lines().next()?.strip_prefix("gitdir: ")?);
    let gemeinsam = std::fs::read_to_string(ordner.join("commondir")).ok()?;
    Some(ordner.join(gemeinsam.lines().next()?))
}

/// Könnte eines der Muster `name` meinen? Ein Muster passt, wenn einer seiner Teile passt; Klassen,
/// Auswahlen und Fluchtzeichen gelten als passend, sobald der feste Anfang stimmt.
fn koennte_passen(muster: &[String], name: &str) -> bool {
    let name = name.to_lowercase();
    muster
        .iter()
        .flat_map(|m| m.split('/'))
        .filter(|t| !t.is_empty())
        .any(|teil| match teil.find(['*', '?', '[', '{', '\\']) {
            None => teil == name,
            Some(i) => {
                let ende = teil.rsplit(['*', '?']).next().unwrap_or_default();
                name.starts_with(&teil[..i])
                    && (teil.contains(['[', '{', '\\']) || name.ends_with(ende))
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxy_policy::Category;
    use proxy_tasks::Principal;
    use serde_json::json;

    /// Ohne eigenes Projekt: Es zählen nur die Regeln.
    impl Baumregeln {
        fn pruefen(
            &self,
            aktion: &Action,
            physisch: Option<&str>,
            argumente: Option<&Map<String, Value>>,
            mit_schreiben: bool,
        ) -> Option<Befund> {
            self.pruefen_mit(&Schutz::Keiner, aktion, physisch, argumente, mit_schreiben)
        }

        fn pruefen_bis(
            &self,
            aktion: &Action,
            physisch: Option<&str>,
            argumente: Option<&Map<String, Value>>,
            mit_schreiben: bool,
            max: usize,
        ) -> Option<Befund> {
            self.durchgehen(
                &Schutz::Keiner,
                aktion,
                physisch,
                argumente,
                mit_schreiben,
                max,
            )
        }
    }

    /// Projektordner mit `dateien`; Lesen erlaubt, außer unter den Pfaden in `gesperrt`.
    struct Fall {
        _temp: tempfile::TempDir,
        ordner: PathBuf,
        regeln: Baumregeln,
    }

    fn fall(dateien: &[(&str, &str)], gesperrt: &[&str]) -> Fall {
        let temp = tempfile::tempdir().expect("tempdir");
        // Unter Windows kann `TEMP` Kurznamen enthalten (`RUNNER~1`); die lehnt die Richtlinie ab.
        let lang = std::fs::canonicalize(temp.path()).expect("Pfad");
        let lang = lang.to_str().expect("Unicode");
        let ordner = PathBuf::from(lang.strip_prefix(r"\\?\").unwrap_or(lang));
        for (rel, inhalt) in dateien {
            let p = ordner.join(rel);
            std::fs::create_dir_all(p.parent().expect("Ordner")).expect("mkdir");
            std::fs::write(p, inhalt).expect("Datei");
        }
        let mut toml = format!(
            "version = 1\n[[rule]]\nid = \"lesen\"\neffect = \"allow\"\ncategories = [\"read\"]\n\
             paths = ['{}']\n",
            ordner.display()
        );
        for (i, rel) in gesperrt.iter().enumerate() {
            toml.push_str(&format!(
                "[[rule]]\nid = \"s{i}\"\neffect = \"deny\"\ncategories = [\"read\"]\n\
                 paths = ['{}']\n",
                ordner.join(rel).display()
            ));
        }
        let policy = Policy::from_toml(&toml, PathFlavor::native()).expect("Regeln");
        Fall {
            regeln: Baumregeln::neu(&policy),
            _temp: temp,
            ordner,
        }
    }

    impl Fall {
        fn frage(&self, rel: &str, args: Value, mit_schreiben: bool, max: usize) -> Option<Befund> {
            let aktion = Action {
                path: Some(self.ordner.join(rel).display().to_string()),
                ..Action::new(Principal::Agent("coder".into()), Category::Read)
            };
            self.regeln
                .pruefen_bis(&aktion, None, args.as_object(), mit_schreiben, max)
        }

        /// Pfad des ersten gesperrten Eintrags; `None`: `tree` darf laufen.
        fn gesperrt(&self, rel: &str, args: Value) -> Option<String> {
            match self.frage(rel, args, false, MAX_EINTRAEGE) {
                None => None,
                Some(Befund::Gesperrt(g)) => {
                    assert_eq!(g.entscheidung.effect, Effect::Deny);
                    Some(g.rel)
                }
                Some(Befund::ZuGross) => panic!("zu groß"),
            }
        }
    }

    /// Die Tiefe zählt wie im Werkzeug: `depth` zeigt Einträge bis zur Ebene `depth` + 1.
    #[test]
    fn so_tief_wie_das_werkzeug() {
        let f = fall(
            &[("a/b/c/geheim/x.c", "x"), ("src/a.c", "a")],
            &["a/b/c/geheim"],
        );
        let ja = Some("a/b/c/geheim".to_owned());
        assert_eq!(f.gesperrt(".", json!({})), None, "Vorgabe 2: drei Ebenen");
        assert_eq!(f.gesperrt(".", json!({"depth": 2})), None);
        assert_eq!(f.gesperrt(".", json!({"depth": 3})), ja);
        assert_eq!(f.gesperrt(".", json!({"depth": 0})), ja, "ohne Grenze");
        assert_eq!(f.gesperrt(".", json!({"depth": u32::MAX})), ja);
        for v in [json!(-1), json!("3"), json!(2.5), json!(null)] {
            assert_eq!(f.gesperrt(".", json!({ "depth": v })), ja, "unbrauchbar");
        }
        assert_eq!(f.gesperrt("a", json!({})), Some("b/c/geheim".into()));
        assert_eq!(f.gesperrt("src", json!({"depth": 0})), None);
    }

    /// Eine einzelne gesperrte Datei zählt auch; ein Name, der nur ähnlich beginnt, nicht.
    #[test]
    fn dateien_und_aehnliche_namen() {
        let f = fall(
            &[("src/schluessel.c", "x"), ("geheimnis/a.c", "a")],
            &["src/schluessel.c", "geheim"],
        );
        assert_eq!(f.gesperrt(".", json!({})), Some("src/schluessel.c".into()));
        assert_eq!(f.gesperrt("geheimnis", json!({})), None);
    }

    /// Ohne eine Regel, die etwas sperrt, liest die Prüfung nichts.
    #[test]
    fn ohne_sperre_kein_durchlauf() {
        let f = fall(&[("a.c", ""), ("b.c", "")], &[]);
        assert!(f.frage(".", json!({}), false, 1).is_none());
        let f = fall(&[("a.c", ""), ("b.c", "")], &["geheim"]);
        assert!(matches!(
            f.frage(".", json!({}), false, 1),
            Some(Befund::ZuGross)
        ));
        assert!(f.frage(".", json!({}), false, 2).is_none());
    }

    /// Namen mit Punkt zeigt `tree` nur, wenn ein Muster mit `!` sie zurückholt.
    #[test]
    fn namen_mit_punkt() {
        let ja = Some(".geheim".to_owned());
        let mit = |datei: &str, inhalt: &str| {
            fall(
                &[(".geheim/x", "x"), ("src/a.c", "a"), (datei, inhalt)],
                &[".geheim"],
            )
        };
        assert_eq!(mit("b.c", "").gesperrt(".", json!({})), None);
        for m in [
            "target/",
            "!*.c",
            "!/src/",
            "# !.geheim",
            "\\!.geheim",
            "!.git*",
        ] {
            assert_eq!(mit(".gitignore", m).gesperrt(".", json!({})), None, "{m}");
        }
        for m in [
            "*\n!.geheim",
            "!.geheim/",
            "!/.geheim",
            "!.GEHEIM",
            "!.geh*",
            "!.*",
            "!**/",
            "!*.*",
            "!.gehei[m]",
            "!{a,.geheim}",
            "!\\.geheim",
            "!.geheim/**",
            "\u{feff}!.geheim",
            "!.gehei?",
        ] {
            assert_eq!(mit(".gitignore", m).gesperrt(".", json!({})), ja, "{m}");
        }
        for datei in [".ignore", ".git/info/exclude"] {
            assert_eq!(
                mit(datei, "!.geheim").gesperrt(".", json!({})),
                ja,
                "{datei}"
            );
        }
        // Das Muster steht in einem Ordner darüber oder kommt erst mit derselben Nachricht.
        let f = fall(
            &[("a/.geheim/x", "x"), (".gitignore", "!.geheim")],
            &["a/.geheim"],
        );
        assert_eq!(f.gesperrt("a", json!({})), ja);
        let f = mit("b.c", "");
        assert!(f.frage(".", json!({}), true, MAX_EINTRAEGE).is_some());
        // In einem weiteren Arbeitsbaum steht die Liste im gemeinsamen Git-Ordner.
        let f = mit("haupt/.git/info/exclude", "!.geheim");
        let w = f.ordner.join("haupt/.git/worktrees/w");
        std::fs::create_dir_all(&w).expect("mkdir");
        std::fs::write(w.join("commondir"), "../..\n").expect("commondir");
        assert_eq!(f.gesperrt(".", json!({})), None);
        std::fs::write(f.ordner.join(".git"), format!("gitdir: {}\n", w.display())).expect(".git");
        assert_eq!(f.gesperrt(".", json!({})), ja);
    }

    /// Pfade, die das echte Werkzeug zeigt.
    fn gezeigt(ordner: &Path, depth: u32) -> Vec<String> {
        use goose::agents::platform_extensions::developer::tree::{TreeParams, TreeTool};
        let aus = TreeTool::new().tree(TreeParams {
            path: ordner.display().to_string(),
            depth,
        });
        let text = &aus.content[0].as_text().expect("Text").text;
        let mut lage: Vec<&str> = Vec::new();
        text.lines()
            .filter(|z| *z != "(empty directory)")
            .map(|z| {
                let ohne = z.trim_start();
                lage.truncate((z.len() - ohne.len()) / 2);
                let name = ohne.split("  ").next().unwrap_or_default();
                lage.push(name.trim_end_matches('/'));
                lage.join("/")
            })
            .collect()
    }

    /// Vergleich mit dem echten Werkzeug an 1.000 zufälligen, wiederholbaren Ordnern: Lässt die
    /// Prüfung den Aufruf zu, zeigt `tree` nichts Gesperrtes. Ohne Dateien wie `.gitignore` lehnt
    /// sie nur ab, was `tree` wirklich zeigen würde.
    #[test]
    fn wie_das_echte_werkzeug() {
        const ORDNER: [&str; 5] = ["a", "b", ".p", ".q", "Ab"];
        const DATEIEN: [&str; 4] = ["f.c", "g.h", ".h", "x"];
        const ZEILEN: [&str; 16] = [
            "*", "a", "b/", "/a", "!a", "!.p", "!.p/", "!/.q", "!.*", "!*", "!**/", "!*.c", ".p",
            "!a/.p", "!.[pq]", "!.h",
        ];
        let mut zustand = 0x9E37_79B9_7F4A_7C15_u64;
        let mut zufall = move |n: usize| {
            zustand ^= zustand << 13;
            zustand ^= zustand >> 7;
            zustand ^= zustand << 17;
            (zustand % n as u64) as usize
        };
        let (mut sichtbar, mut abgelehnt, mut umsonst) = (0, 0, 0);
        for nr in 0..1000 {
            let mit_listen = nr % 3 != 0;
            let mut dateien: Vec<(String, String)> = Vec::new();
            for _ in 0..3 + zufall(8) {
                let mut rel = String::new();
                for _ in 0..zufall(5) {
                    rel += ORDNER[zufall(ORDNER.len())];
                    rel += "/";
                }
                if mit_listen && zufall(3) == 0 {
                    let zeilen: Vec<_> = (0..1 + zufall(3))
                        .map(|_| ZEILEN[zufall(ZEILEN.len())])
                        .collect();
                    let name = [".gitignore", ".ignore", ".git/info/exclude"][zufall(3)];
                    dateien.push((rel + name, zeilen.join("\n")));
                } else {
                    dateien.push((rel + DATEIEN[zufall(DATEIEN.len())], "1\n".into()));
                }
            }
            // Gesperrt ist ein Eintrag, den es gibt: eine Datei oder einer ihrer Ordner.
            let teile: Vec<&str> = dateien[zufall(dateien.len())].0.split('/').collect();
            let ziel = teile[..1 + zufall(teile.len())].join("/");
            let liste: Vec<_> = dateien.iter().map(|(a, b)| (&**a, &**b)).collect();
            let f = fall(&liste, &[&ziel]);
            let tiefe = zufall(5) as u32;
            let zeigt = gezeigt(&f.ordner, tiefe).iter().any(|p| {
                Path::new(p).starts_with(&ziel)
                    || (cfg!(windows) && p.to_lowercase().starts_with(&ziel.to_lowercase()))
            });
            let nein = f.gesperrt(".", json!({ "depth": tiefe })).is_some();
            let bild = || format!("{nr}: {ziel} gesperrt, depth {tiefe}, {dateien:?}");
            assert!(nein || !zeigt, "tree zeigt Gesperrtes, {}", bild());
            assert!(mit_listen || nein == zeigt, "umsonst abgelehnt, {}", bild());
            sichtbar += u32::from(zeigt);
            abgelehnt += u32::from(nein);
            umsonst += u32::from(nein && !zeigt);
        }
        println!("{sichtbar} sichtbar, {abgelehnt} abgelehnt, davon {umsonst} vorsorglich");
        assert!(sichtbar > 200 && abgelehnt < 800, "{sichtbar} {abgelehnt}");
    }

    /// Links zeigt und verfolgt `tree` nicht; ein harter Verweis sperrt es nicht.
    #[cfg(unix)]
    #[test]
    fn links_und_harte_verweise() {
        let f = fall(
            &[("a.c", "a"), ("tief/geheim/x", "x")],
            &["geheim", "tief/geheim"],
        );
        let p = &f.ordner;
        std::os::unix::fs::symlink(p.join("tief"), p.join("geheim")).expect("Link");
        std::os::unix::fs::symlink(p.join("tief"), p.join("umweg")).expect("Link");
        std::fs::hard_link(p.join("a.c"), p.join("b.c")).expect("harter Verweis");
        assert_eq!(
            f.gesperrt(".", json!({"depth": 1})),
            Some("tief/geheim".into())
        );
        std::fs::remove_dir_all(p.join("tief")).expect("tief");
        assert_eq!(f.gesperrt(".", json!({"depth": 0})), None);
    }

    /// In einer Arbeitskopie zählt der Pfad im Hauptordner, gelesen wird die Kopie.
    #[test]
    fn arbeitskopie() {
        let f = fall(&[("a.c", "a")], &["geheim"]);
        let kopie = fall(&[("geheim/x.c", "x")], &[]);
        let frage = |physisch: Option<&str>| {
            let aktion = Action {
                path: Some(f.ordner.display().to_string()),
                ..Action::new(Principal::Agent("coder".into()), Category::Read)
            };
            f.regeln.pruefen(&aktion, physisch, None, false)
        };
        assert!(frage(None).is_none());
        let ort = kopie.ordner.display().to_string();
        let Some(Befund::Gesperrt(g)) = frage(Some(&ort)) else {
            panic!("gesperrt erwartet");
        };
        assert_eq!(g.rel, "geheim");
        assert_eq!(g.aktion.path.as_deref(), f.ordner.join("geheim").to_str());
    }

    /// Windows vergleicht ohne Groß- und Kleinschreibung; der Trenner der Regeln gilt.
    #[test]
    fn schreibweise_der_regeln() {
        assert_eq!(
            anhaengen("C:\\p", "a/b", PathFlavor::Windows),
            "C:\\p\\a\\b"
        );
        assert_eq!(anhaengen("C:\\", "a", PathFlavor::Windows), "C:\\a");
        assert_eq!(anhaengen("/", "a", PathFlavor::Posix), "/a");
        if cfg!(windows) {
            let f = fall(&[("GEHEIM/x.c", "x")], &["geheim"]);
            assert_eq!(f.gesperrt(".", json!({})), Some("GEHEIM".into()));
        }
    }
}
