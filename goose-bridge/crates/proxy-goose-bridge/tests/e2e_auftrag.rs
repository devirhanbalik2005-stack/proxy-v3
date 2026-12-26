//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, „Fertig, wenn“ 1 und 2; ADR-036) mit echtem
//! Broker und GCC: ein Auftrag in einem neu angelegten Projekt, geführt von `proxy-goose auftrag`.
//! Der Broker startet über `src/broker_start.rs` (Launcher), baut und testet im AppContainer.
//! Modell = Skript-Server (**kein Modell**, keine Aussage über Leistung).
//!
//! - AUFTRAG-00 `projekt neu`, `store anlegen`, `broker einrichten`. Das Projekt liegt im
//!   gewöhnlichen Temp-Ordner, außerhalb der Ordner des Brokers; Rechte ändert niemand.
//! - AUFTRAG-01 falsche Zeichen stimmen nicht zu; der erste Arbeitsplan wird abgelehnt, der zweite
//!   angenommen; am Prüfplan hält der Mensch an, kein Lauf im Container.
//! - AUFTRAG-02 derselbe Befehl setzt fort: Bau und Tests im Container, Schreiben nach `.git`
//!   abgelehnt, Bericht „fertig und geprüft“, Exit-Code 0.
//! - AUFTRAG-03 der Befehl aus dem Bericht baut das Programm außerhalb der Sandbox.
//! - AUFTRAG-04 zweiter Auftrag mit rotem Test: Bericht „gescheitert“ mit der Meldung des Tests.
//!
//! Läuft NUR in der Windows-CI (Job `gcc-einzelschritte`) mit dem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-goose-bridge --test e2e_auftrag -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_AUF_KONFIG`: Broker-Konfiguration mit `programm.pruefling` und eigenem, leerem
//!   `zustand_basis` (nie ein produktives)
//! * `PSB_AUF_PRUEFLING`: Pfad von `programm.pruefling`
//! * `PSB_GCC_TOOLCHAIN`: Ordner der Toolchain (für AUFTRAG-03)
//! * `PSB_ERHOEHT_ERLAUBT=ci` (der Runner läuft erhöht; nur der Test setzt den Schalter)
//!
//! Fehlt eine davon, meldet der Test "NICHT AUSGEFUEHRT"; die CI prüft die Kennungen bis
//! `AUFTRAG-ENDE ok`.
#![cfg(windows)]

mod gemeinsam;

// Derselbe Weg wie im Programm `proxy-goose` (der Architekturtest erlaubt den Launcher nur dort).
#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::path::PathBuf;
use std::process::Command;

use broker_start::LauncherQuelle;
use gemeinsam::auftraghilfe::{plan_einreichen, Tippt, Werkstatt};
use gemeinsam::e2ehilfe::umgebung;
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zughilfe::{laufzeit, pfad, rufen, skript, text, ALIAS};
use proxy_tasks::TaskState;
use Tippt::{FalschesJa, Ja, Zeile};

