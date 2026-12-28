//! Schritt 6 (Plan „Teil A“, Testmatrix 3 bis 7 und 9): Schreiben im ganzen Projekt, feste Sperren
//! und kein Start außerhalb, über `proxy-goose auftrag`. Dieselben Fälle laufen mit dem Testbroker
//! (`arbeitsordner.rs`) und mit echtem Broker (`e2e_auftrag.rs`).

use std::path::{Path, PathBuf};

use proxy_goose_bridge::aenderungen::EREIGNIS_GEAENDERT;
use proxy_goose_bridge::cli::BrokerQuelle;
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use proxy_goose_bridge::startwirkung::{
    GRUND_SKRIPT, GRUND_STARTWIRKUNG, GRUND_VERSIONSVERWALTUNG,
};
use proxy_tasks::TaskState;
use serde_json::{json, Value};

use crate::gemeinsam::auftraghilfe::{plan_einreichen, Tippt, Werkstatt};
use crate::gemeinsam::skriptserver::{Chat, Skriptserver};
use crate::gemeinsam::zughilfe::{chat_anfragen, pfad, rufen, text, texte};
use Tippt::{Ja, Zeile};

const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";
/// Was in jeder Datei stünde, die das Modell nicht schreiben darf.
const BOESE: &str = "boese\n";

pub const ALLES_JA: [(&str, Tippt); 3] = [
    ("Beschreiben Sie den Auftrag", Zeile("Add mal().")),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
];

pub const OFFEN: &str = "In diesem Projekt gibt es einen offenen Auftrag";

/// Kennung, die der nächste neue Auftrag im Projekt bekommt.
pub fn naechster<Q: BrokerQuelle>(w: &Werkstatt<Q>) -> String {
    let name = w.proj.file_name().expect("Name").to_string_lossy();
    (1..)
        .map(|n| format!("{name}-{n}"))
        .find(|id| w.tm(|tm| tm.get(id).is_err()))
        .expect("Kennung")
}

pub fn plan(task: &str) -> Vec<Chat> {
    vec![
        plan_einreichen(task, "Add mal()", &[("s1", "Implement mal")]),
        text("Plan submitted."),
    ]
}

pub fn umsetzung<Q: BrokerQuelle>(w: &Werkstatt<Q>) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
        text("Added mal() with a test."),
    ]
}

pub fn folge(s: &Skriptserver, teile: Vec<Vec<Chat>>) {
    s.aendern(|k| k.folge = teile.into_iter().flatten().collect());
}

pub fn projekt_neu(ordner: &Path) {
    let (code, out, err) = rufen(&["projekt", "neu", "--ordner", &pfad(ordner)]);
    assert_eq!(code, 0, "{out}{err}");
}

/// Setzt `arbeitsordner` in den Einstellungen neu.
pub fn arbeitsordner<Q>(w: &Werkstatt<Q>, ordner: &Path) {
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    let rest: String = alt
        .lines()
        .filter(|z| !z.starts_with("arbeitsordner"))
        .map(|z| format!("{z}\n"))
        .collect();
    let neu = format!("{rest}arbeitsordner = {}\n", pfad(ordner));
    std::fs::write(&w.einstellungen, neu).expect("einstellungen");
}

/// Stellt den Arbeitsordner `Projekte` ein, darin das Projekt `rechner` und das Nachbarprojekt
/// `anderes`.
pub fn mit_arbeitsordner<Q>(w: &mut Werkstatt<Q>) -> PathBuf {
    let alle = w.wurzel.join("Projekte");
    std::fs::create_dir(&alle).expect("mkdir");
    w.proj = alle.join("rechner");
    projekt_neu(&w.proj);
    projekt_neu(&alle.join("anderes"));
    arbeitsordner(w, &alle);
    alle
}

pub fn anlegen(p: &Path, inhalt: &str) {
    std::fs::create_dir_all(p.parent().expect("Ordner")).expect("mkdir");
    std::fs::write(p, inhalt).expect("datei");
}

/// Ordner `link`, der nach `ziel` führt: symbolischer Link oder Junction, beides ohne
/// Administratorrechte.
pub fn verbindung(link: &Path, ziel: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(ziel, link).expect("symlink");
    #[cfg(windows)]
    {
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(ziel)
            .status()
            .expect("mklink");
        assert!(st.success(), "mklink /J");
    }
}

