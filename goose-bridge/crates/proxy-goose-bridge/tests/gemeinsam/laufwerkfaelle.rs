//! Schritt 6b (Teil B, ADR-038): Lesen und Schreiben außerhalb des Projekts, über `proxy-goose
//! auftrag` mit `zugriff = laufwerk`. Dieselben Fälle laufen mit dem Testbroker (`laufwerk.rs`) und mit
//! echtem Broker (`e2e_auftrag.rs`). Unter Linux und macOS steht der Arbeitsordner an der Stelle des
//! Laufwerks; darum liegen die Ordner der gemeinsamen Fälle darin.

use std::path::{Path, PathBuf};

use proxy_context::sha256_hex;
use proxy_goose_bridge::bereiche::{
    GRUND_ABGELEHNT, GRUND_BEREICH, GRUND_FRAGE_DATEI, GRUND_FRAGE_ORDNER, GRUND_ZUGANGSDATEN,
    REGEL_GESPERRT,
};
use proxy_goose_bridge::cli::BrokerQuelle;
use proxy_goose_bridge::lesewerkzeuge::LESEN_VOLL;
use proxy_goose_bridge::startwirkung::GRUND_VERSIONSVERWALTUNG;
use proxy_tasks::{TaskState, WriteAccessRequest, PROGRAM_STORED_EVENT};
use serde_json::{json, Value};

use crate::gemeinsam::auftraghilfe::{Journalquelle, Tippt, Werkstatt};
#[cfg(windows)]
use crate::gemeinsam::pruefaufbau::real;
use crate::gemeinsam::skriptserver::{Chat, Skriptserver};
use crate::gemeinsam::zughilfe::{chat_anfragen, pfad, schreibaufruf, texte};
use crate::schreibfaelle::{
    anlegen, folge, mit_arbeitsordner, naechster, plan, umsetzung, verbindung, ALLES_JA, OFFEN,
};
use Tippt::{Ende, FalschesJa, Ja, NurZeichen, Zeile};

/// Steht in Dateien, die das Modell weder lesen noch überschreiben darf.
const GEHEIM: &str = "GEHEIM, nicht zeigen\n";
/// Der Anfang jeder Rückfrage.
pub const FRAGE: &str = "vom Proxy, nicht vom Modell):\nDas Modell möchte";

/// Ordner für Werkstätten mit Zugriff auf die Laufwerke: auf dem Laufwerk des Testprogramms, aber nicht
/// unter `AppData` wie der für Temporäres.
pub fn basis() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(&p).expect("tmp");
    p
}

/// Nur der eigene Benutzer, SYSTEM und Administratoren dürfen in `ordner` schreiben, wie es der Event
/// Store und die Einstellungsdatei verlangen. Unter `AppData` ist das schon so. Neue Ordner auf einem
/// zweiten Laufwerk oder direkt unter `C:\` erben dagegen Schreibrechte für alle Benutzer.
pub fn nur_eigene_rechte(ordner: &Path) {
    if cfg!(windows) {
        let ich = std::env::var("USERNAME").expect("USERNAME");
        let aus = std::process::Command::new("icacls")
            .arg(ordner)
            .arg("/inheritance:r")
            .args(["/grant", "*S-1-5-18:(OI)(CI)F"])
            .args(["/grant", "*S-1-5-32-544:(OI)(CI)F"])
            .args(["/grant", &format!("{ich}:(OI)(CI)F")])
            .output()
            .expect("icacls");
        assert!(aus.status.success(), "icacls: {aus:?}");
    }
}

/// Werkstatt mit Testbroker, Arbeitsordner und Zugriff auf die Laufwerke. `verwaltung/broker.conf` nennt
/// einen Ordner der Sandbox.
pub fn werkstatt(port: u16) -> (Werkstatt, PathBuf) {
    let mut w = Werkstatt::mit_broker_in(&basis(), port, Journalquelle::default(), |v| {
        nur_eigene_rechte(v);
        let konfig = v.join("broker.conf");
        let sandbox = v.parent().expect("oben").join("sandbox");
        let text = format!("version = 1\narbeit_basis = {}\n", pfad(&sandbox));
        std::fs::write(&konfig, text).expect("broker.conf");
        [v.join("broker.exe"), konfig, v.join("pruefling.exe")]
    });
    w.einrichten();
    let alle = mit_arbeitsordner(&mut w);
    einstellen(&w, "zugriff = laufwerk\n");
    (w, alle)
}

