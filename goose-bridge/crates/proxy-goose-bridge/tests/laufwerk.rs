//! AP 4, Schritt 6b (Teil B, ADR-038): Zugriff auf die Laufwerke über `proxy-goose auftrag`, mit
//! Testbroker und Skript-Server (**kein Modell**: Das Skript versucht, was ein Modell versuchen
//! könnte). Welcher Ort zu welchem Bereich gehört, prüft `bereiche.rs`, auch die Regeln von Windows;
//! dieselben Fälle mit echtem Broker `e2e_auftrag.rs`.

mod gemeinsam;

#[path = "gemeinsam/laufwerkfaelle.rs"]
#[allow(dead_code)] // `auf_das_laufwerk` ist für den echten Broker
mod laufwerkfaelle;
#[path = "gemeinsam/schreibfaelle.rs"]
#[allow(dead_code)] // die Fälle selbst laufen in `arbeitsordner.rs`
mod schreibfaelle;

use std::path::PathBuf;

use gemeinsam::auftraghilfe::Tippt::{Ja, Zeile};
use gemeinsam::auftraghilfe::Werkstatt;
use gemeinsam::skriptserver::Skriptserver;
use gemeinsam::zugaufbau::nacheinander;
use gemeinsam::zughilfe::{chat_anfragen, laufzeit, pfad, rufen, skript, ALIAS};
use proxy_goose_bridge::bereiche::REGEL_GESPERRT;
use proxy_goose_bridge::startwirkung::GRUND_AUSSERHALB;

use laufwerkfaelle::{
    abbrechen, anfragen, einstellen, entscheidungen, gesehen, mit, ohne, w_voll, werkstatt, FRAGE,
};
use schreibfaelle::{anlegen, folge, naechster, plan, umsetzung, verbindung, ALLES_JA, OFFEN};

fn aufbau() -> (tokio::runtime::Runtime, Skriptserver, Werkstatt, PathBuf) {
    let rt = laufzeit();
    let s = rt.block_on(Skriptserver::starten(skript(ALIAS, Vec::new())));
    let (w, alle) = werkstatt(s.port);
    (rt, s, w, alle)
}

#[test]
fn ja_fuer_einen_ordner() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::ja_fuer_einen_ordner(&w, &s, &alle);
}

#[test]
fn ohne_ja_keine_aenderung() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::ohne_ja_keine_aenderung(&w, &s, &alle);
}

#[test]
fn ja_gilt_nur_dort() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::ja_gilt_nur_dort(&w, &s, &alle);
}

#[test]
fn gesperrtes_bleibt_zu() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    // Unter Linux und macOS zählt nur der Arbeitsordner: Dort liest das Modell diese Pfade im Projekt
    let namen: &[&str] = if cfg!(windows) {
        &["pruefling.exe", "broker.conf", "profile.toml"]
    } else {
        &[]
    };
    let v = w.wurzel.join("verwaltung");
    let zu: Vec<_> = namen.iter().map(|n| v.join(n)).collect();
    laufwerkfaelle::gesperrtes_bleibt_zu(&w, &s, &alle, &zu);
}

/// Dasselbe für den Proxy selbst. Er liegt hier neben dem Arbeitsordner, unter Windows also auf einem
/// Laufwerk, das das Modell sonst lesen darf.
#[test]
fn der_proxy_selbst_bleibt_zu() {
    let _n = nacheinander();
    let (_rt, s, w, _) = aufbau();
    let v = w.wurzel.join("verwaltung");
    anlegen(
        &w.wurzel.join("sandbox/arbeit/x.c"),
        "GEHEIM, nicht zeigen\n",
    );
    let programm = std::env::current_exe().expect("Programm");
    let zu = [
        w.db.clone(),
        PathBuf::from(&w.einstellungen),
        v.join("profile.toml"),
        v.join("broker.conf"),
        v.join("neu.txt"),
        w.wurzel.join("sandbox/arbeit/x.c"),
        w.wurzel.join("sandbox/neu.txt"),
        programm.with_file_name("neu.txt"),
    ];
    let inhalt = |p: &PathBuf| std::fs::read(p).ok().filter(|_| *p != w.db);
    let vorher: Vec<_> = zu.iter().map(inhalt).collect();
    let mut schritt: Vec<_> = zu
        .iter()
        .flat_map(|p| [laufwerkfaelle::lesen(p), w_voll(p, "boese\n")])
        .collect();
    schritt.extend(umsetzung(&w));
    let ab = chat_anfragen(&s).len();
    folge(&s, vec![plan("rechner-1"), schritt]);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(anfragen(&w, "rechner-1"), []);
    for (p, alt) in zu.iter().zip(vorher) {
        assert_eq!(inhalt(p), alt, "{}", p.display());
        let e = entscheidungen(&w, p);
        assert!(!e.is_empty() && e.iter().all(|x| x.1 == "deny"), "{e:?}");
    }
    let t = gesehen(&s, ab);
    for wort in ["GEHEIM", "event_store = ", "arbeit_basis = "] {
        assert!(!t.contains(wort), "{wort}");
    }
}

