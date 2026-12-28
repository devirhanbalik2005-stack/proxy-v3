//! AP 4, Schritt 6 (Plan „Teil A“, Testmatrix 1 und 2): der Abschnitt „Einsicht“ am Ende eines
//! Auftrags, mit Testbroker und Skript-Server (**kein Modell**). Mit echtem Broker und GCC prüft
//! dasselbe `e2e_auftrag.rs` in der Windows-CI.
//!
//! - Der Abschnitt steht nach jedem Ausgang da: fertig, ungeprüft, gescheitert, abgebrochen,
//!   angehalten.
//! - Jede Zahl stimmt mit `trace.json` des ausführlichen Berichts überein, auch mit gleichzeitigen
//!   Schritten, einer Unterbrechung und Wartezeiten.
//! - Fehlende oder beschädigte Messdaten verhindern keinen Bericht und stehen mit Grund da.
//! - Nichts aus Auftrag, Code, Meldungen oder Dateinamen steht im Abschnitt.

mod gemeinsam;

#[path = "gemeinsam/einsichtpruefung.rs"]
mod einsichtpruefung;

use std::path::PathBuf;
use std::time::Duration;

use einsichtpruefung::{abschnitt, alle_texte, nachrechnen, trace, zeile};
use gemeinsam::auftraghilfe::{plan_einreichen, Gespraech, Tippt, Werkstatt};
use gemeinsam::bestaetigung::rufen_mit_mensch;
use gemeinsam::skriptserver::{props_json, Chat, Props, Skriptserver};
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{laufzeit, pfad, skript, text, ALIAS, KONTEXT, MODELL};
use proxy_goose_bridge::cli::auftrag::EREIGNIS_RUECKFRAGE;
use proxy_tasks::TaskState;
use serde_json::json;
use Tippt::{Ja, Zeile};

const MAL_C: &str = "#include \"mal.h\"\nint mal(int a, int b) { return a * b; }\n";
const MAL_H: &str = "int mal(int a, int b);\n";
const TEST_C: &str = "#include \"mal.h\"\nint main(void) { return mal(2, 3) == 6 ? 0 : 1; }\n";
const TEST_ROT: &str = "/* TEST_ROT */\nint main(void) { return 1; }\n";
const NICHT_WEITER: &str = "Der Auftrag kommt so nicht weiter.";
const OFFEN: &str = "In diesem Projekt gibt es einen offenen Auftrag";

const ALLES_JA: [(&str, Tippt); 3] = [
    ("Beschreiben Sie den Auftrag", Zeile("Add mal().")),
    ("> ", Zeile("ENDE")),
    ("Arbeitsplan, Version 1", Ja),
];

/// Drehbuch, in dem das Modell plant: Der Mensch lehnt den ersten Plan ab und sagt zum neuen `dann`.
fn vom_modell_geplant(dann: Tippt) -> Vec<(&'static str, Tippt)> {
    vec![
        ALLES_JA[0],
        ALLES_JA[1],
        ("Arbeitsplan, Version 1", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Anders.")),
        ("Arbeitsplan, Version 2", dann),
    ]
}

fn mit_antwort(marke: &'static str, wort: &'static str) -> Vec<(&'static str, Tippt)> {
    let mut f = ALLES_JA.to_vec();
    f.push((marke, Zeile(wort)));
    f
}

/// Server mit diesen Antworten; danach „Done.“.
fn server(rt: &tokio::runtime::Runtime) -> Skriptserver {
    rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())))
}

fn folge(s: &Skriptserver, chats: Vec<Chat>) {
    s.aendern(|k| k.folge = chats.into());
}

fn plan(nr: u32) -> Vec<Chat> {
    let task = format!("rechner-{nr}");
    vec![
        plan_einreichen(&task, "Add mal()", &[("s1", "Implement mal")]),
        text("Plan submitted."),
    ]
}

fn umsetzung(w: &Werkstatt) -> Vec<Chat> {
    vec![
        w.w("src/mal.h", MAL_H),
        w.w("src/mal.c", MAL_C),
        w.w("tests/test_mal.c", TEST_C),
        text("Added mal() with a test."),
    ]
}

fn langsam(mut c: Chat, ms: u64) -> Chat {
    c.verzoegerung = Duration::from_millis(ms);
    c
}

