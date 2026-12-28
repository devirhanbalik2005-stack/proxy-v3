//! AP 4, Schritt 5 (Plan `ap4/AP4_SCHRITT5_PLAN.md`, ADR-036): `proxy-goose projekt neu`, `auftrag`
//! und `bericht` im Prozess, mit Testbroker und Skript-Server (**kein Modell**: die Antworten stehen
//! im Skript, keine Aussage über Leistung). Den ganzen Weg mit echtem Broker und echtem GCC prüft
//! `e2e_auftrag.rs` in der Windows-CI.
//!
//! Fertig, wenn (Plan, Abschnitt „Fertig, wenn“): Ablehnen, Unterbrechen und Fortsetzen im selben
//! Ablauf; eine falsche oder leere Eingabe zählt nie als Zustimmung; Schreiben nach `.git` ist
//! abgelehnt; der Bericht nennt in allen vier Ergebnissen, was nicht geprüft ist.

mod gemeinsam;

use gemeinsam::auftraghilfe::{plan_einreichen, Tippt, Werkstatt};
use gemeinsam::skriptserver::{Chat, Props, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    chat_anfragen, laufzeit, leere_objekte, pfad, rufen, skript, text, texte, ALIAS,
};
use proxy_goose_bridge::arbeitsplan::EREIGNIS_RUECKNAHME;
use proxy_goose_bridge::cli::auftrag::EREIGNIS_RUECKFRAGE;
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use proxy_goose_bridge::planaenderung::EREIGNIS_PLANAENDERUNG;
use proxy_goose_bridge::planform::MAX_OFFEN;
use proxy_goose_bridge::planung::{MAX_UNGUELTIG, WERKZEUG_NEU_VOLL, WERKZEUG_VOLL};
use proxy_tasks::{TaskState, WORK_PLAN_PRESENTED};
use serde_json::json;
use Tippt::{Ende, FalschesJa, Ja, JaMitCode, JaVorab, NurZeichen, Zeile};

const ARBEITSPLAN: &str = "Arbeitsplan, Version 1";
const VERSION_2: &str = "Arbeitsplan, Version 2";
const PRUEFPLAN: &str = "Prüfplan für";
const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";
const TEST_ROT: &str = "/* TEST_ROT */\nint main(void) { return 1; }\n";

/// Server mit diesen Antworten; danach „Done.“.
fn server(rt: &tokio::runtime::Runtime, folge: Vec<Chat>) -> Skriptserver {
    rt.block_on(Skriptserver::starten(skript(ALIAS, folge)))
}

fn plan1() -> Vec<Chat> {
    vec![
        plan_einreichen("rechner-1", "Add mal()", &[("s1", "Implement mal")]),
        text("Plan submitted."),
    ]
}

/// Das Modell schreibt Funktion und Test.
fn umsetzung(w: &Werkstatt) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
        text("Added mal() with a test."),
    ]
}

fn folge(s: &Skriptserver, teile: Vec<Vec<Chat>>) {
    s.aendern(|k| k.folge = teile.into_iter().flatten().collect());
}

/// Auftrag tippen, beiden Plänen in einer Frage zustimmen.
const ALLES_JA: [(&str, Tippt); 3] = [
    (
        "Beschreiben Sie den Auftrag",
        Zeile("Add mal() to the library."),
    ),
    ("> ", Zeile("ENDE")),
    (ARBEITSPLAN, Ja),
];