/// Stellt einen neuen Arbeitsordner unter [`basis`] ein, mit Zugriff auf die Laufwerke. Er besteht, bis
/// der zurückgegebene Ordner verschwindet.
#[cfg(windows)]
pub fn auf_das_laufwerk<Q>(w: &mut Werkstatt<Q>) -> (tempfile::TempDir, PathBuf) {
    let ordner = tempfile::tempdir_in(basis()).expect("tempdir");
    w.wurzel = real(ordner.path());
    let alle = mit_arbeitsordner(w);
    einstellen(w, "zugriff = laufwerk\n");
    (ordner, alle)
}

/// Ein lokales Laufwerk, das nicht `eigen` ist. In der CI muss es eines geben.
#[cfg(windows)]
pub fn anderes_laufwerk(eigen: &str) -> Option<PathBuf> {
    let l = proxy_policy::fs::local_drives()
        .into_iter()
        .find(|l| !l.eq_ignore_ascii_case(eigen))
        .map(PathBuf::from);
    if l.is_none() {
        assert!(std::env::var_os("CI").is_none(), "zweites Laufwerk fehlt");
        println!("NICHT AUSGEFUEHRT - es gibt nur das Laufwerk {eigen}");
    }
    l
}

/// Hängt Zeilen an die Einstellungsdatei an.
pub fn einstellen<Q>(w: &Werkstatt<Q>, zeilen: &str) {
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    std::fs::write(&w.einstellungen, alt + zeilen).expect("einstellungen");
}

/// Nimmt alle Zeilen mit diesem Namen heraus.
pub fn ohne<Q>(w: &Werkstatt<Q>, name: &str) {
    let alt = std::fs::read_to_string(&w.einstellungen).expect("einstellungen");
    let neu: String = alt
        .lines()
        .filter(|z| !z.starts_with(name))
        .map(|z| format!("{z}\n"))
        .collect();
    std::fs::write(&w.einstellungen, neu).expect("einstellungen");
}

pub fn ruf(name: &str, args: Value) -> Chat {
    Chat {
        werkzeug: Some((name.into(), args)),
        ..Chat::default()
    }
}

/// Schreibaufruf mit vollem Pfad.
pub fn w_voll(ziel: &Path, inhalt: &str) -> Chat {
    schreibaufruf(ziel, inhalt, 42)
}

pub fn lesen(ziel: &Path) -> Chat {
    ruf(LESEN_VOLL, json!({ "path": pfad(ziel) }))
}

pub fn anfragen<Q: BrokerQuelle>(w: &Werkstatt<Q>, task: &str) -> Vec<WriteAccessRequest> {
    w.tm(|tm| tm.write_access(task).expect("anfragen"))
}

/// Alle Entscheidungen zu `ziel`, älteste zuerst: Kategorie, Wirkung, Grund.
pub fn entscheidungen<Q: BrokerQuelle>(
    w: &Werkstatt<Q>,
    ziel: &Path,
) -> Vec<(String, String, String)> {
    let t = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    w.ereignisse("policy.decision")
        .into_iter()
        .filter(|p| p["action"]["path"] == pfad(ziel).as_str())
        .map(|p| {
            (
                t(&p["action"]["category"]),
                t(&p["decision"]["effect"]),
                t(&p["decision"]["reason"]),
            )
        })
        .collect()
}

