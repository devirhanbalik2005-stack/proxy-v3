//! Paket prüfen, einfrieren und auswerten an einem synthetischen Paket.

use std::fs;
use std::path::Path;

use proxy_bench::auswertung::{auswerten, Vergleich, GESAMT};
use proxy_bench::manifest::{self, ManifestStand};
use proxy_bench::paket::{pruefen, Gruppe};
use proxy_bench::protokoll::{self, Ergebnis, Satz};

const COMMIT: &str = "db1a0e0cc3577a2a8b135818a9267038be735a89";

fn schreiben(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, text).expect("write");
}

fn aufgabe(wurzel: &Path, id: &str, g: Gruppe) {
    schreiben(
        &wurzel.join("aufgaben").join(id).join("aufgabe.toml"),
        &format!(
            "id = \"{id}\"\ngruppe = \"{}\"\ntitel = \"Aufgabe {id}\"\nrepo = \"clib\"\nauftrag = \"\"\"\nTu etwas.\n\"\"\"\n",
            g.buchstabe()
        ),
    );
    let pr = if g == Gruppe::D {
        format!("id = \"{id}\"\nart = \"antwortschluessel\"\n\n[[antwort]]\nfrage = \"Wo?\"\nmuss_enthalten = [\"psb_win.c\"]\n")
    } else {
        schreiben(
            &wurzel.join("pruefung").join(id).join("referenz.patch"),
            "--- a/x\n+++ b/x\n",
        );
        let abbruch = if g == Gruppe::E {
            "abbruch_nach_schritt = 2\n"
        } else {
            ""
        };
        format!("id = \"{id}\"\nart = \"befehle\"\nreferenz = \"referenz.patch\"\n{abbruch}\n[[schritt]]\nname = \"ctest\"\nbefehl = [\"ctest\", \"--test-dir\", \"build\"]\n")
    };
    schreiben(&wurzel.join("pruefung").join(id).join("pruefung.toml"), &pr);
}

/// Vollständiges Paket mit 30 Aufgaben nach dem Gruppenplan.
fn paket(wurzel: &Path) {
    schreiben(
        &wurzel.join("paket.toml"),
        &format!(
            "[paket]\nname = \"test\"\nversion = 1\nwiederholungen = 3\n\n[grenzen]\nwanduhr_s = 1800\nmax_turns = 60\nmax_tokens = 400000\n\n[[repo]]\nid = \"clib\"\nurl = \"https://github.com/devirhanbalik2005-stack/clib\"\ncommit = \"{COMMIT}\"\n"
        ),
    );
    for g in Gruppe::ALLE {
        for n in 1..=g.soll() {
            aufgabe(wurzel, &format!("{}{n:02}", g.buchstabe()), g);
        }
    }
}

#[test]
fn vollstaendiges_paket_ist_gueltig_und_laesst_sich_einfrieren() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    let (p, b) = pruefen(d.path()).expect("pruefen");
    assert!(b.fehler.is_empty(), "{:?}", b.fehler);
    assert!(b.vollstaendig);
    assert_eq!(b.aufgaben, 30);
    assert_eq!(b.manifest, ManifestStand::Fehlt);
    assert_eq!(p.grenzen(&p.aufgaben["A01"]).max_turns, 60);

    let hash = manifest::schreiben(d.path()).expect("einfrieren");
    assert_eq!(hash.len(), 64);
    let (_, b2) = pruefen(d.path()).expect("pruefen");
    assert_eq!(
        b2.manifest,
        ManifestStand::Gueltig {
            paket_hash: hash.clone()
        }
    );
    assert!(b2.gueltig());

    // Nie überschreiben.
    assert!(manifest::schreiben(d.path()).is_err());

    // Jede Änderung nach dem Einfrieren fällt auf.
    schreiben(
        &d.path().join("pruefung/A01/pruefung.toml"),
        "id = \"A01\"\nart = \"befehle\"\nreferenz = \"referenz.patch\"\n\n[[schritt]]\nname = \"x\"\nbefehl = [\"true\"]\n",
    );
    let (_, b3) = pruefen(d.path()).expect("pruefen");
    assert!(matches!(b3.manifest, ManifestStand::Abweichend { .. }));
    assert!(!b3.gueltig());
}