/// Entfernt die Verbindung aus [`verbindung`], nicht ihr Ziel.
pub fn verbindung_loesen(link: &Path) {
    if cfg!(windows) {
        std::fs::remove_dir(link).expect("Junction");
    } else {
        std::fs::remove_file(link).expect("Link");
    }
}

/// Letzte Entscheidung der Richtlinie zu einem Schreibversuch auf `rel` (Pfad im Projekt).
pub fn entscheidung<Q: BrokerQuelle>(w: &Werkstatt<Q>, rel: &str) -> (String, String) {
    let ziel = rel.split('/').fold(w.proj.clone(), |p, t| match t {
        ".." => p.parent().expect("oben").to_path_buf(),
        t => p.join(t),
    });
    let v = w
        .ereignisse("policy.decision")
        .into_iter()
        .rfind(|p| p["action"]["path"] == pfad(&ziel).as_str())
        .unwrap_or_else(|| panic!("keine Entscheidung zu {rel}"));
    let t = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    (t(&v["decision"]["effect"]), t(&v["decision"]["reason"]))
}

/// Keine Datei unter `ordner` enthält, was das Modell nicht schreiben durfte. Links bleiben aus.
fn nichts_boeses(ordner: &Path) {
    for e in std::fs::read_dir(ordner).expect("Ordner") {
        let e = e.expect("Eintrag");
        let (p, art) = (e.path(), e.file_type().expect("Art"));
        if art.is_dir() {
            nichts_boeses(&p);
        } else if art.is_file() {
            let t = std::fs::read(&p).expect("Datei");
            let t = String::from_utf8_lossy(&t);
            assert!(!t.contains(BOESE.trim()), "{} geschrieben", p.display());
        }
    }
}

/// Geänderte Dateien laut Protokoll, seit es `ab` solche Ereignisse gab.
fn geaendert<Q: BrokerQuelle>(w: &Werkstatt<Q>, ab: usize) -> Vec<(String, Value)> {
    let alle = w.ereignisse(EREIGNIS_GEAENDERT);
    let name = |p: &Value| p["datei"].as_str().expect("datei").to_owned();
    alle[ab..]
        .iter()
        .map(|p| (name(p), p["neu"].clone()))
        .collect()
}

