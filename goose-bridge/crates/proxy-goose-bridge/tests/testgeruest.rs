//! ADR-042: Das Gerüst `alle.c` der Projektvorlage mit dem GCC des Rechners. Stürzt ein Testprogramm
//! ab, steht sein Name in der Ausgabe, und der Proxy nennt es.
#![cfg(target_os = "linux")]

mod gemeinsam;

use std::process::{Command, Stdio};

use proxy_goose_bridge::projekt;
use proxy_sandbox::diagnose;

const HEIL: &str = "int main(void)\n{\n    return 0;\n}\n";
const ABSTURZ: &str = "#include <stddef.h>\n\nint main(void)\n{\n    \
                       volatile int *volatile p = NULL;\n    *p = 1;\n    return 0;\n}\n";
const ROT: &str =
    "#include <stdio.h>\n\nint main(void)\n{\n    printf(\"check failed: x == 1\\n\");\n    \
                   return 1;\n}\n";

/// Baut das Rezept der Tests mit diesen Testprogrammen und startet es: Exit-Code (`None`: Signal)
/// und Ausgabe.
fn lauf(tests: &[(&str, &str)]) -> (Option<i32>, String) {
    let t = tempfile::tempdir().expect("tempdir");
    let proj = gemeinsam::pruefaufbau::real(t.path()).join("rechner");
    let (p, _) = projekt::anlegen(&proj).expect("anlegen");
    let r = projekt::pruefplan(&p).rezepte[1].clone();
    let mut vorhanden: Vec<(String, Vec<u8>)> = ["src/beispiel.c", "src/beispiel.h"]
        .iter()
        .map(|n| ((*n).to_owned(), std::fs::read(proj.join(n)).expect("datei")))
        .collect();
    vorhanden.extend(
        tests
            .iter()
            .map(|(n, inhalt)| ((*n).to_owned(), inhalt.as_bytes().to_vec())),
    );
    let (dateien, quellen) = r.auswahl(&vorhanden).expect("auswahl");
    let bau = tempfile::tempdir().expect("bau");
    for (n, inhalt) in &dateien {
        let ziel = bau.path().join(n);
        std::fs::create_dir_all(ziel.parent().expect("ordner")).expect("mkdir");
        std::fs::write(ziel, inhalt).expect("datei");
    }
    let gcc = Command::new("gcc")
        .args(&r.optionen)
        .args(&quellen)
        .args(["-o", "alle"])
        .args(&r.link_optionen)
        .current_dir(bau.path())
        .output()
        .expect("gcc");
    assert!(gcc.status.success(), "{gcc:?}");
    let aus = Command::new(bau.path().join("alle"))
        .stdin(Stdio::null())
        .output()
        .expect("start");
    (
        aus.status.code(),
        String::from_utf8_lossy(&aus.stdout).into_owned(),
    )
}

#[test]
fn absturz_nennt_das_testprogramm() {
    let (code, aus) = lauf(&[
        ("tests/test_a.c", HEIL),
        ("tests/test_b.c", ABSTURZ),
        ("tests/test_c.c", HEIL),
    ]);
    assert_eq!(code, None, "ein Signal: {aus}");
    assert_eq!(
        aus,
        "[ RUN  ] tests/test_a.c\n[  OK  ] tests/test_a.c\n[ RUN  ] tests/test_b.c\n"
    );
    // Unter Windows meldet der Broker denselben Absturz als 0xC0000005
    assert_eq!(
        diagnose::test_kopf("The tests", 0xC000_0005, "normal", &aus),
        "The tests CRASHED in test 'tests/test_b.c' (access violation, exit 0xC0000005)"
    );
}

#[test]
fn fehlschlag_und_erfolg_wie_bisher() {
    let (code, aus) = lauf(&[("tests/test_a.c", HEIL), ("tests/test_b.c", ROT)]);
    assert_eq!(code, Some(1), "{aus}");
    assert!(aus.ends_with("check failed: x == 1\nFAILED: tests/test_b.c\n"));
    assert_eq!(
        diagnose::test_kopf("The tests", 1, "normal", &aus),
        "The tests failed (exit 1, normal)"
    );
    let b = diagnose::fehlschlag_bericht(&aus, 40);
    assert!(
        b.contains("| check failed: x == 1\n") && !b.contains("test_a.c"),
        "{b}"
    );
    let (code, aus) = lauf(&[("tests/test_a.c", HEIL), ("tests/test_b.c", HEIL)]);
    assert_eq!(code, Some(0), "{aus}");
    assert!(aus.ends_with("test programs passed: 2\n"), "{aus}");
}
