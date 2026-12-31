//! AP 4, Schritt 6 (ADR-037): Sperre für eigene Projekte, die keine Regel aufhebt.
//!
//! Eine Regel der Richtlinie nennt Pfade, keine Namen in beliebiger Tiefe. Dürfte das Modell im
//! ganzen Projekt schreiben, könnte es Dateien anlegen, die später **ohne Sandbox** laufen, sobald
//! ein Mensch baut, den Ordner öffnet oder Git aufruft. Darum gilt für jeden Task eines eigenen
//! Projekts ([`crate::projekt::EREIGNIS_PROJEKT`]) zusätzlich zu den Regeln, in jeder Tiefe:
//!
//! 1. **Versionsverwaltung** ([`VERSIONSVERWALTUNG`]): weder lesen noch schreiben (`.git/config` kann
//!    Zugangsdaten enthalten).
//! 2. **Startwirkung** ([`ORDNER`], [`DATEIEN`], [`STAEMME`], [`ENDUNGEN`]): nicht schreiben. Dazu
//!    gehört `HEAD`: Ein Ordner mit `HEAD`, `config`, `objects` und `refs` ist für Git auch ohne den
//!    Namen `.git` ein Repository, und dessen `config` kann Befehle starten.
//! 3. **Vorhandene Skripte ohne eindeutigen Namen**: Eine Datei, die mit `#!` beginnt oder (Linux,
//!    macOS) ohne Endung ausführbar ist, wird nicht geändert.
//! 4. **Außerhalb des Projektordners** wird nicht geschrieben, was auch immer die Regeln sagen.
//!
//! Verglichen wird ohne Groß- und Kleinschreibung und ohne die Zeichen, die ein Dateisystem weglässt
//! ([`schluessel`]); im Zweifel ist ein Name also eher gesperrt. [`entscheiden`] ist die **einzige
//! Stelle der Anbindung, die die Regeln fragt**: So gilt die Sperre bei jedem Zugriff (Werkzeugaufruf,
//! Lesewerkzeuge, Einträge von `tree`, Übernahme aus einer Arbeitskopie), nicht nur beim Start.
//!
//! Mit `zugriff = laufwerk` (Schritt 6b, ADR-038) kommen die Bereiche von [`crate::bereiche`] dazu:
//! Lesen geht dann auch außerhalb des Projekts, und statt der Punkte 2 bis 4 entscheidet der Mensch
//! über den einzelnen Ordner oder die einzelne Datei ([`Effect::RequireApproval`]).
//!
//! Für andere Tasks (Messungen, einzelne Befehle ohne Projekt) ändert sich nichts.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use proxy_policy::fs::FsCheck;
use proxy_policy::path::{canonicalize, CanonPath, PathFlavor};
use proxy_policy::{Action, Category, Decision, Effect, Engine};
use proxy_tasks::{TaskManager, TaskState};

use crate::bereiche::{self, Urteil, Zugriff};

/// Lesen oder Schreiben in den Daten einer Versionsverwaltung.
pub const GRUND_VERSIONSVERWALTUNG: &str =
    "invariant: version control data is locked in every folder of the project";
/// Schreiben einer Datei mit Startwirkung.
pub const GRUND_STARTWIRKUNG: &str =
    "invariant: this file can start programs outside the sandbox, it is locked in every folder of \
     the project";
/// Ändern eines vorhandenen Skripts.
pub const GRUND_SKRIPT: &str = "invariant: an existing script is not changed";
/// Schreiben außerhalb des Projektordners oder in einem Projekt, das der Event Store nicht nennt.
pub const GRUND_AUSSERHALB: &str = "invariant: writing only inside the project folder of the task";