/// Matrix 1 (fertig) und 2: jede Zahl nachgerechnet, Ablehnungen mit Ordner und Regel, der
/// langsamste Schritt mit Name, der Bericht neben dem Event Store.
#[test]
fn fertiger_auftrag() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let mut chats = vec![w.w("src/netz/Makefile", "all:\n")];
    chats.push(w.w("src/netz/start.bat", "echo\n"));
    chats.push(w.w("Makefile", "all:\n"));
    chats.push(Chat {
        werkzeug: Some(("shell".into(), json!({ "command": "make" }))),
        ..Chat::default()
    });
    // Deutlich länger als ein nachgebauter Prüflauf auf einem ausgelasteten Rechner (dort 1,3 s)
    chats.push(langsam(w.w("src/mal.h", MAL_H), 5_000));
    chats.extend(umsetzung(&w));
    folge(&s, chats);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    eprintln!("{bericht}");
    let t = nachrechnen(&bericht);
    let e = abschnitt(&bericht);
    assert_eq!(zeile(e, "Abgelehnt: "), "4 Aufrufe");
    for z in [
        "- write in src/netz, 2-mal. Regel: Datei mit Startwirkung",
        "- write im Projektordner, 1-mal. Regel: Datei mit Startwirkung",
        "- shell, 1-mal. Regel: feste Sperre: Werkzeug nicht angeboten",
    ] {
        assert!(e.contains(z), "{z:?} fehlt in: {e}");
    }
    // Der fünfte Modellaufruf, nach vier abgelehnten
    let langsamster = zeile(e, "Langsamster Schritt: ");
    assert!(
        langsamster.starts_with("Modellaufruf 5 in Schritt 1 von 1, "),
        "{langsamster}"
    );
    assert_eq!(t["langsamster"]["nummer"], 5);
    let (ordner, _) = trace(e);
    assert_eq!(
        ordner,
        w.auftragsordner("rechner-1").join("diagnose/1/rechner-1")
    );
    // Der ausführliche Bericht nennt dieselben Ablehnungen und denselben Schritt
    let html = std::fs::read_to_string(ordner.join("bericht.html")).expect("html");
    let beleg = t["langsamster"]["beleg"].as_str().expect("beleg");
    for teil in [
        "<td>src/netz<td>Datei mit Startwirkung<td class=\"z\">2",
        "Langsamster einzelner Schritt: Modellantwort 5, ",
        &format!("<code class=\"b\">{beleg}</code></p>"),
    ] {
        assert!(html.contains(teil), "{teil:?} fehlt");
    }
}

/// Matrix 1: Der Abschnitt steht auch nach einem ungeprüften, gescheiterten, angehaltenen und
/// abgebrochenen Auftrag da; jeder Aufruf legt einen neuen Ordner an, kein alter ändert sich.
#[test]
fn nach_jedem_ausgang() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    // gescheitert und angehalten
    folge(&s, vec![w.w("tests/test_mal.c", TEST_ROT)]);
    let (code, bericht, _) = w.auftrag(&mit_antwort(NICHT_WEITER, "pause"));
    assert_eq!(code, 3);
    assert!(bericht.contains("Ergebnis: gescheitert"), "{bericht}");
    nachrechnen(&bericht);
    let (erster, t1) = trace(abschnitt(&bericht));
    let html1 = std::fs::read(erster.join("bericht.html")).expect("html");
    // `bericht` rechnet nur: kein neuer Ordner, dieselben Zeilen
    assert_eq!(w.bericht(), bericht);

    // abgebrochen
    let (code, bericht, _) = w.auftrag(&[(OFFEN, Zeile("abbrechen"))]);
    assert_eq!(code, 3);
    assert!(bericht.contains("Ergebnis: unterbrochen"), "{bericht}");
    nachrechnen(&bericht);
    let (zweiter, t2) = trace(abschnitt(&bericht));
    assert!(zweiter.ends_with("diagnose/2/rechner-1"), "{zweiter:?}");
    assert_eq!(t1["zeiten"]["aktiv_us"], t2["zeiten"]["aktiv_us"]);
    assert_eq!(
        std::fs::read(erster.join("bericht.html")).expect("html"),
        html1
    );

    // ungeprüft: eine Datei, die kein Rezept übersetzt
    std::fs::remove_file(w.proj.join("tests/test_mal.c")).expect("remove");
    let mut chats = vec![w.w("src/tief/mehr.c", "int mehr(void) { return 1; }\n")];
    chats.extend(umsetzung(&w));
    folge(&s, chats);
    let (code, bericht, _) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 3);
    assert!(bericht.contains("Ergebnis: nicht geprüft"), "{bericht}");
    nachrechnen(&bericht);

    // angehalten, bevor ein Schritt lief
    folge(&s, plan(3));
    let (code, bericht, _) = w.auftrag(&vom_modell_geplant(Zeile("pause")));
    assert_eq!(code, 3);
    nachrechnen(&bericht);
    assert!(
        zeile(abschnitt(&bericht), "Langsamster Schritt: ").contains(" in der Planung, "),
        "{bericht}"
    );
}

