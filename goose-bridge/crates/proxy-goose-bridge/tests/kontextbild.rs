//! CX-B (CX-03): Was das Modell in sechs Lagen eines Auftrags wirklich bekommt, als Bild in
//! `tests/daten/kontextbild/`. Ändert sich ein Satz, die Reihenfolge der Nachrichten, ein Werkzeug
//! oder ein Feld der Anfrage, schlägt der Test fehl und nennt die Stelle. Skript-Server und
//! Testbroker (**kein Modell**, keine Aussage über die Wirkung auf eines). Nur Tests: Am Programm
//! ändert sich nichts.
//!
//! KB-1 neuer Auftrag, KB-2 nach einem Baufehler, KB-3 nach einem Absturz im Test (ADR-042), KB-4 nach
//! einer Änderung mit Formfehler (ADR-042), KB-5 nach einer Verdichtung, KB-6 nach `weiter` (ADR-043).
//! KB-7 bis KB-10 sind Gegenproben. Bilder erneuern: `docs/DEVELOPMENT.md`, Abschnitt „Kontextbilder“.

mod gemeinsam;

use std::collections::BTreeSet;
use std::path::PathBuf;

use gemeinsam::auftraghilfe::{Tippt, Werkstatt};
use gemeinsam::schnappschuss::{ablage, darstellen, erneuern, unterschied, vergleichen, Bild};
use gemeinsam::skriptserver::{Chat, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{
    chat_anfragen, laufzeit, skript, text, texte, ALIAS, UEBER, ZUSAMMENFASSUNG,
};
use proxy_goose_bridge::projekt::{REZEPT_PROGRAMM, REZEPT_TESTS};
use proxy_goose_bridge::pruefung::WERKZEUG_VOLL;
use serde_json::{json, Value};
use Tippt::{Ja, Zeile};

const AUFTRAG: &str = "Add mal(). Example: rechner 2 3 prints 6.";
const MAL_H: &str = "int mal(int a, int b);\n";
const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";
/// `FEHLER`, `TEST_ABSTURZ` und `TEST_ROT` lesen die Nachbauten von GCC und Prüfling.
const MAL_KAPUTT: &str =
    "#include \"mal.h\"\nint mal(int a, int b) { return a * c; } /* FEHLER */\n";
const MAL_OFFEN: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b;\n";
const TEST_ABSTURZ: &str = "/* TEST_ABSTURZ */\nint main(void) { return *(volatile int *)0; }\n";
const TEST_ROT: &str = "/* TEST_ROT */\nint main(void) { return 1; }\n";

const ALLES_JA: [(&str, Tippt); 3] = [
    ("Beschreiben Sie den Auftrag", Zeile(AUFTRAG)),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
];

/// Name des Betriebssystems, wie ihn der Systemtext nennt.
const SYSTEM: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};

/// Eine Anfrage und der Ordner, in dem sie entstand.
struct Lage {
    anfrage: Value,
    ordner: PathBuf,
}

impl Lage {
    fn bild(&self) -> Result<Bild, String> {
        darstellen(&self.anfrage, &self.ordner, SYSTEM)
    }
}

fn bauen(rezept: &str) -> Chat {
    Chat {
        werkzeug: Some((WERKZEUG_VOLL.into(), json!({ "recipe": rezept }))),
        ..Chat::default()
    }
}

fn umsetzung(w: &Werkstatt) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
    ]
}

fn welt() -> (tokio::runtime::Runtime, Skriptserver, Werkstatt) {
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let w = Werkstatt::neu(s.port);
    (rt, s, w)
}

/// Ein ganzer Auftrag mit `anfang`, danach setzt das Modell um und wird fertig. Gibt die Anfrage nach
/// `anfang` zurück; sie enthält am Ende `marke`.
fn nach(anfang: impl FnOnce(&Werkstatt) -> Vec<Chat>, marke: &str) -> Lage {
    let (_rt, s, w) = welt();
    let mut folge = anfang(&w);
    let nr = folge.len();
    folge.extend(umsetzung(&w));
    s.aendern(|k| k.folge = folge.into());
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    lage(&s, &w, nr, marke)
}

/// Die Anfrage `nr` (ab 0). `marke` steht in den Nachrichten seit der letzten des Modells: Sonst wäre
/// es nicht die Lage, die das Bild zeigen soll.
fn lage(s: &Skriptserver, w: &Werkstatt, nr: usize, marke: &str) -> Lage {
    let anfrage = chat_anfragen(s)[nr].clone();
    let m = anfrage["messages"].as_array().expect("messages");
    let ab = m
        .iter()
        .rposition(|n| n["role"] == "assistant")
        .map_or(0, |i| i + 1);
    let neu = texte(&json!({ "messages": m[ab..] })).join("\n");
    assert!(neu.contains(marke), "{marke:?} fehlt in: {neu}");
    Lage {
        anfrage,
        ordner: w.wurzel.clone(),
    }
}