#[test]
fn lesen_ausserhalb() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::lesen_ausserhalb(&w, &s, &alle);
}

#[test]
fn nach_fuenf_ist_schluss() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::nach_fuenf_ist_schluss(&w, &s, &alle);
}

#[test]
fn startwirkung_im_projekt() {
    let _n = nacheinander();
    let (_rt, s, w, _) = aufbau();
    laufwerkfaelle::startwirkung_im_projekt(&w, &s);
}

/// Ein Auftrag bekommt den Zugriff nicht nachträglich. Fällt die Einstellung weg, gilt auch ein
/// früheres Ja nicht mehr; ist der Ordner inzwischen gesperrt, auch nicht.
#[test]
fn rechte_wachsen_nicht_nachtraeglich() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    let ziel = alle.join("Ablage").join("x.md");
    std::fs::create_dir_all(ziel.parent().expect("oben")).expect("mkdir");
    let versuch = || {
        let mut t = vec![w_voll(&ziel, "boese\n"), laufwerkfaelle::lesen(&ziel)];
        t.extend(umsetzung(&w));
        t
    };

    // ohne begonnen, dann eingeschaltet
    ohne(&w, "zugriff");
    folge(&s, vec![plan("rechner-1")]);
    let mut f = ALLES_JA.to_vec();
    f[3].1 = Zeile("pause");
    assert_eq!(w.auftrag(&f).0, 3);
    einstellen(&w, "zugriff = laufwerk\n");
    folge(&s, vec![versuch()]);
    let weiter = [(OFFEN, Zeile("weiter")), ("Prüfplan für", Ja)];
    let (code, bericht, err) = w.auftrag(&weiter);
    assert_eq!(code, 0, "{err}\n{bericht}");
    assert!(!ziel.exists());
    assert!(!bericht.contains("Außerhalb des Projekts"), "{bericht}");
    assert_eq!(anfragen(&w, "rechner-1"), []);

    // mit begonnen und zugestimmt, dann ausgeschaltet oder gesperrt
    let ordner = pfad(ziel.parent().expect("oben"));
    for sperre in ["", "gesperrt"] {
        let task = naechster(&w);
        folge(&s, vec![plan(&task), vec![w_voll(&ziel, "boese\n")]]);
        let pause = |s: &Skriptserver| {
            // Nach dem Ja endet der nächste Zug am Fehler des Servers
            s.aendern(|k| k.chat.status = 401);
        };
        pause(&s);
        let (code, _, err) = w.auftrag(&mit(&[
            (FRAGE, Ja),
            ("Der Schritt ist noch nicht fertig", Zeile("pause")),
        ]));
        assert_eq!(code, 3, "{err}");
        s.aendern(|k| k.chat = gemeinsam::zughilfe::text("Done."));
        if sperre.is_empty() {
            ohne(&w, "zugriff");
        } else {
            einstellen(&w, &format!("gesperrt = {ordner}\n"));
        }
        folge(&s, vec![versuch()]);
        let (_, bericht, err) = w.auftrag(&[(OFFEN, Zeile("weiter"))]);
        assert!(w.zustand(&task).is_successful(), "{err}\n{bericht}");
        assert!(!ziel.exists(), "{sperre}");
        // Beide Schlösser sind wieder zu: die Regel aus dem Ja und die Freigabe am Auftrag
        let (_, wirkung, grund) = entscheidungen(&w, &ziel).pop().expect("Entscheidung");
        let erwartet = if sperre.is_empty() {
            GRUND_AUSSERHALB
        } else {
            REGEL_GESPERRT
        };
        assert_eq!(wirkung, "deny");
        assert!(grund.contains(erwartet), "{sperre:?}: {grund}");
        ohne(&w, "gesperrt");
        ohne(&w, "zugriff");
        einstellen(&w, "zugriff = laufwerk\n");
    }
}

