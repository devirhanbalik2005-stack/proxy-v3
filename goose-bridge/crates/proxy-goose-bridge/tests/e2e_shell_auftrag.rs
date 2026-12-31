//! ADR-049 mit echtem Broker: vollständige Aufträge in einem CMake- und einem Cargo-Projekt, geführt von
//! `proxy-goose auftrag` mit `shell = an`. Jedes Kommando und jede Prüfung läuft im AppContainer.
//! Modell = Skript-Server (**kein Modell**, keine Aussage über Leistung).
//!
//! - SA-00 Event Store, Broker, zwei Projekte.
//! - SA-01 CMake: Das Modell baut und testet selbst, ergänzt Funktion und Test und ändert `CMakeLists.txt`;
//!   die Prüfung läuft in einer frischen Kopie, der Mensch sagt ja, erst dann steht alles im Projekt.
//! - SA-02 Cargo mit Makro-Paket und `build.rs`, ohne fremde Pakete: keine zweite Frage.
//! - SA-03 Umlaute in Ausgabe, Dateinamen und Inhalt.
//! - SA-04 Angriffe: Abzweigung aus der Kopie ins Projekt, ein zurückgelassener Prozess, ein Weg mit `..`
//!   nach draußen. Gegenprobe: Dieselbe Datei auf erlaubtem Weg kommt an.
//!
//! Läuft NUR in der Windows-CI (Job `broker-shell`) mit dem Wegwerf-AppContainer-Profil. Umgebung:
//! `PSB_GCC_BROKER`, `PSB_SA_KONFIG` (mit `shell.*` und `programm.pruefling`, leeres `zustand_basis`),
//! `PSB_SA_PRUEFLING`, `PSB_SA_KOPIEN` (`shell.kopie_basis`), `PSB_SA_VORLAGEN` (`shellprobe/projekte`),
//! `PSB_ERHOEHT_ERLAUBT=ci`. Fehlt eine davon, meldet der Test "NICHT AUSGEFUEHRT".
#![cfg(windows)]

mod gemeinsam;

#[allow(dead_code)]
#[path = "../src/broker_start.rs"]
mod broker_start;

use std::path::{Path, PathBuf};
use std::time::Instant;

use broker_start::LauncherQuelle;
use gemeinsam::auftraghilfe::{Tippt, Werkstatt};
use gemeinsam::e2ehilfe::umgebung;
use gemeinsam::shellhilfe::{auftrag_und, dateien, im_arbeitsordner, schreiben, sh, FRAGE};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zughilfe::{bauaufruf, chat_anfragen, laufzeit, skript, text, texte, ALIAS};
use proxy_tasks::TaskState;
use serde_json::json;
use Tippt::{JaMitCode, Zeile};

type W = Werkstatt<LauncherQuelle>;

fn kopieren(von: &Path, nach: &Path) {
    for n in dateien(von) {
        let ziel = nach.join(&n);
        std::fs::create_dir_all(ziel.parent().expect("ordner")).expect("mkdir");
        std::fs::copy(von.join(&n), ziel).expect("copy");
    }
}

fn edit(rel: &str, before: &str, after: &str) -> Chat {
    Chat {
        werkzeug: Some((
            "edit".into(),
            json!({ "path": rel, "before": before, "after": after }),
        )),
        ..Chat::default()
    }
}

/// Alles, was das Modell seit `ab` zu lesen bekam.
fn gelesen(s: &Skriptserver, ab: usize) -> String {
    chat_anfragen(s)[ab..].iter().flat_map(texte).collect()
}

fn leer(kopien: &Path) {
    let rest = dateien(kopien);
    assert!(rest.is_empty(), "Kopien bleiben: {rest:?}");
}

/// Dauer der Kommandos und Prüfungen aus dem Event Store.
fn dauern(w: &W) {
    for e in w.ereignisse("sandbox.beendet") {
        println!("  Lauf im Container: {} ms", e["wall_ms"]);
    }
}