fn neuer_auftrag() -> Lage {
    nach(|_| Vec::new(), AUFTRAG)
}

fn baufehler() -> Lage {
    nach(
        |w| {
            vec![
                w.w("src/mal.h", MAL_H),
                w.w("src/mal.c", MAL_KAPUTT),
                bauen(REZEPT_PROGRAMM),
            ]
        },
        "FAIL: recipe 'programm' did not build",
    )
}

fn absturz() -> Lage {
    nach(
        |w| {
            vec![
                w.w("src/mal.h", MAL_H),
                w.w("src/mal.c", MAL_C),
                w.w("tests/test_mal.c", TEST_ABSTURZ),
                bauen(REZEPT_TESTS),
            ]
        },
        "CRASHED in test 'tests/test_mal.c'",
    )
}

fn formfehler() -> Lage {
    nach(
        |w| vec![w.w("src/mal.h", MAL_H), w.w("src/mal.c", MAL_OFFEN)],
        "src/mal.c has an unclosed bracket after this change",
    )
}

fn verdichtung() -> Lage {
    nach(
        |w| {
            vec![
                w.w("src/mal.h", MAL_H),
                Chat {
                    eingabe_tokens: UEBER,
                    ..w.w("src/mal.c", MAL_C)
                },
                text(ZUSAMMENFASSUNG),
            ]
        },
        AUFTRAG,
    )
}

