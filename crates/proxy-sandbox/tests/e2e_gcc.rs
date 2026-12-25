//! End-to-End-Tests des GCC-Einzelschritt-Controllers (AP 4, ADR-015): Rust-Harness <-> echter
//! Broker 0.5.0 <-> AppContainer mit Kind-Richtlinie (ADR-012) <-> GCC 15.2.0 (MSYS2 UCRT64).
//!
//! Laufen NUR in der Windows-CI (Job `gcc-einzelschritte`) mit einem Wegwerf-AppContainer-Profil:
//!
//! ```text
//! cargo test -p proxy-sandbox --test e2e_gcc -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Umgebung:
//! * `PSB_GCC_BROKER`: Pfad von `proxy-sandbox-broker.exe`
//! * `PSB_GCC_KONFIG`: Broker-Konfiguration mit `programm.gcc/gxx/cc1/cc1plus/as/ld`
//! * `PSB_GCC_ZUSTAND`: leerer `zustand_basis` (Wegwerf-Ordner, nie ein produktives Journal)
//! * `PSB_GCC_TOOLCHAIN`: Toolchain-Ordner (Gegenprobe ausserhalb des Containers, DLLs beim Ausfuehren)
//! * `PSB_GCC_PROJEKTE`: `messphase/projekte`
//! * `PSB_ERHOEHT_ERLAUBT=ci`
//!
//! G-07 (P-1): DLL-Dateien als Eingabe werden abgelehnt.
//! G-09 (AE-11): was eine Quelle mit einem absoluten `#include` lesen kann.
//!
//! Fehlt `PSB_GCC_BROKER`, meldet der Test "NICHT AUSGEFUEHRT"; die CI prueft die letzte Kennung.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use proxy_sandbox::abgleich::{
    anker_lesen, freigabe_anfordern, journal_anlegen, verbinden, FreigabeArt, Lage,
};
use proxy_sandbox::gcc::{gcc_kette_ausfuehren, GccAuftrag, GccBericht, Sprache, Ziel};
use proxy_sandbox::harness::{BrokerInfo, HarnessFehler};
use proxy_sandbox::launcher::{Broker, BrokerStart};
use proxy_sandbox::protokoll::{Ende, JobId, Programmname, StartAuftrag, Warten, Zustand};
use proxy_store::Store;
use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};

struct Umgebung {
    start: BrokerStart,
    zustand: PathBuf,
    toolchain: PathBuf,
    projekte: PathBuf,
}

fn umgebung() -> Option<Umgebung> {
    let exe = std::env::var_os("PSB_GCC_BROKER")?;
    let pfad = |n: &str| PathBuf::from(std::env::var_os(n).unwrap_or_else(|| panic!("{n} fehlt")));
    Some(Umgebung {
        start: BrokerStart {
            exe: PathBuf::from(exe),
            konfig: pfad("PSB_GCC_KONFIG"),
            erhoeht_erlaubt_ci: std::env::var("PSB_ERHOEHT_ERLAUBT").as_deref() == Ok("ci"),
            start_frist: Duration::from_secs(20),
        },
        zustand: pfad("PSB_GCC_ZUSTAND"),
        toolchain: pfad("PSB_GCC_TOOLCHAIN"),
        projekte: pfad("PSB_GCC_PROJEKTE"),
    })
}

fn mensch() -> Principal {
    Principal::User("ci".into())
}

fn info() -> BrokerInfo {
    BrokerInfo {
        version: "e2e-gcc".into(),
        konfig_sha256: "-".into(),
    }
}

fn bis_ready(m: &mut TaskManager, id: &str) {
    let sys = Principal::System;
    m.create(id, "e2e-gcc", None, &[], &sys).expect("create");
    for s in [
        TaskState::Analyzing,
        TaskState::Planning,
        TaskState::AwaitingApproval,
    ] {
        m.transition(
            id,
            s,
            TransitionInput {
                reason: "e2e".into(),
                ..Default::default()
            },
            &sys,
        )
        .expect("transition");
    }
    let a = m.request_approval(id, "gcc", &sys).expect("request");
    m.decide(a.id, true, &mensch()).expect("grant");
    m.transition(
        id,
        TaskState::Ready,
        TransitionInput {
            reason: "frei".into(),
            approval_id: Some(a.id),
            ..Default::default()
        },
        &sys,
    )
    .expect("ready");
}

