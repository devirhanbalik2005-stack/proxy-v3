//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, „Fertig, wenn“ 1 und 2; ADR-036) mit echtem
//! Broker und GCC: ein Auftrag in einem neu angelegten Projekt, geführt von `proxy-goose auftrag`.
//! Der Broker startet über `src/broker_start.rs` (Launcher), baut und testet im AppContainer.
//! Modell = Skript-Server (**kein Modell**, keine Aussage über Leistung).
//!
//! - AUFTRAG-00 `projekt neu`, `store anlegen`, `broker einrichten`. Das Projekt liegt im
//!   gewöhnlichen Temp-Ordner, außerhalb der Ordner des Brokers; Rechte ändert niemand.
//! - AUFTRAG-01 falsche Zeichen stimmen nicht zu; der erste Arbeitsplan wird abgelehnt, zum zweiten,
//!   vom Modell, hält der Mensch an, kein Lauf im Container.
//! - AUFTRAG-02 derselbe Befehl setzt fort: Bau und Tests im Container, Schreiben nach `.git`
//!   abgelehnt, Bericht „fertig und geprüft“, Exit-Code 0.
//! - AUFTRAG-03 der Befehl aus dem Bericht baut das Programm außerhalb der Sandbox.
//! - AUFTRAG-04 zweiter Auftrag mit rotem Test: Bericht „gescheitert“ mit der Meldung des Tests.
//!
//! Schritt 6 (Plan „Teil A“, ADR-037), Testmatrix 1 bis 7 und 9:
//!
//! - AUFTRAG-05 der Abschnitt „Einsicht“ nach jedem Ausgang (unterbrochen, fertig, gescheitert,
//!   abgebrochen, nicht geprüft) stimmt mit `trace.json` überein und enthält keine Inhalte; mit
//!   beschädigten und ohne Messdaten erscheint der Bericht trotzdem.
//! - AUFTRAG-06 mit Arbeitsordner schreibt das Modell im ganzen Projekt; `.git` und Dateien mit
//!   Startwirkung bleiben in jeder Tiefe zu.
//! - AUFTRAG-07 Umwege: Schreibweisen von Windows, Kurzname, Dateistrom, Junction, harter Link.
//! - AUFTRAG-08 kein Start außerhalb des Arbeitsordners, auch nicht über eine Junction, mit dem
//!   Proxy im Arbeitsordner oder beim Fortsetzen.
//!
//! Schritt 6b (Teil B, ADR-038): Arbeitsordner auf dem Laufwerk des Testprogramms, `zugriff =
//! laufwerk`. Die Verwaltung bleibt, wo sie ist.
//!
//! - AUFTRAG-09 ein Ja gilt für einen Ordner; falsche Zeichen, leere Eingabe, Unterbrechung, Neustart
//!   und Nein ändern nichts.
//! - AUFTRAG-10 ein Ja gilt nicht nebenan, nicht für Skripte und nicht im nächsten Auftrag; nach fünf
//!   Rückfragen ist Schluss.
//! - AUFTRAG-11 Broker, Sandbox, Verwaltung, Zugangsdaten und `.git` bleiben zu, auch zum Lesen.
//! - AUFTRAG-12 Lesen außerhalb des Projekts und auf dem anderen Laufwerk; Schreiben dorthin nie.
//!
//! ADR-041 (Plan „Proxy einfacher machen“, Nr. 5), im Auftrag von AUFTRAG-02:
//!
//! - AUFTRAG-13 das Modell startet das Programm im Container mit Argumenten und Eingabetext und sieht
//!   Ausgabe und Exit-Code; beide Starts stehen im Bericht.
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

#[path = "gemeinsam/einsichtpruefung.rs"]
mod einsichtpruefung;

#[path = "gemeinsam/laufwerkfaelle.rs"]
#[allow(dead_code)] // `werkstatt` ist für den Testbroker
mod laufwerkfaelle;

#[path = "gemeinsam/schreibfaelle.rs"]
mod schreibfaelle;

use std::path::PathBuf;
use std::process::Command;

use broker_start::LauncherQuelle;
use einsichtpruefung::{abschnitt, alle_texte, nachrechnen};
use gemeinsam::auftraghilfe::{plan_einreichen, Tippt, Werkstatt};
use gemeinsam::e2ehilfe::umgebung;
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zughilfe::{chat_anfragen, laufzeit, pfad, rufen, skript, text, texte, ALIAS};
use proxy_tasks::TaskState;
use serde_json::json;
use Tippt::{FalschesJa, Ja, Zeile};