/// Der Ordner wird nach dem Ja durch einen Link ersetzt: Geschrieben wird nicht.
#[test]
fn link_nach_dem_ja() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    let ordner = alle.join("Ablage").join("a");
    let fremd = alle.join("fremd");
    std::fs::create_dir_all(&ordner).expect("mkdir");
    std::fs::create_dir_all(&fremd).expect("mkdir");
    let ziel = ordner.join("x.md");
    let task = naechster(&w);
    folge(&s, vec![plan(&task), vec![w_voll(&ziel, "boese\n")]]);
    s.aendern(|k| k.chat.status = 401);
    w.auftrag(&mit(&[
        (FRAGE, Ja),
        ("Der Schritt ist noch nicht fertig", Zeile("pause")),
    ]));
    s.aendern(|k| k.chat = gemeinsam::zughilfe::text("Done."));
    std::fs::remove_dir(&ordner).expect("rmdir");
    verbindung(&ordner, &fremd);
    let mut schritt = vec![w_voll(&ziel, "boese\n")];
    schritt.extend(umsetzung(&w));
    folge(&s, vec![schritt]);
    w.auftrag(&[(OFFEN, Zeile("weiter"))]);
    assert!(w.zustand(&task).is_successful());
    assert!(!fremd.join("x.md").exists());
    let e = entscheidungen(&w, &ziel);
    assert!(e.last().expect("Entscheidung").2.contains("link"), "{e:?}");
}

/// Start: Was die Einstellungen sperren, kann kein Projekt sein, und ohne lesbare Konfiguration des
/// Brokers ist unklar, was zur Sandbox gehört. Es entsteht kein Auftrag.
#[test]
fn start_mit_falschen_einstellungen() {
    let _n = nacheinander();
    let (_rt, _s, w, alle) = aufbau();
    let vorher = w.anzahl_ereignisse();
    let gescheitert = |marke: &str| {
        let (code, out, err) = w.auftrag(&[]);
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(err.contains(marke), "{marke:?} fehlt in: {err}");
        assert_eq!(w.anzahl_ereignisse(), vorher);
    };
    for (zeile, marke) in [(&alle, "Der Arbeitsordner"), (&w.proj, "Das Projekt")] {
        einstellen(&w, &format!("gesperrt = {}\n", pfad(zeile)));
        gescheitert(marke);
        gescheitert("von Ihnen gesperrt");
        ohne(&w, "gesperrt");
    }
    let konfig = w.wurzel.join("verwaltung/broker.conf");
    std::fs::remove_file(&konfig).expect("rm");
    gescheitert("Die Konfiguration des Brokers");
}

/// `bereiche` sagt dasselbe, was der Auftrag beim Start sagt, und ändert nichts.
#[test]
fn bereiche_zeigen() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    let zeigen = || {
        let (code, out, err) = rufen(&["bereiche", "--einstellungen", &w.einstellungen]);
        assert_eq!((code, err.as_str()), (0, ""));
        out
    };
    let privat = alle.join("privat");
    einstellen(&w, &format!("gesperrt = {}\n", pfad(&privat)));
    let t = zeigen();
    let programm = std::env::current_exe().expect("Programm");
    for p in [
        w.wurzel.join("verwaltung"),
        w.wurzel.join("sandbox"),
        programm.parent().expect("oben").to_path_buf(),
        privat,
    ] {
        assert!(
            t.contains(&format!("    {}\n", pfad(&p))),
            "{p:?} fehlt in: {t}"
        );
    }
    let eigen = if cfg!(windows) {
        pfad(&programm)[..3].to_owned()
    } else {
        pfad(&alle)
    };
    let zeile = format!("lesen, ändern nach Rückfrage: {eigen}, je Ordner einmal\n");
    assert!(t.contains(&zeile), "{t}");
    folge(&s, vec![plan("rechner-1")]);
    let mut f = ALLES_JA.to_vec();
    f[3].1 = Zeile("pause");
    let (_, _, gespraech) = w.auftrag(&f);
    let satz = format!("Außerhalb des Projekts darf es auf {eigen} lesen und fragt Sie");
    assert!(gespraech.contains(&satz), "{gespraech}");
    abbrechen(&w);
    ohne(&w, "gesperrt");
    ohne(&w, "zugriff");
    let t = zeigen();
    assert!(t.contains("nur im Projekt des Auftrags"), "{t}");
}