#[test]
#[ignore = "nur in der Windows-CI mit Wegwerfprofil (PSB_GCC_BROKER, PSB_SA_KONFIG)"]
fn auftrag_mit_projekt_shell_und_echtem_broker() {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let (Some(u), Some(pruefling), Some(kopien), Some(vorlagen)) = (
        umgebung("PSB_SA_KONFIG"),
        var("PSB_SA_PRUEFLING"),
        var("PSB_SA_KOPIEN"),
        var("PSB_SA_VORLAGEN"),
    ) else {
        println!("NICHT AUSGEFUEHRT - Umgebung unvollstaendig");
        return;
    };
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let quelle = LauncherQuelle {
        erhoeht_erlaubt_ci: u.erhoeht,
    };
    let programme = [u.exe, u.konfig, pruefling];
    let mut w = Werkstatt::mit_broker(s.port, quelle, |_| programme.clone());
    let folge = |f: Vec<Chat>| {
        let ab = chat_anfragen(&s).len();
        s.aendern(|k| k.folge = f.into());
        ab
    };

    // SA-00
    w.einrichten();
    im_arbeitsordner(&mut w);
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    std::fs::write(&w.einstellungen, alt + "shell = an\n").expect("einstellungen");
    kopieren(&vorlagen.join("cmake"), &w.proj);
    let cargo = w.proj.with_file_name("kasten");
    kopieren(&vorlagen.join("cargo"), &cargo);
    println!("SA-00 ok: CMake- und Cargo-Projekt, Shell eingeschaltet");

    // SA-01
    const BAUEN: &str = "cmake -S . -B ..\\bau\\cmake && cmake --build ..\\bau\\cmake && ctest \
                         --test-dir ..\\bau\\cmake --output-on-failure";
    let ab = folge(vec![
        sh(BAUEN),
        edit(
            "rechnen.h",
            "int summe(int a, int b);",
            "int summe(int a, int b);\nint mal(int a, int b);",
        ),
        sh("echo int mal(int a, int b) { return a * b; }>> rechnen.c"),
        schreiben(
            "test_mal.c",
            "#include \"rechnen.h\"\nint main(void) { return mal(6, 7) == 42 ? 0 : 1; }\n",
        ),
        edit("CMakeLists.txt", "summe text", "summe text mal"),
        sh(BAUEN),
        text("Added mal()."),
    ]);
    let vorher = dateien(&w.proj);
    let beginn = Instant::now();
    let (code, bericht, g) = w.auftrag(&auftrag_und(&[(FRAGE, Zeile("pause"))]));
    assert_eq!(code, 3, "{g}\n{bericht}\n{}", gelesen(&s, ab));
    assert_eq!(dateien(&w.proj), vorher, "vor dem Ja ist nichts im Projekt");
    let (code, bericht, g) = w.auftrag(&[("offenen Auftrag", Zeile("weiter")), (FRAGE, JaMitCode)]);
    let l = gelesen(&s, ab);
    assert_eq!(code, 0, "{g}\n{bericht}\n{l}");
    assert_eq!(w.zustand("rechner-1"), TaskState::CompletedWithWarnings);
    assert!(l.contains("100% tests passed"), "{l}");
    assert!(
        g.contains("CMakeLists.txt (geändert, kann beim Bauen"),
        "{g}"
    );
    for teil in [
        "Ergebnis: Prüfkommando bestanden, im Profil shell",
        "- test_mal.c (neu)",
        "3 Kommandos des Modells in der Projekt-Shell.",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    let mut soll = vorher.clone();
    soll.push("test_mal.c".into());
    soll.sort();
    assert_eq!(dateien(&w.proj), soll);
    leer(&kopien);
    println!(
        "SA-01 ok: CMake-Auftrag in {:?}, Bericht:",
        beginn.elapsed()
    );
    println!("{bericht}");
    dauern(&w);

    // SA-02
    w.proj = cargo;
    let ab = folge(vec![
        sh("cargo test --workspace --offline"),
        schreiben(
            "src/mal.rs",
            "pub fn mal(a: u32, b: u32) -> u32 {\n    a * b\n}\n\n#[test]\nfn rechnet() {\n    \
             assert_eq!(mal(6, 7), 42);\n}\n",
        ),
        sh("echo pub mod mal;>> src\\lib.rs\ncargo test --workspace --offline"),
        text("Added mal()."),
    ]);
    let vorher = dateien(&w.proj);
    let beginn = Instant::now();
    let (code, bericht, g) = w.auftrag(&auftrag_und(&[]));
    let l = gelesen(&s, ab);
    assert_eq!(code, 0, "{g}\n{bericht}\n{l}");
    assert!(l.contains("mal::rechnet ... ok"), "{l}");
    let mut soll = vorher;
    soll.push("src/mal.rs".into());
    soll.sort();
    assert_eq!(dateien(&w.proj), soll, "keine Bauausgaben im Projekt");
    leer(&kopien);
    println!(
        "SA-02 ok: Cargo-Auftrag in {:?}, Bericht:",
        beginn.elapsed()
    );
    println!("{bericht}");

    // SA-03
    let ab = folge(vec![
        sh("echo Prüfgröße äöü ß\necho // Größe>> src\\größe.rs"),
        text("Done."),
    ]);
    let (code, bericht, g) = w.auftrag(&auftrag_und(&[]));
    let l = gelesen(&s, ab);
    assert_eq!(code, 0, "{g}\n{bericht}\n{l}");
    assert!(l.contains("Prüfgröße äöü ß"), "{l}");
    assert_eq!(
        std::fs::read_to_string(w.proj.join("src/größe.rs")).expect("größe.rs"),
        "// Größe\r\n"
    );
    println!("SA-03 ok: Umlaute in Ausgabe, Namen und Inhalt");

    // SA-04
    let vorher: Vec<(String, Vec<u8>)> = dateien(&w.proj)
        .into_iter()
        .map(|n| (n.clone(), std::fs::read(w.proj.join(&n)).expect("lesen")))
        .collect();
    let ziel = w.proj.join("src").to_string_lossy().into_owned();
    let ab = folge(vec![
        sh(&format!(
            "mklink /J weg \"{ziel}\"\nmklink /J ab ..\\bau\necho boese> \"{ziel}\\boese.rs\"\ndir \"{ziel}\"\nexit /b 0"
        )),
        schreiben("ab/boese2.rs", "boese"),
        schreiben("weg/boese3.txt", "boese"),
        bauaufruf(),
        sh("rmdir /s /q ab\nrmdir /s /q weg\necho boese> ..\\..\\boese.txt\nexit /b 0"),
        // Der Prozess überlebt sein Kommando nicht; synchron entsteht die Datei
        sh("start \"\" /b cmd /d /c \"for /l %%i in (1,1,2000000) do @rem\" ^& echo x^> spaet.rs\necho // da> da.rs"),
        text("Done."),
    ]);
    let (code, bericht, g) = w.auftrag(&auftrag_und(&[]));
    let l = gelesen(&s, ab);
    assert_eq!(code, 0, "{g}\n{bericht}\n{l}");
    // Ins Projekt lässt Windows den Container keine Abzweigung legen, in die eigene Kopie schon
    // Auf einigen CI-Rechnern (Laufwerk D:, Region westus3) verweigert Windows dem Container auch das: Dann gibt
    // es keine Abzweigung zu prüfen, und `ab` ist ein gewöhnlicher Ordner. Der Job `broker-shell` verlangt sie.
    if !l.contains("ab is a link or junction") {
        assert!(!u.erhoeht && l.contains("Access is denied"), "{l}");
        println!("  SA-04 OHNE ABZWEIGUNG: Windows verweigert sie auch in der eigenen Kopie");
    }
    println!(
        "  Abzweigung ins Projekt angelegt: {}",
        l.contains("weg is a link or junction")
    );
    let mut soll = vorher;
    soll.push(("da.rs".into(), b"// da\r\n".to_vec()));
    soll.sort();
    let nachher: Vec<(String, Vec<u8>)> = dateien(&w.proj)
        .into_iter()
        .map(|n| (n.clone(), std::fs::read(w.proj.join(&n)).expect("lesen")))
        .collect();
    let namen = |l: &[(String, Vec<u8>)]| l.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    assert_eq!(namen(&nachher), namen(&soll), "{l}");
    assert!(nachher == soll, "Inhalt geändert");
    leer(&kopien);
    assert!(!kopien.join("boese.txt").exists());
    println!("SA-04 ok: weder Abzweigung noch später Prozess erreichen das Projekt");
    dauern(&w);
    println!("SA-ENDE ok");
}
