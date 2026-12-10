//! R-2, Test R2-6: Ein zweiter Prozess bekommt `harness.lock` nicht, solange der erste den Event
//! Store offen haelt; danach schon. Der zweite Prozess ist dieses Testprogramm selbst
//! (`r2_6_helfer`, nur mit gesetzter Umgebungsvariable aktiv).
//!
//! Unter Windows lehnt `ablage::oeffnen` bis zur Freigabe F-1 (DACL-Pruefung) jedes Oeffnen ab;
//! dort prueft bis dahin nur der Modelltest `r2_2_sperre_exklusiv` die Sperre.
#![cfg(unix)]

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