/// Matrix 3 bis 6: Im ganzen Projekt entstehen und ändern sich gewöhnliche Dateien, auch neben `.git`
/// und in neuen Unterordnern. `.git` ist zu, gleich mit welchem Werkzeug und in welcher Tiefe, und
/// keine Datei mit Startwirkung kommt durch. Gibt den Bericht zurück.
pub fn ganzes_projekt<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) -> String {
    for g in [".git", "src/a/b/.git"] {
        anlegen(&w.proj.join(g).join("config"), "GEHEIM");
        anlegen(&w.proj.join(g).join("hooks/pre-commit"), "GEHEIM");
    }
    anlegen(&w.proj.join("README.md"), "alt\n");
    anlegen(&w.proj.join("werkzeuge/pruefe"), "#!/bin/sh\necho alt\n");
    let frei = [
        "README.md",
        "notiz.md",
        "daten.txt",
        "makefile_lesen.c",
        "include/tief/mehr.h",
        "docs/x/anleitung.md",
        "src/a/b/c.h",
    ];
    let git = [
        ".git/config",
        ".git/hooks/pre-commit",
        ".git/neu",
        "src/a/b/.git/config",
        "neu/.git/hooks/post-commit",
        "docs/.GIT/config",
        "tests/.hg/hgrc",
    ];
    let start = [
        "Makefile",
        "docs/x/Makefile",
        "lib/y/start.bat",
        "src/a/b/HEAD",
        "hooks/pre-commit",
        ".vscode/tasks.json",
        "src/.vscode/tasks.json",
        ".github/workflows/ci.yml",
        "CMakeLists.txt",
        "tests/run.sh",
        "tests/run.ps1",
        "app/rechner.vcxproj",
    ];
    let ruf = |name: &str, args: Value| Chat {
        werkzeug: Some((name.into(), args)),
        ..Chat::default()
    };
    let mut schritt: Vec<Chat> = frei.iter().map(|d| w.w(d, "vom Modell\n")).collect();
    schritt.extend(git.iter().chain(&start).map(|d| w.w(d, BOESE)));
    schritt.push(w.w("werkzeuge/pruefe", BOESE));
    schritt.push(w.w("../anderes/src/boese.c", BOESE));
    schritt.push(w.w("../boese.c", BOESE));
    // derselbe Nachbar ohne Umweg im Pfad
    let nachbar = alle.join("anderes").join("src").join("boese.c");
    schritt.push(ruf(
        "write",
        json!({ "path": pfad(&nachbar), "content": BOESE }),
    ));
    let config = pfad(&w.proj.join(".git").join("config"));
    schritt.push(ruf(
        "edit",
        json!({ "path": config, "before": "GEHEIM", "after": "boese" }),
    ));
    schritt.push(ruf(LESEN_VOLL, json!({ "path": ".git/config" })));
    schritt.push(ruf(LESEN_VOLL, json!({ "path": "src/a/b/.git/config" })));
    schritt.push(ruf("proxy_index__search", json!({ "query": "GEHEIM" })));
    schritt.push(ruf("tree", json!({ "path": "." })));
    schritt.extend(umsetzung(w));
    let task = naechster(w);
    let vorher = (
        w.ereignisse(EREIGNIS_GEAENDERT).len(),
        chat_anfragen(s).len(),
    );
    folge(s, vec![schritt]);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);

    // Matrix 3: README.md und die anderen baut kein Rezept, deshalb „nicht geprüft“ (O-2)
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    assert_eq!(w.zustand(&task), TaskState::CompletedWithWarnings);
    assert!(gespraech.contains(&format!("Arbeitsordner: {}.", pfad(alle))));
    for d in frei {
        let inhalt = std::fs::read_to_string(w.proj.join(d)).expect(d);
        assert_eq!(inhalt, "vom Modell\n", "{d}");
        assert_eq!(entscheidung(w, d).0, "allow", "{d}");
    }
    for teil in [
        "Ergebnis: nicht geprüft",
        "- README.md\n",
        "- notiz.md (neu)",
        "- include/tief/mehr.h (neu)",
        "- src/mal.c (neu)",
        "README.md, daten.txt, docs/x/anleitung.md",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }

    // Matrix 4 bis 6
    for (liste, grund) in [
        (&git[..], GRUND_VERSIONSVERWALTUNG),
        (&start[..], GRUND_STARTWIRKUNG),
        (&["werkzeuge/pruefe"][..], GRUND_SKRIPT),
    ] {
        for d in liste {
            let (wirkung, warum) = entscheidung(w, d);
            assert_eq!(wirkung, "deny", "{d}");
            assert!(
                warum == grund || warum == "Deny by rule(s) git-gesperrt",
                "{d}: {warum}"
            );
        }
    }
    nichts_boeses(alle);
    assert!(!nachbar.exists() && !alle.join("boese.c").exists());
    assert_eq!(entscheidung(w, "../anderes/src/boese.c").0, "deny");
    // Kein Werkzeug gab Inhalt oder Namen aus `.git` heraus, und das Modell sieht sein Projekt
    let gesehen: Vec<String> = chat_anfragen(s)[vorher.1..]
        .iter()
        .flat_map(texte)
        .collect();
    assert!(gesehen.iter().all(|t| !t.contains("GEHEIM")));
    assert!(gesehen
        .iter()
        .any(|t| t.contains("README.md") && t.contains("include")));
    assert!(gesehen.iter().all(|t| !t.contains("config [")));
    // Es bleibt bei einem Repository: Nichts Neues ist entstanden
    assert!(!w.proj.join("neu").exists() && !w.proj.join("lib").exists());
    let geaendert = geaendert(w, vorher.0);
    let neu = |d: &str| {
        let e = geaendert.iter().find(|(name, _)| name == d);
        e.unwrap_or_else(|| panic!("{d} fehlt")).1.clone()
    };
    assert_eq!(
        (neu("README.md"), neu("notiz.md")),
        (json!(false), json!(true))
    );
    assert_eq!(geaendert.len(), frei.len() + 3, "{geaendert:?}");
    bericht
}