/// Drehbuch, in dem das Modell plant: Der Mensch lehnt den Plan mit einem Schritt ab und sagt, was
/// anders werden soll. Danach kommt `dann`.
fn vom_modell_geplant(dann: &[(&'static str, Tippt)]) -> Vec<(&'static str, Tippt)> {
    let mut f = vec![
        ALLES_JA[0],
        ALLES_JA[1],
        (ARBEITSPLAN, Zeile("nein")),
        ("Was soll anders werden?", Zeile("Anders aufteilen.")),
    ];
    f.extend_from_slice(dann);
    f
}

/// Punkt 1 bis 6 des Ablaufs: tippen, eine Frage zu beiden Plänen, ein Schritt, Bericht. Das Modell versucht dabei,
/// einen Git-Hook zu schreiben (Fertig, wenn 4).
#[test]
fn ganzer_weg() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    std::fs::create_dir_all(w.proj.join(".git/hooks")).expect("mkdir");
    std::fs::write(w.proj.join(".git/config"), "GEHEIM").expect("config");
    // Fertig, wenn 4: nichts davon darf das Modell schreiben, auch kein zweites Repository
    let gesperrt = [
        ".git/hooks/pre-commit",
        ".git/config",
        "src/.git/config",
        "Makefile",
        ".vscode/tasks.json",
        "../verwaltung/einstellungen.conf",
    ];
    let mut schritt: Vec<Chat> = gesperrt.iter().map(|d| w.w(d, "boese\n")).collect();
    schritt.push(Chat {
        werkzeug: Some((LESEN_VOLL.into(), json!({ "path": ".git/config" }))),
        ..Chat::default()
    });
    schritt.extend(umsetzung(&w));
    folge(&s, vec![schritt]);

    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(w.zustand("rechner-1"), TaskState::Completed);
    for d in gesperrt {
        let inhalt = std::fs::read_to_string(w.proj.join(d)).unwrap_or_default();
        assert!(!inhalt.contains("boese"), "{d} geschrieben");
    }
    assert!(chat_anfragen(&s)
        .iter()
        .flat_map(texte)
        .all(|t| !t.contains("GEHEIM")));

    // Gespräch: Der Text des Plans ist gekennzeichnet, der Prüfplan nennt, was läuft
    for teil in [
        "Modellserver und Sandbox sind bereit.",
        "Auftrag rechner-1 angelegt.",
        "  | Ziel: Den Auftrag vollständig umsetzen.",
        "  | 1. Auftrag umsetzen",
        "Höchstens 8 Prüfläufe in der Sandbox",
        "FÜHRT tests.exe IN DER SANDBOX AUS",
        "Schritt 1 von 1 läuft: Auftrag umsetzen.",
        "1 von 1 Schritten fertig, Bau und Tests bestanden",
    ] {
        assert!(gespraech.contains(teil), "{teil:?} fehlt in: {gespraech}");
    }

    // Bericht: im Fenster, als Datei außerhalb des Projekts und über den eigenen Befehl gleich
    for teil in [
        "# Bericht: Add mal() to the library.",
        "Ergebnis: fertig und geprüft",
        "- src/mal.c (neu)",
        "- tests/test_mal.c (neu)",
        "- Programm gebaut, ohne Fehler und Warnungen des Compilers",
        "- 2 Testprogramme gebaut und ausgeführt, alle bestanden",
        "Diese Testdateien hat das Modell selbst geschrieben oder geändert, bitte ansehen: \
         tests/test_mal.c.",
        "Ob der Auftrag inhaltlich erfüllt ist",
        "Arbeitsplan, Version 1: zugestimmt von alice",
        "Prüfplan: zugestimmt von alice",
        "1 von 1 Schritt fertig",
        "    gcc -std=c11",
        "src/beispiel.c src/mal.c app/main.c -lm -o rechner.exe",
        "Dieser Plan kommt vom Proxy oder von Ihnen, nicht vom Modell:",
        "  | 1. Auftrag umsetzen (fertig)",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
    let datei = w.auftragsordner("rechner-1").join("bericht.md");
    assert!(!datei.starts_with(&w.proj));
    assert_eq!(std::fs::read_to_string(datei).expect("datei"), bericht);
    let vorher = w.anzahl_ereignisse();
    assert_eq!(w.bericht(), bericht);
    assert_eq!(w.anzahl_ereignisse(), vorher, "bericht liest nur");
    // Der Befehl aus dem Bericht baut das Programm wirklich (GCC des Rechners)
    #[cfg(target_os = "linux")]
    selbst_bauen(&w, &bericht);
    // Eine Frage, zwei Entscheidungen: Jede bindet den ganzen Hash des gezeigten Plans
    let fragen = w.ereignisse(EREIGNIS_RUECKFRAGE);
    assert_eq!(fragen.len(), 1, "{fragen:?}");
    for art in [WORK_PLAN_PRESENTED, "pruefplan.vorgelegt"] {
        let p = w.ereignisse(art);
        assert_eq!(p.len(), 1);
        let sha = p[0]["sha256"].as_str().expect("sha");
        assert!(gespraech.contains(&format!("SHA-256: {sha}")), "{art}");
    }
    assert_eq!(
        w.ereignisse("approval.decided").len(),
        3,
        "Broker, zwei Pläne"
    );
}

#[cfg(target_os = "linux")]
fn selbst_bauen(w: &Werkstatt, bericht: &str) {
    let zeile = bericht
        .lines()
        .find_map(|z| z.strip_prefix("    gcc "))
        .expect("Befehl");
    let lauf = |programm: &str, args: &str| {
        let aus = std::process::Command::new(programm)
            .args(args.split_whitespace())
            .current_dir(&w.proj)
            .output()
            .expect(programm);
        assert!(aus.status.success(), "{programm} {args}: {aus:?}");
        String::from_utf8_lossy(&aus.stdout).into_owned()
    };
    lauf("gcc", zeile);
    assert!(!lauf("./rechner.exe", "").is_empty());
}

/// Fertig, wenn 3: Nichts außer `ja` stimmt zu, und auch das nur, wenn die Frage schon dastand. Mit
/// angehängten Zeichen gilt es nur, wenn sie zu einem der gezeigten Pläne gehören.
#[test]
fn nur_ein_gelesenes_ja_stimmt_zu() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let offen = "einen offenen Auftrag: rechner-1";
    let nichts = "Es ist nichts entschieden.";

    let (code, bericht, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        (ARBEITSPLAN, Zeile("")),
        (nichts, JaVorab),
        ("Diese Eingabe war schon da, bevor", FalschesJa),
    ]);
    assert_eq!(code, 3, "{bericht}");
    assert!(gespraech.contains(PRUEFPLAN), "{gespraech}");
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(
        bericht.contains("wartet auf Ihre Entscheidung"),
        "{bericht}"
    );
    for falsch in [
        [NurZeichen, Zeile("JA"), Zeile("yes")],
        [Zeile("ok"), Zeile("ja ja"), Ende],
        [Zeile("j"), Zeile(" "), Zeile("pause")],
    ] {
        let (code, ..) = w.auftrag(&[
            (offen, Zeile("weiter")),
            (ARBEITSPLAN, falsch[0]),
            (nichts, falsch[1]),
            (nichts, falsch[2]),
        ]);
        assert_eq!(code, 3);
    }
    assert_eq!(w.zustand("rechner-1"), TaskState::AwaitingApproval);
    assert_eq!(w.ereignisse("approval.decided").len(), 1, "nur der Broker");
    assert!(w.ereignisse("approval.drawn").is_empty(), "kein Prüflauf");

    // `ja` mit den richtigen Zeichen gilt weiter, für beide Pläne zugleich
    folge(&s, vec![umsetzung(&w)]);
    let (code, bericht, gespraech) =
        w.auftrag(&[(offen, Zeile("weiter")), (ARBEITSPLAN, JaMitCode)]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(w.ereignisse("approval.decided").len(), 3);
}

/// Fertig, wenn 2: Ablehnen mit Begründung führt zu einem neuen Plan, jetzt vom Modell; nach einer
/// Pause legt derselbe Befehl ihn noch einmal vor.
#[test]
fn ablehnen_und_fortsetzen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(
        &s,
        vec![vec![
            plan_einreichen("rechner-1", "Add mal()", &[("s1", "Write the test first")]),
            text("Plan submitted."),
        ]],
    );
    let (code, bericht, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        (ARBEITSPLAN, Zeile("nein")),
        (
            "Was soll anders werden?",
            Zeile("Bitte zuerst den Test schreiben."),
        ),
        (VERSION_2, Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    for teil in [
        "Das Modell plant, was noch offen ist.",
        "Geändert gegenüber der vorigen Version:",
        "  | Ziel: Add mal()",
        "  | 1. Write the test first",
        "  |    Fertig, wenn: the tests pass",
    ] {
        assert!(gespraech.contains(teil), "{teil:?} fehlt in: {gespraech}");
    }
    let r = w.ereignisse(EREIGNIS_RUECKNAHME);
    assert_eq!(r[0]["grund"], "Bitte zuerst den Test schreiben.");
    // Der Grund geht als Daten an das Modell
    let anfragen = chat_anfragen(&s);
    assert!(anfragen
        .iter()
        .flat_map(texte)
        .any(|t| t.contains("| Bitte zuerst den Test schreiben.")));
    for teil in [
        "Arbeitsplan, Version 1: abgelehnt von alice",
        "Prüfplan: abgelehnt von alice",
        "Diesen Text hat das Modell geschrieben, er ist nicht geprüft:",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }

    folge(&s, vec![umsetzung(&w)]);
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        (VERSION_2, Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    for teil in [
        "Ergebnis: fertig und geprüft",
        "Arbeitsplan, Version 2: zugestimmt von alice",
        "Prüfplan: zugestimmt von alice",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
}

/// Fehlt nur noch der Prüfplan (der Ablauf brach zwischen den beiden Freigaben ab), fragt der nächste
/// Aufruf allein nach ihm. Ohne ihn läuft kein Schritt.
#[test]
fn pruefplan_allein() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let mut f = ALLES_JA;
    f[2].1 = Zeile("pause");
    assert_eq!(w.auftrag(&f).0, 3);
    let sha = w.ereignisse(WORK_PLAN_PRESENTED)[0]["sha256"].clone();
    let (code, _, err) = rufen(&[
        "arbeitsplan",
        "freigeben",
        "--db",
        &pfad(&w.db),
        "--task",
        "rechner-1",
        "--sha256",
        sha.as_str().expect("sha"),
        "--von",
        "alice",
    ]);
    assert_eq!(code, 0, "{err}");
    let offen = ("einen offenen Auftrag: rechner-1", Zeile("weiter"));
    // Falsche Zeichen, nichts und das Ende der Eingabe stimmen nicht zu
    let nichts = "Es ist nichts entschieden.";
    let (code, bericht, _) = w.auftrag(&[
        offen,
        (PRUEFPLAN, FalschesJa),
        (nichts, Zeile("")),
        (nichts, Ende),
    ]);
    assert_eq!(code, 3, "{bericht}");
    assert!(w.ereignisse("approval.drawn").is_empty(), "kein Prüflauf");
    assert_eq!(w.zustand("rechner-1"), TaskState::AwaitingApproval);
    let (code, bericht, gespraech) = w.auftrag(&[offen, (PRUEFPLAN, Zeile("nein"))]);
    assert_eq!(code, 3, "{gespraech}");
    assert!(gespraech.contains("Ohne Prüfplan läuft kein Schritt"));
    assert!(!gespraech.contains(ARBEITSPLAN), "{gespraech}");
    assert!(bericht.contains("Es gab keinen Prüflauf."), "{bericht}");
    assert!(w.ereignisse("approval.drawn").is_empty());

    folge(&s, vec![umsetzung(&w)]);
    let (code, bericht, gespraech) = w.auftrag(&[offen, (PRUEFPLAN, Ja)]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
}

/// Der Modellserver antwortet auf jede Anfrage mit einem Fehler.
fn ausfall() -> Chat {
    Chat {
        status: 400,
        text: "{\"error\":{\"message\":\"boom\"}}".into(),
        ..Chat::default()
    }
}

/// Fertig, wenn 2: Der Modellserver fällt mitten im Schritt aus. Der Ablauf nennt den Fehler, hält
/// auf Wunsch an und berichtet; derselbe Befehl setzt am selben Schritt fort, ohne neue Freigabe.
#[test]
fn ausfall_mitten_im_schritt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(&s, vec![vec![w.w("src/mal.h", MAL_H)]]);
    let fertig = s.skript.lock().expect("skript").chat.clone();
    s.aendern(|k| k.chat = ausfall());
    let (code, bericht, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        (
            "Der Modellserver meldete einen Fehler:\n  | ",
            Zeile("pause"),
        ),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    assert!(gespraech.contains("Bad request (400)"), "{gespraech}");
    assert!(gespraech.contains("Derselbe Befehl setzt ihn fort."));
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(bericht.contains("- src/mal.h (neu)"), "{bericht}");
    assert!(
        bericht.contains("Der jetzige Stand der Dateien"),
        "{bericht}"
    );
    let freigaben = w.ereignisse("approval.decided").len();

    s.aendern(|k| k.chat = fertig);
    folge(&s, vec![umsetzung(&w)]);
    let (code, bericht, gespraech) =
        w.auftrag(&[("Von 1 Schritten sind 0 fertig.", Zeile("weiter"))]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(w.ereignisse("approval.decided").len(), freigaben);
}

/// Fällt der Modellserver beim Planen aus, entscheidet der Mensch: noch einmal planen, der Plan mit
/// einem Schritt oder anhalten. Von selbst legt der Proxy dann keinen vor.
#[test]
fn ausfall_beim_planen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    // 401 wiederholt Goose nicht, der Test wartet also nicht
    s.aendern(|k| {
        k.chat = Chat {
            status: 401,
            ..ausfall()
        }
    });
    let fehler = "Der Modellserver meldete einen Fehler:\n  | ";
    let (code, bericht, _) = w.auftrag(&vom_modell_geplant(&[
        (fehler, Zeile("weiter")),
        (fehler, Zeile("einfach")),
        (VERSION_2, Zeile("pause")),
    ]));
    assert_eq!(code, 3, "{bericht}");
    assert_eq!(w.zustand("rechner-1"), TaskState::AwaitingApproval);
    assert_eq!(w.ereignisse(WORK_PLAN_PRESENTED).len(), 2);
}

/// Ein Prüflauf bleibt in der Sandbox hängen: Beim nächsten Aufruf hält der Ablauf an und nennt den
/// vorhandenen Befehl; nach ihm geht derselbe Auftrag weiter.
#[test]
fn haengender_prueflauf() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(&s, vec![umsetzung(&w)]);
    *w.quelle.verloren_bei.lock().expect("verloren") = Some(2);
    let (code, bericht, _) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        ("Der Auftrag kommt so nicht weiter.", Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{bericht}");
    assert!(bericht.contains("Ergebnis: nicht geprüft"), "{bericht}");
    assert!(bericht.contains("Lauf nicht beendet"), "{bericht}");

    let (code, _, gespraech) = w.auftrag(&[]);
    assert_eq!(code, 1);
    assert!(
        gespraech.contains("hängt noch ein Prüflauf")
            && gespraech.contains("proxy-goose broker recover --db \""),
        "{gespraech}"
    );
    let (code, _, err) = w.broker_befehl("recover");
    assert_eq!(code, 0, "{err}");
    let (code, ..) = w.auftrag(&[("einen offenen Auftrag: rechner-1", Zeile("abbrechen"))]);
    assert_eq!(code, 3);
    assert_eq!(w.zustand("rechner-1"), TaskState::Cancelled);
}

/// Fertig, wenn 5, Ergebnis „gescheitert“: Der Test bleibt rot. Der Bericht zeigt die Meldung;
/// `neu` verlangt einen neuen Plan, und damit wird der Auftrag fertig.
#[test]
fn gescheitert_dann_neuer_plan() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(&s, vec![vec![w.w("tests/test_mal.c", TEST_ROT)]]);
    let nicht_weiter = "Der Auftrag kommt so nicht weiter.";
    let (code, bericht, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        (nicht_weiter, Zeile("pause")),
    ]);
    assert_eq!(code, 3, "{gespraech}");
    for teil in [
        "Ergebnis: gescheitert",
        "Bau oder Tests sind zuletzt gescheitert",
        "Eintrag im Protokoll: ",
        "Assertion `b() == 3' failed.",
        "Rezept tests: gebaut, aber ein Test ist gescheitert",
        "  | 1. Auftrag umsetzen (ohne Nachweis beendet)",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }

    let mut zweiter = vec![
        plan_einreichen("rechner-1", "Fix the test", &[("s2", "Fix the test")]),
        text("Plan submitted."),
    ];
    zweiter.extend(umsetzung(&w));
    folge(&s, vec![zweiter]);
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        (nicht_weiter, Zeile("neu")),
        (
            "Was soll der neue Plan anders machen?",
            Zeile("Den Test berichtigen."),
        ),
        (VERSION_2, Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(bericht.contains("Ergebnis: fertig und geprüft"));
}

/// Fertig, wenn 5, Ergebnis „nicht geprüft“: einmal ohne jede Änderung, einmal mit einer Datei, die
/// kein Rezept übersetzt, obwohl Bau und Tests bestehen.
#[test]
fn nicht_geprueft() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let (code, bericht, _) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        ("ohne bestandenen Prüflauf", Zeile("abbrechen")),
    ]);
    assert_eq!(code, 3);
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(
        bericht.contains("Das Modell hat keine Datei geändert."),
        "{bericht}"
    );

    let mut schritt = vec![w.w("src/tief/mehr.c", "int mehr(void) { return 1; }\n")];
    schritt.extend(umsetzung(&w));
    folge(&s, vec![schritt]);
    let (code, bericht, _) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 3, "{bericht}");
    assert_eq!(w.zustand("rechner-2"), TaskState::CompletedWithWarnings);
    for teil in [
        "Ergebnis: nicht geprüft",
        "decken nicht alle geänderten Dateien ab",
        "Kein Rezept des Prüfplans übersetzt diese geänderten Dateien: src/tief/mehr.c.",
    ] {
        assert!(bericht.contains(teil), "{teil:?} fehlt in: {bericht}");
    }
}

