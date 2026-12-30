//! T-1a: Meldungen von `rustc` 1.95.0 (`--error-format=json`) als Diagnosen. `c01` bis `c05` sind die
//! unveränderten Ausgaben zu den Endständen der Aufgaben C01, C02, C03 und C05 der Messung K3b, bei
//! denen das Modell mit einem Baufehler aufhörte; `makro_std` und `ausleihe` stammen von kleinen
//! Beispielen.
#![allow(clippy::unwrap_used)]

use proxy_sandbox::diagnose::{bericht, fehler_stellen, fingerabdruck, zerlegen, Schwere};

macro_rules! ausgabe {
    ($name:literal) => {
        include_str!(concat!("daten/rustc/", $name, ".jsonl"))
    };
}

#[test]
fn c01_fehlendes_argument_mit_vorschlag() {
    assert_eq!(
        bericht(ausgabe!("c01_argument"), 20),
        "1 error, 0 warnings\n\
         crates/proxy-cli/tests/cli.rs:76:12: error: [E0061] this method takes 4 arguments but 3 \
         arguments were supplied\n\
         crates/proxy-cli/tests/cli.rs:76:23: note: expected `&str`, found `String`\n\
         crates/proxy-cli/tests/cli.rs:76:54: note: argument #3 of type `TransitionInput` is \
         missing\n\
         crates/proxy-tasks/src/lib.rs:280:12: note: method defined here\n\
         crates/proxy-cli/tests/cli.rs:76:23: note: consider borrowing here: insert `&`\n\
         crates/proxy-cli/tests/cli.rs:76:22: note: provide the argument: replace it with \
         `(/* &str */, TaskState::Analyzing, /* TransitionInput */, \
         &Principal::User(\"owner\".into()))`"
    );
}

#[test]
fn c02_zwei_fehler_und_eine_warnung() {
    let d = zerlegen(ausgabe!("c02_funktion"));
    let fehler: Vec<String> = d
        .iter()
        .filter(|d| d.schwere == Schwere::Fehler)
        .map(|d| d.zeile_fuer_modell())
        .collect();
    assert_eq!(
        fehler,
        [
            "crates/proxy-tasks/tests/endzustaende.rs:55:24: error: [E0599] no function or \
             associated item named `new_memory` found for struct `proxy_store::Store` in the \
             current scope (function or associated item not found in `proxy_store::Store`)",
            "crates/proxy-tasks/tests/endzustaende.rs:62:8: error: [E0061] this method takes 5 \
             arguments but 3 arguments were supplied",
        ]
    );
    let b = bericht(ausgabe!("c02_funktion"), 20);
    assert!(b.starts_with("2 errors, 1 warning\n"), "{b}");
    for teil in [
        "crates/proxy-tasks/tests/endzustaende.rs:11:1: note: remove the whole `use` item: delete it",
        "crates/proxy-store/src/lib.rs:145:5: note: if you're trying to build a new \
         `proxy_store::Store` consider using one of the following associated functions: \
         proxy_store::Store::open proxy_store::Store::open_with_clock",
        "replace it with `(task_id, \"Test Task\", /* Option<&str> */, /* &[&str] */, &principal)`",
    ] {
        assert!(b.contains(teil), "{teil}\n{b}");
    }
}

#[test]
fn c03_und_c05_nennen_ort_und_vorschlag() {
    for (text, erwartet) in [
        (
            ausgabe!("c03_crate"),
            &[
                "crates/proxy-cli/src/lib.rs:78:49: error: [E0433] cannot find module or crate \
                 `serde` in this scope (use of unresolved module or unlinked crate `serde`)",
                "note: if you wanted to use a crate named `serde`, use `cargo add serde` to add it \
                 to your `Cargo.toml`",
            ][..],
        ),
        (
            ausgabe!("c05_merkmal"),
            &[
                "crates/proxy-cli/src/lib.rs:117:32: error: [E0599] no variant or associated item \
                 named `from_str` found for enum `PathFlavor` in the current scope (variant or \
                 associated item not found in `PathFlavor`)",
                "crates/proxy-cli/src/lib.rs:12:1: note: trait `FromStr` which provides `from_str` \
                 is implemented but not in scope; perhaps you want to import it: insert \
                 `use std::str::FromStr;`",
            ],
        ),
        (
            ausgabe!("c05_doppelt"),
            &[
                "crates/proxy-policy/src/path.rs:272:1: error: [E0428] the name `tests` is defined \
                 multiple times (`tests` redefined here)",
                "crates/proxy-policy/src/path.rs:33:1: note: previous definition of the module \
                 `tests` here",
            ],
        ),
    ] {
        let b = bericht(text, 20);
        assert!(b.starts_with("1 error, 0 warnings\n"), "{b}");
        for z in erwartet {
            assert!(b.lines().any(|l| l == *z), "{z}\n{b}");
        }
        // Zählung am Ende und Verweis auf `--explain` sind keine Diagnosen
        assert!(!b.contains("aborting") && !b.contains("--explain"), "{b}");
    }
}