const TEST_MAL: &str = "#include \"mal.h\"\n#include \"pruefen.h\"\n\n\
                        int main(void)\n{\n    PRUEFE(mal(6, 7) == 42);\n    return 0;\n}\n";

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_AUF_KONFIG)"]
fn auftrag_e2e_mit_echtem_broker() {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let (Some(u), Some(pruefling), Some(toolchain)) = (
        umgebung("PSB_AUF_KONFIG"),
        var("PSB_AUF_PRUEFLING"),
        var("PSB_GCC_TOOLCHAIN"),
    ) else {
        println!(
            "NICHT AUSGEFUEHRT - PSB_GCC_BROKER, PSB_AUF_KONFIG, PSB_AUF_PRUEFLING oder \
             PSB_GCC_TOOLCHAIN fehlt"
        );
        return;
    };
    let rt = laufzeit();
    let server = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    let w = Werkstatt::mit_broker(server.port, quelle, |_| [u.exe, u.konfig, pruefling]);

    // AUFTRAG-00
    w.einrichten();
    std::fs::create_dir_all(w.proj.join(".git").join("hooks")).expect("mkdir");
    println!("AUFTRAG-00 ok: Projekt {} angelegt", pfad(&w.proj));

    // AUFTRAG-01
    let plan = |task: &str, id: &str, titel: &str| {
        [
            plan_einreichen(task, "Add mal()", &[(id, titel)]),
            text("Plan submitted."),
        ]
    };
    server.aendern(|k| {
        k.folge = plan("rechner-1", "s1", "Implement mal")
            .into_iter()
            .chain(plan("rechner-1", "s1", "Implement mal with a test"))
            .collect()
    });
    let auftrag = ("Beschreiben Sie den Auftrag", Zeile("Add mal()."));
    let ende = ("> ", Zeile("ENDE"));
    let pruefplan = "Prüfplan für";
    let (code, bericht, gespraech) = w.auftrag(&[
        auftrag,
        ende,
        ("Arbeitsplan, Version 1", FalschesJa),
        ("Es ist nichts entschieden.", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Bitte mit Test.")),
        ("Arbeitsplan, Version 2", Ja),
        (pruefplan, Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(w.ereignisse("approval.drawn").is_empty(), "kein Prüflauf");
    println!("AUFTRAG-01 ok: abgelehnt, neu geplant, angehalten ohne Prüflauf");

    // AUFTRAG-02
    server.aendern(|k| {
        k.folge = vec![
            w.w(".git/hooks/pre-commit", "#!/bin/sh\n"),
            w.w("src/mal.h", "int mal(int a, int b);\n"),
            w.w(
                "src/mal.c",
                "#include \"mal.h\"\n\nint mal(int a, int b)\n{\n    return a * b;\n}\n",
            ),
            w.w("tests/test_mal.c", TEST_MAL),
            text("Added mal() with a test."),
        ]
        .into()
    });
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        (pruefplan, Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(w.zustand("rechner-1"), TaskState::Completed);
    assert!(!w.proj.join(".git/hooks/pre-commit").exists());
    for teil in [
        "Ergebnis: fertig und geprüft",
        "- src/mal.c (neu)",
        "- Programm gebaut, ohne Fehler und Warnungen des Compilers",
        "- 2 Testprogramme gebaut und ausgeführt, alle bestanden",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    println!("AUFTRAG-02 ok: fortgesetzt, im Container gebaut und getestet, Bericht:");
    println!("{bericht}");

    // AUFTRAG-03
    let zeile = bericht
        .lines()
        .find_map(|z| z.strip_prefix("    gcc "))
        .expect("Befehl zum Selbstbauen");
    let bin = toolchain.join("bin");
    let aus = Command::new(bin.join("gcc.exe"))
        .args(zeile.split_whitespace())
        .current_dir(&w.proj)
        .env("PATH", &bin)
        .output()
        .expect("gcc");
    assert!(aus.status.success(), "{aus:?}");
    let aus = Command::new(w.proj.join("rechner.exe"))
        .output()
        .expect("rechner");
    assert!(aus.status.success() && !aus.stdout.is_empty(), "{aus:?}");
    println!("AUFTRAG-03 ok: gcc {zeile}");

    // AUFTRAG-04
    server.aendern(|k| {
        let mut f: Vec<_> = plan("rechner-2", "s1", "Test the edge case").into();
        f.push(w.w("tests/test_mal.c", &TEST_MAL.replace("== 42", "== 43")));
        k.folge = f.into()
    });
    let (code, bericht, gespraech) = w.auftrag(&[
        ("Beschreiben Sie den Auftrag", Zeile("Test mal().")),
        ende,
        ("Arbeitsplan, Version 1", Ja),
        (pruefplan, Ja),
        ("Der Auftrag kommt so nicht weiter.", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    for teil in [
        "Ergebnis: gescheitert",
        "- tests/test_mal.c\n",
        "Rezept tests: gebaut, aber ein Test ist gescheitert",
        "mal(6, 7) == 43",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    println!("AUFTRAG-04 ok: roter Test, Bericht gescheitert");

    let (code, _, err) = rufen(&["pruefen", "--db", &pfad(&w.db)]);
    assert_eq!(code, 0, "{err}");
    println!("AUFTRAG-ENDE ok");
}