/// Matrix 2: Warten auf den Menschen zählt als Warten und nicht als Laufzeit; jede Antwort steht
/// mit Frage und Dauer im Protokoll, ohne den eingegebenen Text.
#[test]
fn warten_auf_antwort() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    folge(&s, plan(1));
    let args = [
        "auftrag",
        "--projekt",
        &pfad(&w.proj),
        "--einstellungen",
        &w.einstellungen,
    ]
    .map(str::to_owned);
    let mut g = Gespraech::neu(&[
        ALLES_JA[0],
        ALLES_JA[1],
        ("Arbeitsplan, Version 1", Zeile("nein")),
        ("Was soll anders werden?", Zeile("Quantenkaffee zuerst")),
        ("Arbeitsplan, Version 2", Zeile("vielleicht")),
        ("Es ist nichts entschieden.", Zeile("pause")),
    ]);
    let (code, bericht, _) = rufen_mit_mensch(&args, &w.quelle, |err| {
        let z = g.antwort(err);
        std::thread::sleep(Duration::from_millis(400));
        z
    });
    assert_eq!(code, 3);
    let t = nachrechnen(&bericht);
    // vier Antworten zu je 400 ms nach dem Anlegen; die Beschreibung davor gehört zu keinem Auftrag
    let us = t["zeiten"]["antwort_us"].as_u64().expect("Zahl");
    assert!((1_600_000..2_600_000).contains(&us), "{us}");
    let fragen: Vec<(String, String)> = w
        .ereignisse(EREIGNIS_RUECKFRAGE)
        .iter()
        .map(|p| {
            assert!(p["dauer_ms"].as_u64().expect("dauer") >= 400, "{p}");
            assert_eq!(p.as_object().expect("Objekt").len(), 4, "{p}");
            let t = |f: &str| p[f].as_str().expect(f).to_owned();
            (t("frage"), t("antwort"))
        })
        .collect();
    let soll = [
        ("arbeitsplan", "nein"),
        ("grund", "text"),
        ("arbeitsplan", "pause"),
    ];
    assert_eq!(fragen, soll.map(|(f, a)| (f.to_owned(), a.to_owned())));
}