/// Der Hauptort liegt im Makro `vec!` der Standardbibliothek; gemeint ist die Zeile des Projekts.
#[test]
fn makros_der_standardbibliothek_zeigen_ins_projekt() {
    let text = ausgabe!("makro_std");
    assert!(text.contains("/rustc/") && text.contains("macros.rs"));
    let o = fehler_stellen(text);
    assert_eq!(o.len(), 1);
    assert_eq!((o[0].datei.as_str(), o[0].zeile), ("b.rs", 2));
    // mit der Komponente `rust-src` steht dort ein Ort in der Toolchain
    for (alt, neu) in [
        ("/rustc/", "/opt/rust/lib/rustlib/src/rust/"),
        ("/rustc/", r"C:\\rust\\lib\\rustlib\\src\\rust\\"),
    ] {
        let o = fehler_stellen(&text.replace(alt, neu));
        assert_eq!((o[0].datei.as_str(), o[0].zeile), ("b.rs", 2), "{neu}");
    }
}

#[test]
fn ausleihfehler_nennt_beide_orte() {
    assert_eq!(
        bericht(ausgabe!("ausleihe"), 20),
        "1 error, 0 warnings\n\
         c.rs:4:5: error: [E0502] cannot borrow `v` as mutable because it is also borrowed as \
         immutable (mutable borrow occurs here)\n\
         c.rs:3:13: note: immutable borrow occurs here\n\
         c.rs:5:16: note: immutable borrow later used here"
    );
}

/// IK-2: derselbe Fehler nach einer Verschiebung um eine Zeile bleibt derselbe Fehler.
#[test]
fn fingerabdruck_haengt_nicht_an_zeilen() {
    let text = ausgabe!("c05_doppelt");
    let f = fingerabdruck(&zerlegen(text)).unwrap();
    let verschoben = text
        .replace("\"line_start\":272", "\"line_start\":273")
        .replace("\"line_start\":33,", "\"line_start\":34,");
    assert_ne!(verschoben, text);
    assert_eq!(fingerabdruck(&zerlegen(&verschoben)), Some(f.clone()));
    assert_ne!(fingerabdruck(&zerlegen(ausgabe!("c05_merkmal"))), Some(f));
}

/// Andere Zeilen behalten ihre Bedeutung: Meldungen von GCC, fremdes und kaputtes JSON.
#[test]
fn nur_meldungen_von_rustc_werden_uebersetzt() {
    let gcc = "src/a.c:3:5: error: expected ';' before '}' token\n";
    assert_eq!(zerlegen(gcc).len(), 1);
    let gemischt = format!("{gcc}{}{gcc}", ausgabe!("ausleihe"));
    assert_eq!(zerlegen(&gemischt).len(), 1 + 3 + 1);
    for fremd in [
        "{\"message\":\"a\"}",
        "{\"$message_type\":\"artifact\",\"artifact\":\"/tmp/a.rmeta\",\"emit\":\"metadata\"}",
        "{ int x; }",
        "{",
    ] {
        assert!(zerlegen(fremd).is_empty(), "{fremd}");
        assert_eq!(
            bericht(fremd, 20),
            format!("compiler output (no diagnostics recognized):\n{fremd}")
        );
    }
    // abgeschnittene Meldung: kein Absturz, der Rest zählt
    let text = ausgabe!("c02_funktion");
    let halb = &text[..text.find("E0061").unwrap()];
    assert_eq!(
        zerlegen(halb)
            .iter()
            .filter(|d| d.schwere == Schwere::Fehler)
            .count(),
        1
    );
}

/// Der Text einer Meldung enthält Quelltext und ist damit frei wählbar: keine Steuerzeichen, Länge
/// begrenzt.
#[test]
fn texte_werden_bereinigt_und_begrenzt() {
    let lang = "x".repeat(2_000);
    let m = serde_json::json!({
        "$message_type": "diagnostic",
        "message": format!("a\u{1b}[31m b\nc {lang}"),
        "code": null,
        "level": "error",
        "spans": [],
        "children": [],
        "rendered": null
    });
    let d = zerlegen(&m.to_string());
    assert_eq!(d.len(), 1);
    assert!(d[0].text.starts_with("a[31m b c xxx"), "{}", d[0].text);
    assert_eq!(d[0].text.chars().count(), proxy_sandbox::diagnose::MAX_TEXT);
    assert!(d[0].text.ends_with('…'));
}

/// Rust-Probe (`.github/workflows/rust-probe.yml`): die Ausgabe von `rustc` aus dem Container unter
/// Windows, so wie sie der Kern des Brokers erfasst hat.
#[test]
#[ignore = "braucht die Ausgabe der Rust-Probe in PROXY_RUSTC_AUSGABE"]
fn ausgabe_aus_dem_container() {
    let pfad = std::env::var("PROXY_RUSTC_AUSGABE").expect("PROXY_RUSTC_AUSGABE");
    let b = bericht(&std::fs::read_to_string(pfad).expect("Ausgabe"), 20);
    println!("{b}");
    assert!(b.starts_with("1 error, 0 warnings\n"), "{b}");
    assert!(
        b.contains("src/lib.rs:2:10: error: [E0599] no method named `lenn` found"),
        "{b}"
    );
    assert!(b.contains("replace it with `len`"), "{b}");
    println!("RUSTC-MELDUNG ok");
}