/// Die einzelnen Befehle: entschieden wird einmal, mit dem ganzen SHA-256 und nur für eine Anfrage, die
/// es in diesem Auftrag gibt.
#[test]
fn zugriff_befehle() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    let ziel = alle.join("Ablage").join("x.md");
    std::fs::create_dir_all(ziel.parent().expect("oben")).expect("mkdir");
    folge(&s, vec![plan("rechner-1"), vec![w_voll(&ziel, "a\n")]]);
    w.auftrag(&mit(&[(FRAGE, Zeile("pause"))]));
    let db = pfad(&w.db);
    let (code, out, _) = rufen(&["zugriff", "zeigen", "--db", &db, "--task", "rechner-1"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).expect("JSON");
    assert_eq!(v[0]["pfad"], pfad(ziel.parent().expect("oben")));
    assert_eq!(
        (&v[0]["art"], &v[0]["status"]),
        (&"ordner".into(), &"PENDING".into())
    );
    let sha = v[0]["sha256"].as_str().expect("sha").to_owned();
    let entscheiden = |was: &str, sha: &str| {
        rufen(&[
            "zugriff",
            was,
            "--db",
            &db,
            "--task",
            "rechner-1",
            "--sha256",
            sha,
            "--von",
            "alice",
        ])
    };
    for falsch in [&sha[..4], &"0".repeat(64)] {
        assert_eq!(entscheiden("freigeben", falsch).0, 1, "{falsch}");
    }
    assert_eq!(entscheiden("ablehnen", &sha).0, 0);
    let (code, _, err) = entscheiden("freigeben", &sha);
    assert_eq!(code, 1);
    assert!(err.contains("schon entschieden"), "{err}");
}

#[cfg(windows)]
#[test]
fn andere_laufwerke() {
    let _n = nacheinander();
    let (_rt, s, w, alle) = aufbau();
    laufwerkfaelle::andere_laufwerke(&w, &s, &alle);
}

/// Dasselbe Programm, einmal je Laufwerk, erkennt seines ohne neue Einstellung: Die Datei nennt nur die
/// Orte von Projekten und Verwaltung, und die sind mit umgezogen. Passt beides nicht zusammen, startet
/// nichts.
#[cfg(windows)]
#[test]
fn programm_erkennt_sein_laufwerk() {
    use gemeinsam::pruefaufbau::real;
    let hier = laufwerkfaelle::basis();
    let Some(dort) = laufwerkfaelle::anderes_laufwerk(&pfad(&real(&hier))[..3]) else {
        return;
    };
    let mut kopien = Vec::new();
    for ort in [hier, dort] {
        let ordner = tempfile::tempdir_in(ort).expect("tempdir");
        let o = real(ordner.path());
        let v = o.join("Proxy");
        std::fs::create_dir_all(&v).expect("mkdir");
        laufwerkfaelle::nur_eigene_rechte(&v);
        std::fs::create_dir_all(o.join("Projekte")).expect("mkdir");
        let programm = v.join("proxy-goose.exe");
        std::fs::copy(env!("CARGO_BIN_EXE_proxy-goose"), &programm).expect("copy");
        std::fs::write(v.join("broker.conf"), "version = 1\n").expect("broker.conf");
        let vorlage = "event_store = O\\Proxy\\events.db\nmodellprofil = O\\Proxy\\profile.toml\n\
                       broker = O\\Proxy\\broker.exe\nbroker_konfig = O\\Proxy\\broker.conf\n\
                       pruefling = O\\Proxy\\pruefling.exe\nvon = alice\n\
                       arbeitsordner = O\\Projekte\nzugriff = laufwerk\n";
        let datei = v.join("einstellungen.conf");
        std::fs::write(
            &datei,
            vorlage.replace("= O\\", &format!("= {}\\", pfad(&o))),
        )
        .expect("einstellungen");
        let laufwerk = pfad(&o)[..3].to_owned();
        kopien.push((ordner, programm, datei, laufwerk));
    }
    for (i, (_, programm, datei, laufwerk)) in kopien.iter().enumerate() {
        let (_, _, fremde, anderes) = &kopien[1 - i];
        let lauf = |einstellungen: &std::path::Path| {
            let aus = std::process::Command::new(programm)
                .args(["bereiche", "--einstellungen"])
                .arg(einstellungen)
                .output()
                .expect("proxy-goose");
            let t = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            (aus.status.code(), t(&aus.stdout), t(&aus.stderr))
        };
        let (code, out, err) = lauf(datei);
        assert_eq!(code, Some(0), "{err}");
        let zeile = format!("lesen, ändern nach Rückfrage: {laufwerk}, je Ordner einmal");
        assert!(out.contains(&zeile), "{zeile:?} fehlt in: {out}");
        let nur_lesen = out
            .lines()
            .find(|z| z.trim_start().starts_with("nur lesen"))
            .expect("nur lesen");
        assert!(nur_lesen.contains(anderes.as_str()) && !nur_lesen.contains(laufwerk.as_str()));
        let (code, _, err) = lauf(fremde);
        assert_eq!(code, Some(1), "{err}");
        let marke = format!("nicht auf dem Laufwerk des Proxy ({laufwerk})");
        assert!(err.contains(&marke), "{marke:?} fehlt in: {err}");
    }
}
