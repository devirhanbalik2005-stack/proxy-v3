//! `goose-holen`: holt Goose fest auf einen Upstream-Commit und wendet die
//! Patches der Bridge an (ADR-018, AP 4.C G-1).
//!
//! Ergebnis ist `goose-bridge/upstream/goose` (von Git ignoriert). Der Bridge-
//! Workspace bindet Goose per Pfad daraus ein. Gebraucht wird nur `git`.
//!
//! Ablauf: leerer Ordner `upstream/goose.neu`, flacher Abruf genau des Commits
//! (nur `crates/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`,
//! `LICENSE`), Prüfung des Commits, je Patch `git apply --check` und
//! `git apply`, dann Vergleich des entstandenen Baums (`git write-tree`) mit
//! dem erwarteten. Erst danach wird `goose.neu` zu `goose` umbenannt.
//!
//! Gibt es `upstream/goose` schon, wird nur geprüft (ohne Netz). Weicht der
//! Stand ab, bricht das Werkzeug ab und löscht nichts.
//!
//! Aufruf (aus dem Repository-Wurzelordner):
//! `cargo run --locked --manifest-path goose-bridge/holen/Cargo.toml`
//! Mit `-- --pruefen` wird nur geprüft und nie abgerufen.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Was geholt wird. Ändert sich der Upstream-Stand oder ein Patch, ändern
/// sich `commit` bzw. `baum` mit (im selben Commit wie der Patch).
struct Quelle<'a> {
    url: &'a str,
    commit: &'a str,
    /// Dateinamen in `patches/`, in der Reihenfolge der Anwendung.
    patches: &'a [&'a str],
    /// Baum nach allen Patches (`git write-tree`).
    baum: &'a str,
    /// Pfade für den Sparse-Checkout (Muster ohne Cone-Modus).
    pfade: &'a [&'a str],
}

const GOOSE: Quelle<'static> = Quelle {
    url: "https://github.com/aaif-goose/goose",
    commit: "9cb35ed08b11047936e5ffb9b35197d307a0fad5",
    patches: &["P-A.patch", "P-B.patch", "P-C.patch"],
    baum: "2e9a6b7fdf54e33db7bdc06bdb2754ef4acbb24d",
    pfade: &[
        "/crates/",
        "/Cargo.toml",
        "/Cargo.lock",
        "/rust-toolchain.toml",
        "/LICENSE",
    ],
};

#[derive(Debug)]
enum Fehler {
    Git { schritt: String, ausgabe: String },
    Abweichung(String),
    Io { was: String, fehler: std::io::Error },
}

impl fmt::Display for Fehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fehler::Git { schritt, ausgabe } => {
                write!(f, "git {schritt} fehlgeschlagen: {ausgabe}")
            }
            Fehler::Abweichung(text) => f.write_str(text),
            Fehler::Io { was, fehler } => write!(f, "{was}: {fehler}"),
        }
    }
}

fn io(was: impl Into<String>) -> impl FnOnce(std::io::Error) -> Fehler {
    let was = was.into();
    move |fehler| Fehler::Io { was, fehler }
}