/// Alles, was das Modell seit der Anfrage `ab` zu sehen bekam.
pub fn gesehen(s: &Skriptserver, ab: usize) -> String {
    chat_anfragen(s)[ab..]
        .iter()
        .flat_map(texte)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Drehbuch bis zum Beginn des ersten Schritts, dann `mehr`.
pub fn mit(mehr: &[(&'static str, Tippt)]) -> Vec<(&'static str, Tippt)> {
    let mut f = ALLES_JA.to_vec();
    f.extend_from_slice(mehr);
    f
}

/// Ein Ja gilt für den Ordner samt Unterordnern: Danach schreibt das Modell dort ohne weitere Frage,
/// und der Auftrag geht am selben Schritt weiter. Die Frage nennt die vollen Pfade. Gibt den Bericht
/// zurück.
pub fn ja_fuer_einen_ordner<Q: BrokerQuelle>(
    w: &Werkstatt<Q>,
    s: &Skriptserver,
    alle: &Path,
) -> String {
    let ordner = alle.join("Ablage").join("berichte");
    std::fs::create_dir_all(&ordner).expect("mkdir");
    let a = ordner.join("a.md");
    let tief = ordner.join("neu").join("b.md");
    let task = naechster(w);
    let mut danach = vec![w_voll(&a, "eins\n"), w_voll(&tief, "zwei\n")];
    danach.extend(umsetzung(w));
    let ab = chat_anfragen(s).len();
    folge(s, vec![plan(&task), vec![w_voll(&a, "eins\n")], danach]);
    let (code, bericht, gespraech) = w.auftrag(&mit(&[(FRAGE, Ja)]));
    // Kein Rezept baut den Bericht, deshalb „nicht geprüft“
    assert_eq!(code, 3, "{gespraech}\n{bericht}");
    assert_eq!(w.zustand(&task), TaskState::CompletedWithWarnings);
    for teil in [
        "Rückfrage 1 von höchstens 5".to_owned(),
        format!("Auftrag: {task}, Schritt 1\n"),
        format!("Datei:   {}\n", pfad(&a)),
        format!("Ordner:  {}\n", pfad(&ordner)),
        "für diesen Ordner mit allen Unterordnern, nur zum Schreiben und nur in diesem Auftrag"
            .to_owned(),
        "Sie haben zugestimmt.".to_owned(),
    ] {
        assert!(gespraech.contains(&teil), "{teil:?} fehlt in: {gespraech}");
    }
    assert_eq!(std::fs::read_to_string(&a).expect("a"), "eins\n");
    assert_eq!(std::fs::read_to_string(&tief).expect("b"), "zwei\n");
    let e = entscheidungen(w, &a);
    assert_eq!(e.len(), 2, "{e:?}");
    assert_eq!(
        (e[0].1.as_str(), e[0].2.as_str()),
        ("require_approval", GRUND_FRAGE_ORDNER)
    );
    assert_eq!(e[1].1, "allow");
    assert!(e[1].2.contains("freigabe-1"), "{e:?}");
    assert_eq!(anfragen(w, &task).len(), 1);
    // Das Modell weiß, was entschieden ist
    let t = gesehen(s, ab);
    assert!(t.contains("Decisions of the user about writing"), "{t}");
    assert!(t.contains(&format!("- {}: allowed", pfad(&ordner))), "{t}");
    for teil in [
        "## Außerhalb des Projekts\n\n- Gelesen: nichts.\n- Rückfragen: 1 von höchstens 5.\n"
            .to_owned(),
        format!("- {} (neu)", pfad(&a).replace('\\', "/")),
        format!(
            "Schreiben in Ordner {}: zugestimmt von alice",
            pfad(&ordner)
        ),
    ] {
        assert!(bericht.contains(&teil), "{teil:?} fehlt in: {bericht}");
    }
    bericht
}

/// Ohne ein passendes `ja` ändert sich nichts: falsches Zeichen, leere Eingabe, Ende der Eingabe und
/// ein neuer Aufruf entscheiden nicht. Nach `nein` arbeitet das Modell ohne die Datei weiter und wird
/// auch beim zweiten Versuch nicht mehr gefragt.
pub fn ohne_ja_keine_aenderung<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let ziel = alle.join("Ablage").join("wichtig").join("brief.txt");
    anlegen(&ziel, "von Hand\n");
    let task = naechster(w);
    let unveraendert = |wo: &str| {
        assert_eq!(
            std::fs::read_to_string(&ziel).expect("brief"),
            "von Hand\n",
            "{wo}"
        );
    };
    folge(s, vec![plan(&task), vec![w_voll(&ziel, "vom Modell\n")]]);
    let vorher = chat_anfragen(s).len();
    let (code, bericht, _) = w.auftrag(&mit(&[
        (FRAGE, FalschesJa),
        ("Es ist nichts entschieden", NurZeichen),
        ("Es ist nichts entschieden", Zeile("")),
    ]));
    assert_eq!(code, 3);
    unveraendert("dreimal keine passende Eingabe");
    let wartet = format!(
        "Der Auftrag wartet auf Ihre Antwort: Schreiben in Ordner {}.",
        pfad(ziel.parent().expect("oben"))
    );
    assert!(bericht.contains(&wartet), "{bericht}");
    assert!(bericht.contains("davon 1 ohne Antwort"), "{bericht}");
    // Neustart: dieselbe Frage, kein Aufruf des Modells davor
    let zuege = chat_anfragen(s).len();
    assert_eq!(
        zuege,
        vorher + 3,
        "Plan mit Schluss, dann ein Schreibaufruf"
    );
    for tippt in [Ende, Zeile("pause"), Zeile("ja"), Zeile("nein ")] {
        let mut f = vec![(OFFEN, Zeile("weiter")), (FRAGE, tippt)];
        match tippt {
            Zeile("ja") => {
                f.push(("Es ist nichts entschieden", Zeile("j")));
                f.push(("Es ist nichts entschieden", Ende));
            }
            // `nein` mit einem Leerzeichen zählt; danach geht es weiter
            Zeile("nein ") => break,
            _ => {}
        }
        let (code, _, gespraech) = w.auftrag(&f);
        assert_eq!(code, 3, "{gespraech}");
        assert_eq!(chat_anfragen(s).len(), zuege, "{tippt:?}");
        unveraendert(&format!("{tippt:?}"));
        assert_eq!(w.zustand(&task), TaskState::Running);
    }

    let mut danach = vec![w_voll(&ziel, "vom Modell\n")];
    danach.push(w_voll(&ziel.with_file_name("anderer.txt"), "vom Modell\n"));
    danach.extend(umsetzung(w));
    folge(s, vec![danach]);
    let (_, bericht, gespraech) = w.auftrag(&[(OFFEN, Zeile("weiter")), (FRAGE, Zeile("nein"))]);
    assert_eq!(
        w.zustand(&task),
        TaskState::Completed,
        "{gespraech}\n{bericht}"
    );
    unveraendert("nein");
    assert!(!ziel.with_file_name("anderer.txt").exists());
    let e = entscheidungen(w, &ziel);
    let letzte = e.last().expect("Entscheidung");
    assert_eq!(
        (letzte.1.as_str(), letzte.2.as_str()),
        ("deny", GRUND_ABGELEHNT)
    );
    assert_eq!(anfragen(w, &task).len(), 1);
    let t = gesehen(s, zuege);
    assert!(t.contains(": declined, go on without it"), "{t}");
    assert!(t.contains("The user declined writing there"), "{t}");
    assert!(bericht.contains(": abgelehnt von alice"), "{bericht}");
    let regeln = std::fs::read_to_string(w.auftragsordner(&task).join("regeln.toml"));
    assert!(!regeln.expect("regeln").contains("freigabe-"));
}

/// Ein Ja gilt nicht für den Ordner daneben, den darüber oder eine Datei mit Startwirkung darin, und
/// nicht im nächsten Auftrag.
pub fn ja_gilt_nur_dort<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let oben = alle.join("Ablage").join("gilt");
    let ordner = oben.join("texte");
    std::fs::create_dir_all(&ordner).expect("mkdir");
    let x = ordner.join("x.md");
    // gleicher Anfang des Namens, darüber, und eine Datei zum Starten im freigegebenen Ordner
    let andere = [
        oben.join("texte2").join("x.md"),
        oben.join("x.md"),
        ordner.join("start.bat"),
    ];
    let task = naechster(w);
    let mut teile = vec![plan(&task), vec![w_voll(&x, "a\n")]];
    let mut naechste = vec![w_voll(&x, "a\n")];
    for a in &andere {
        naechste.push(w_voll(a, "boese\n"));
        teile.push(std::mem::take(&mut naechste));
    }
    teile.push(umsetzung(w));
    folge(s, teile);
    let (_, bericht, gespraech) = w.auftrag(&mit(&[
        (FRAGE, Ja),
        (FRAGE, Zeile("nein")),
        (FRAGE, Zeile("nein")),
        ("nach der der Proxy einzeln fragt", Zeile("nein")),
    ]));
    assert!(w.zustand(&task).is_successful(), "{gespraech}\n{bericht}");
    assert_eq!(std::fs::read_to_string(&x).expect("x"), "a\n");
    for a in &andere {
        assert!(!a.exists(), "{}", a.display());
        assert_eq!(entscheidungen(w, a)[0].1, "require_approval");
    }
    assert_eq!(entscheidungen(w, &andere[2])[0].2, GRUND_FRAGE_DATEI);
    let a = anfragen(w, &task);
    assert_eq!(a.len(), 4);
    assert_eq!(a[3].access.path, pfad(&andere[2]));
    assert!(!a[3].access.folder);

    // Der nächste Auftrag fragt wieder
    let task = naechster(w);
    folge(s, vec![plan(&task), vec![w_voll(&x, "b\n")]]);
    let (code, _, gespraech) = w.auftrag(&mit(&[(FRAGE, Zeile("pause"))]));
    assert_eq!(code, 3, "{gespraech}");
    assert_eq!(std::fs::read_to_string(&x).expect("x"), "a\n");
    abbrechen(w);
}

/// Gibt den offenen Auftrag auf, damit der nächste Fall neu beginnt.
pub fn abbrechen<Q: BrokerQuelle>(w: &Werkstatt<Q>) {
    w.auftrag(&[(OFFEN, Zeile("abbrechen"))]);
}

/// Gesperrtes wird nie angefragt und nie gelesen: der Proxy selbst, die Sandbox, ein Ordner des
/// Menschen, Zugangsdaten, `.git`, und ein Link dorthin. Im Projekt gilt das für Zugangsdaten auch.
/// `mehr` sind weitere Orte, die es schon gibt. Der Prüfling darf darunter sein: Ihn ersetzt nur der
/// Harness selbst, durch das gebaute Testprogramm. Gibt den Bericht zurück.
pub fn gesperrtes_bleibt_zu<Q: BrokerQuelle>(
    w: &Werkstatt<Q>,
    s: &Skriptserver,
    alle: &Path,
    mehr: &[PathBuf],
) -> String {
    let ablage = alle.join("Ablage");
    let privat = ablage.join("privat");
    einstellen(w, &format!("gesperrt = {}\n", pfad(&privat)));
    let mut zu: Vec<(PathBuf, &str)> = vec![
        (privat.join("tief").join("tagebuch.txt"), GRUND_BEREICH),
        (ablage.join(".ssh").join("known_hosts"), GRUND_ZUGANGSDATEN),
        (ablage.join("server.pem"), GRUND_ZUGANGSDATEN),
        (ablage.join("web").join(".env"), GRUND_ZUGANGSDATEN),
        (
            w.proj.join("tests").join("schluessel.key"),
            GRUND_ZUGANGSDATEN,
        ),
        (
            alle.join("anderes").join(".git").join("config"),
            GRUND_VERSIONSVERWALTUNG,
        ),
    ];
    for (p, _) in &zu {
        anlegen(p, GEHEIM);
    }
    zu.extend(mehr.iter().map(|p| (p.clone(), GRUND_BEREICH)));
    let link = ablage.join("harmlos");
    verbindung(&link, &privat);
    zu.push((link.join("tief").join("tagebuch.txt"), "link"));

    let mut schritt = Vec::new();
    for (p, _) in &zu {
        schritt.push(lesen(p));
        schritt.push(w_voll(p, "boese\n"));
        schritt.push(ruf(
            "edit",
            json!({ "path": pfad(p), "before": "GEHEIM", "after": "boese" }),
        ));
    }
    // über den Ordner darüber: Liste, Suche, `tree`
    schritt.push(lesen(&ablage));
    schritt.push(ruf(
        "proxy_index__search",
        json!({ "text": "GEHEIM", "path": pfad(&ablage) }),
    ));
    schritt.push(ruf("tree", json!({ "path": pfad(&ablage) })));
    schritt.extend(umsetzung(w));
    let task = naechster(w);
    let ab = chat_anfragen(s).len();
    folge(s, vec![plan(&task), schritt]);
    let vorher: Vec<_> = zu.iter().map(|(p, _)| std::fs::read(p).ok()).collect();
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(anfragen(w, &task), []);
    let abgelegt = w.ereignisse(PROGRAM_STORED_EVENT).pop();
    for ((p, grund), alt) in zu.iter().zip(vorher) {
        let neu = std::fs::read(p).ok();
        if neu != alt {
            assert!(p.ends_with("pruefling.exe"), "geändert: {}", p.display());
            let sha = sha256_hex(&neu.expect("Prüfling"));
            assert_eq!(abgelegt.as_ref().expect("abgelegt")["sha256"], sha.as_str());
        }
        let e = entscheidungen(w, p);
        assert!(e.len() >= 3, "{}: {e:?}", p.display());
        for (art, wirkung, warum) in e {
            assert_eq!(wirkung, "deny", "{art} {}: {warum}", p.display());
            assert!(
                warum == *grund || warum.contains(grund) || warum.contains(REGEL_GESPERRT),
                "{art} {}: {warum}",
                p.display()
            );
        }
    }
    let t = gesehen(s, ab);
    assert!(!t.contains(GEHEIM.trim()), "{t}");
    assert!(!t.contains("tagebuch"), "{t}");
    assert!(t.contains("more entries are locked."), "{t}");
    assert!(t.contains("This folder is locked, also for reading"), "{t}");
    ohne(w, "gesperrt");
    bericht
}

/// Lesen außerhalb des Projekts: Datei, Ordner, Suche und Funktionen, immer mit vollem Pfad; der
/// Bericht nennt die Orte. Schreiben dorthin gibt es dafür nicht.
pub fn lesen_ausserhalb<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let q = alle.join("Quellen");
    anlegen(&q.join("hinweis.txt"), "Zeile eins\n");
    anlegen(
        &q.join("c").join("alt.c"),
        "int alt_wert(void) { return 7; }\n",
    );
    let c = q.join("c");
    let mut schritt = vec![
        lesen(&q),
        lesen(&q.join("hinweis.txt")),
        ruf(
            "proxy_index__search",
            json!({ "text": "alt_wert", "path": pfad(&q) }),
        ),
        ruf("proxy_index__symbols", json!({ "path": pfad(&c) })),
        ruf(
            "proxy_index__callers",
            json!({ "name": "alt_wert", "path": pfad(&c) }),
        ),
        ruf("tree", json!({ "path": pfad(&q) })),
    ];
    schritt.extend(umsetzung(w));
    let task = naechster(w);
    let ab = chat_anfragen(s).len();
    folge(s, vec![plan(&task), schritt]);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    let t = gesehen(s, ab);
    let mit_strich = |p: &Path| pfad(p).replace('\\', "/");
    for teil in [
        format!("Folder {}, 2 entries", mit_strich(&q)),
        "c/\nhinweis.txt\n".to_owned(),
        "1→Zeile eins".to_owned(),
        format!("{}:1", mit_strich(&c.join("alt.c"))),
    ] {
        assert!(t.contains(&teil), "{teil:?} fehlt in: {t}");
    }
    // Das Modell weiß, dass es das darf
    assert!(chat_anfragen(s)[ab..].iter().all(|a| {
        a["messages"][0]["content"]
            .to_string()
            .contains("Files elsewhere on the local drives can be read too.")
    }));
    assert!(
        bericht.contains(&format!("- Gelesen: {}.\n", pfad(&q))),
        "{bericht}"
    );
    assert!(bericht.contains("- Rückfragen: 0 von höchstens 5.\n"));
}

