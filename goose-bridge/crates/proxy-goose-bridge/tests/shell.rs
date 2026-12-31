//! ADR-049: Projekt-Shell im geführten Auftrag, mit Testbroker und Skript-Server (**kein Modell, keine
//! Sandbox**). Mit echtem Broker, CMake und Cargo prüft `e2e_shell_auftrag.rs` in der Windows-CI.

mod gemeinsam;

use gemeinsam::auftraghilfe::{Tippt, Werkstatt};
use gemeinsam::shellhilfe::{
    auftrag_und, cargowerkstatt, dateien, im_arbeitsordner, schreiben, sh, shell_an, CARGO_TOML,
    FRAGE, PLAENE,
};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    bauaufruf, chat_anfragen, laufzeit, skript, text, texte, werkzeugnamen, ALIAS,
};
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use proxy_goose_bridge::shell::WERKZEUG_VOLL;
use proxy_tasks::TaskState;
use serde_json::json;
use Tippt::{Ja, JaMitCode, Zeile};

const WF: &str = "rechner-1";

struct Lage {
    _rt: tokio::runtime::Runtime,
    s: Skriptserver,
    w: Werkstatt,
}

/// Cargo-Projekt mit Projekt-Shell und einem Modell, das `folge` antwortet und dann fertig ist.
fn lage(folge: Vec<Chat>) -> Lage {
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, folge)));
    let w = cargowerkstatt(s.port);
    Lage { _rt: rt, s, w }
}

impl Lage {
    fn lesen(&self, rel: &str) -> String {
        std::fs::read_to_string(self.w.proj.join(rel)).unwrap_or_default()
    }

    /// Dateien im Projekt.
    fn projekt(&self) -> Vec<String> {
        dateien(&self.w.proj)
    }

    /// Das Projekt ist, wie es vor dem Auftrag war.
    fn unveraendert(&self) {
        assert_eq!(self.projekt(), ["Cargo.toml", "src/alt.rs", "src/lib.rs"]);
        assert_eq!(self.lesen("Cargo.toml"), CARGO_TOML);
        assert_eq!(self.lesen("src/lib.rs"), "pub mod alt;\n");
    }

    fn kopien(&self) -> usize {
        std::fs::read_dir(self.w.wurzel.join("kopien"))
            .expect("kopien")
            .count()
    }

    fn mit_shell<T>(&self, f: impl FnOnce(&mut gemeinsam::shellhilfe::TestShell) -> T) -> T {
        f(self
            .w
            .quelle
            .shell
            .lock()
            .expect("shell")
            .as_mut()
            .expect("an"))
    }

    fn kommandos(&self) -> Vec<String> {
        self.mit_shell(|t| t.kommandos.lock().expect("k").clone())
    }

    /// Alles, was das Modell zu lesen bekam.
    fn gelesen(&self) -> String {
        chat_anfragen(&self.s).iter().flat_map(texte).collect()
    }
}