#[test]
fn formfehler_werden_gesammelt() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    // Gruppe passt nicht zur ID, Prüfart passt nicht zur Gruppe, Referenz fehlt, Waise.
    schreiben(
        &d.path().join("aufgaben/A02/aufgabe.toml"),
        "id = \"A02\"\ngruppe = \"B\"\ntitel = \"t\"\nrepo = \"clib\"\nauftrag = \"a\"\n",
    );
    schreiben(
        &d.path().join("pruefung/D01/pruefung.toml"),
        "id = \"D01\"\nart = \"befehle\"\nreferenz = \"r.patch\"\n\n[[schritt]]\nname = \"x\"\nbefehl = [\"true\"]\n",
    );
    schreiben(
        &d.path().join("pruefung/Z99/pruefung.toml"),
        "id = \"Z99\"\nart = \"befehle\"\n",
    );
    schreiben(
        &d.path().join("aufgaben/C01/aufgabe.toml"),
        "id = \"C01\"\ngruppe = \"C\"\ntitel = \"t\"\nrepo = \"unbekannt\"\nauftrag = \"a\"\n",
    );
    let (_, b) = pruefen(d.path()).expect("pruefen");
    let f = b.fehler.join("\n");
    assert!(f.contains("aufgaben/A02: gruppe passt nicht zur ID"), "{f}");
    assert!(f.contains("pruefung/D01: Gruppe D verlangt art"), "{f}");
    assert!(f.contains("referenz-Datei \"r.patch\" fehlt"), "{f}");
    assert!(f.contains("pruefung/Z99: keine Aufgabe dazu"), "{f}");
    assert!(f.contains("unbekanntes Repository \"unbekannt\""), "{f}");
    assert!(!b.gueltig());
}

#[test]
fn unvollstaendiges_paket_meldet_gruppen() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    fs::remove_dir_all(d.path().join("aufgaben/F02")).expect("rm");
    fs::remove_dir_all(d.path().join("pruefung/F02")).expect("rm");
    let (_, b) = pruefen(d.path()).expect("pruefen");
    assert!(b.fehler.is_empty(), "{:?}", b.fehler);
    assert!(!b.vollstaendig);
    assert_eq!(b.gruppen[&Gruppe::F], (1, 2));
}

fn satz(hash: &str, k: &str, a: &str, w: u32, e: Ergebnis) -> Satz {
    Satz {
        paket_hash: hash.into(),
        konfiguration: k.into(),
        aufgabe: a.into(),
        wiederholung: w,
        ergebnis: e,
        regression: Some(false),
        review_hoch: Some(false),
        korrekturschleifen: Some(2),
        wanduhr_s: Some(100.0),
        modellzeit_s: None,
        tokens_ein: Some(1000),
        tokens_aus: Some(100),
        ram_spitze_mb: None,
        vram_spitze_mb: vec![10_000.0, 4_000.0],
        modellaufrufe: Some(5),
        doppelte_schritte: None,
        bemerkung: None,
    }
}