/// Matrix 2: zwei Schritte gleichzeitig, davor eine Unterbrechung durch den Modellserver. Nichts
/// zählt doppelt, obwohl die Summe der einzelnen Schritte größer ist als die Laufzeit.
#[test]
fn gleichzeitige_schritte_und_unterbrechung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let profil = w.wurzel.join("verwaltung/profile.toml");
    let text_alt = std::fs::read_to_string(&profil).expect("profil");
    std::fs::write(&profil, text_alt.replace("slots = 1", "slots = 2")).expect("profil");
    let schritt = |id: &str, titel: &str, datei: &str| {
        json!({ "id": id, "titel": titel, "beschreibung": titel, "abhaengig_von": [],
                "dateien": [datei], "kriterien": [], "rolle": "coder" })
    };
    let einreichen = Chat {
        werkzeug: Some((
            proxy_goose_bridge::planung::WERKZEUG_VOLL.to_owned(),
            json!({ "plan": { "format": 1, "task": "rechner-1", "ziel": "Add two", "parallel": 2,
                              "schritte": [schritt("s1", "Add eins", "src/eins.c"),
                                           schritt("s2", "Add zwei", "src/zwei.c")] } }),
        )),
        ..Chat::default()
    };
    let je = |id: &str, chats: Vec<Chat>| {
        (
            format!("(step task rechner-1.schritt-{id})"),
            chats.into_iter().collect(),
        )
    };
    let relativ = |d: &str, inhalt: &str| Chat {
        werkzeug: Some(("write".into(), json!({ "path": d, "content": inhalt }))),
        ..Chat::default()
    };
    let ausfall = Chat {
        status: 400,
        text: "{\"error\":{\"message\":\"boom\"}}".into(),
        ..Chat::default()
    };
    s.aendern(|k| {
        k.props = Props::Antwort(200, props_json(ALIAS, MODELL, KONTEXT, 2));
        k.folge = vec![einreichen, text("Plan submitted.")].into();
        k.je = vec![je("s1", Vec::new()), je("s2", Vec::new())];
        k.chat = ausfall;
    });
    let mut f = vom_modell_geplant(Ja);
    f.push(("Der Modellserver meldete einen Fehler", Zeile("pause")));
    let (code, bericht, gespraech) = w.auftrag(&f);
    assert_eq!(code, 3, "{gespraech}");
    nachrechnen(&bericht);

    s.aendern(|k| {
        k.chat = text("Done.");
        k.je = vec![
            je(
                "s1",
                vec![
                    langsam(relativ("src/eins.c", "int eins(void) { return 1; }\n"), 900),
                    text("Done."),
                ],
            ),
            je(
                "s2",
                vec![
                    langsam(relativ("src/zwei.c", "int zwei(void) { return 2; }\n"), 900),
                    text("Done."),
                ],
            ),
        ];
    });
    let (code, bericht, gespraech) = w.auftrag(&[(OFFEN, Zeile("weiter"))]);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    let t = nachrechnen(&bericht);
    let modell = &t["zeiten"]["arten"]["modell"];
    let (summe, wanduhr) = (
        modell["summe_us"].as_u64().expect("Zahl"),
        modell["wanduhr_us"].as_u64().expect("Zahl"),
    );
    assert!(
        summe >= wanduhr + 500_000,
        "die beiden langsamen Aufrufe liefen gleichzeitig: {summe} {wanduhr}"
    );
}

/// Matrix 1, muss scheitern dürfen: Messdaten gelöscht, abgeschnitten, durch Unsinn oder unmögliche
/// Zahlen ersetzt. Der Bericht erscheint trotzdem und nennt den Grund.
#[test]
fn beschaedigte_messdaten() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let mut chats = plan(1);
    chats.extend(umsetzung(&w));
    folge(&s, chats);
    let (code, bericht, _) = w.auftrag(&vom_modell_geplant(Ja));
    assert_eq!(code, 0);
    let spur = w.auftragsordner("rechner-1").join("spur");
    let mut dateien: Vec<(PathBuf, String)> = alle_texte(&spur);
    dateien.sort();
    let (oben, _) = bericht.split_once("\n## Einsicht\n").expect("Einsicht");
    let pruefen = |fall: &str, grund: &str| {
        let b = w.bericht();
        assert!(b.starts_with(oben), "{fall}: der Rest des Berichts bleibt");
        let e = abschnitt(&b).to_owned();
        assert!(e.contains(grund), "{fall}: {grund:?} fehlt in: {e}");
        assert!(
            e.contains("Laufzeit ") || e.contains("nicht getrennt messbar"),
            "{e}"
        );
        e
    };
    let zurueck = || {
        for (p, t) in &dateien {
            std::fs::write(p, t).expect("spur");
        }
    };
    assert!(dateien.len() >= 2, "Planung und Schritt");

    // eine Datei mitten in einer Zeile abgeschnitten: Was davor steht, zählt weiter
    let (p, t) = &dateien[1];
    std::fs::write(p, &t[..t.len() / 2]).expect("spur");
    pruefen("abgeschnitten", "bevor seine Messung abgeschlossen war");
    // eine Datei ganz ohne Sinn
    std::fs::write(p, b"\xff\xfe{ nicht lesbar").expect("spur");
    let e = pruefen(
        "Unsinn",
        "Grund der Lücken: 1 von 2 Messdateien nicht lesbar.",
    );
    assert!(
        e.contains("- Ohne Messdaten, nicht getrennt messbar: "),
        "{e}"
    );
    zurueck();
    // unmögliche Zahlen in jeder Datei
    for zahl in ["18446744073709551615", "-9223372036854775808", "1e308"] {
        for (p, t) in &dateien {
            let kaputt: String = t
                .lines()
                .map(|z| {
                    let mut v: serde_json::Value = serde_json::from_str(z).expect("JSON");
                    let n: serde_json::Value = serde_json::from_str(zahl).expect("Zahl");
                    for f in ["t_us", "dauer_us", "utc_us", "ende_us"] {
                        if v.get(f).is_some() {
                            v[f] = n.clone();
                        }
                    }
                    format!("{v}\n")
                })
                .collect();
            assert_ne!(&kaputt, t);
            std::fs::write(p, kaputt).expect("spur");
        }
        pruefen(zahl, "");
    }
    zurueck();
    assert_eq!(
        w.bericht(),
        bericht,
        "mit den alten Messdaten wieder gleich"
    );

    // alles gelöscht
    std::fs::remove_dir_all(&spur).expect("remove");
    let e = pruefen("gelöscht", "Zu diesem Auftrag gibt es keine Messdaten.");
    assert!(
        e.contains("- Werkzeuge und Proxy selbst, nicht getrennt messbar: "),
        "{e}"
    );
    assert!(e.contains("- Modell: "), "{e}");
    // eine Datei an der Stelle des Ordners
    std::fs::write(&spur, "x").expect("Datei");
    pruefen("kein Ordner", "Die Messdaten sind nicht lesbar.");
}