fn weiter() -> Lage {
    let (_rt, s, w) = welt();
    s.aendern(|k| k.folge = vec![w.w("tests/test_mal.c", TEST_ROT)].into());
    let mut halt = ALLES_JA.to_vec();
    halt.push(("Der Auftrag kommt so nicht weiter.", Zeile("pause")));
    let (code, _, gespraech) = w.auftrag(&halt);
    assert_eq!(code, 3, "{gespraech}");
    let vorher = chat_anfragen(&s).len();
    s.aendern(|k| k.folge = umsetzung(&w).into());
    let (code, bericht, gespraech) = w.auftrag(&[
        ("einen offenen Auftrag: rechner-1", Zeile("weiter")),
        ("am selben Auftrag weiterarbeiten lassen", Zeile("weiter")),
        ("Arbeitsplan, Version 2", Ja),
    ]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    lage(&s, &w, vorher, AUFTRAG)
}

/// Name der Bilddatei und der Ablauf dazu.
type Ablauf = (&'static str, fn() -> Lage);

const ABLAEUFE: [Ablauf; 6] = [
    ("1_neuer_auftrag", neuer_auftrag),
    ("2_baufehler", baufehler),
    ("3_absturz", absturz),
    ("4_formfehler", formfehler),
    ("5_verdichtung", verdichtung),
    ("6_weiter", weiter),
];

/// Zwei Läufe hintereinander in verschiedenen Ordnern ergeben dasselbe Bild, und es ist das abgelegte.
fn pruefen(nr: usize) {
    let _n = nacheinander();
    let (name, ablauf) = ABLAEUFE[nr];
    let bild = ablauf().bild().expect("bild");
    let noch_einmal = ablauf().bild().expect("bild");
    for (teil, a, b) in [
        ("system", &bild.system, &noch_einmal.system),
        ("werkzeuge", &bild.werkzeuge, &noch_einmal.werkzeuge),
        (name, &bild.verlauf, &noch_einmal.verlauf),
    ] {
        if let Some(u) = unterschied(a, b) {
            panic!("{teil}: zwei Läufe, zwei Bilder. {u}");
        }
        vergleichen(teil, a).unwrap_or_else(|e| panic!("{e}"));
    }
}

#[test]
fn kb_1_neuer_auftrag() {
    pruefen(0);
}

#[test]
fn kb_2_nach_einem_baufehler() {
    pruefen(1);
}

#[test]
fn kb_3_nach_einem_absturz_im_test() {
    pruefen(2);
}

#[test]
fn kb_4_nach_einem_formfehler() {
    pruefen(3);
}

#[test]
fn kb_5_nach_einer_verdichtung() {
    pruefen(4);
}

#[test]
fn kb_6_nach_weiter() {
    pruefen(5);
}

/// KB-7, Gegenproben an einer echten Anfrage: ein Zeichen im Systemtext, vertauschte Werkzeuge, eine
/// fehlende Nachricht und ein unbekanntes Feld (in der Anfrage, einer Nachricht, einem Aufruf).
#[test]
fn kb_7_gegenproben() {
    let _n = nacheinander();
    let l = baufehler();
    let bild = l.bild().expect("bild");
    let mit = |f: &dyn Fn(&mut Value)| {
        let mut anfrage = l.anfrage.clone();
        f(&mut anfrage);
        assert_ne!(anfrage, l.anfrage, "die Gegenprobe ändert nichts");
        darstellen(&anfrage, &l.ordner, SYSTEM)
    };

    let b = mit(&|a| {
        let t = a["messages"][0]["content"].as_str().expect("system");
        a["messages"][0]["content"] = json!(format!("{t} "));
    })
    .expect("bild");
    assert!(unterschied(&bild.system, &b.system).is_some());
    assert_eq!((&b.werkzeuge, &b.verlauf), (&bild.werkzeuge, &bild.verlauf));

    let b = mit(&|a| a["tools"].as_array_mut().expect("tools").swap(0, 1)).expect("bild");
    assert!(unterschied(&bild.werkzeuge, &b.werkzeuge).is_some());

    let zahl = l.anfrage["messages"].as_array().expect("messages").len();
    for i in 1..zahl {
        let b = mit(&|a| {
            a["messages"].as_array_mut().expect("messages").remove(i);
        })
        .expect("bild");
        assert!(
            unterschied(&bild.verlauf, &b.verlauf).is_some(),
            "Nachricht {i}"
        );
    }

    let aufruf = l.anfrage["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .position(|m| m["tool_calls"].is_array())
        .expect("ein Aufruf");
    let f = mit(&|a| a["neu"] = json!(1));
    assert_eq!(f, Err("Anfrage: unbekanntes Feld \"neu\"".into()));
    let f = mit(&|a| a["messages"][1]["neu"] = Value::Null);
    assert_eq!(f, Err("Nachricht 2: unbekanntes Feld \"neu\"".into()));
    let f = mit(&|a| a["messages"][aufruf]["tool_calls"][0]["neu"] = json!(""));
    assert!(f.expect_err("feld").contains("unbekanntes Feld \"neu\""));
    // In der Werkzeugliste steht jedes Feld im Bild
    let b = mit(&|a| a["tools"][0]["neu"] = json!(1)).expect("bild");
    assert!(unterschied(&bild.werkzeuge, &b.werkzeuge).is_some());
}

/// KB-8: Ersetzt wird nur der wechselnde Wert. Gleiche Werte bekommen gleiche Nummern, und was nur so
/// ähnlich aussieht, bleibt stehen.
#[test]
fn kb_8_nur_wechselnde_werte_werden_ersetzt() {
    let ordner = PathBuf::from(if cfg!(windows) { r"C:\t\x" } else { "/t/x" });
    let datei = ordner.join("p").join("a.c");
    let (h1, h2) = ("ab".repeat(32), "cd".repeat(32));
    let bild = |t: &str| {
        let system = format!("You work in one project directory on {SYSTEM}.\n");
        let anfrage = json!({
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": t },
            ],
            "tools": [],
        });
        let b = darstellen(&anfrage, &ordner, SYSTEM).expect("bild");
        let (_, v) = b.verlauf.split_once("user ===\n").expect("nachricht");
        v.to_owned()
    };
    for (ein, aus) in [
        (
            format!("Created {} (1 lines)", datei.display()),
            "| Created <Ordner>/p/a.c (1 lines)\n",
        ),
        (
            format!("{h1} {h2} {h1}"),
            "| <SHA-256 1> <SHA-256 2> <SHA-256 1>\n",
        ),
        (
            "at 2026-12-29 20:19:01 +01:00.".to_owned(),
            "| at <Zeit>.\n",
        ),
        ("2026-12-29 20:19".to_owned(), "| <Zeit>\n"),
        (
            "2026-12-29 abcdef 12:30".to_owned(),
            "| 2026-12-29 abcdef 12:30\n",
        ),
        ("a \\n b\r\n\n".to_owned(), "| a \\n b\\r\n| \n| \n"),
    ] {
        assert_eq!(bild(&ein), aus, "{ein:?}");
    }
    let lang = "a".repeat(65);
    assert_eq!(bild(&lang), format!("| {lang}\n"));
}

/// KB-9: Erneuern geht nur mit `1` und nie, wenn `CI` gesetzt ist.
#[test]
fn kb_9_erneuern_ist_in_der_ci_gesperrt() {
    assert_eq!(erneuern(None, None), Ok(false));
    assert_eq!(erneuern(None, Some("true")), Ok(false));
    assert_eq!(erneuern(Some("1"), None), Ok(true));
    for (neu, ci) in [("1", Some("true")), ("1", Some("")), ("0", None)] {
        assert!(erneuern(Some(neu), ci).is_err(), "{neu} {ci:?}");
    }
}

/// KB-10: Es liegen genau die Bilder da, die ein Test prüft.
#[test]
fn kb_10_kein_bild_ohne_test() {
    let da: BTreeSet<String> = std::fs::read_dir(ablage())
        .expect("ablage")
        .map(|e| e.expect("datei").file_name().to_string_lossy().into_owned())
        .collect();
    let soll: BTreeSet<String> = ["system", "werkzeuge"]
        .into_iter()
        .chain(ABLAEUFE.map(|(n, _)| n))
        .map(|n| format!("{n}.txt"))
        .collect();
    assert_eq!(da, soll);
}
