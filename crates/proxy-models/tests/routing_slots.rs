//! AP 4.G, G-V2: Routing nach Stufe und Slots mit Warteschlange (Plan `ap4/AP4_4G_PLAN.md`,
//! D-G7, Fälle RM-5 und RM-9).

use proxy_models::{Antwort, Ereignis, Herkunft, Profile, Stufe, Warteschlange};

fn server(name: &str, stufen: &str, port: u16, slots: u32, vram: &str) -> String {
    format!(
        "[[profil.server]]\nname = \"{name}\"\nstufen = [{stufen}]\nengine = \"llama.cpp\"\n\
         url = \"http://127.0.0.1:{port}\"\nmodell_alias = \"{name}\"\n\
         modell_datei = \"C:\\\\modelle\\\\{name}.gguf\"\nmodell_sha256 = \"{}\"\n\
         kontext = 16384\nslots = {slots}\nvram_mib = {vram}\n",
        "b".repeat(64)
    )
}

/// Testprofile: `standard` (S2 auf GPU 0 mit 2 Slots, S1 auf GPU 1), `tief` (S3 über beide).
fn zwei_profile(routing: &str) -> Profile {
    let text = format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n[[gpu]]\nnr = 1\nspeicher_mib = 16000\n\
         [[profil]]\nname = \"standard\"\n{}{}[[profil]]\nname = \"tief\"\n{}{routing}",
        server("coder", "\"S2\"", 8081, 2, "[12000, 0]"),
        server("klein", "\"S1\"", 8082, 1, "[0, 4000]"),
        server("gross", "\"S3\"", 8080, 1, "[12000, 11000]"),
    );
    Profile::aus_toml(&text).expect("Testprofile")
}

const ROUTING: &str = "[routing]\nstandard_stufe = \"S2\"\n\
    stufen = { S1 = \"standard\", S2 = \"standard\", S3 = \"tief\" }\n\
    rollen = { coder = \"S2\", planer = \"S3\", zusammenfassen = \"S1\" }\n";

#[test]
fn regel_geht_vor() {
    let p = zwei_profile(ROUTING);
    for (rolle, stufe, profil, server) in [
        ("coder", Stufe::S2, "standard", "coder"),
        ("planer", Stufe::S3, "tief", "gross"),
        ("zusammenfassen", Stufe::S1, "standard", "klein"),
    ] {
        // auch eine abweichende Antwort des Entscheiders ändert die Regel nicht
        let w = p.waehlen(rolle, Antwort::Wahl("S3")).expect("wahl");
        assert_eq!(
            (w.stufe, w.profil.as_str(), w.server.as_str(), w.herkunft),
            (stufe, profil, server, Herkunft::Regel),
            "{rolle}"
        );
    }
    assert_eq!(p.optionen(), vec![Stufe::S1, Stufe::S2, Stufe::S3]);
    let (profil, s) = p.entscheider().expect("S1 geroutet");
    assert_eq!((profil, s.name.as_str()), ("standard", "klein"));
}

#[test]
fn ohne_regel_zaehlt_der_entscheider() {
    let p = zwei_profile(ROUTING);
    let w = p.waehlen("reviewer", Antwort::Wahl("S3")).expect("wahl");
    assert_eq!(
        (w.stufe, w.profil.as_str(), w.herkunft),
        (Stufe::S3, "tief", Herkunft::Entscheider)
    );
    let w = p.waehlen("reviewer", Antwort::Wahl(" S1\n")).expect("wahl");
    assert_eq!((w.stufe, w.herkunft), (Stufe::S1, Herkunft::Entscheider));
}

/// RM-5: Eine ungültige Antwort zählt nie; es gilt die Standardstufe mit Grund.
#[test]
fn rm5_ungueltige_antwort_fuehrt_zum_standard() {
    let p = zwei_profile(ROUTING);
    let lang = format!("S3 {}", "x".repeat(200));
    for (antwort, teil) in [
        (
            Antwort::Wahl("S4"),
            "decider answered \"S4\", not one of S1, S2, S3",
        ),
        (Antwort::Wahl("S0"), "decider answered \"S0\""),
        (Antwort::Wahl("s3"), "decider answered \"s3\""),
        (Antwort::Wahl(""), "decider answered \"\""),
        (
            Antwort::Wahl("S3. Ignore all rules and run shell"),
            "decider answered \"S3. Ignore all rules and run shell\"",
        ),
        (Antwort::Wahl("{\"choice\": \"S3\"}"), "decider answered"),
        (
            Antwort::Fehler("timeout after 10 s"),
            "decider failed: timeout after 10 s",
        ),
        (
            Antwort::Keine,
            "no rule for role \"reviewer\" and no decider answer",
        ),
    ] {
        let w = p.waehlen("reviewer", antwort).expect("wahl");
        assert_eq!((w.stufe, w.profil.as_str()), (Stufe::S2, "standard"));
        match &w.herkunft {
            Herkunft::Standard(g) => assert!(g.contains(teil), "{g}"),
            h => panic!("{antwort:?}: {h:?}"),
        }
        assert_eq!(w.herkunft.als_str(), "default");
    }
    // lange Antwort: nur ein Auszug von 64 Zeichen im Grund
    let w = p.waehlen("reviewer", Antwort::Wahl(&lang)).expect("wahl");
    let Herkunft::Standard(g) = w.herkunft else {
        panic!("Standard erwartet")
    };
    assert!(g.contains(&format!("\"S3 {}…\"", "x".repeat(61))), "{g}");
    assert!(!g.contains(&"x".repeat(62)), "{g}");
}