/// Ordner der Versionsverwaltung: jeder Teil des Pfades, auch zum Lesen gesperrt.
pub const VERSIONSVERWALTUNG: &[&str] = &[".git", ".svn", ".hg"];
/// Ordner, aus denen Git, Editoren, Entwicklungsumgebungen und Dienste von selbst Befehle nehmen:
/// jeder Teil des Pfades.
pub const ORDNER: &[&str] = &[
    ".githooks",
    ".husky",
    ".github",
    ".gitlab",
    ".gitea",
    ".forgejo",
    ".circleci",
    ".vscode",
    ".vs",
    ".idea",
    ".fleet",
    ".zed",
    ".devcontainer",
    ".cargo",
    ".claude",
    ".codex",
    ".cursor",
    ".gemini",
    ".goose",
];
/// Dateinamen mit Startwirkung.
pub const DATEIEN: &[&str] = &[
    // verstecktes Repository
    "head",
    // Git
    ".gitattributes",
    ".gitconfig",
    ".gitmodules",
    ".pre-commit-config.yaml",
    // Git-Hooks: Unter Windows läuft ein Hook auch ohne Ausführrecht (`core.hooksPath`)
    "applypatch-msg",
    "commit-msg",
    "fsmonitor-watchman",
    "post-applypatch",
    "post-checkout",
    "post-commit",
    "post-merge",
    "post-rewrite",
    "pre-applypatch",
    "pre-auto-gc",
    "pre-commit",
    "pre-merge-commit",
    "pre-push",
    "pre-rebase",
    "prepare-commit-msg",
    "reference-transaction",
    // Bauen
    "build",
    "build.bazel",
    "module.bazel",
    "workspace",
    "workspace.bazel",
    "cmakelists.txt",
    "cmakepresets.json",
    "cmakeuserpresets.json",
    "meson.build",
    "configure",
    "config.guess",
    "config.status",
    "config.sub",
    "libtool",
    "sconscript",
    "sconstruct",
    "wscript",
    "tupfile",
    "justfile",
    ".justfile",
    "rakefile",
    "gemfile",
    "procfile",
    "vagrantfile",
    "jenkinsfile",
    "taskfile.yml",
    "taskfile.yaml",
    "package.json",
    "cargo.toml",
    "build.rs",
    "nuget.config",
    "gradlew",
    "mvnw",
    "pom.xml",
    // Dienste und Container
    ".gitlab-ci.yml",
    ".travis.yml",
    "azure-pipelines.yml",
    "appveyor.yml",
    ".appveyor.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
    "compose.yml",
    "compose.yaml",
    // Programme, die ihre Einstellungen aus dem Ordner laden
    ".envrc",
    ".gdbinit",
    ".lldbinit",
    ".vimrc",
    ".nvimrc",
    ".exrc",
    ".dir-locals.el",
    ".mcp.json",
    ".npmrc",
];
/// Dateinamen, die auch mit angehängter Endung zählen (`Makefile.win`, `Dockerfile.dev`).
pub const STAEMME: &[&str] = &[
    "makefile",
    "gnumakefile",
    "bsdmakefile",
    "dockerfile",
    "containerfile",
];
/// Namen, deren Datei der Windows-Explorer beim Öffnen des Ordners oder Laufwerks auswertet.
const EXPLORER: &[&str] = &["autorun.inf", "desktop.ini"];
/// Endungen mit Startwirkung.
pub const ENDUNGEN: &[&str] = &[
    // Bauen
    "ac",
    "am",
    "bzl",
    "cbp",
    "cmake",
    "gradle",
    "kts",
    "m4",
    "mak",
    "mk",
    "ninja",
    "pro",
    "props",
    "rsp",
    "sln",
    "slnx",
    "targets",
    "user",
    "vcxproj",
    "csproj",
    "code-workspace",
    "sublime-build",
    "sublime-project",
    // Windows
    "bat",
    "cmd",
    "com",
    "exe",
    "scr",
    "pif",
    "cpl",
    "dll",
    "ocx",
    "sys",
    "drv",
    "msi",
    "msp",
    "mst",
    "msc",
    "msix",
    "appx",
    "application",
    "appref-ms",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "wsc",
    "sct",
    "hta",
    "chm",
    "lnk",
    "url",
    "scf",
    "library-ms",
    "search-ms",
    "reg",
    "inf",
    "jar",
    // Skripte
    "sh",
    "bash",
    "zsh",
    "fish",
    "ksh",
    "csh",
    "py",
    "pyw",
    "pyz",
    "pl",
    "rb",
    "lua",
    "tcl",
    "command",
    "desktop",
    "awk",
    "so",
    "dylib",
];