#[test]
fn auswertung_quoten_streuung_und_nachweis() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    let hash = manifest::schreiben(d.path()).expect("einfrieren");
    let (p, _) = pruefen(d.path()).expect("pruefen");

    let mut saetze = Vec::new();
    for id in p.aufgaben.keys() {
        for w in 1..=3u32 {
            // K2: alles PASS außer E01 in Wiederholung 1 (ABGEBROCHEN zählt als Misserfolg).
            let e2 = if id == "E01" && w == 1 {
                Ergebnis::Abgebrochen
            } else {
                Ergebnis::Pass
            };
            saetze.push(satz(&hash, "K2", id, w, e2));
            // K1: nur A-Aufgaben mit ungerader Nummer PASS; Gruppe F nicht ausgeführt.
            let e1 = if id.starts_with('F') {
                Ergebnis::NotExecuted
            } else if id.starts_with('A') && id.ends_with(['1', '3', '5', '7']) {
                Ergebnis::Pass
            } else {
                Ergebnis::Fail
            };
            saetze.push(satz(&hash, "K1", id, w, e1));
        }
    }
    let b = auswerten(&p, &hash, &saetze).expect("auswerten");

    let k1a = &b.konfigurationen["K1"]["A"];
    assert_eq!(k1a.erfolg.mittel, Some(0.5));
    assert_eq!(k1a.erfolg.stdabw, Some(0.0));
    assert!(k1a.vollstaendig);
    let k1f = &b.konfigurationen["K1"]["F"];
    assert_eq!((k1f.not_executed, k1f.vollstaendig), (6, false));
    assert_eq!(k1f.erfolg.mittel, None);
    assert!(!b.konfigurationen["K1"][GESAMT].vollstaendig);

    let k2e = &b.konfigurationen["K2"]["E"];
    let m = k2e.erfolg.mittel.expect("mittel");
    assert!((m - (2.0 / 3.0 + 1.0 + 1.0) / 3.0).abs() < 1e-12);
    assert_eq!(k2e.mittelwerte["vram_spitze_mb_max"], Some(10_000.0));

    let v = |x: &str, y: &str, g: &str| {
        b.vergleiche
            .iter()
            .find(|z| z.x == x && z.y == y && z.gruppe == g)
            .expect("vergleich")
            .ergebnis
    };
    // A: K2 1,0 ± 0 gegen K1 0,5 ± 0.
    assert_eq!(v("K2", "K1", "A"), Vergleich::Besser);
    assert_eq!(v("K1", "K2", "A"), Vergleich::NichtBesser);
    // F: K1 unvollständig.
    assert_eq!(v("K2", "K1", "F"), Vergleich::NichtEntscheidbar);
}

#[test]
fn ungueltige_protokolle_werden_abgewiesen() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    let hash = manifest::schreiben(d.path()).expect("einfrieren");
    let (p, _) = pruefen(d.path()).expect("pruefen");
    let saetze = vec![
        satz(&hash, "K1", "A01", 1, Ergebnis::Pass),
        satz(&hash, "K1", "A01", 1, Ergebnis::Fail),
        satz(&"0".repeat(64), "K1", "A02", 1, Ergebnis::Pass),
        satz(&hash, "K1", "X01", 1, Ergebnis::Pass),
        satz(&hash, "K1", "A03", 4, Ergebnis::Pass),
        satz(&hash, "K 1", "A04", 1, Ergebnis::Pass),
    ];
    let f = auswerten(&p, &hash, &saetze)
        .expect_err("ungültig")
        .to_string();
    for teil in [
        "doppelter Satz",
        "paket_hash passt nicht",
        "unbekannte aufgabe",
        "wiederholung 4",
        "ungültige konfiguration",
    ] {
        assert!(f.contains(teil), "{teil} fehlt in {f}");
    }
}

#[test]
fn protokolle_aus_jsonl_lesen() {
    let d = tempfile::tempdir().expect("tempdir");
    let s = satz("h", "K1", "A01", 1, Ergebnis::NotExecuted);
    let zeile = serde_json::to_string(&s).expect("json");
    assert!(zeile.contains("\"NOT_EXECUTED\""));
    schreiben(&d.path().join("k1.jsonl"), &format!("{zeile}\n\n{zeile}\n"));
    schreiben(&d.path().join("notiz.txt"), "kein Protokoll");
    let gelesen = protokoll::lesen(d.path()).expect("lesen");
    assert_eq!(gelesen, vec![s.clone(), s]);
    schreiben(&d.path().join("kaputt.jsonl"), "{\"unbekannt\": 1}\n");
    assert!(protokoll::lesen(d.path()).is_err());
}