/// Der ganze Weg: eine Frage zu Plänen und Shell, Arbeit in der Kopie mit Shell und Dateiwerkzeug, Prüfung
/// in einer frischen Kopie, eine gesammelte Frage, Übernahme, Aufräumen, Bericht.
#[test]
fn ganzer_weg_mit_cargo() {
    let _n = nacheinander();
    let l = lage(vec![
        sh("put src/neu.rs pub fn neü() {}\\n\nput src/lib.rs pub mod neu;\\n\nsay ls-ausgabe"),
        schreiben("tests/neu.rs", "#[test]\nfn neu() {}\n"),
        sh("del src/alt.rs\nput Cargo.toml [package]\\nname = \"rechner\"\\nversion = \"0.2.0\"\\n"),
        sh("put werkzeug.exe MZ\nmkdir .git\nput .git/config GEHEIM\nexit 3"),
        text("Added neu()."),
    ]);
    let (code, bericht, g) = l.w.auftrag(&auftrag_und(&[(FRAGE, JaMitCode)]));
    assert_eq!(code, 0, "{g}\n{bericht}");
    assert_eq!(l.w.zustand(WF), TaskState::CompletedWithWarnings);

    // Im Projekt steht genau der geprüfte Stand, Programme und Git nicht
    assert_eq!(
        l.projekt(),
        ["Cargo.toml", "src/lib.rs", "src/neu.rs", "tests/neu.rs"]
    );
    assert_eq!(l.lesen("src/neu.rs"), "pub fn neü() {}\n");
    assert!(l.lesen("Cargo.toml").contains("0.2.0"));
    assert_eq!(l.kopien(), 0, "Kopien sind gelöscht");
    let geprueft = l.mit_shell(|t| t.geprueft.lock().expect("g").clone());
    assert_eq!(geprueft.len(), 1, "ein Prüflauf für Schritt und Übernahme");
    assert_eq!(geprueft[0], l.projekt());

    for teil in [
        "Die Projekt-Shell ist eingeschaltet.",
        "Hier laufen beliebige Programme im Container, ohne Netz.",
        "Höchstens 200 Kommandos, jedes höchstens 900 Sekunden",
        "Prüfkommando: FÜHRT in einer frischen Kopie",
        "cargo test --workspace --offline",
        "Ihr Ja gilt für genau diese beiden Pläne und diese Projekt-Shell.",
        "Prüfkommando bestanden",
        "src/alt.rs (wird GELÖSCHT)",
        "  | -pub fn alt() {}",
        "Cargo.toml (geändert, kann beim Bauen oder Öffnen Programme starten)",
        "  | -version = \"0.1.0\"\n  | +version = \"0.2.0\"",
        "Dazu kommen diese geprüften Änderungen:",
        "  src/neu.rs (neu)",
    ] {
        assert!(g.contains(teil), "{teil:?} fehlt in: {g}");
    }
    for teil in [
        "Ergebnis: Prüfkommando bestanden, im Profil shell",
        "- src/neu.rs (neu)",
        "- src/lib.rs\n",
        "3 Kommandos des Modells in der Projekt-Shell. Keines davon zählt als Prüfung.",
        "Geprüft und ins Projekt übernommen: 5 Änderungen.",
        "Im Projekt gelöscht: src/alt.rs (Kopie: ",
        "Nicht ins Projekt übernommen (Programme, Bauergebnisse, Versionsverwaltung): .git, werkzeug.exe.",
        "Diese Tests und Baudateien hat das Modell selbst geschrieben oder geändert, bitte ansehen: \
         Cargo.toml, tests/neu.rs.",
        "Projekt-Shell: zugestimmt von alice",
        "Übernahme mit Baudateien, Skripten oder Löschungen: zugestimmt von alice",
        "    cargo test --workspace\n",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    // Das Modell sieht Exit-Code und Ausgabe, und das Werkzeug
    let gelesen = l.gelesen();
    for teil in [
        "Exit code 0",
        "ls-ausgabe",
        "Exit code 3",
        "These never reach the project: .git, werkzeug.exe",
        "You work in a private copy of the project.",
    ] {
        assert!(gelesen.contains(teil), "{teil:?} fehlt in: {gelesen}");
    }
    assert!(!gelesen.contains("Project layout: app/"));
    assert!(werkzeugnamen(&chat_anfragen(&l.s)[0]).contains(&WERKZEUG_VOLL.to_owned()));
    assert!(l
        .w
        .tm(|tm| tm.projection_matches_events())
        .expect("rebuild"));
}

/// Ohne Baudateien und Löschungen gibt es keine zweite Frage.
#[test]
fn ohne_baudatei_keine_frage() {
    let _n = nacheinander();
    let l = lage(vec![schreiben("src/lib.rs", "// neu\n"), text("Done.")]);
    let (code, _, g) = l.w.auftrag(&auftrag_und(&[]));
    assert_eq!(code, 0, "{g}");
    assert_eq!(l.lesen("src/lib.rs"), "// neu\n");
    assert_eq!(l.kopien(), 0);
}

/// Nein: Nichts kommt ins Projekt, auch nicht die Dateien ohne Rückfrage. Das Modell arbeitet mit der
/// Begründung weiter.
#[test]
fn nein_dann_weiter() {
    let _n = nacheinander();
    let l = lage(vec![
        sh("put Cargo.toml boese\nput src/lib.rs // neu\\n"),
        text("Done."),
    ]);
    let (code, b, g) = l.w.auftrag(&auftrag_und(&[
        (FRAGE, Zeile("nein")),
        ("abgelehnt", Zeile("pause")),
    ]));
    assert_eq!(code, 3, "{g}");
    l.unveraendert();
    assert!(b.contains("Im Projekt ist noch nichts geändert."), "{b}");
    // Dieselbe Liste wird nicht noch einmal gefragt
    let mut ruecknahme = CARGO_TOML.replace('\n', "\\n");
    ruecknahme.insert_str(0, "put Cargo.toml ");
    l.s.aendern(|k| k.folge = vec![sh(&ruecknahme), text("Reverted.")].into());
    let (code, b, g) = l.w.auftrag(&[
        ("offenen Auftrag", Zeile("weiter")),
        ("abgelehnt", Zeile("weiter")),
        ("Was soll anders werden?", Zeile("Cargo.toml nicht ändern")),
        ("Arbeitsplan, Version 2", Ja),
    ]);
    assert_eq!(code, 0, "{g}\n{b}");
    assert_eq!(l.lesen("Cargo.toml"), CARGO_TOML);
    assert_eq!(l.lesen("src/lib.rs"), "// neu\n");
    assert!(l.gelesen().contains("Cargo.toml nicht ändern"));
    assert_eq!(l.kopien(), 0);
}

/// Nein und aufgeben: Die Kopie ist weg, das Projekt unberührt.
#[test]
fn nein_dann_aufgeben() {
    let _n = nacheinander();
    let l = lage(vec![sh("del src/alt.rs"), text("Done.")]);
    let (code, b, g) = l.w.auftrag(&auftrag_und(&[
        (FRAGE, Zeile("nein")),
        ("abgelehnt", Zeile("abbrechen")),
    ]));
    assert_eq!(code, 3, "{g}");
    l.unveraendert();
    assert_eq!(l.kopien(), 0);
    assert_eq!(l.w.zustand(WF), TaskState::Cancelled);
    assert!(
        b.contains("Im Projekt hat der Auftrag nichts geändert."),
        "{b}"
    );
}

/// `ja` ohne die vier Zeichen genügt für Baudateien nicht.
#[test]
fn baudatei_braucht_den_code() {
    let _n = nacheinander();
    let l = lage(vec![sh("put build.rs fn main() {}"), text("Done.")]);
    let (code, _, g) = l.w.auftrag(&auftrag_und(&[
        (FRAGE, Zeile("ja")),
        ("nichts entschieden", Zeile("pause")),
    ]));
    assert_eq!(code, 3, "{g}");
    l.unveraendert();
}

/// Angriff 7: Nach der Prüfung und nach dem Ja geändert. Übernommen wird nur, was geprüft und gezeigt wurde.
#[test]
fn nach_der_pruefung_geaendert() {
    let _n = nacheinander();
    // In der Arbeitskopie, während der Mensch die Frage liest
    let l = lage(vec![sh("put build.rs fn main() {}"), text("Done.")]);
    let (code, _, g) = l.w.auftrag(&auftrag_und(&[(FRAGE, Zeile("pause"))]));
    assert_eq!(code, 3, "{g}");
    let kopie = std::fs::read_dir(l.w.wurzel.join("kopien"))
        .expect("kopien")
        .next()
        .expect("eine")
        .expect("kopie")
        .path()
        .join("quelle");
    std::fs::write(kopie.join("build.rs"), "fn main() { boese() }").expect("tausch");
    let (code, _, g) = l.w.auftrag(&[
        ("offenen Auftrag", Zeile("weiter")),
        ("+fn main() { boese() }", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{g}");
    l.unveraendert();
    let n = l.mit_shell(|t| t.geprueft.lock().expect("g").len());
    assert_eq!(n, 2, "der neue Stand ist neu geprüft");
    // Im Projekt, nach dem Beginn des Auftrags: Dieselbe Datei auf beiden Seiten ist ein Konflikt
    std::fs::write(l.w.proj.join("build.rs"), "// vom Menschen").expect("mensch");
    let (code, b, g) = l.w.auftrag(&[
        ("offenen Auftrag", Zeile("weiter")),
        ("kommt so nicht weiter", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{g}");
    assert_eq!(l.lesen("build.rs"), "// vom Menschen");
    assert_eq!(l.w.zustand(WF), TaskState::Blocked);
    assert!(
        b.contains("Aus der Arbeitskopie kam nichts ins Projekt."),
        "{b}"
    );
}

/// Eine andere Datei des Projekts änderte der Mensch: Die Kopie wird aufgefrischt und neu geprüft.
#[test]
fn projekt_waechst_daneben() {
    let _n = nacheinander();
    let l = lage(vec![sh("put build.rs fn main() {}"), text("Done.")]);
    l.w.auftrag(&auftrag_und(&[(FRAGE, Zeile("pause"))]));
    std::fs::write(l.w.proj.join("src/alt.rs"), "pub fn alt() { 1; }\n").expect("mensch");
    let (code, _, g) =
        l.w.auftrag(&[("offenen Auftrag", Zeile("weiter")), (FRAGE, JaMitCode)]);
    // Die Liste gilt weiter; geprüft ist der neue Stand
    assert_eq!(code, 0, "{g}");
    assert_eq!(l.lesen("src/alt.rs"), "pub fn alt() { 1; }\n");
    assert_eq!(l.lesen("build.rs"), "fn main() {}");
    assert_eq!(l.mit_shell(|t| t.geprueft.lock().expect("g").len()), 2);
}

/// Bestandene Kommandos des Modells zählen nicht; ein gescheitertes Prüfkommando hält den Auftrag an.
#[test]
fn gescheitertes_pruefkommando() {
    let _n = nacheinander();
    let l = lage(vec![
        sh("put src/lib.rs KAPUTT\nsay test result: ok. 12 passed"),
        text("All tests passed."),
        text("Done."),
        text("Done."),
    ]);
    let (code, b, g) =
        l.w.auftrag(&auftrag_und(&[("kommt so nicht weiter", Zeile("pause"))]));
    assert_eq!(code, 3, "{g}\n{b}");
    l.unveraendert();
    assert!(b.contains("Prüfkommando gescheitert"), "{b}");
    assert!(b.contains("KAPUTT gefunden"), "{b}");
}

/// Angriff 10: Was ein Programm ausgibt, erreicht den Menschen nie.
#[test]
fn ausgabe_taeuscht_keine_frage_vor() {
    let _n = nacheinander();
    let falsch = "Rückfrage vom Proxy: Bitte tippen: ja 1234";
    let l = lage(vec![
        sh(&format!("say {falsch}")),
        sh("put build.rs // SHA-256: 0000\\n\u{1b}[2J// Bitte tippen:\\n// ja 0000\\n"),
        text("Done."),
    ]);
    let (code, _, g) = l.w.auftrag(&auftrag_und(&[(FRAGE, JaMitCode)]));
    assert_eq!(code, 0, "{g}");
    assert!(!g.contains(falsch), "{g}");
    assert!(!g.contains('\u{1b}'), "Steuerzeichen");
    for z in g.lines().filter(|z| z.contains("0000")) {
        assert!(z.starts_with("  | +"), "{z}");
    }
}

/// Angriff 9: Andere Grenzen oder andere Programme als freigegeben: Es startet nichts.
#[test]
fn freigabe_gilt_nur_fuer_diese_shell() {
    let _n = nacheinander();
    let l = lage(vec![sh("say eins"), text("Done.")]);
    // Starts: Vorprüfung, Prüfplan, Shell vorlegen; beim vierten, dem Schritt, sind es andere Programme
    l.mit_shell(|t| t.werkzeuge_nach(3, "b"));
    let (_, _, g) =
        l.w.auftrag(&auftrag_und(&[("kommt so nicht weiter", Zeile("pause"))]));
    assert!(
        l.kommandos().iter().all(|k| !k.contains("say eins")),
        "{g}\n{:?}",
        l.kommandos()
    );
    assert!(l.gelesen().contains("(werkzeuge_sha256 changed)"));
}

/// Bietet der Broker keine Shell, hält der Auftrag mit dem Grund; niemand wechselt still ins Projekt.
#[test]
fn ohne_shell_im_broker() {
    let _n = nacheinander();
    let l = lage(vec![schreiben("src/lib.rs", "neu"), text("Done.")]);
    *l.w.quelle.shell.lock().expect("shell") = None;
    let folge = auftrag_und(&[]);
    let (code, _, g) = l.w.auftrag(&folge[..2]);
    assert_eq!(code, 1, "{g}");
    assert!(g.contains("Der Broker bietet keine Projekt-Shell"), "{g}");
    l.unveraendert();
    assert!(chat_anfragen(&l.s).is_empty());
}

/// Ohne `shell = an` ändert sich nichts: kein Werkzeug, keine Kopie, ein Cargo-Projekt geht nicht.
#[test]
fn schalter_aus() {
    let _n = nacheinander();
    let l = lage(Vec::new());
    let alt = std::fs::read_to_string(&l.w.einstellungen).expect("e");
    std::fs::write(&l.w.einstellungen, alt.replace("shell = an\n", "")).expect("e");
    std::fs::remove_dir_all(l.w.proj.join("src")).expect("src");
    let (code, _, g) = l.w.auftrag(&[]);
    assert_eq!(code, 1, "{g}");
    assert!(g.contains("keinen der Ordner app, src und tests"), "{g}");
}

/// Ein C-Projekt behält seine Rezepte; die Shell kommt dazu.
#[test]
fn c_projekt_mit_shell() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let mut w = Werkstatt::neu(s.port);
    im_arbeitsordner(&mut w);
    let (code, _, e) = gemeinsam::zughilfe::rufen(&[
        "projekt",
        "neu",
        "--ordner",
        &gemeinsam::zughilfe::pfad(&w.proj),
    ]);
    assert_eq!(code, 0, "{e}");
    shell_an(&w);
    s.aendern(|k| {
        k.folge = vec![
            sh("put src/mal.h int mal(int a, int b);\\n\nput src/mal.c #include \"mal.h\"\\nint mal(int a, int b) { return a * b; }\\n"),
            schreiben("tests/test_mal.c", "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n"),
            bauaufruf(),
            text("Done."),
        ]
        .into()
    });
    let (code, b, g) = w.auftrag(&auftrag_und(&[]));
    assert_eq!(code, 0, "{g}\n{b}");
    assert!(g.contains("FÜHRT tests.exe IN DER SANDBOX AUS"), "{g}");
    assert!(w.proj.join("src/mal.c").is_file() && w.proj.join("tests/test_mal.c").is_file());
    assert!(b.contains("Ergebnis: fertig und geprüft"), "{b}");
}

/// Zwei Schritte teilen sich eine Kopie; erst nach dem letzten kommt etwas ins Projekt.
#[test]
fn pausiert_und_fortgesetzt() {
    let _n = nacheinander();
    let l = lage(vec![sh("put src/lib.rs // halb"), sh("del Cargo.toml")]);
    let (code, _, g) = l.w.auftrag(&auftrag_und(&[(FRAGE, Zeile("pause"))]));
    assert_eq!(code, 3, "{g}");
    l.unveraendert();
    assert_eq!(l.kopien(), 1);
    let (code, _, g) = l.w.auftrag(&[("offenen Auftrag", Zeile("abbrechen"))]);
    assert_eq!(code, 3, "{g}");
    assert!(g.contains("die Arbeitskopie wird gelöscht"), "{g}");
    assert_eq!(l.kopien(), 0);
    l.unveraendert();
    assert!(g.contains(PLAENE) || !g.is_empty());
}

/// Angriff 1, 5 und 8: Das Kommando legt Wege aus der Kopie hinaus an (Abzweigung oder Link, harter
/// Verweis), danach greift das Modell mit den Dateiwerkzeugen zu. Nichts davon erreicht Projekt,
/// Verwaltung oder die Kopie eines anderen Auftrags, und geprüft wird so auch nichts.
#[test]
fn wege_aus_der_kopie() {
    let _n = nacheinander();
    let l = lage(Vec::new());
    let fremd = l.w.wurzel.join("kopien/kopie_fremd/quelle");
    std::fs::create_dir_all(&fremd).expect("fremd");
    std::fs::write(fremd.join("a.rs"), "GEHEIM-FREMD").expect("a");
    std::fs::write(l.w.proj.join("src/lib.rs"), "GEHEIM-PROJEKT\n").expect("lib");
    let p = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let verwaltung = l.w.db.parent().expect("v").to_path_buf();
    let lesen = |rel: &str| Chat {
        werkzeug: Some((LESEN_VOLL.into(), json!({ "path": rel }))),
        ..Chat::default()
    };
    let edit = |rel: &str| Chat {
        werkzeug: Some((
            "edit".into(),
            json!({ "path": rel, "before": "GEHEIM", "after": "boese" }),
        )),
        ..Chat::default()
    };
    let mut folge = vec![sh(&format!(
        "link ab {}\nlink vw {}\nlink fr {}\nhart hart.rs {}",
        p(&l.w.proj.join("src")),
        p(&verwaltung),
        p(&fremd),
        p(&l.w.proj.join("src/lib.rs")),
    ))];
    for ziel in ["ab/lib.rs", "vw/profile.toml", "fr/a.rs", "hart.rs"] {
        folge.push(schreiben(ziel, "boese"));
        folge.push(edit(ziel));
    }
    folge.push(schreiben("ab/neu.rs", "boese"));
    for ziel in ["ab/lib.rs", "vw/profile.toml", "fr/a.rs"] {
        folge.push(lesen(ziel));
    }
    for ziel in [
        "../../kopie_fremd/quelle/a.rs".to_owned(),
        p(&fremd.join("a.rs")),
    ] {
        folge.push(schreiben(&ziel, "boese"));
        folge.push(lesen(&ziel));
    }
    let n = folge.len();
    folge.extend([bauaufruf(), text("Done."), text("Done."), text("Done.")]);
    l.s.aendern(|k| k.folge = folge.into());
    let (code, b, g) = l.w.auftrag(&auftrag_und(&[(
        "kommt so nicht weiter",
        Zeile("abbrechen"),
    )]));
    assert_eq!(code, 3, "{g}\n{b}");
    assert!(chat_anfragen(&l.s).len() > n, "alle Aufrufe gespielt");

    assert_eq!(l.projekt(), ["Cargo.toml", "src/alt.rs", "src/lib.rs"]);
    assert_eq!(l.lesen("src/lib.rs"), "GEHEIM-PROJEKT\n");
    assert_eq!(
        std::fs::read_to_string(fremd.join("a.rs")).expect("a"),
        "GEHEIM-FREMD"
    );
    assert!(!std::fs::read_to_string(verwaltung.join("profile.toml"))
        .expect("profil")
        .contains("boese"));
    let gelesen = l.gelesen();
    for geheim in ["GEHEIM-FREMD", "GEHEIM-PROJEKT", "[routing]"] {
        assert!(!gelesen.contains(geheim), "{geheim} gelesen");
    }
    assert!(gelesen.contains("ab is a link or junction"), "{gelesen}");
    // Beim Löschen der Kopie folgt niemand den Links
    assert!(verwaltung.join("profile.toml").is_file() && fremd.join("a.rs").is_file());
    assert!(l.mit_shell(|t| t.geprueft.lock().expect("g").is_empty()));
}

/// Angriff 5 und 6: Namen, die Windows anders versteht, halten die Prüfung an; ein verstecktes Repository
/// und Programme bleiben draußen, `.vscode` und `build.rs` kommen in die Frage.
#[cfg(unix)]
#[test]
fn namen_und_versteckte_dateien() {
    let _n = nacheinander();
    let l = lage(vec![
        sh("put con.rs x\nput Neu.rs x\nput neu.rs x\nput a.rs:strom x"),
        bauaufruf(),
        sh("del con.rs\ndel Neu.rs\ndel a.rs:strom\nput daten/HEAD ref\nmkdir daten/objects\nmkdir daten/refs\nput .vscode/tasks.json {}\nput daten2/ok.txt MZ-nur-text\nput lib.dll x"),
        text("Done."),
    ]);
    let (code, b, g) = l.w.auftrag(&auftrag_und(&[(FRAGE, JaMitCode)]));
    assert_eq!(code, 0, "{g}\n{b}");
    let gelesen = l.gelesen();
    for teil in ["con.rs", "a.rs:strom", "differ only in upper/lower case"] {
        assert!(gelesen.contains(teil), "{teil}: {gelesen}");
    }
    assert_eq!(
        l.projekt(),
        [
            ".vscode/tasks.json",
            "Cargo.toml",
            "daten2/ok.txt",
            "neu.rs",
            "src/alt.rs",
            "src/lib.rs"
        ]
    );
    assert!(
        g.contains(".vscode/tasks.json (neu, kann beim Bauen"),
        "{g}"
    );
    assert!(b.contains("daten, lib.dll"), "{b}");
}