fn dateien(ordner: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(ordner)
        .expect("Projekt")
        .filter_map(|e| e.ok())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).expect("lesen"),
            )
        })
        .collect();
    v.sort();
    v
}

fn s(x: &str) -> String {
    x.to_owned()
}

fn auftrag(
    sprache: Sprache,
    dateien: Vec<(String, Vec<u8>)>,
    quellen: &[&str],
    optionen: &[&str],
    link: &[&str],
    ziel: Ziel,
) -> GccAuftrag {
    GccAuftrag {
        sprache,
        dateien,
        quellen: quellen.iter().map(|q| s(q)).collect(),
        optionen: optionen.iter().map(|q| s(q)).collect(),
        link_optionen: link.iter().map(|q| s(q)).collect(),
        ziel,
        grenzen: None,
        max_dauer_schritt: Duration::from_secs(150),
        max_dauer_kette: Some(Duration::from_secs(1800)),
        gcc_version: Some(s("15.2.0")),
    }
}

fn mit_pfad(cmd: &mut Command, tc: &Path) {
    let alt = std::env::var_os("PATH").unwrap_or_default();
    let mut p = std::ffi::OsString::from(tc.join("bin"));
    p.push(";");
    p.push(alt);
    cmd.env("PATH", p);
}

/// Gegenprobe: dasselbe Projekt ausserhalb des Containers mit dem normalen Treiber bauen.
fn referenz(u: &Umgebung, treiber: &str, projekt: &Path, args: &[&str], d: &Path) -> PathBuf {
    for (n, b) in dateien(projekt) {
        std::fs::write(d.join(n), b).expect("kopieren");
    }
    let mut c = Command::new(u.toolchain.join("bin").join(treiber));
    c.args(args).current_dir(d);
    mit_pfad(&mut c, &u.toolchain);
    let aus = c.output().expect("Referenz-GCC");
    assert!(
        aus.status.success(),
        "Referenzbau: {}",
        String::from_utf8_lossy(&aus.stderr)
    );
    d.join("ref.exe")
}

fn ausfuehren(u: &Umgebung, exe: &Path) -> String {
    let mut c = Command::new(exe);
    mit_pfad(&mut c, &u.toolchain);
    let aus = c.output().expect("Programm ausfuehren");
    assert!(aus.status.success(), "{exe:?}: {:?}", aus.status);
    String::from_utf8_lossy(&aus.stdout).replace("\r\n", "\n")
}

fn starts_im_journal(zustand: &Path) -> usize {
    std::fs::read_to_string(zustand.join("jobs.log"))
        .expect("Journal")
        .lines()
        .filter(|z| z.contains("\"art\":\"start\""))
        .count()
}

fn bericht_zeigen(r: &GccBericht) {
    for st in &r.schritte {
        println!(
            "  Schritt {:>2} {:<20} {:<8} exit {} job {}",
            st.schritt, st.rolle, st.programm, st.exit_code, st.job_id
        );
    }
}