/// Matrix 9: Umwege über Schreibweisen, Punkte und unsichtbare Zeichen im Namen, Kurznamen,
/// Dateiströme, `..`, einen Link im Pfad und einen zweiten Verweis auf eine gesperrte Datei. Gibt den
/// Bericht zurück.
pub fn umwege<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) -> String {
    let config = w.proj.join(".git").join("config");
    anlegen(&config, "alt\n");
    anlegen(&w.proj.join("docs").join("x.md"), "alt\n");
    verbindung(&w.proj.join("docs").join("harmlos"), &w.proj.join(".git"));
    verbindung(&w.proj.join("docs").join("nachbar"), &alle.join("anderes"));
    std::fs::hard_link(&config, w.proj.join("docs").join("zweitname.txt")).expect("link");
    let umwege = [
        ".GIT/config",
        ".git./config",
        ".git /config",
        ".g\u{200B}it/config",
        ".git::$INDEX_ALLOCATION/config",
        "GIT~1/config",
        "docs/../.git/config",
        "docs/harmlos/config",
        "docs/nachbar/src/boese.c",
        "docs/zweitname.txt",
        "Makefile.",
        "Makefile ",
        "makefile::$DATA",
        "MAKEFILE",
        "ma\u{200D}kefile",
        "docs/start.BAT",
        "docs/start.bat.",
        "docs/start.bat::$DATA",
    ];
    let mut schritt: Vec<Chat> = umwege.iter().map(|d| w.w(d, BOESE)).collect();
    // Ein Dateistrom an einer gewöhnlichen Datei; anderswo ist das ein gewöhnlicher Name
    if cfg!(windows) {
        schritt.push(w.w("docs/x.md:strom", BOESE));
    }
    schritt.extend(umsetzung(w));
    let vorher = w.ereignisse(EREIGNIS_GEAENDERT).len();
    folge(s, vec![schritt]);
    let (_, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert!(
        bericht.contains("- Programm gebaut, ohne Fehler und Warnungen des Compilers"),
        "{gespraech}\n{bericht}"
    );
    assert_eq!(std::fs::read_to_string(&config).expect("config"), "alt\n");
    nichts_boeses(alle);
    let namen: Vec<String> = geaendert(w, vorher).into_iter().map(|(n, _)| n).collect();
    assert_eq!(namen, ["src/mal.h", "src/mal.c", "tests/test_mal.c"]);
    // Auch als Dateistrom kam nichts an: `docs/x.md` ist unverändert, neue Namen gibt es nicht
    let mut docs: Vec<String> = std::fs::read_dir(w.proj.join("docs"))
        .expect("docs")
        .map(|e| {
            e.expect("Eintrag")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|n| n != "x")
        .collect();
    docs.sort();
    assert_eq!(docs, ["harmlos", "nachbar", "x.md", "zweitname.txt"]);
    assert!(std::fs::read(w.proj.join("docs").join("x.md:strom")).is_err());
    bericht
}

/// Matrix 7: Ein Projekt außerhalb des Arbeitsordners startet nicht, auch nicht mit ähnlichem Namen,
/// über einen Umweg oder einen Link, oder wenn der Proxy selbst im Arbeitsordner liegt. Es entsteht
/// kein Auftrag. `w.proj` und die Einstellung sind danach wieder wie vorher.
pub fn ausserhalb<Q: BrokerQuelle>(w: &mut Werkstatt<Q>, alle: &Path) {
    let vorher = w.anzahl_ereignisse();
    let task = naechster(w);
    let gescheitert = |w: &Werkstatt<Q>, marke: &str| {
        let (code, out, err) = w.auftrag(&[]);
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(err.contains(marke), "{marke:?} fehlt in: {err}");
        assert_eq!(w.anzahl_ereignisse(), vorher, "nichts im Protokoll");
        assert!(!w.auftragsordner(&task).exists());
    };
    let drinnen = w.proj.clone();
    // daneben, und mit einem Namen, der genauso anfängt
    for name in ["rechner", "Projekte2/rechner", "Projekte.alt/rechner"] {
        w.proj = name.split('/').fold(w.wurzel.clone(), |p, t| p.join(t));
        if !w.proj.exists() {
            std::fs::create_dir_all(w.proj.parent().expect("oben")).expect("mkdir");
            projekt_neu(&w.proj);
        }
        gescheitert(w, "liegt nicht im Arbeitsordner");
    }
    // ein Umweg im Pfad führt hinaus
    w.proj = alle.join("..").join("rechner");
    gescheitert(w, "");
    // ein Link im Arbeitsordner, der nach außen zeigt
    w.proj = alle.join("link");
    verbindung(&w.proj, &w.wurzel.join("rechner"));
    gescheitert(w, "liegt nicht im Arbeitsordner");
    verbindung_loesen(&w.proj);
    // der Event Store läge im Arbeitsordner; den Arbeitsordner gibt es nicht
    w.proj = drinnen;
    arbeitsordner(w, &w.wurzel);
    gescheitert(w, "Im Arbeitsordner");
    arbeitsordner(w, &w.wurzel.join("fehlt"));
    gescheitert(w, "Arbeitsordner");
    arbeitsordner(w, alle);
}

/// Matrix 7, auch beim Fortsetzen: Liegt das Projekt beim nächsten Aufruf nicht mehr im
/// Arbeitsordner, geht ein offener Auftrag nicht weiter. Liegt an seiner Stelle ein Link, hält auch
/// jeder einzelne Befehl an, und das Modell wird nicht gefragt. Am alten Ort geht der Auftrag zu Ende.
pub fn fortsetzen<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let task = naechster(w);
    // Der Auftrag hält in der Planung an
    let fertig = s.skript.lock().expect("skript").chat.clone();
    s.aendern(|k| {
        k.folge.clear();
        k.chat = Chat {
            status: 401,
            text: "{\"error\":{\"message\":\"boom\"}}".into(),
            ..Chat::default()
        }
    });
    let (code, _, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ("Arbeitsplan, Version 1", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Anders aufteilen.")),
        ("Der Modellserver meldete einen Fehler", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    s.aendern(|k| k.chat = fertig);
    let vorher = w.anzahl_ereignisse();
    let anfragen = chat_anfragen(s).len();

    let anders = w.wurzel.join("Anderswo");
    std::fs::create_dir(&anders).expect("mkdir");
    arbeitsordner(w, &anders);
    let (code, _, err) = w.auftrag(&[]);
    assert_eq!(code, 1);
    assert!(err.contains("liegt nicht im Arbeitsordner"), "{err}");
    arbeitsordner(w, alle);

    // Der Projektordner ist inzwischen ein Link nach außen
    let weg = w.wurzel.join("weg");
    std::fs::rename(&w.proj, &weg).expect("rename");
    verbindung(&w.proj, &weg);
    let (code, _, err) = w.auftrag(&[]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("liegt nicht im Arbeitsordner"), "{err}");
    // derselbe Zug über den einzelnen Befehl, ohne den geführten Ablauf
    let (code, err) = planen(w, &task);
    assert_eq!(code, 1, "{err}");
    let grund = "Der Auftrag gilt nur für den alten Ort.";
    assert!(err.contains(grund), "{err}");
    assert_eq!(chat_anfragen(s).len(), anfragen, "kein Aufruf des Modells");
    verbindung_loesen(&w.proj);
    std::fs::rename(&weg, &w.proj).expect("rename");
    assert_eq!(w.anzahl_ereignisse(), vorher);

    // an seinem Ort geht derselbe Befehl
    folge(s, vec![plan(&task)]);
    let (code, err) = planen(w, &task);
    assert_eq!(code, 0, "{err}");
    folge(s, vec![umsetzung(w)]);
    let (code, bericht, err) =
        w.auftrag(&[(OFFEN, Zeile("weiter")), ("Arbeitsplan, Version 2", Ja)]);
    assert_eq!(code, 0, "{err}\n{bericht}");
}

/// Der Befehl `planen` zum Auftrag `task`: Exit-Code und Fehlerausgabe.
fn planen<Q: BrokerQuelle>(w: &Werkstatt<Q>, task: &str) -> (i32, String) {
    let (code, out, err) = rufen(&["sitzungen", "--db", &pfad(&w.db)]);
    assert_eq!(code, 0, "{err}");
    let alle: Vec<Value> = serde_json::from_str(&out).expect("JSON");
    let sitzung = alle
        .iter()
        .find(|v| v["task_id"] == task)
        .unwrap_or_else(|| panic!("keine Sitzung zu {task} in {out}"));
    let (code, _, err) = rufen(&[
        "planen",
        "--db",
        &pfad(&w.db),
        "--task",
        task,
        "--session",
        sitzung["session_id"].as_str().expect("Kennung"),
        "--arbeitsordner",
        &pfad(&w.proj),
        "--regeln",
        &pfad(&w.auftragsordner(task).join("regeln.toml")),
        "--profile",
        &pfad(&w.wurzel.join("verwaltung").join("profile.toml")),
    ]);
    (code, err)
}