/// Was die Sperre für einen Task tut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Schutz {
    /// Kein eigenes Projekt: Es gelten nur die Regeln.
    Keiner,
    /// Eigenes Projekt in diesem Ordner. `None`: Der Task oder sein Projekt ist nicht lesbar, dann
    /// ist Schreiben ganz gesperrt.
    Projekt(Option<CanonPath>),
    /// Eigenes Projekt mit Zugriff auf die Laufwerke ([`crate::bereiche`]). `None`: Die Angaben sind
    /// nicht lesbar, dann ist auch Lesen gesperrt.
    Laufwerk(Option<Arc<Zugriff>>),
}

/// Der [`Schutz`] von `task`: Ein eigenes Projekt steht als Ereignis an ihm oder an einem seiner
/// Eltern-Tasks.
pub(crate) fn schutz(tm: &TaskManager, task: &str) -> Schutz {
    /// Mehr Ebenen gibt es nicht (Aufgabe, Schritt, Prüfung).
    const MAX_EBENEN: usize = 8;
    let mut id = task.to_owned();
    for _ in 0..MAX_EBENEN {
        match crate::projekt::ausgangslage(tm, &id) {
            Ok(None) => {}
            Ok(Some(a)) => {
                let ordner = &a.projekt.ordner;
                return match Zugriff::lesen(tm, &id, ordner) {
                    Ok(None) => Schutz::Projekt(
                        ordner
                            .to_str()
                            .and_then(|o| canonicalize(o, PathFlavor::native()).ok()),
                    ),
                    z => Schutz::Laufwerk(z.ok().flatten().map(Arc::new)),
                };
            }
            Err(_) => return Schutz::Projekt(None),
        }
        match tm.get(&id).map(|t| t.parent_id) {
            Ok(Some(eltern)) => id = eltern,
            Ok(None) => return Schutz::Keiner,
            Err(_) => return Schutz::Projekt(None),
        }
    }
    Schutz::Projekt(None)
}