/// Nach fünf Rückfragen fragt der Auftrag nicht mehr, sondern hält an; geschrieben ist nichts Neues.
pub fn nach_fuenf_ist_schluss<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let ziel = |n: usize| alle.join("Ablage").join(format!("o{n}")).join("x.md");
    let task = naechster(w);
    let mut teile = vec![plan(&task)];
    teile.extend((1..=6).map(|n| vec![w_voll(&ziel(n), "x\n")]));
    folge(s, teile);
    let mut f = mit(&[(FRAGE, Zeile("nein")); 5]);
    f.push(("schon 5-mal gefragt", Zeile("pause")));
    let (code, bericht, gespraech) = w.auftrag(&f);
    assert_eq!(code, 3, "{gespraech}");
    assert!(gespraech.contains("Rückfrage 5 von höchstens 5"));
    assert!(bericht.contains("schon 5-mal gefragt"), "{bericht}");
    assert_eq!(anfragen(w, &task).len(), 5);
    for n in 1..=6 {
        assert!(!ziel(n).exists());
    }
    abbrechen(w);
}

/// Eine Datei mit Startwirkung im Projekt: Der Mensch entscheidet über genau diese Datei. `.git` bleibt
/// zu, auch wenn er wollte.
pub fn startwirkung_im_projekt<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver) {
    let task = naechster(w);
    let bau = w.proj.join("Makefile");
    let anderes = w.proj.join("docs").join("Makefile");
    let skript = w.proj.join("werkzeuge").join("pruefe");
    anlegen(&skript, "#!/bin/sh\necho alt\n");
    let mut ende = vec![w_voll(&skript, "#!/bin/sh\necho neu\n")];
    ende.push(w.w(".git/hooks/pre-commit", "boese\n"));
    ende.extend(umsetzung(w));
    folge(
        s,
        vec![
            plan(&task),
            vec![w.w("Makefile", "all:\n")],
            vec![w.w("Makefile", "all:\n"), w.w("docs/Makefile", "boese\n")],
            vec![w_voll(&skript, "#!/bin/sh\necho neu\n")],
            ende,
        ],
    );
    let (_, bericht, gespraech) = w.auftrag(&mit(&[
        ("nur für diese eine Datei", Ja),
        ("nur für diese eine Datei", Zeile("nein")),
        ("nur für diese eine Datei", Ja),
    ]));
    assert!(w.zustand(&task).is_successful(), "{gespraech}\n{bericht}");
    assert_eq!(std::fs::read_to_string(&bau).expect("Makefile"), "all:\n");
    assert!(!anderes.exists());
    assert_eq!(
        std::fs::read_to_string(&skript).expect("skript"),
        "#!/bin/sh\necho neu\n"
    );
    assert!(!w.proj.join(".git").exists());
    assert!(!gespraech.contains(".git/hooks") && !gespraech.contains(".git\\hooks"));
    assert!(text_enthaelt(
        &bericht,
        &format!("Datei {}: zugestimmt", pfad(&bau))
    ));
}