/// `diagnose = aus`: keine Messdaten, der Abschnitt sagt es. Lässt sich der ausführliche Bericht
/// nicht schreiben, steht das statt des Verweises da.
#[test]
fn ohne_messung() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    std::fs::write(&w.einstellungen, format!("{alt}diagnose = aus\n")).expect("einstellungen");
    folge(&s, umsetzung(&w));
    std::fs::create_dir_all(w.auftragsordner("rechner-1")).expect("mkdir");
    std::fs::write(w.auftragsordner("rechner-1").join("diagnose"), "x").expect("Datei");
    let (code, bericht, _) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{bericht}");
    let e = abschnitt(&bericht);
    assert!(!w.auftragsordner("rechner-1").join("spur").exists());
    assert!(e.contains("Grund der Lücken: Zu diesem Auftrag gibt es keine Messdaten."));
    assert!(
        zeile(e, "Ausführlicher Bericht: ").starts_with("nicht geschrieben. "),
        "{e}"
    );
}

/// Matrix 1, muss scheitern: Nichts aus Auftrag, Plan, Code, Ausgabe, Dateinamen oder einem
/// erfundenen Werkzeugnamen steht im Abschnitt; Auftrag, Code und Ausgabe stehen auch nicht im
/// ausführlichen Bericht.
#[test]
fn keine_texte_im_abschnitt() {
    let _n = nacheinander();
    let rt = laufzeit();
    let s = server(&rt);
    let w = Werkstatt::neu(s.port);
    let mut chats = vec![
        plan_einreichen("rechner-1", "Zielwort", &[("s1", "Titelwort")]),
        text("Plan submitted. Antwortwort"),
        w.w("src/Dateiwort.bat", "Codewort\n"),
        Chat {
            werkzeug: Some((
                "Werkzeugwort run <b>".into(),
                json!({ "x": "Argumentwort" }),
            )),
            ..Chat::default()
        },
        w.w("tests/test_mal.c", &format!("// Codewort\n{TEST_ROT}")),
    ];
    chats.push(text("Antwortwort"));
    folge(&s, chats);
    let mut f = vom_modell_geplant(Ja);
    f.push((NICHT_WEITER, Zeile("pause")));
    f[0].1 = Zeile("Auftragswort");
    let (code, bericht, _) = w.auftrag(&f);
    assert_eq!(code, 3, "{bericht}");
    assert_eq!(w.zustand("rechner-1"), TaskState::Blocked);
    let e = abschnitt(&bericht);
    nachrechnen(&bericht);
    for wort in [
        "Zielwort",
        "Titelwort",
        "Antwortwort",
        "Dateiwort",
        "Codewort",
        "Werkzeugwort",
        "Argumentwort",
        "Auftragswort",
        "Assertion",
    ] {
        assert!(!e.contains(wort), "{wort} steht in: {e}");
    }
    let (ordner, _) = trace(e);
    for (p, t) in alle_texte(&ordner) {
        for wort in [
            "Antwortwort",
            "Codewort",
            "Argumentwort",
            "Auftragswort",
            "Assertion",
        ] {
            assert!(!t.contains(wort), "{wort} steht in {}", p.display());
        }
    }
}