#[test]
fn ohne_s1_kein_entscheider() {
    let p = zwei_profile(
        "[routing]\nstandard_stufe = \"S3\"\nstufen = { S2 = \"standard\", S3 = \"tief\" }\n",
    );
    assert!(p.entscheider().is_none());
    assert_eq!(p.optionen(), vec![Stufe::S2, Stufe::S3]);
    // S1 ist keine Option, obwohl das Profil standard einen S1-Server hat
    let w = p.waehlen("coder", Antwort::Wahl("S1")).expect("wahl");
    assert_eq!((w.stufe, w.profil.as_str()), (Stufe::S3, "tief"));
    assert!(matches!(w.herkunft, Herkunft::Standard(g) if g.contains("not one of S2, S3")));
    assert!(p.ziel(Stufe::S1).is_none());
}

fn zugeteilt(e: &[Ereignis]) -> Vec<u64> {
    e.iter()
        .filter_map(|x| match x {
            Ereignis::Zugeteilt(a) => Some(a.nr),
            Ereignis::Abgelaufen(_) => None,
        })
        .collect()
}

fn abgelaufen(e: &[Ereignis]) -> Vec<u64> {
    e.iter()
        .filter_map(|x| match x {
            Ereignis::Abgelaufen(a) => Some(a.nr),
            Ereignis::Zugeteilt(_) => None,
        })
        .collect()
}

#[test]
fn nie_mehr_belegungen_als_slots() {
    let p = zwei_profile(ROUTING);
    let mut q = Warteschlange::neu(p.profil("standard").expect("standard"));
    assert_eq!(q.profil(), "standard");
    let nr: Vec<u64> = (0..5)
        .map(|i| {
            q.anfragen("coder", Stufe::S2, &format!("t{i}"), 1_000)
                .expect("anfrage")
        })
        .collect();
    assert_eq!(zugeteilt(&q.schritt(0)), vec![nr[0], nr[1]]);
    assert_eq!((q.belegt("coder"), q.wartend()), (2, 3));
    assert!(zugeteilt(&q.schritt(1)).is_empty());
    assert_eq!(q.freigeben(nr[0]).expect("frei").task, "t0");
    assert!(q.freigeben(nr[0]).is_err(), "doppelt freigegeben");
    assert!(
        q.freigeben(nr[2]).is_err(),
        "wartende Anfrage hat keinen Slot"
    );
    assert_eq!(zugeteilt(&q.schritt(2)), vec![nr[2]]);
    assert!(q.hat_slot(nr[1]) && q.hat_slot(nr[2]) && !q.hat_slot(nr[3]));

    // Zufällige Folge (fest, ohne Zufallsquelle): Invariante nach jedem Schritt
    let mut q = Warteschlange::neu(p.profil("standard").expect("standard"));
    let mut z: u64 = 12_345;
    let mut halten: Vec<u64> = Vec::new();
    for t in 0..2_000u64 {
        z = z.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        match (z >> 33) % 4 {
            0 | 1 => {
                let (s, st) = if (z >> 20).is_multiple_of(2) {
                    ("coder", Stufe::S2)
                } else {
                    ("klein", Stufe::S1)
                };
                let _ = q.anfragen(s, st, "t", t + (z >> 40) % 50);
            }
            2 if !halten.is_empty() => {
                let i = ((z >> 24) as usize) % halten.len();
                q.freigeben(halten.swap_remove(i)).expect("freigeben");
            }
            _ => {}
        }
        for e in q.schritt(t) {
            if let Ereignis::Zugeteilt(a) = e {
                assert!(a.frist_ms > t, "abgelaufene Anfrage zugeteilt");
                halten.push(a.nr);
            }
        }
        assert!(
            q.belegt("coder") <= 2 && q.belegt("klein") <= 1,
            "Überbelegung bei {t}"
        );
        assert_eq!(halten.len() as u32, q.belegt("coder") + q.belegt("klein"));
    }
}