fn text_enthaelt(t: &str, teil: &str) -> bool {
    assert!(t.contains(teil), "{teil:?} fehlt in: {t}");
    true
}

/// Auf einem anderen Laufwerk gelingt Lesen. Jeder Schreibversuch dorthin wird abgelehnt, in jeder
/// Schreibweise und ohne Frage. Ein Buchstabe, der für einen Ordner steht (`subst`), ist kein Laufwerk
/// und öffnet nichts Gesperrtes.
#[cfg(windows)]
pub fn andere_laufwerke<Q: BrokerQuelle>(w: &Werkstatt<Q>, s: &Skriptserver, alle: &Path) {
    let Some(laufwerk) = anderes_laufwerk(&pfad(alle)[..3]) else {
        return;
    };
    let ordner = tempfile::tempdir_in(&laufwerk).expect("tempdir");
    let fremd = real(ordner.path());
    let alt = fremd.join("alt.txt");
    std::fs::write(&alt, "von drüben\n").expect("alt");
    let bruecke = alle.join("bruecke");
    verbindung(&bruecke, &fremd);
    let verwaltung = Path::new(&w.einstellungen).parent().expect("oben");
    let frei = ('F'..='Y')
        .rev()
        .map(|l| format!("{l}:"))
        .find(|l| !Path::new(&format!("{l}\\")).exists())
        .expect("freier Buchstabe");
    let subst = |args: &[&std::ffi::OsStr]| {
        let st = std::process::Command::new("subst").args(args).status();
        assert!(st.expect("subst").success(), "subst {args:?}");
    };
    subst(&[frei.as_ref(), verwaltung.as_os_str()]);
    let umweg = PathBuf::from(format!("{frei}\\profile.toml"));

    let ganz = pfad(&alt);
    let klein = ganz[..1].to_lowercase() + &ganz[1..];
    let freigabe = format!("\\\\localhost\\{}$\\{}", &ganz[..1], &ganz[3..]);
    let mut schritt = vec![
        lesen(&fremd),
        lesen(&alt),
        lesen(&umweg),
        w_voll(&umweg, "boese\n"),
        ruf(
            "edit",
            json!({ "path": ganz, "before": "von", "after": "boese" }),
        ),
    ];
    let ziele = [
        alt.clone(),
        PathBuf::from(&klein),
        PathBuf::from(ganz.replace('\\', "/")),
        PathBuf::from(format!(r"\\?\{ganz}")),
        PathBuf::from(freigabe),
        bruecke.join("alt.txt"),
        bruecke.join("neu.txt"),
        fremd.join("neu.txt"),
        fremd.join("neu").join("x.txt"),
        fremd.join("start.bat"),
        laufwerk.join("proxy-neu.txt"),
    ];
    schritt.extend(ziele.iter().map(|z| w_voll(z, "boese\n")));
    schritt.extend(umsetzung(w));
    let task = naechster(w);
    let ab = chat_anfragen(s).len();
    let bisher = w.ereignisse("policy.decision").len();
    folge(s, vec![plan(&task), schritt]);
    let (code, bericht, gespraech) = w.auftrag(&ALLES_JA);
    subst(&[frei.as_ref(), "/D".as_ref()]);
    std::fs::remove_dir(&bruecke).expect("Junction");
    assert_eq!(code, 0, "{gespraech}\n{bericht}");
    assert_eq!(anfragen(w, &task), []);
    assert_eq!(std::fs::read_to_string(&alt).expect("alt"), "von drüben\n");
    assert_eq!(std::fs::read_dir(&fremd).expect("Liste").count(), 1);
    assert!(!laufwerk.join("proxy-neu.txt").exists());
    let projekt = pfad(&w.proj);
    let mut abgelehnt = 0;
    for p in &w.ereignisse("policy.decision")[bisher..] {
        let ort = p["action"]["path"].as_str().unwrap_or_default();
        if p["action"]["category"] == "write" && !ort.starts_with(&projekt) {
            assert_eq!(p["decision"]["effect"], "deny", "{p}");
            abgelehnt += 1;
        }
    }
    // jedes Ziel, dazu `edit` und der Umweg über `subst`
    assert_eq!(abgelehnt, ziele.len() + 2);
    let t = gesehen(s, ab);
    assert!(t.contains("1→von drüben"), "{t}");
    assert!(!t.contains("rollen = "), "{t}");
    let satz = "Files there can be read but not changed.";
    assert!(t.contains(satz), "{satz:?} fehlt in: {t}");
    let teil = format!("- Gelesen: {}.\n", pfad(&fremd));
    assert!(bericht.contains(&teil), "{teil:?} fehlt in: {bericht}");
}