/// Führt `git` im Ordner `ordner` aus und gibt die Standardausgabe zurück.
fn git(ordner: &Path, args: &[&str]) -> Result<String, Fehler> {
    let schritt = args.join(" ");
    let ausgabe = Command::new("git")
        .args(args)
        .current_dir(ordner)
        // Nie nach Zugangsdaten fragen: der Abruf ist öffentlich.
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(io(format!("git {schritt} starten")))?;
    if !ausgabe.status.success() {
        return Err(Fehler::Git {
            schritt,
            ausgabe: String::from_utf8_lossy(&ausgabe.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&ausgabe.stdout).trim().to_string())
}

/// Prüft einen vorhandenen Stand: Commit und Baum nach den Patches.
fn pruefen(quelle: &Quelle<'_>, ziel: &Path) -> Result<(), Fehler> {
    let kopf = git(ziel, &["rev-parse", "HEAD"])?;
    if kopf != quelle.commit {
        return Err(Fehler::Abweichung(format!(
            "{} steht auf {kopf}, erwartet {}",
            ziel.display(),
            quelle.commit
        )));
    }
    // Index auf den Arbeitsstand bringen, dann den Baum bilden. Ignorierte
    // Dateien (etwa target/) zählen nicht mit.
    git(ziel, &["add", "--all"])?;
    let baum = git(ziel, &["write-tree"])?;
    if baum != quelle.baum {
        return Err(Fehler::Abweichung(format!(
            "{} hat den Baum {baum}, erwartet {} (Upstream {} mit {})",
            ziel.display(),
            quelle.baum,
            &quelle.commit[..7],
            quelle.patches.join(", ")
        )));
    }
    Ok(())
}

/// Holt den Commit nach `neu`, wendet die Patches an und prüft das Ergebnis.
fn abrufen(quelle: &Quelle<'_>, patches: &Path, neu: &Path) -> Result<(), Fehler> {
    std::fs::create_dir_all(neu).map_err(io(format!("{} anlegen", neu.display())))?;
    git(neu, &["init", "--quiet"])?;
    for (schluessel, wert) in [
        // Bytes wie im Upstream (die Patches und der Baum hängen daran).
        ("core.autocrlf", "false"),
        ("core.eol", "lf"),
        // Tiefe Pfade unter Windows.
        ("core.longpaths", "true"),
        ("advice.detachedHead", "false"),
    ] {
        git(neu, &["config", schluessel, wert])?;
    }
    git(neu, &["remote", "add", "origin", quelle.url])?;
    let mut sparse = vec!["sparse-checkout", "set", "--no-cone"];
    sparse.extend(quelle.pfade);
    git(neu, &sparse)?;
    git(
        neu,
        &[
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "--filter=blob:none",
            "origin",
            quelle.commit,
        ],
    )?;
    git(neu, &["checkout", "--quiet", "--detach", "FETCH_HEAD"])?;
    let kopf = git(neu, &["rev-parse", "HEAD"])?;
    if kopf != quelle.commit {
        return Err(Fehler::Abweichung(format!(
            "abgerufen wurde {kopf}, erwartet {}",
            quelle.commit
        )));
    }
    for name in quelle.patches {
        let datei = patches.join(name);
        let datei = datei.to_string_lossy();
        git(neu, &["apply", "--check", &datei])?;
        git(neu, &["apply", &datei])?;
        println!("angewendet: {name}");
    }
    pruefen(quelle, neu)
}

fn holen(quelle: &Quelle<'_>, wurzel: &Path, nur_pruefen: bool) -> Result<PathBuf, Fehler> {
    let ziel = wurzel.join("upstream").join("goose");
    let neu = wurzel.join("upstream").join("goose.neu");
    if ziel.exists() {
        pruefen(quelle, &ziel)?;
        return Ok(ziel);
    }
    if nur_pruefen {
        return Err(Fehler::Abweichung(format!(
            "{} fehlt (zuerst ohne --pruefen holen)",
            ziel.display()
        )));
    }
    if neu.exists() {
        return Err(Fehler::Abweichung(format!(
            "{} ist der Rest eines abgebrochenen Laufs; bitte entfernen und erneut holen",
            neu.display()
        )));
    }
    abrufen(quelle, &wurzel.join("patches"), &neu)?;
    std::fs::rename(&neu, &ziel).map_err(io(format!(
        "{} in {} umbenennen",
        neu.display(),
        ziel.display()
    )))?;
    Ok(ziel)
}

fn main() -> ExitCode {
    let mut nur_pruefen = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--pruefen" => nur_pruefen = true,
            anderes => {
                eprintln!("unbekannter Schalter {anderes} (erlaubt: --pruefen)");
                return ExitCode::from(2);
            }
        }
    }
    // goose-bridge/ (Elternordner dieses Pakets)
    let wurzel = match Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
        Some(wurzel) => wurzel.to_path_buf(),
        None => {
            eprintln!("Ordner goose-bridge nicht gefunden");
            return ExitCode::FAILURE;
        }
    };
    match holen(&GOOSE, &wurzel, nur_pruefen) {
        Ok(ziel) => {
            println!(
                "Goose {} mit {} bereit in {} (Baum {})",
                &GOOSE.commit[..7],
                GOOSE.patches.join(", "),
                ziel.display(),
                GOOSE.baum
            );
            ExitCode::SUCCESS
        }
        Err(fehler) => {
            eprintln!("goose-holen: {fehler}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    //! Gegen ein lokales Git-Repository (file://), ohne Netz. Braucht `git`.

    use super::*;

    /// Eigener Ordner je Test unter dem System-Temp, am Ende entfernt.
    struct Ordner(PathBuf);

    impl Ordner {
        fn neu(name: &str) -> Ordner {
            let pfad =
                std::env::temp_dir().join(format!("goose-holen-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&pfad);
            std::fs::create_dir_all(&pfad).expect("Testordner");
            Ordner(pfad)
        }
    }

    impl Drop for Ordner {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn schreiben(pfad: &Path, inhalt: &str) {
        if let Some(eltern) = pfad.parent() {
            std::fs::create_dir_all(eltern).expect("Ordner");
        }
        std::fs::write(pfad, inhalt).expect("Datei");
    }

    fn g(ordner: &Path, args: &[&str]) -> String {
        git(ordner, args).expect("git im Test")
    }

    /// Upstream mit einem Commit, ein Patch dazu und der erwartete Baum.
    struct Aufbau {
        _ordner: Ordner,
        url: String,
        commit: String,
        baum: String,
        wurzel: PathBuf,
    }

    fn aufbau(name: &str) -> Aufbau {
        let ordner = Ordner::neu(name);
        let upstream = ordner.0.join("upstream-quelle");
        std::fs::create_dir_all(&upstream).expect("Ordner");
        g(&upstream, &["init", "--quiet"]);
        for (k, v) in [
            ("user.name", "test"),
            ("user.email", "test@localhost"),
            ("core.autocrlf", "false"),
            ("uploadpack.allowAnySHA1InWant", "true"),
            ("uploadpack.allowFilter", "true"),
        ] {
            g(&upstream, &["config", k, v]);
        }
        schreiben(&upstream.join("crates/a/src/lib.rs"), "pub fn a() {}\n");
        schreiben(&upstream.join("Cargo.toml"), "[workspace]\n");
        schreiben(&upstream.join("docs/gross.txt"), "nicht gebraucht\n");
        g(&upstream, &["add", "--all"]);
        g(&upstream, &["commit", "--quiet", "-m", "upstream"]);
        let commit = g(&upstream, &["rev-parse", "HEAD"]);

        // Patch wie die echten: Änderung, git diff, zurücksetzen.
        schreiben(
            &upstream.join("crates/a/src/lib.rs"),
            "pub fn a() {}\npub fn b() {}\n",
        );
        let patch = g(&upstream, &["diff"]) + "\n";
        g(&upstream, &["add", "--all"]);
        let baum_voll = g(&upstream, &["write-tree"]);
        g(&upstream, &["reset", "--quiet", "--hard", "HEAD"]);

        let wurzel = ordner.0.join("goose-bridge");
        schreiben(&wurzel.join("patches/P-X.patch"), &patch);
        let pfad = upstream.display().to_string().replace('\\', "/");
        // file:///C:/... unter Windows, file:///tmp/... sonst.
        let url = format!(
            "file://{}{pfad}",
            if pfad.starts_with('/') { "" } else { "/" }
        );
        Aufbau {
            _ordner: ordner,
            url,
            commit,
            baum: baum_voll,
            wurzel,
        }
    }

    fn quelle<'a>(a: &'a Aufbau, baum: &'a str) -> Quelle<'a> {
        Quelle {
            url: &a.url,
            commit: &a.commit,
            patches: &["P-X.patch"],
            baum,
            pfade: &["/crates/", "/Cargo.toml"],
        }
    }

    #[test]
    fn holt_wendet_an_und_prueft() {
        let a = aufbau("ok");
        let ziel = holen(&quelle(&a, &a.baum), &a.wurzel, false).expect("holen");
        let lib = std::fs::read_to_string(ziel.join("crates/a/src/lib.rs")).expect("lib.rs");
        assert!(lib.contains("pub fn b()"));
        // Sparse: nicht gebrauchte Ordner fehlen, der Baum ist trotzdem vollständig.
        assert!(!ziel.join("docs").exists());
        assert!(!a.wurzel.join("upstream/goose.neu").exists());
        // Zweiter Lauf prüft nur.
        holen(&quelle(&a, &a.baum), &a.wurzel, true).expect("pruefen");
    }

    #[test]
    fn veraenderter_stand_wird_abgelehnt() {
        let a = aufbau("geaendert");
        let ziel = holen(&quelle(&a, &a.baum), &a.wurzel, false).expect("holen");
        schreiben(&ziel.join("crates/a/src/lib.rs"), "pub fn boese() {}\n");
        let fehler = holen(&quelle(&a, &a.baum), &a.wurzel, true).expect_err("Abweichung");
        assert!(fehler.to_string().contains("hat den Baum"), "{fehler}");
        // Nichts gelöscht.
        assert!(ziel.join("crates/a/src/lib.rs").exists());
    }

    #[test]
    fn falscher_baum_bricht_vor_dem_umbenennen_ab() {
        let a = aufbau("baum");
        let falsch = "0".repeat(40);
        let fehler = holen(&quelle(&a, &falsch), &a.wurzel, false).expect_err("Baum");
        assert!(fehler.to_string().contains("hat den Baum"), "{fehler}");
        assert!(!a.wurzel.join("upstream/goose").exists());
        // Der Rest bleibt stehen und blockiert den nächsten Lauf.
        let fehler = holen(&quelle(&a, &a.baum), &a.wurzel, false).expect_err("Rest");
        assert!(
            fehler.to_string().contains("abgebrochenen Laufs"),
            "{fehler}"
        );
    }

    #[test]
    fn nicht_passender_patch_wird_abgelehnt() {
        let a = aufbau("patch");
        schreiben(
            &a.wurzel.join("patches/P-X.patch"),
            "diff --git a/crates/a/src/lib.rs b/crates/a/src/lib.rs\n\
             --- a/crates/a/src/lib.rs\n\
             +++ b/crates/a/src/lib.rs\n\
             @@ -1 +1 @@\n\
             -pub fn gibt_es_nicht() {}\n\
             +pub fn x() {}\n",
        );
        let fehler = holen(&quelle(&a, &a.baum), &a.wurzel, false).expect_err("Patch");
        assert!(fehler.to_string().contains("git apply --check"), "{fehler}");
    }

    #[test]
    fn nur_pruefen_holt_nichts() {
        let a = aufbau("nurpruefen");
        let fehler = holen(&quelle(&a, &a.baum), &a.wurzel, true).expect_err("fehlt");
        assert!(fehler.to_string().contains("fehlt"), "{fehler}");
        assert!(!a.wurzel.join("upstream").exists());
    }

    #[test]
    fn goose_konstanten_sind_vollstaendig() {
        assert_eq!(GOOSE.commit.len(), 40);
        assert_eq!(GOOSE.baum.len(), 40);
        let patches = Path::new(env!("CARGO_MANIFEST_DIR")).join("../patches");
        for name in GOOSE.patches {
            assert!(patches.join(name).is_file(), "{name} fehlt");
        }
    }
}