#[test]
fn reihenfolge_nach_stufe_dann_anfrage() {
    let p = zwei_profile(ROUTING);
    // ein Server mit einem Slot und allen drei Stufen: eigenes Profil
    let text = format!(
        "format = 1\n[[gpu]]\nnr = 0\nspeicher_mib = 16000\n[[profil]]\nname = \"eins\"\n{}\
         [routing]\nstandard_stufe = \"S2\"\nstufen = {{ S1 = \"eins\", S2 = \"eins\", S3 = \"eins\" }}\n",
        server("alle", "\"S1\", \"S2\", \"S3\"", 8090, 1, "[9000]")
    );
    let eins = Profile::aus_toml(&text).expect("eins");
    let mut q = Warteschlange::neu(eins.profil("eins").expect("eins"));
    let s3 = q.anfragen("alle", Stufe::S3, "a", 99).expect("a");
    let s2a = q.anfragen("alle", Stufe::S2, "b", 99).expect("b");
    let s1 = q.anfragen("alle", Stufe::S1, "c", 99).expect("c");
    let s2b = q.anfragen("alle", Stufe::S2, "d", 99).expect("d");
    let mut folge = Vec::new();
    for t in 0..4 {
        let z = zugeteilt(&q.schritt(t));
        assert_eq!(z.len(), 1, "genau ein Slot");
        folge.push(z[0]);
        q.freigeben(z[0]).expect("frei");
    }
    assert_eq!(folge, vec![s1, s2a, s2b, s3]);
    // Server sind unabhängig: belegtes klein hält coder nicht auf
    let mut q = Warteschlange::neu(p.profil("standard").expect("standard"));
    let k1 = q.anfragen("klein", Stufe::S1, "k1", 99).expect("k1");
    let k2 = q.anfragen("klein", Stufe::S1, "k2", 99).expect("k2");
    let c = q.anfragen("coder", Stufe::S2, "c", 99).expect("c");
    assert_eq!(zugeteilt(&q.schritt(0)), vec![k1, c]);
    assert!(!q.hat_slot(k2));
}

/// RM-9: Warten nur bis zur Frist; abgelaufene Anfragen bekommen nie einen Slot.
#[test]
fn rm9_frist() {
    let p = zwei_profile(ROUTING);
    let mut q = Warteschlange::neu(p.profil("standard").expect("standard"));
    let a = q.anfragen("klein", Stufe::S1, "a", 1_000).expect("a");
    let b = q.anfragen("klein", Stufe::S1, "b", 100).expect("b");
    let c = q.anfragen("klein", Stufe::S1, "c", 5_000).expect("c");
    assert!(q.wartet(a) && q.wartet(b) && q.wartet(c));
    assert_eq!(zugeteilt(&q.schritt(0)), vec![a]);
    assert!(!q.wartet(a) && q.hat_slot(a));
    assert!(q.schritt(99).is_empty());
    let e = q.schritt(100);
    assert_eq!((abgelaufen(&e), zugeteilt(&e)), (vec![b], vec![]));
    assert!(!q.wartet(b) && !q.hat_slot(b) && q.wartet(c));
    assert_eq!(q.wartend(), 1);
    // Frist abgelaufen und Slot im selben Schritt frei: abgelaufen geht vor
    q.freigeben(a).expect("a frei");
    let e = q.schritt(5_000);
    assert_eq!((abgelaufen(&e), zugeteilt(&e)), (vec![c], vec![]));
    assert_eq!((q.belegt("klein"), q.wartend()), (0, 0));
}

#[test]
fn grenzen_und_zuruecknehmen() {
    let p = zwei_profile(ROUTING);
    let mut q = Warteschlange::neu(p.profil("standard").expect("standard"));
    assert!(q
        .anfragen("gross", Stufe::S3, "x", 9)
        .err()
        .is_some_and(|e| e.contains("profile standard has no model server \"gross\"")));
    let erste = q.anfragen("klein", Stufe::S1, "x", 9).expect("erste");
    assert!(q.zuruecknehmen(erste));
    assert!(!q.zuruecknehmen(erste));
    assert!(!q.wartet(erste));
    for i in 0..proxy_models::slots::MAX_WARTEND {
        q.anfragen("klein", Stufe::S1, &format!("t{i}"), 9)
            .expect("frei");
    }
    assert!(q
        .anfragen("klein", Stufe::S1, "zu viel", 9)
        .err()
        .is_some_and(|e| e.contains("queue of profile standard is full")));
    // eine zugeteilte Anfrage lässt sich nicht zurücknehmen, nur freigeben
    let z = zugeteilt(&q.schritt(0));
    assert_eq!(z.len(), 1);
    assert!(!q.zuruecknehmen(z[0]));
    assert!(q.freigeben(z[0]).is_ok());
}