/// Fragt die Regeln nach `aktion` und wendet die Sperre an. `physisch`: Pfad derselben Datei in einer
/// Arbeitskopie. Hat schon eine Regel oder die Richtlinie selbst abgelehnt, bleibt ihr Grund stehen.
///
/// `shell`: Der Zugriff gilt der Arbeitskopie eines Auftrags mit Projekt-Shell (ADR-049). Dort bleiben die
/// Versionsverwaltung und alles außerhalb des Projekts gesperrt; Dateien mit Startwirkung und Skripte sind
/// frei, weil sie nur mit Zustimmung des Menschen ins Projekt kommen ([`crate::shellkopie`]).
pub(crate) fn entscheiden<F: FsCheck>(
    engine: &Engine<F>,
    schutz: &Schutz,
    aktion: &Action,
    physisch: Option<&str>,
    shell: bool,
) -> Decision {
    let d = engine.evaluate(aktion);
    if *schutz == Schutz::Keiner {
        return d;
    }
    if d.effect == Effect::Deny
        && !(d.matched_rules.is_empty() && d.reason.starts_with("no rule allows"))
    {
        return d;
    }
    let Some(pfad) = aktion.path.as_deref() else {
        return d;
    };
    let statt = |effect, grund: &str| Decision {
        effect,
        matched_rules: Vec::new(),
        reason: grund.to_owned(),
    };
    match schutz {
        Schutz::Keiner => d,
        Schutz::Projekt(ordner) => sperre(
            pfad,
            physisch,
            engine.policy().flavor(),
            aktion.category,
            ordner.as_ref(),
            shell,
        )
        .map_or(d, |g| statt(Effect::Deny, g)),
        Schutz::Laufwerk(None) => statt(Effect::Deny, bereiche::GRUND_FREMD),
        Schutz::Laufwerk(Some(z)) => match z.pruefen(pfad, physisch, aktion.category) {
            Urteil::Frei => d,
            Urteil::Gesperrt(g) => statt(Effect::Deny, g),
            Urteil::Fragen(w) if shell && !w.folder => d,
            // Wer gerade nichts ändern darf (Planen), fragt auch nicht danach
            Urteil::Fragen(_)
                if aktion.task_state.as_deref() != Some(TaskState::Running.as_str()) =>
            {
                statt(Effect::Deny, &d.reason)
            }
            // In einer Arbeitskopie laufen mehrere Züge zugleich: Dort wartet keiner auf eine Antwort
            Urteil::Fragen(w) if physisch.is_some() => statt(
                Effect::Deny,
                if w.folder {
                    GRUND_AUSSERHALB
                } else {
                    GRUND_STARTWIRKUNG
                },
            ),
            Urteil::Fragen(w) => statt(
                Effect::RequireApproval,
                if w.folder {
                    bereiche::GRUND_FRAGE_ORDNER
                } else {
                    bereiche::GRUND_FRAGE_DATEI
                },
            ),
        },
    }
}

/// Grund, aus dem ein eigenes Projekt den Zugriff auf `pfad` sperrt.
fn sperre(
    pfad: &str,
    physisch: Option<&str>,
    flavor: PathFlavor,
    art: Category,
    projekt: Option<&CanonPath>,
    shell: bool,
) -> Option<&'static str> {
    // Einen Pfad, den die Richtlinie nicht annimmt, hat sie schon abgelehnt
    let kanonisch = canonicalize(pfad, flavor).ok()?;
    if let Some(g) = name_gesperrt(&kanonisch, shell || art == Category::Read) {
        return Some(g);
    }
    if art == Category::Read {
        return None;
    }
    if !projekt.is_some_and(|p| kanonisch.starts_with(p)) {
        return Some(GRUND_AUSSERHALB);
    }
    if shell {
        return None;
    }
    [Some(pfad), physisch]
        .into_iter()
        .flatten()
        .any(|p| vorhandenes_skript(Path::new(p)))
        .then_some(GRUND_SKRIPT)
}

/// Grund, aus dem der Name `pfad` in einem eigenen Projekt gesperrt ist; ohne Blick auf die Platte.
pub fn name_gesperrt(pfad: &CanonPath, nur_lesen: bool) -> Option<&'static str> {
    let teile: Vec<String> = pfad.components().iter().map(|t| schluessel(t)).collect();
    if teile
        .iter()
        .any(|t| VERSIONSVERWALTUNG.contains(&t.as_str()))
    {
        return Some(GRUND_VERSIONSVERWALTUNG);
    }
    if nur_lesen {
        return None;
    }
    let datei = teile.last()?.as_str();
    let stamm = datei.split('.').next().unwrap_or_default();
    let endung = datei.rsplit_once('.').map(|(_, e)| e);
    (teile.iter().any(|t| ORDNER.contains(&t.as_str()))
        || DATEIEN.contains(&datei)
        || EXPLORER.contains(&datei)
        || STAEMME.contains(&stamm)
        || endung.is_some_and(|e| ENDUNGEN.contains(&e)))
    .then_some(GRUND_STARTWIRKUNG)
}