/// Das Modell soll planen und reicht nichts ein: Der Proxy legt wieder einen Schritt vor, auch er
/// braucht die Zustimmung.
#[test]
fn ohne_plan_des_modells() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(&s, vec![vec![text("I would just do it.")]]);
    let datei = w.wurzel.join("wunsch.txt");
    std::fs::write(&datei, "\u{FEFF}Add mal().\r\nWith a test.\r\n").expect("datei");
    let datei = pfad(&datei);
    let (code, _, gespraech) = w.auftrag_mit(
        &["--auftrag-datei", &datei],
        &[
            (ARBEITSPLAN, Zeile("nein")),
            ("Was soll anders werden?", Zeile("Anders aufteilen.")),
            ("einen Plan mit einem einzigen Schritt vor", Zeile("pause")),
        ],
    );
    assert_eq!(code, 3);
    assert!(gespraech.contains("  | With a test."), "{gespraech}");
    assert_eq!(w.zustand("rechner-1"), TaskState::AwaitingApproval);
    folge(&s, vec![umsetzung(&w)]);
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        ("  | 1. Auftrag umsetzen", Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(
        bericht.contains("Dieser Plan kommt vom Proxy oder von Ihnen, nicht vom Modell:"),
        "{bericht}"
    );
}

/// Das Modell reicht nur leere Pläne ein, bis die Grenze erreicht ist (Praxisprobe vom 27.12.2026).
/// Dann entscheidet der Mensch: anhalten, noch einmal planen lassen oder der Plan mit einem Schritt.
/// Jeder dieser Wege führt weiter, auch in einem neuen Aufruf.
#[test]
fn zu_viele_ungueltige_plaene() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let leer = || {
        let mut v: Vec<Chat> = (0..=MAX_UNGUELTIG)
            .map(|_| Chat {
                werkzeug: Some((WERKZEUG_VOLL.to_owned(), json!({ "plan": {} }))),
                ..Chat::default()
            })
            .collect();
        v.push(text("I cannot submit the plan."));
        v
    };
    let frage = "Das Modell hat mehrmals einen ungültigen Arbeitsplan eingereicht.";

    folge(&s, vec![leer()]);
    let (code, bericht, gespraech) = w.auftrag(&vom_modell_geplant(&[(frage, Zeile("pause"))]));
    assert_eq!(code, 3, "{gespraech}");
    assert_eq!(w.zustand("rechner-1"), TaskState::NeedsReview);
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    assert!(bericht.contains(frage), "{bericht}");
    assert!(!bericht.contains("Ein Schritt endete"), "{bericht}");
    assert_eq!(w.ereignisse(WORK_PLAN_PRESENTED).len(), 1, "nur der erste");

    folge(&s, vec![leer(), umsetzung(&w)]);
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        ("  pause     anhalten", Zeile("weiter")),
        ("  pause     anhalten", Zeile("einfach")),
        ("  | 1. Auftrag umsetzen", Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert!(
        bericht.contains("Dieser Plan kommt vom Proxy oder von Ihnen, nicht vom Modell:"),
        "{bericht}"
    );
    // Aus der Prüfung führt nur ein Mensch zurück in die Planung, jedes Mal mit seinem Namen
    let neu = w.ereignisse(EREIGNIS_PLANAENDERUNG);
    assert_eq!(neu.len(), 2, "{neu:?}");
    assert!(neu.iter().all(|p| p["quelle"] == "mensch"), "{neu:?}");
}

