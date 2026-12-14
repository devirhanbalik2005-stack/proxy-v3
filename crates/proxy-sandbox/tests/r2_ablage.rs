//! R-2: Event Store fuer das Harness (`proxy_sandbox::ablage`), Tests mit echten Prozessen und
//! echten Rechten.
//!
//! * R2-6: Ein zweiter Prozess bekommt `harness.lock` nicht, solange der erste den Event Store
//!   offen haelt; danach schon. Der zweite Prozess ist dieses Testprogramm selbst
//!   (`r2_6_helfer`, nur mit gesetzter Umgebungsvariable aktiv). Alle Plattformen.
//! * R2-5 (nur Windows, nur in der CI): Fremde Schreibrechte auf Ordner oder Datei werden
//!   abgelehnt. Aendert die Rechte eines vom Test angelegten Temp-Ordners mit `icacls`; laeuft
//!   darum nur mit `--ignored` im Job `broker e2e` (`SB_CI_WEGWERFPROFIL=1`).

use std::path::PathBuf;
use std::process::Command;

use proxy_sandbox::ablage::{oeffnen, AblageFehler};

const VAR: &str = "PROXY_R2_DATEI";

#[test]
#[ignore = "nur als zweiter Prozess von r2_6_zweiter_prozess"]
fn r2_6_helfer() {
    let Some(d) = std::env::var_os(VAR) else {
        return;
    };
    match oeffnen(&PathBuf::from(d)) {
        Err(AblageFehler::Gesperrt(_)) => println!("R2-6 GESPERRT"),
        Ok(_) => println!("R2-6 ERHALTEN"),
        Err(e) => println!("R2-6 FEHLER {e}"),
    }
}

#[test]
fn r2_6_zweiter_prozess() {
    let d = tempfile::tempdir().expect("tempdir");
    let db = d.path().join("ereignisse.db");
    let zweiter = || {
        let a = Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                "r2_6_helfer",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(VAR, &db)
            .output()
            .expect("zweiter Prozess");
        String::from_utf8_lossy(&a.stdout).into_owned()
    };
    let erster = oeffnen(&db).expect("erster");
    let aus = zweiter();
    assert!(aus.contains("R2-6 GESPERRT"), "{aus}");
    drop(erster);
    let aus = zweiter();
    assert!(aus.contains("R2-6 ERHALTEN"), "{aus}");
}

#[cfg(windows)]
#[test]
#[ignore = "nur in der CI (broker e2e, SB_CI_WEGWERFPROFIL=1): aendert Rechte eines Test-Ordners"]
fn r2_5_fremde_schreibrechte_abgelehnt() {
    assert_eq!(
        std::env::var("SB_CI_WEGWERFPROFIL").as_deref(),
        Ok("1"),
        "R2-5 NICHT AUSGEFUEHRT - nur in der CI"
    );
    use std::path::Path;
    let icacls = |pfad: &Path, recht: &str| {
        let a = Command::new("icacls")
            .arg(pfad)
            .args(["/grant", recht])
            .output()
            .expect("icacls");
        assert!(
            a.status.success(),
            "icacls {recht}: {}",
            String::from_utf8_lossy(&a.stdout)
        );
    };
    let abgelehnt = |db: &Path, sid: &str, was: &str| match oeffnen(db) {
        Err(AblageFehler::Rechte(t)) => assert!(t.contains(sid) && t.starts_with(was), "{t}"),
        Err(e) => panic!("falscher Fehler: {e}"),
        Ok(_) => panic!("{was} mit Schreibrecht fuer {sid} nicht abgelehnt"),
    };
    // Ordner: Authentifizierte Benutzer mit Aendern (wie ein Ordner direkt unter C:\)
    let d = tempfile::tempdir().expect("tempdir");
    let db = d.path().join("ereignisse.db");
    drop(oeffnen(&db).expect("vorher in Ordnung"));
    icacls(d.path(), "*S-1-5-11:(OI)(CI)M");
    abgelehnt(&db, "S-1-5-11", "Ordner");
    // Datei: Jeder mit Aendern, nur auf der Datei
    let d = tempfile::tempdir().expect("tempdir");
    let db = d.path().join("ereignisse.db");
    drop(oeffnen(&db).expect("vorher in Ordnung"));
    icacls(&db, "*S-1-1-0:M");
    abgelehnt(&db, "S-1-1-0", "Datei");
    println!("R2-5 ok: Schreibrechte fuer S-1-5-11 (Ordner) und S-1-1-0 (Datei) abgelehnt");
}

/// AP 4.G, RM-4 (nur Windows, nur in der CI): eine Konfigurationsdatei des Harness wird mit
/// fremden Schreibrechten auf Ordner oder Datei nicht gelesen (`geschuetzt_lesen`).
#[cfg(windows)]
#[test]
#[ignore = "nur in der CI (broker e2e, SB_CI_WEGWERFPROFIL=1): aendert Rechte eines Test-Ordners"]
fn rm4_geschuetzt_lesen_fremde_schreibrechte_abgelehnt() {
    assert_eq!(
        std::env::var("SB_CI_WEGWERFPROFIL").as_deref(),
        Ok("1"),
        "RM-4 NICHT AUSGEFUEHRT - nur in der CI"
    );
    use proxy_sandbox::ablage::geschuetzt_lesen;
    use std::path::Path;
    let icacls = |pfad: &Path, recht: &str| {
        let a = Command::new("icacls")
            .arg(pfad)
            .args(["/grant", recht])
            .output()
            .expect("icacls");
        assert!(a.status.success(), "icacls {recht}");
    };
    let abgelehnt = |p: &Path, sid: &str, was: &str| match geschuetzt_lesen(p, 4096) {
        Err(AblageFehler::Rechte(t)) => assert!(t.contains(sid) && t.starts_with(was), "{t}"),
        Err(e) => panic!("falscher Fehler: {e}"),
        Ok(_) => panic!("{was} mit Schreibrecht fuer {sid} gelesen"),
    };
    let d = tempfile::tempdir().expect("tempdir");
    let p = d.path().join("profile.toml");
    std::fs::write(&p, "format = 1\n").expect("schreiben");
    assert_eq!(geschuetzt_lesen(&p, 4096).expect("vorher"), "format = 1\n");
    icacls(d.path(), "*S-1-5-11:(OI)(CI)M");
    abgelehnt(&p, "S-1-5-11", "Ordner");
    let d = tempfile::tempdir().expect("tempdir");
    let p = d.path().join("profile.toml");
    std::fs::write(&p, "format = 1\n").expect("schreiben");
    icacls(&p, "*S-1-1-0:M");
    abgelehnt(&p, "S-1-1-0", "Datei");
    println!("RM-4 ok: Profildatei mit Schreibrecht fuer S-1-5-11 (Ordner) und S-1-1-0 (Datei) nicht gelesen");
}