/// Ein Teil eines Pfades, wie ihn ein Dateisystem im weitesten Sinn versteht: ohne Datenstrom, ohne
/// unsichtbare Zeichen (macOS überging sie), ohne Punkte und Leerzeichen am Ende (Windows) und ohne
/// Groß- und Kleinschreibung. Der Umweg über Großbuchstaben faltet auch Zeichen, die nur groß gleich
/// sind (`ſ` und `s`). `GIT~1` ist der Kurzname von `.git` auf NTFS, auch von Linux aus (WSL).
pub(crate) fn schluessel(teil: &str) -> String {
    let name = teil
        .split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !proxy_plan::verbotenes_zeichen(*c) && !('\u{206A}'..='\u{206F}').contains(c))
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_uppercase()
        .to_lowercase();
    match name.strip_prefix("git~") {
        Some(n) if n.starts_with(|c: char| c.is_ascii_digit()) => ".git".into(),
        _ => name,
    }
}

/// Gibt es unter `p` eine Datei, die ein Programm als Skript startet? Was nicht lesbar ist, zählt.
pub(crate) fn vorhandenes_skript(p: &Path) -> bool {
    let md = match std::fs::symlink_metadata(p) {
        Ok(md) => md,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    if !md.is_file() {
        return false;
    }
    // Auf manchen Datenträgern ist unter Linux jede Datei ausführbar; mit Endung zählt das nicht
    #[cfg(unix)]
    if p.extension().is_none()
        && std::os::unix::fs::PermissionsExt::mode(&md.permissions()) & 0o111 != 0
    {
        return true;
    }
    let mut kopf = [0u8; 2];
    match std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut kopf)) {
        Ok(()) => &kopf == b"#!",
        Err(e) => e.kind() != std::io::ErrorKind::UnexpectedEof,
    }
}

#[cfg(test)]
mod tests {
    use proxy_diagnostics::bestand::ablehnungsgrund;
    use proxy_policy::fs::FakeFs;
    use proxy_policy::Policy;
    use proxy_tasks::Principal;

    use super::*;