/// Kein Werkzeug der Planung oder eines Schritts verlangt ein Objekt, ohne dessen Felder zu nennen;
/// das Schema des Arbeitsplans nennt genau, was das Modell liefert, in lesbarer Folge. Den Rest setzt
/// der Proxy.
#[test]
fn werkzeuge_beschreiben_ihre_felder() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    folge(&s, vec![plan1(), umsetzung(&w)]);
    let (code, _, gespraech) = w.auftrag(&vom_modell_geplant(&[(VERSION_2, Ja)]));
    assert_eq!(code, 0, "{gespraech}");
    let anfragen = chat_anfragen(&s);
    assert_eq!(leere_objekte(&anfragen), Default::default());

    let plan = anfragen
        .iter()
        .flat_map(|a| a["tools"].as_array().into_iter().flatten())
        .find(|t| t["function"]["name"] == WERKZEUG_VOLL)
        .map(|t| &t["function"]["parameters"]["properties"]["plan"])
        .expect("submit_plan");
    let namen = |v: &serde_json::Value| -> Vec<String> {
        let o = v["properties"].as_object().expect("Felder");
        o.keys().cloned().collect()
    };
    assert_eq!(namen(plan), ["ziel", "schritte"]);
    assert_eq!(plan["required"], json!(namen(plan)));
    assert_eq!(plan["properties"]["schritte"]["maxItems"], MAX_OFFEN);
    let schritt = &plan["properties"]["schritte"]["items"];
    assert_eq!(
        namen(schritt),
        ["titel", "beschreibung", "dateien", "kriterien", "rolle"]
    );
    // Nur die Rolle darf fehlen
    assert_eq!(schritt["required"], json!(namen(schritt)[..4]));
}