#[test]
#[ignore = "nur Windows-CI mit Wegwerf-AppContainer und GCC 15.2.0 (Job gcc-einzelschritte)"]
fn gcc_einzelschritte_e2e() {
    let Some(u) = umgebung() else {
        println!("NICHT AUSGEFUEHRT - PSB_GCC_BROKER nicht gesetzt");
        return;
    };
    let d = tempfile::tempdir().expect("tempdir");
    let mut tm = TaskManager::new(Store::open(&d.path().join("t.db")).expect("store")).expect("tm");
    let abbruch = AtomicBool::new(false);

    // --- G-00: Broker ohne Journal -> Genesis mit Freigabe, hello mit Allowlist ----------------
    let broker = Broker::starten(&u.start).expect("Broker startet");
    let mut c0 = broker.verbinden_ohne_hello().expect("verbinden");
    let Lage::OhneJournal {
        befund,
        befund_sha256,
    } = verbinden(&mut tm, &mut c0, broker.token()).expect("Abgleich")
    else {
        panic!("ohne Journal erwartet");
    };
    let a = freigabe_anfordern(
        &mut tm,
        &befund,
        &befund_sha256,
        FreigabeArt::JournalGenesis,
        Duration::from_secs(600),
    )
    .expect("anfordern");
    tm.decide(a.id, true, &mensch()).expect("erteilen");
    assert_eq!(
        journal_anlegen(&mut tm, &mut c0, a.id).expect("Genesis"),
        Lage::Bereit
    );
    drop(c0);
    let anker = anker_lesen(&tm).expect("anker").expect("Anker");
    let (mut c, hello) = broker.verbinden(Some(&anker.anker())).expect("verbinden");
    assert_eq!(hello.broker, "0.5.0");
    let programme: Vec<Programmname> = hello.programme.clone();
    let namen: Vec<&str> = programme.iter().map(Programmname::as_str).collect();
    for n in ["gcc", "gxx", "cc1", "cc1plus", "as", "ld"] {
        assert!(namen.contains(&n), "{n} fehlt in der Allowlist: {namen:?}");
    }
    println!(
        "G-00 ok: Broker {} bereit, Allowlist {namen:?}",
        hello.broker
    );

    // --- G-01: C, drei Uebersetzungseinheiten, -lm; jeder Schritt ein eigener Broker-Auftrag ---
    let p1 = u.projekte.join("p1_c");
    bis_ready(&mut tm, "g1");
    let vorher = starts_im_journal(&u.zustand);
    let r = gcc_kette_ausfuehren(
        &mut tm,
        "g1",
        &mut c,
        &auftrag(
            Sprache::C,
            dateien(&p1),
            &["a.c", "b.c", "c.c"],
            &["-O2", "-Wall"],
            &["-lm"],
            Ziel::Programm(s("p1.exe")),
        ),
        &programme,
        &info(),
        &abbruch,
    )
    .unwrap_or_else(|e| panic!("G-01 Kette: {e}"));
    bericht_zeigen(&r);
    assert_eq!(r.endzustand, TaskState::Validating);
    assert_eq!(tm.get("g1").expect("t").state, TaskState::Validating);
    assert_eq!(r.gcc_version, "15.2.0");
    // Sonde + 3 cc1 + Sonde + 3 as + Sonde + ld
    assert_eq!(r.schritte.len(), 10);
    assert_eq!(
        starts_im_journal(&u.zustand) - vorher,
        10,
        "jede Stufe eine start-Zeile"
    );
    let rollen: Vec<&str> = r.schritte.iter().map(|x| x.programm.as_str()).collect();
    assert_eq!(
        rollen,
        ["gcc", "cc1", "cc1", "cc1", "gcc", "as", "as", "as", "gcc", "ld"]
    );
    assert_eq!(
        anker_lesen(&tm).expect("anker").map(|a| a.position()),
        c.position().cloned(),
        "Anker = Ende des Journals"
    );
    let (name, exe, _) = &r.ergebnisse[0];
    assert_eq!(name, "p1.exe");
    assert!(exe.starts_with(b"MZ"));
    let ed = tempfile::tempdir().expect("tempdir");
    std::fs::write(ed.path().join("p1.exe"), exe).expect("schreiben");
    let im = ausfuehren(&u, &ed.path().join("p1.exe"));
    let rd = tempfile::tempdir().expect("tempdir");
    let ref_exe = referenz(
        &u,
        "gcc.exe",
        &p1,
        &["-O2", "-Wall", "a.c", "b.c", "c.c", "-o", "ref.exe", "-lm"],
        rd.path(),
    );
    let draussen = ausfuehren(&u, &ref_exe);
    assert_eq!(im, draussen, "Ausgabe wie beim Bau ausserhalb");
    assert!(im.contains("summe "), "{im}");
    println!("G-01 ok: C-Programm in 10 Einzelschritten gebaut, Ausgabe wie Referenz:\n{im}");

    // --- G-02: C++17, zwei Einheiten, statisch gelinkt (Ausnahmen, Threads, statische Konstruktoren)
    let p2 = u.projekte.join("p2_cpp");
    bis_ready(&mut tm, "g2");
    let r = gcc_kette_ausfuehren(
        &mut tm,
        "g2",
        &mut c,
        &auftrag(
            Sprache::Cxx,
            dateien(&p2),
            &["x.cpp", "y.cpp"],
            &["-O2", "-std=c++17"],
            &["-static"],
            Ziel::Programm(s("p2.exe")),
        ),
        &programme,
        &info(),
        &abbruch,
    )
    .unwrap_or_else(|e| panic!("G-02 Kette: {e}"));
    bericht_zeigen(&r);
    assert_eq!(r.endzustand, TaskState::Validating);
    let rollen: Vec<&str> = r.schritte.iter().map(|x| x.programm.as_str()).collect();
    assert_eq!(
        rollen,
        ["gxx", "cc1plus", "cc1plus", "gxx", "as", "as", "gxx", "ld"]
    );
    let ed = tempfile::tempdir().expect("tempdir");
    std::fs::write(ed.path().join("p2.exe"), &r.ergebnisse[0].1).expect("schreiben");
    let im = ausfuehren(&u, &ed.path().join("p2.exe"));
    let rd = tempfile::tempdir().expect("tempdir");
    let ref_exe = referenz(
        &u,
        "g++.exe",
        &p2,
        &[
            "-O2",
            "-std=c++17",
            "x.cpp",
            "y.cpp",
            "-o",
            "ref.exe",
            "-static",
        ],
        rd.path(),
    );
    assert_eq!(
        im,
        ausfuehren(&u, &ref_exe),
        "Ausgabe wie beim Bau ausserhalb"
    );
    println!("G-02 ok: C++-Programm in 8 Einzelschritten gebaut, Ausgabe wie Referenz:\n{im}");

    // --- G-03: nur Objekte -------------------------------------------------------------------
    bis_ready(&mut tm, "g3");
    let r = gcc_kette_ausfuehren(
        &mut tm,
        "g3",
        &mut c,
        &auftrag(
            Sprache::C,
            dateien(&p1),
            &["b.c"],
            &["-O1"],
            &[],
            Ziel::Objekte,
        ),
        &programme,
        &info(),
        &abbruch,
    )
    .unwrap_or_else(|e| panic!("G-03 Kette: {e}"));
    assert_eq!(r.schritte.len(), 4);
    assert_eq!(r.ergebnisse[0].0, "b.o");
    assert!(r.ergebnisse[0].1.starts_with(&[0x64, 0x86]), "COFF x86-64");
    println!(
        "G-03 ok: Objektdatei b.o ({} Bytes)",
        r.ergebnisse[0].1.len()
    );

    // --- G-04: Uebersetzungsfehler -> FAILED, keine weiteren Schritte, kein Neuversuch -----------
    bis_ready(&mut tm, "g4");
    let vorher = starts_im_journal(&u.zustand);
    let mut kaputt = dateien(&p1);
    kaputt.push((
        s("kaputt.c"),
        b"int f(void) { return nicht_deklariert; }\n".to_vec(),
    ));
    let r = gcc_kette_ausfuehren(
        &mut tm,
        "g4",
        &mut c,
        &auftrag(
            Sprache::C,
            kaputt.clone(),
            &["a.c", "kaputt.c", "c.c"],
            &["-O2"],
            &["-lm"],
            Ziel::Programm(s("p.exe")),
        ),
        &programme,
        &info(),
        &abbruch,
    );
    let Err(HarnessFehler::Kette { grund, endzustand }) = r else {
        panic!("G-04: Kettenfehler erwartet: {r:?}");
    };
    assert_eq!(endzustand, TaskState::Failed);
    assert!(grund.contains("nicht_deklariert"), "{grund}");
    assert_eq!(tm.get("g4").expect("t").state, TaskState::Failed);
    // Sonde, cc1 a.c, cc1 kaputt.c (Fehler); c.c wird nicht mehr uebersetzt
    assert_eq!(starts_im_journal(&u.zustand) - vorher, 3);
    let r = gcc_kette_ausfuehren(
        &mut tm,
        "g4",
        &mut c,
        &auftrag(Sprache::C, kaputt, &["a.c"], &[], &[], Ziel::Objekte),
        &programme,
        &info(),
        &abbruch,
    );
    assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))), "{r:?}");
    assert_eq!(starts_im_journal(&u.zustand) - vorher, 3, "kein Neuversuch");
    println!("G-04 ok: Fehler in Schritt 3 -> FAILED, kein weiterer Start, kein Neuversuch");

    // --- G-05: verbotene Option -> nichts startet, Aufgabe bleibt READY -------------------------
    bis_ready(&mut tm, "g5");
    let vorher = starts_im_journal(&u.zustand);
    for o in [
        "-fplugin=x.dll",
        "-B.",
        "-wrapper",
        "@antwort",
        "-save-temps",
        "-flto",
    ] {
        let r = gcc_kette_ausfuehren(
            &mut tm,
            "g5",
            &mut c,
            &auftrag(Sprache::C, dateien(&p1), &["a.c"], &[o], &[], Ziel::Objekte),
            &programme,
            &info(),
            &abbruch,
        );
        assert!(
            matches!(r, Err(HarnessFehler::NichtZulaessig(_))),
            "{o}: {r:?}"
        );
    }
    assert_eq!(tm.get("g5").expect("t").state, TaskState::Ready);
    assert_eq!(starts_im_journal(&u.zustand), vorher);
    println!("G-05 ok: verbotene Optionen abgelehnt, nichts gestartet, Aufgabe READY");

    // --- G-07: DLL als Eingabe (P-1) -> abgelehnt, nichts gestartet ---------------------------
    // cc1.exe findet seine DLLs nur ueber PATH; das aktuelle Verzeichnis (Kettenordner) kommt davor.
    // Vor der Behebung lud cc1 eine Eingabe "zlib1.dll" (CI 48099625761: Exit 0xC000012F).
    bis_ready(&mut tm, "g7");
    let vorher = starts_im_journal(&u.zustand);
    for n in ["zlib1.dll", "libgmp-10.dll", "cc1.exe.local", "x.manifest"] {
        let mut mit_dll = dateien(&p1);
        mit_dll.push((s(n), b"keine echte DLL".to_vec()));
        let r = gcc_kette_ausfuehren(
            &mut tm,
            "g7",
            &mut c,
            &auftrag(Sprache::C, mit_dll, &["b.c"], &["-O1"], &[], Ziel::Objekte),
            &programme,
            &info(),
            &abbruch,
        );
        assert!(
            matches!(r, Err(HarnessFehler::NichtZulaessig(_))),
            "{n}: {r:?}"
        );
    }
    assert_eq!(tm.get("g7").expect("t").state, TaskState::Ready);
    assert_eq!(starts_im_journal(&u.zustand), vorher, "nichts gestartet");
    println!("G-07 ok: DLL/EXE/Manifest als Eingabe abgelehnt, nichts gestartet");

    // --- G-09 (AE-11, ADR-035): `#include` mit absolutem Pfad ausserhalb des Kettenordners --------
    // Die Meldung des Compilers zeigt Zeilen der eingebundenen Datei. Die Grenze ist, was der
    // Container lesen darf: weder das Benutzerprofil noch einen fremden Ordner auf einem
    // Laufwerk, wohl aber Dateien von Windows. Gegenprobe: ausserhalb sind alle lesbar.
    {
        const MARKE: &str = "ae11_inhalt";
        let name = format!("psb_ae11_{}", JobId::zufaellig().expect("zufall").as_str());
        let umgebung = |n: &str| PathBuf::from(std::env::var_os(n).expect(n));
        let mut ordner = vec![
            umgebung("USERPROFILE").join(&name),
            PathBuf::from(format!("{}\\", umgebung("SystemDrive").display())).join(&name),
        ];
        // Das Laufwerk des Projekts, wenn es ein anderes ist (auf dem Zielrechner liegt es auf E:)
        let hier = std::env::current_dir().expect("Ordner");
        let wurzel = hier.ancestors().last().expect("Laufwerk").join(&name);
        if !ordner.contains(&wurzel) {
            ordner.push(wurzel);
        }
        let mut faelle: Vec<(PathBuf, &str, bool)> = Vec::new();
        for o in &ordner {
            std::fs::create_dir(o).unwrap_or_else(|e| panic!("{o:?}: {e}"));
            let kopf = o.join("kopf.h");
            std::fs::write(&kopf, format!("#error {MARKE}\n")).expect("kopf.h");
            faelle.push((kopf, MARKE, false));
        }
        let hosts = umgebung("SystemRoot").join(r"System32\drivers\etc\hosts");
        faelle.push((hosts, "Copyright", true));

        let mut ergebnisse = Vec::new();
        for (i, (pfad, _, _)) in faelle.iter().enumerate() {
            let quelle = format!(
                "#include \"{}\"\n",
                pfad.display().to_string().replace('\\', "/")
            );
            let ad = tempfile::tempdir().expect("tempdir");
            std::fs::write(ad.path().join("t.c"), &quelle).expect("t.c");
            let mut gcc = Command::new(u.toolchain.join("bin").join("gcc.exe"));
            gcc.args(["-fsyntax-only", "t.c"]).current_dir(ad.path());
            mit_pfad(&mut gcc, &u.toolchain);
            let aussen = gcc.output().expect("GCC ausserhalb").stderr;
            let id = format!("g9-{i}");
            bis_ready(&mut tm, &id);
            let innen = gcc_kette_ausfuehren(
                &mut tm,
                &id,
                &mut c,
                &auftrag(
                    Sprache::C,
                    vec![(s("t.c"), quelle.into_bytes())],
                    &["t.c"],
                    &[],
                    &[],
                    Ziel::Objekte,
                ),
                &programme,
                &info(),
                &abbruch,
            );
            ergebnisse.push((String::from_utf8_lossy(&aussen).into_owned(), innen));
        }
        // Erst aufraeumen, dann pruefen
        for o in &ordner {
            std::fs::remove_dir_all(o).unwrap_or_else(|e| panic!("{o:?}: {e}"));
        }
        for ((pfad, inhalt, lesbar), (aussen, innen)) in faelle.iter().zip(ergebnisse) {
            let Err(HarnessFehler::Kette { grund, .. }) = innen else {
                panic!("G-09 {pfad:?}: Kettenfehler erwartet: {innen:?}");
            };
            println!("G-09 {}: im Container: {grund}", pfad.display());
            assert!(aussen.contains(inhalt), "Gegenprobe {pfad:?}: {aussen}");
            assert_eq!(grund.contains(inhalt), *lesbar, "{pfad:?}: {grund}");
            let fehlt = ["Permission denied", "No such file"]
                .iter()
                .any(|t| grund.contains(t));
            assert_eq!(fehlt, !lesbar, "{pfad:?}: {grund}");
        }
        println!("G-09 ok: Profil und fremde Ordner nicht lesbar, Dateien von Windows lesbar");
    }

    // --- G-06: Gegenprobe Kind-Richtlinie: der GCC-Treiber selbst kann cc1 nicht starten -------
    // Roher Client (am Harness vorbei, deshalb zuletzt): gcc -c im Container muss scheitern.
    let k = JobId::zufaellig().expect("zufall");
    c.kette_oeffnen(&k).expect("kette_oeffnen");
    c.datei_schreiben(&k, "a.c", b"int a(void){return 1;}\n")
        .expect("schreiben");
    let job = JobId::zufaellig().expect("zufall");
    let z = c
        .start(&StartAuftrag {
            job_id: job.clone(),
            approval_id: "e2e-gegenprobe".into(),
            programm: Programmname::neu("gcc").expect("n"),
            argv: vec![s("-c"), s("a.c")],
            grenzen: None,
            warten: Warten::Job,
            kette_id: Some(k.clone()),
        })
        .expect("start");
    assert_eq!(z.zustand, Zustand::Laeuft);
    let erg = loop {
        let z = c.wait(&job, 5000).expect("wait");
        if z.zustand == Zustand::Beendet {
            break z.ergebnis.expect("ergebnis");
        }
    };
    let aus = c.ausgabe(&job).expect("ausgabe");
    c.release(&job).expect("release");
    let text = String::from_utf8_lossy(&aus.daten);
    println!(
        "G-06 Treiber im Container: ende {:?} exit {} prozesse {}\n{text}",
        erg.ende, erg.exit_code, erg.prozesse_gesamt
    );
    assert_eq!(erg.ende, Ende::Normal);
    assert_ne!(erg.exit_code, 0, "gcc -c darf im Container nicht gelingen");
    assert_eq!(erg.prozesse_gesamt, 1, "kein Kindprozess im Job");
    assert!(c.datei_lesen(&k, "a.o").is_err(), "kein a.o");
    c.kette_schliessen(&k).expect("schliessen");
    println!("G-06 ok: Treiber ohne Einzelschritte scheitert, prozesse_gesamt 1");

    // --- G-08 (P-8): Ordnerpruefung vor dem Kettenschritt im echten Broker ----------------------
    // Eine DLL, die nicht ueber die Schnittstelle kommt (hier: vom Testprozess direkt in den
    // Kettenordner gelegt), verhindert jeden weiteren Start mit E_SETUP. Das Journal folgt der
    // Regel "zuerst das Journal" (psb_broker.c OpStart): start, ende startfehler, release; kein
    // Prozess laeuft.
    let arbeit = std::env::var_os("PSB_GCC_ARBEIT").map(PathBuf::from);
    if let Some(arbeit) = arbeit {
        let k = JobId::zufaellig().expect("zufall");
        c.kette_oeffnen(&k).expect("kette_oeffnen");
        c.datei_schreiben(&k, "a.c", b"int a(void){return 1;}\n")
            .expect("schreiben");
        let fremd = arbeit
            .join(format!("kette_{}", k.as_str()))
            .join("zlib1.dll");
        std::fs::write(&fremd, b"MZ keine echte DLL").expect("DLL in den Kettenordner legen");
        let job08 = JobId::zufaellig().expect("zufall");
        let r = c.start(&StartAuftrag {
            job_id: job08.clone(),
            approval_id: "e2e-g08".into(),
            programm: Programmname::neu("cc1").expect("n"),
            argv: vec![s("a.c"), s("-o"), s("a.s")],
            grenzen: None,
            warten: Warten::Job,
            kette_id: Some(k.clone()),
        });
        println!("G-08 Start mit zlib1.dll im Kettenordner: {r:?}");
        match &r {
            Err(proxy_sandbox::client::SandboxFehler::Broker(f)) => {
                assert_eq!(f.code, proxy_sandbox::protokoll::FehlerCode::Setup, "{f:?}");
                assert!(f.detail.contains("Kettenordner"), "{f:?}");
            }
            other => panic!("G-08: E_SETUP erwartet, erhalten {other:?}"),
        }
        let journal = std::fs::read_to_string(u.zustand.join("jobs.log")).expect("Journal");
        let zeilen: Vec<&str> = journal
            .lines()
            .filter(|z| z.contains(job08.as_str()))
            .collect();
        println!("G-08 Journal: {zeilen:#?}");
        assert_eq!(zeilen.len(), 3, "start, ende, release");
        assert!(zeilen[0].contains("\"art\":\"start\""));
        assert!(zeilen[1].contains("\"ende\":\"startfehler\""));
        assert!(zeilen[2].contains("\"art\":\"release\""));
        std::fs::remove_file(&fremd).expect("aufraeumen");
        let _ = c.kette_schliessen(&k);
        println!("G-08 ok: unzulaessige Datei im Kettenordner verhindert den Start (E_SETUP)");
    } else {
        println!("G-08 NICHT AUSGEFUEHRT - PSB_GCC_ARBEIT nicht gesetzt");
    }

    println!("G-ENDE ok");
}