    /// Grund für `rel` in einem Projekt; Pfade, die schon die Richtlinie ablehnt, zählen als gesperrt.
    fn grund(rel: &str, flavor: PathFlavor, nur_lesen: bool) -> Option<&'static str> {
        let ganz = match flavor {
            PathFlavor::Windows => format!(r"E:\Projekte\rechner\{}", rel.replace('/', "\\")),
            PathFlavor::Posix => format!("/projekte/rechner/{rel}"),
        };
        match canonicalize(&ganz, flavor) {
            Ok(p) => name_gesperrt(&p, nur_lesen),
            Err(_) => Some("path"),
        }
    }

    const BEIDE: [PathFlavor; 2] = [PathFlavor::Windows, PathFlavor::Posix];

    #[test]
    fn jeder_eintrag_gilt_in_jeder_tiefe() {
        let mut dateien: Vec<String> = Vec::new();
        for o in VERSIONSVERWALTUNG.iter().chain(ORDNER) {
            dateien.push(format!("{o}/x"));
            dateien.push(format!("{o}/tief/notiz.md"));
        }
        dateien.extend(DATEIEN.iter().chain(EXPLORER).map(|d| (*d).to_owned()));
        for s in STAEMME {
            dateien.push((*s).to_owned());
            dateien.push(format!("{s}.win"));
        }
        dateien.extend(ENDUNGEN.iter().map(|e| format!("start.{e}")));
        assert!(dateien.len() > 200);
        for d in &dateien {
            for vorn in ["", "src/", "src/a/b/", "docs/x/", "neu/"] {
                for name in [d.clone(), d.to_uppercase()] {
                    for flavor in BEIDE {
                        let rel = format!("{vorn}{name}");
                        assert!(grund(&rel, flavor, false).is_some(), "{rel} ist frei");
                    }
                }
            }
        }
    }

    #[test]
    fn listen_sind_vergleichbar() {
        for l in [
            VERSIONSVERWALTUNG,
            ORDNER,
            DATEIEN,
            STAEMME,
            EXPLORER,
            ENDUNGEN,
        ] {
            let mut gesehen = std::collections::BTreeSet::new();
            for e in l {
                assert_eq!(schluessel(e), *e, "Schreibweise in der Liste");
                assert!(gesehen.insert(e), "{e} doppelt");
            }
        }
    }

    #[test]
    fn gewoehnliche_dateien_bleiben_frei() {
        for d in [
            "README.md",
            "notiz.md",
            "daten.txt",
            "config",
            "LICENSE",
            ".gitignore",
            ".editorconfig",
            ".clang-format",
            "makefile_lesen.c",
            "docs/makefile-hinweise.md",
            "src/head.c",
            "src/HEAD.h",
            "src/a/b/c.c",
            "src/build/x.c",
            "src/configure.c",
            "src/github/x.c",
            "src/git/x.c",
            "include/tief/mal.h",
            "tests/test_start.c",
            "daten/punkte.csv",
            "daten/x.json",
        ] {
            for flavor in BEIDE {
                assert_eq!(grund(d, flavor, false), None, "{d}");
            }
        }
    }

    /// Umgehungsversuche über die Schreibweise.
    #[test]
    fn schreibweisen() {
        for d in [
            ".GIT/config",
            ".Git/hooks/pre-commit",
            ".git./config",
            ".git /config",
            ".g\u{200B}it/config",
            ".g\u{206A}it/config",
            ".git\u{FEFF}/config",
            ".git::$INDEX_ALLOCATION/config",
            "GIT~1/config",
            "a/../.git/config",
            "a\\..\\.git\\config",
            "Makefile.",
            "makefile ",
            "makefile::$DATA",
            "Makefile:strom",
            "ma\u{200D}kefile",
            "CMakeListſ.txt",
            "HEAD.",
            "start.bat.",
            "start.BAT ",
            "start.bat::$DATA",
            "start.b\u{200B}at",
            "start.pſ1",
        ] {
            for flavor in BEIDE {
                // `\` trennt nur unter Windows; anderswo ist das Ganze ein einziger, fremder Name
                if flavor == PathFlavor::Posix && d.contains('\\') {
                    continue;
                }
                assert!(grund(d, flavor, false).is_some(), "{d:?} ist frei");
            }
        }
    }

    #[test]
    fn lesen_sperrt_nur_die_versionsverwaltung() {
        for d in [".git/config", "src/x/.GIT/HEAD", ".hg/hgrc", ".svn/entries"] {
            assert_eq!(
                grund(d, PathFlavor::Posix, true),
                Some(GRUND_VERSIONSVERWALTUNG)
            );
        }
        for d in ["Makefile", ".github/workflows/ci.yml", "build.sh", "HEAD"] {
            assert_eq!(grund(d, PathFlavor::Posix, true), None, "{d}");
        }
    }

    /// Die Regeln erlauben alles; trotzdem gilt die Sperre, und nur in eigenen Projekten.
    #[test]
    fn keine_regel_hebt_die_sperre_auf() {
        let regeln = "version = 1\n[[rule]]\nid = \"alles\"\neffect = \"allow\"\n\
                      categories = [\"read\", \"write\"]\npaths = [\"/p\", \"/etc\"]\n";
        let regeln = Policy::from_toml(regeln, PathFlavor::Posix).expect("regeln");
        let engine = Engine::new(regeln, FakeFs::default());
        let projekt = Schutz::Projekt(canonicalize("/p/rechner", PathFlavor::Posix).ok());
        let fragen = |schutz: &Schutz, art, pfad: &str| {
            let mut a = Action::new(Principal::Agent("coder".into()), art);
            a.path = Some(pfad.to_owned());
            entscheiden(&engine, schutz, &a, None, false)
        };
        for (pfad, soll) in [
            ("/p/rechner/README.md", None),
            ("/p/rechner/neu/tief/x.c", None),
            ("/p/rechner/src/.git/config", Some(GRUND_VERSIONSVERWALTUNG)),
            ("/p/rechner/docs/Makefile", Some(GRUND_STARTWIRKUNG)),
            ("/p/anderes/src/x.c", Some(GRUND_AUSSERHALB)),
            ("/p/rechner2/x.c", Some(GRUND_AUSSERHALB)),
            ("/etc/passwd", Some(GRUND_AUSSERHALB)),
        ] {
            let d = fragen(&projekt, Category::Write, pfad);
            match soll {
                None => assert_eq!(d.effect, Effect::Allow, "{pfad}: {}", d.reason),
                Some(g) => assert_eq!((d.effect, d.reason.as_str()), (Effect::Deny, g), "{pfad}"),
            }
            assert_eq!(
                fragen(&Schutz::Keiner, Category::Write, pfad).effect,
                Effect::Allow
            );
            // Ein nicht lesbarer Task sperrt jedes Schreiben
            assert_eq!(
                fragen(&Schutz::Projekt(None), Category::Write, pfad).effect,
                Effect::Deny
            );
        }
        assert_eq!(
            fragen(&projekt, Category::Read, "/p/rechner/.git/config").reason,
            GRUND_VERSIONSVERWALTUNG
        );
        assert_eq!(
            fragen(&projekt, Category::Read, "/p/rechner/Makefile").effect,
            Effect::Allow
        );
    }

    #[test]
    fn vorhandene_skripte() {
        let o = tempfile::tempdir().expect("tempdir");
        let datei = |name: &str, inhalt: &str| {
            let p = o.path().join(name);
            std::fs::write(&p, inhalt).expect("datei");
            p
        };
        assert!(vorhandenes_skript(&datei("starten", "#!/bin/sh\n")));
        assert!(vorhandenes_skript(&datei("starten.txt", "#!/bin/sh\n")));
        for (name, inhalt) in [("leer", ""), ("eins", "#"), ("text", "Hallo\n")] {
            assert!(!vorhandenes_skript(&datei(name, inhalt)), "{name}");
        }
        assert!(!vorhandenes_skript(&o.path().join("fehlt")));
        assert!(!vorhandenes_skript(o.path()));
        #[cfg(unix)]
        for (name, soll) in [("werkzeug", true), ("tabelle.csv", false)] {
            use std::os::unix::fs::PermissionsExt;
            let p = datei(name, "x\n");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            assert_eq!(vorhandenes_skript(&p), soll, "{name}");
        }
    }

    /// Der Bericht nennt jede Sperre beim Namen ([`crate::einsicht`]).
    #[test]
    fn jeder_grund_hat_einen_namen() {
        for (g, name) in [
            (GRUND_VERSIONSVERWALTUNG, "geschützte Versionsverwaltung"),
            (GRUND_STARTWIRKUNG, "Datei mit Startwirkung"),
            (GRUND_SKRIPT, "vorhandenes Skript"),
            (GRUND_AUSSERHALB, "Schreiben nur im Projekt"),
        ] {
            assert_eq!(ablehnungsgrund(g), name);
        }
    }

    /// Nur dieses Modul fragt die Regeln: Eine zweite Stelle ginge an der Sperre vorbei.
    #[test]
    fn eine_einzige_stelle_fragt_die_regeln() {
        fn quellen(ordner: &Path, aus: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(ordner).expect("src") {
                let p = e.expect("Eintrag").path();
                if p.is_dir() {
                    quellen(&p, aus);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    aus.push(p);
                }
            }
        }
        let mut alle = Vec::new();
        quellen(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut alle,
        );
        assert!(alle.len() > 30);
        let gesucht = concat!(".eval", "uate(");
        let stellen: Vec<String> = alle
            .iter()
            .flat_map(|p| {
                let n = std::fs::read_to_string(p)
                    .expect("Quelle")
                    .matches(gesucht)
                    .count();
                let name = p.file_name().expect("Name").to_string_lossy().into_owned();
                std::iter::repeat_n(name, n)
            })
            .collect();
        assert_eq!(stellen, ["startwirkung.rs"]);
    }
}