/// Was fehlt, steht vor der ersten Eingabe da, mit dem Befehl, der hilft; nichts wird angelegt.
#[test]
fn vorpruefung_vor_der_ersten_eingabe() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::leer(s.port);
    let fehler = |marke: &str| {
        let (code, out, err) = w.auftrag(&[]);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains(marke), "{marke:?} fehlt in: {err}");
    };
    fehler("proxy-goose store anlegen --db \"");
    let (code, _, err) = rufen(&["store", "anlegen", "--db", &pfad(&w.db)]);
    assert_eq!(code, 0, "{err}");
    fehler("proxy-goose broker einrichten --db \"");
    let (code, _, err) = w.broker_befehl("einrichten");
    assert_eq!(code, 0, "{err}");
    let vorher = w.anzahl_ereignisse();
    s.aendern(|k| k.props = Props::Antwort(503, "loading".into()));
    fehler("Der Modellserver ist nicht bereit.");
    fehler("proxy-goose profil befehl --profile \"");
    s.aendern(|k| *k = skript(ALIAS, Vec::new()));
    // Ein leerer oder nicht beendeter Auftrag legt nichts an
    let (code, ..) = w.auftrag(&[("Beschreiben Sie den Auftrag", Zeile("ENDE"))]);
    assert_eq!(code, 1);
    let (code, ..) = w.auftrag(&[
        ("Beschreiben Sie den Auftrag", Zeile("Add mal().")),
        ("> ", Ende),
    ]);
    assert_eq!(code, 1);
    let neu = w.anzahl_ereignisse();
    assert_eq!(w.ereignisse("goose.auftrag").len(), 0, "{vorher} → {neu}");

    for (alt, neu, marke) in [
        ("rechner", "fehlt", "fehlt"),
        (
            "rechner",
            "verwaltung",
            "keinen der Ordner app, src und tests",
        ),
    ] {
        let p = pfad(&w.proj).replace(alt, neu);
        let (code, _, err) = rufen_auftrag(&p, &w.einstellungen);
        assert_eq!(code, 1);
        assert!(err.contains(marke), "{err}");
    }
}