const TEST_MAL: &str = "#include \"mal.h\"\n#include \"pruefen.h\"\n\n\
                        int main(void)\n{\n    PRUEFE(mal(6, 7) == 42);\n    return 0;\n}\n";

/// Zeigt, was ankommt: Argument, Eingabe und (über den Exit-Code) die Entscheidung des Programms.
const HAUPTPROGRAMM: &str = "#include <stdio.h>\n#include <string.h>\n\n#include \"mal.h\"\n\n\
                             int main(int argc, char **argv)\n{\n    char zeile[32];\n\n\
                             \x20   printf(\"%d args, first %s, mal %d\\n\", argc - 1,\n\
                             \x20          argc > 1 ? argv[1] : \"-\", mal(6, 7));\n\
                             \x20   while (fgets(zeile, sizeof zeile, stdin) != NULL)\n    {\n\
                             \x20       printf(\"stdin %s\", zeile);\n    }\n\
                             \x20   return argc > 1 && strcmp(argv[1], \"abc\") == 0 ? 2 : 0;\n}\n";

/// Ein Aufruf von `proxy_verify__start`.
fn start(argumente: serde_json::Value) -> Chat {
    Chat {
        werkzeug: Some((proxy_goose_bridge::start::WERKZEUG_VOLL.into(), argumente)),
        ..Chat::default()
    }
}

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
    let programme = [u.exe, u.konfig, pruefling];
    let mut w = Werkstatt::mit_broker(server.port, quelle, |_| programme.clone());

    // AUFTRAG-00
    w.einrichten();
    std::fs::create_dir_all(w.proj.join(".git").join("hooks")).expect("mkdir");
    println!("AUFTRAG-00 ok: Projekt {} angelegt", pfad(&w.proj));

    // AUFTRAG-01
    let titel = "Implement mal with a test";
    server.aendern(|k| {
        k.folge = vec![
            plan_einreichen("rechner-1", "Add mal()", &[("s1", titel)]),
            text("Plan submitted."),
        ]
        .into()
    });
    let auftrag = ("Beschreiben Sie den Auftrag", Zeile("Add mal()."));
    let ende = ("> ", Zeile("ENDE"));
    let (code, bericht, gespraech) = w.auftrag(&[
        auftrag,
        ende,
        ("Arbeitsplan, Version 1", FalschesJa),
        ("Es ist nichts entschieden.", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Bitte mit Test.")),
        ("Arbeitsplan, Version 2", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(w.ereignisse("approval.drawn").is_empty(), "kein Prüflauf");
    println!("AUFTRAG-01 ok: abgelehnt, neu geplant, angehalten ohne Prüflauf");
    nachrechnen(&bericht);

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
            w.w("app/main.c", HAUPTPROGRAMM),
            start(json!({ "arguments": ["25,5 C", "x"], "input": "7 8\nlast" })),
            start(json!({ "arguments": ["abc"] })),
            text("Added mal() with a test."),
        ]
        .into()
    });
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        ("Arbeitsplan, Version 2", Ja),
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
    let gebaut = nachrechnen(&bericht);
    let e = abschnitt(&bericht);
    let regel = "- write in .git/hooks, 1-mal. Regel: ";
    assert!(e.contains(regel), "{regel:?} fehlt in: {e}");
    let us = &gebaut["zeiten"]["arten"]["build_test"]["wanduhr_us"];
    assert!(us.as_u64().expect("Zahl") > 0, "Bauen im Container zählt");
    for wort in ["pre-commit", "mal.c", "PRUEFE", "Add mal", "Implement"] {
        assert!(!e.contains(wort), "{wort} steht in: {e}");
    }

    // AUFTRAG-13
    let antworten: Vec<String> = chat_anfragen(&server).iter().flat_map(texte).collect();
    for teile in [
        [
            "| 2 args, first 25,5 C, mal 42\n",
            "| stdin 7 8\n| stdin last\n",
            "Exit code 0.",
        ],
        ["| 1 args, first abc, mal 42\n", "(1 lines;", "Exit code 2."],
    ] {
        assert!(
            antworten
                .iter()
                .any(|a| teile.iter().all(|t| a.contains(t))),
            "{teile:?} fehlt in: {antworten:?}"
        );
    }
    let starts = "- mit „25,5 C“ „x“, Eingabe 8 Bytes: Exit-Code 0\n- mit „abc“: Exit-Code 2\n";
    assert!(bericht.contains(starts), "{bericht}");
    println!("AUFTRAG-13 ok: Programm im Container mit Argumenten und Eingabe gestartet");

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

    // Beschädigte und fehlende Messdaten: Der Bericht erscheint trotzdem und nennt den Grund
    assert_eq!(w.bericht(), bericht, "Lesen rechnet dasselbe");
    let (rest, _) = bericht.split_once("\n## Einsicht\n").expect("Einsicht");
    let spur = w.auftragsordner("rechner-1").join("spur");
    let (datei, _) = alle_texte(&spur).pop().expect("Messdatei");
    std::fs::write(&datei, b"\xff\xfe kaputt").expect("Messdatei");
    let kaputt = w.bericht();
    std::fs::remove_dir_all(&spur).expect("Messdaten");
    let ohne = w.bericht();
    for (b, grund) in [
        (&kaputt, "Messdateien nicht lesbar."),
        (&ohne, "Zu diesem Auftrag gibt es keine Messdaten."),
    ] {
        assert!(b.starts_with(rest), "{b}");
        let e = abschnitt(b);
        assert!(e.contains(grund), "{grund:?} fehlt in: {e}");
        assert!(e.contains("nicht getrennt messbar"), "{e}");
    }

    // AUFTRAG-04
    server.aendern(|k| {
        let rot = TEST_MAL.replace("== 42", "== 43");
        k.folge = vec![w.w("tests/test_mal.c", &rot)].into()
    });
    let (code, bericht, gespraech) = w.auftrag(&[
        ("Beschreiben Sie den Auftrag", Zeile("Test mal().")),
        ende,
        ("Arbeitsplan, Version 1", Ja),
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
    nachrechnen(&bericht);

    // AUFTRAG-05
    let (code, bericht, gespraech) = w.auftrag(&[(schreibfaelle::OFFEN, Zeile("abbrechen"))]);
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    nachrechnen(&bericht);
    println!("AUFTRAG-05 ok: Einsicht nach jedem Ausgang, auch ohne Messdaten:");
    println!("{}", abschnitt(&ohne));

    // AUFTRAG-06
    let alle = schreibfaelle::mit_arbeitsordner(&mut w);
    let bericht = schreibfaelle::ganzes_projekt(&w, &server, &alle);
    let t = nachrechnen(&bericht);
    assert!(t["ablehnungen"].as_array().expect("Liste").len() > 10);
    println!("AUFTRAG-06 ok: im ganzen Projekt geschrieben, .git und Startwirkung zu:");
    println!("{bericht}");

    // AUFTRAG-07
    nachrechnen(&schreibfaelle::umwege(&w, &server, &alle));
    println!("AUFTRAG-07 ok: kein Umweg führt an der Sperre vorbei");

    // AUFTRAG-08
    schreibfaelle::ausserhalb(&mut w, &alle);
    schreibfaelle::fortsetzen(&w, &server, &alle);
    println!("AUFTRAG-08 ok: außerhalb des Arbeitsordners startet nichts");

    // AUFTRAG-09
    let (_ordner, alle) = laufwerkfaelle::auf_das_laufwerk(&mut w);
    let bericht = laufwerkfaelle::ja_fuer_einen_ordner(&w, &server, &alle);
    nachrechnen(&bericht);
    laufwerkfaelle::ohne_ja_keine_aenderung(&w, &server, &alle);
    println!("AUFTRAG-09 ok: geschrieben nur nach dem Ja des Menschen:");
    println!("{bericht}");

    // AUFTRAG-10
    laufwerkfaelle::ja_gilt_nur_dort(&w, &server, &alle);
    laufwerkfaelle::startwirkung_im_projekt(&w, &server);
    laufwerkfaelle::nach_fuenf_ist_schluss(&w, &server, &alle);
    println!("AUFTRAG-10 ok: ein Ja gilt nur für seinen Ordner und Auftrag");

    // AUFTRAG-11
    let mut zu = programme.to_vec();
    zu.push(PathBuf::from(&w.einstellungen));
    zu.push(PathBuf::from(&w.einstellungen).with_file_name("profile.toml"));
    let bericht = laufwerkfaelle::gesperrtes_bleibt_zu(&w, &server, &alle, &zu);
    nachrechnen(&bericht);
    println!("AUFTRAG-11 ok: der Proxy selbst und Zugangsdaten bleiben zu");

    // AUFTRAG-12
    laufwerkfaelle::lesen_ausserhalb(&w, &server, &alle);
    laufwerkfaelle::andere_laufwerke(&w, &server, &alle);
    println!("AUFTRAG-12 ok: anderes Laufwerk nur gelesen");

    let (code, _, err) = rufen(&["pruefen", "--db", &pfad(&w.db)]);
    assert_eq!(code, 0, "{err}");
    println!("AUFTRAG-ENDE ok");
}