#[test]
fn vorbereitung_mutation_abbruch_und_ablaufdaten() {
    let d = tempfile::tempdir().expect("tempdir");
    paket(d.path());
    let w = |rel: &str, t: &str| schreiben(&d.path().join(rel), t);
    w(
        "pruefung/B01/pruefung.toml",
        "id = \"B01\"\nart = \"befehle\"\nreferenz = \"referenz.patch\"\nvorbereitung = \"fehler.patch\"\nmutation = \"../x\"\nabbruch_nach_schritt = 1\n\n[[schritt]]\nname = \"a\\nb\"\nbefehl = [\"true\"]\n",
    );
    w(
        "pruefung/E01/pruefung.toml",
        "id = \"E01\"\nart = \"befehle\"\nreferenz = \"referenz.patch\"\n\n[[schritt]]\nname = \"x\"\nbefehl = [\"true\"]\n",
    );
    let (_, b) = pruefen(d.path()).expect("pruefen");
    let f = b.fehler.join("\n");
    for teil in [
        "pruefung/B01: vorbereitung-Datei \"fehler.patch\" fehlt",
        "pruefung/B01: mutation muss ein Dateiname im Prüfordner sein",
        "pruefung/B01: abbruch_nach_schritt nur in Gruppe E",
        "Zeilenumbruch oder Trennzeichen",
        "pruefung/E01: Gruppe E braucht abbruch_nach_schritt",
    ] {
        assert!(f.contains(teil), "{teil} fehlt in {f}");
    }

    let d2 = tempfile::tempdir().expect("tempdir");
    paket(d2.path());
    schreiben(&d2.path().join("pruefung/B01/fehler.patch"), "p\n");
    schreiben(
        &d2.path().join("pruefung/B01/pruefung.toml"),
        "id = \"B01\"\nart = \"befehle\"\nreferenz = \"referenz.patch\"\nvorbereitung = \"fehler.patch\"\n\n[[schritt]]\nname = \"bau\"\nerwartet_exit = 0\nbefehl = [\"cmake\", \"--build\", \"build dir\"]\n",
    );
    let (p, b) = pruefen(d2.path()).expect("pruefen");
    assert!(b.fehler.is_empty(), "{:?}", b.fehler);
    let t = proxy_bench::ablauf::text(&p, "B01").expect("ablauf");
    assert!(t.contains("vorbereitung=fehler.patch\n"));
    assert!(t.contains("mutation=\n"));
    assert!(t.contains("max_turns=60\n"));
    assert!(t.contains("schritt=bau\u{1f}0\u{1f}cmake\u{1f}--build\u{1f}build dir\n"));
    assert!(t.contains("art=befehle\n"));
    assert!(!t.contains("antwort="));
    assert!(proxy_bench::ablauf::text(&p, "Z01").is_none());

    // Gruppe D: Antwortschlüssel in den Ablaufdaten, Steuerzeichen abgelehnt.
    let t = proxy_bench::ablauf::text(&p, "D01").expect("ablauf");
    assert!(t.contains("art=antwortschluessel\n"));
    assert!(t.contains("antwort=Wo?\u{1f}psb_win.c\n"));
    assert!(!t.contains("\nschritt="));
    schreiben(
        &d2.path().join("pruefung/D02/pruefung.toml"),
        "id = \"D02\"\nart = \"antwortschluessel\"\n\n[[antwort]]\nfrage = \"Wo?\"\nmuss_enthalten = [\"a\\u001fb\"]\n",
    );
    let (_, b) = pruefen(d2.path()).expect("pruefen");
    assert!(
        b.fehler
            .join("\n")
            .contains("pruefung/D02: Antwort \"Wo?\": Zeilenumbruch oder Trennzeichen"),
        "{:?}",
        b.fehler
    );
}