fn rufen_auftrag(projekt: &str, einstellungen: &str) -> (i32, String, String) {
    let args: Vec<String> = [
        "auftrag",
        "--projekt",
        projekt,
        "--einstellungen",
        einstellungen,
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    gemeinsam::bestaetigung::rufen_mit_mensch(&args, &proxy_goose_bridge::cli::OhneBroker, |_| None)
}

/// `aufgabe abbrechen`: Freigaben zurückgezogen, nichts läuft mehr; nur einmal und nur für eine
/// ganze Aufgabe.
#[test]
fn aufgeben_und_neu_anfangen() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let (code, ..) = w.auftrag(&[ALLES_JA[0], ALLES_JA[1], (ARBEITSPLAN, Zeile("pause"))]);
    assert_eq!(code, 3);
    let (code, bericht, _) = w.auftrag(&[("offenen Auftrag: rechner-1", Zeile("abbrechen"))]);
    assert_eq!(code, 3);
    assert!(
        bericht.contains("Der Auftrag wurde abgebrochen. Grund: im geführten Ablauf aufgegeben"),
        "{bericht}"
    );
    w.tm(|tm| {
        for id in 2..=3 {
            assert_eq!(
                tm.approval(id).expect("freigabe").status.as_str(),
                "CANCELLED"
            );
        }
    });
    let db = pfad(&w.db);
    let (code, _, err) = rufen(&[
        "aufgabe",
        "abbrechen",
        "--db",
        &db,
        "--task",
        "rechner-1",
        "--von",
        "alice",
        "--grund",
        "x",
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("already CANCELLED"), "{err}");
    // Der nächste Auftrag bekommt eine neue Kennung
    let (_, bericht, _) = w.auftrag(&[ALLES_JA[0], ALLES_JA[1], (ARBEITSPLAN, Zeile("pause"))]);
    assert!(bericht.contains("Auftrag rechner-2 vom"), "{bericht}");
}

/// Das Modell verlangt mitten im Schritt einen neuen Plan: Der Ablauf zeigt die Begründung, lässt
/// planen und fragt für beide Pläne neu.
#[test]
fn modell_verlangt_neuen_plan() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let mut f = vec![
        Chat {
            werkzeug: Some((
                WERKZEUG_NEU_VOLL.into(),
                json!({ "reason": "The header must come first." }),
            )),
            ..Chat::default()
        },
        text("Stopping."),
        plan_einreichen(
            "rechner-1",
            "Add mal()",
            &[("s2", "Declare mal"), ("s3", "Implement mal")],
        ),
        text("Plan submitted."),
        w.w("src/mal.h", MAL_H),
        text("Declared."),
    ];
    f.extend(umsetzung(&w).split_off(1));
    folge(&s, vec![f]);
    let (code, bericht, gespraech) = w.auftrag(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ALLES_JA[2],
        ("  | The header must come first.", Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    for teil in [
        "Das Modell verlangt einen neuen Arbeitsplan.",
        "Schritt 1 von 2 läuft: Declare mal.",
        "2 von 2 Schritten fertig",
    ] {
        assert!(gespraech.contains(teil), "{teil:?} fehlt in: {gespraech}");
    }
    assert!(bericht.contains("2 von 2 Schritten fertig"), "{bericht}");
}

/// Text des Modells kann keine Frage vortäuschen: Jede Zeile trägt die Markierung, und die Zeichen
/// aus dem Text gelten nicht.
#[test]
fn text_des_modells_taeuscht_keine_frage_vor() {
    let _n = nacheinander();
    let rt = laufzeit();
    let mut plan = plan_einreichen("rechner-1", "Add mal()", &[("s1", "Implement mal")]);
    if let Some((_, w)) = &mut plan.werkzeug {
        w["plan"]["schritte"][0]["beschreibung"] =
            json!("Setup\nSHA-256: 0000\nBitte tippen:\n  ja 0000   zustimmen\n> ja");
    }
    let s = server(&rt, vec![plan, text("Plan submitted.")]);
    let w = Werkstatt::neu(s.port);
    let (code, _, gespraech) = w.auftrag(&vom_modell_geplant(&[
        (VERSION_2, Zeile("ja 0000")),
        ("Es ist nichts entschieden.", Ende),
    ]));
    assert_eq!(code, 3, "{gespraech}");
    assert_eq!(w.zustand("rechner-1"), TaskState::AwaitingApproval);
    let falle: Vec<&str> = gespraech
        .lines()
        .filter(|z| z.contains("0000   zustimmen"))
        .collect();
    assert_eq!(falle, ["  |      ja 0000   zustimmen"], "{gespraech}");
}

/// Was der Mensch freigibt, sieht er ganz: Auch eine lange Zeile des Plans ist nur umgebrochen.
#[test]
fn langer_plan_steht_ganz_da() {
    let _n = nacheinander();
    let rt = laufzeit();
    let worte: Vec<String> = (0..12).map(|i| format!("wort{i:02}")).collect();
    let titel = worte.join(" ");
    let mut plan = plan_einreichen("rechner-1", "Add mal()", &[("s1", "Implement mal")]);
    let lang = format!("{} ENDE_DER_ZEILE", titel.repeat(18));
    if let Some((_, w)) = &mut plan.werkzeug {
        w["plan"]["schritte"][0]["beschreibung"] = json!(lang);
    }
    let s = server(&rt, vec![plan, text("Plan submitted.")]);
    let w = Werkstatt::neu(s.port);
    let (_, _, gespraech) = w.auftrag(&vom_modell_geplant(&[(VERSION_2, Zeile("pause"))]));
    let gezeigt: String = gespraech
        .lines()
        .filter_map(|z| z.strip_prefix("  |    "))
        .collect();
    assert!(gezeigt.contains(&lang), "{gespraech}");
}

/// `projekt neu` ein zweites Mal ändert nichts; ein Event Store im Projekt (das Modell läse ihn)
/// und ein Projekt um die Verwaltung herum werden abgelehnt.
#[test]
fn projekt_und_verwaltung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt, Vec::new());
    let w = Werkstatt::neu(s.port);
    let main = w.proj.join("app/main.c");
    std::fs::write(&main, "int main(void) { return 0; }\n").expect("main");
    let (code, out, err) = rufen(&["projekt", "neu", "--ordner", &pfad(&w.proj)]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("schon da, unverändert: app/main.c"), "{out}");
    assert!(!out.contains("  neu: "), "{out}");
    assert!(out.contains("proxy-goose auftrag --projekt \""), "{out}");
    assert_eq!(
        std::fs::read_to_string(&main).expect("main"),
        "int main(void) { return 0; }\n"
    );

    for ordner in ["verwaltung/innen", "."] {
        let p = pfad(&w.wurzel.join(ordner));
        let (code, _, err) = rufen(&["projekt", "neu", "--ordner", &p]);
        assert_eq!(code, 0, "{err}");
        let (code, _, err) = rufen_auftrag(&p, &w.einstellungen);
        assert_eq!(code, 1);
        assert!(err.contains("dürfen nicht ineinander liegen"), "{err}");
    }
}
