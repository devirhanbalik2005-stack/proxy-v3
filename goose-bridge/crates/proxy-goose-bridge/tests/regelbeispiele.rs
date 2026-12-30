//! CX-A (CX-02): Beispiele zu den Regeln, die der Proxy für einen Auftrag erzeugt
//! (`projekt::regeln`, `projekt::regeln_mit`). Geprüft wird die Wirkung jeder Regel; ihre Form prüft
//! schon `Policy::from_toml`. Nur Tests: Richtlinie, Regelformat und Vorlage bleiben, wie sie sind.
//!
//! Jede Regel braucht einen Fall, der sie trifft, und einen, der sie knapp verfehlt. Verglichen werden
//! die Wirkung und die Kennungen aller passenden Regeln, sonst fiele nicht auf, wenn eine andere Regel
//! zufällig dasselbe erlaubt. RB-1 bis RB-3 prüfen die Tabelle, RB-4 bis RB-6 sind Gegenproben.
//!
//! Die Regeln eines Projekts laufen auf jedem System mit Windows- und mit Posix-Pfaden. Die Bereiche
//! der Laufwerke bestimmt der Proxy aus dem laufenden Rechner; diese Fassung läuft deshalb mit den
//! Pfaden des Systems, in der CI also unter Windows, Linux und macOS.
//!
//! Hier entscheidet nur die Richtlinie. Die festen Sperren davor (`startwirkung`, `bereiche`, Phasen)
//! haben eigene Tests.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use proxy_goose_bridge::bereiche::{Bereiche, Eigentum, REGEL_GESPERRT};
use proxy_goose_bridge::projekt::{self, Projekt};
use proxy_policy::fs::{local_drives, FakeFs};
use proxy_policy::path::PathFlavor;
use proxy_policy::{Action, Category, Effect, Engine, Policy};
use proxy_tasks::{Principal, WriteAccess};
use Category::{Execute, Mcp, Network, Read, Write};
use Effect::{Allow, Deny};

const LESEWERKZEUGE: [&str; 10] = [
    "proxy_index__read",
    "proxy_index__search",
    "proxy_index__symbols",
    "proxy_index__includes",
    "proxy_index__callers",
    "proxy_index__artifact",
    "proxy_knowledge__find_function",
    "proxy_knowledge__describe",
    "proxy_knowledge__contract",
    "proxy_knowledge__check_usage",
];

/// Ein Beispiel zur Regel `regel`: Es trifft sie, wenn sie in `passend` steht, sonst verfehlt es sie
/// knapp.
struct Fall {
    regel: &'static str,
    aktion: Action,
    wirkung: Effect,
    /// Kennungen aller passenden Regeln, in der Reihenfolge der Datei.
    passend: Vec<&'static str>,
}

fn fall(
    regel: &'static str,
    (art, ziel, zustand): (Category, &str, &str),
    wirkung: Effect,
    passend: &[&'static str],
) -> Fall {
    let mut aktion = Action::new(Principal::Agent("coder".into()), art);
    aktion.task_state = Some(zustand.to_owned());
    match art {
        Read | Write => aktion.path = Some(ziel.to_owned()),
        Network => aktion.target = Some(ziel.to_owned()),
        _ => aktion.tool = Some(ziel.to_owned()),
    }
    Fall {
        regel,
        aktion,
        wirkung,
        passend: passend.to_vec(),
    }
}

/// `rel` (mit `/`) unter `ordner`, in der Schreibweise von `art`.
fn unter(art: PathFlavor, ordner: &str, rel: &str) -> String {
    match art {
        PathFlavor::Windows => format!("{ordner}\\{}", rel.replace('/', "\\")),
        PathFlavor::Posix => format!("{ordner}/{rel}"),
    }
}

/// Die Beispiele zu den Regeln der Projektvorlage für ein Projekt in `proj`. `ganz`: Schreiben im
/// ganzen Projekt (es liegt im Arbeitsordner), sonst nur in `app`, `src` und `tests`. `laufwerke`: Das
/// Laufwerk ist lesbar, `laufwerke-lesen` passt also auch im Projekt und daneben.
fn beispiele(art: PathFlavor, proj: &str, ganz: bool, laufwerke: bool) -> Vec<Fall> {
    let p = |rel: &str| unter(art, proj, rel);
    // Dazu passt beim Lesen immer auch `laufwerke-lesen`, wenn es die Regel gibt
    let lesen = |ids: &[&'static str]| {
        let mut v = ids.to_vec();
        if laufwerke {
            v.push("laufwerke-lesen");
        }
        v
    };
    let nachbar = format!("{proj}-2");
    let mut f = vec![
        fall(
            "projekt-lesen",
            (Read, &p("src/a.c"), "PLANNING"),
            Allow,
            &lesen(&["projekt-lesen"]),
        ),
        // Der Ordner selbst, wie ihn `tree` prüft
        fall(
            "projekt-lesen",
            (Read, proj, "RUNNING"),
            Allow,
            &lesen(&["projekt-lesen"]),
        ),
        fall(
            "projekt-lesen",
            (Read, &unter(art, &nachbar, "src/a.c"), "RUNNING"),
            if laufwerke { Allow } else { Deny },
            &lesen(&[]),
        ),
    ];
    for git in [
        ".git/config",
        "app/.git/config",
        "src/.git/config",
        "tests/.git/config",
    ] {
        f.push(fall(
            "git-gesperrt",
            (Read, &p(git), "RUNNING"),
            Deny,
            &lesen(&["projekt-lesen", "git-gesperrt"]),
        ));
        let schreiben: &[&str] = if ganz || git != ".git/config" {
            &["git-gesperrt", "quelltext-schreiben"]
        } else {
            &["git-gesperrt"]
        };
        f.push(fall(
            "git-gesperrt",
            (Write, &p(git), "RUNNING"),
            Deny,
            schreiben,
        ));
    }
    f.push(match art {
        // Unter Windows ist `.GIT` derselbe Ordner
        PathFlavor::Windows => fall(
            "git-gesperrt",
            (Read, &p(".GIT/config"), "RUNNING"),
            Deny,
            &lesen(&["projekt-lesen", "git-gesperrt"]),
        ),
        // Sonst ein anderer Name. Findet das Dateisystem ihn trotzdem (macOS), lehnt schon die
        // Prüfung der Schreibweise ab (`wirkung_auf`)
        PathFlavor::Posix => fall(
            "git-gesperrt",
            (Read, &p(".GIT/config"), "RUNNING"),
            Deny,
            &[],
        ),
    });
    f.push(fall(
        "git-gesperrt",
        (Read, &p(".gitignore"), "RUNNING"),
        Allow,
        &lesen(&["projekt-lesen"]),
    ));
    for o in projekt::ORDNER {
        f.push(fall(
            "quelltext-schreiben",
            (Write, &p(&format!("{o}/neu.c")), "RUNNING"),
            Allow,
            &["quelltext-schreiben"],
        ));
    }
    f.push(fall(
        "quelltext-schreiben",
        (Write, &p("src/a.c"), "PLANNING"),
        Deny,
        &[],
    ));
    for daneben in ["src-2/a.c", "NOTIZ.md"] {
        let (wirkung, passend): (_, &[&str]) = if ganz {
            (Allow, &["quelltext-schreiben"])
        } else {
            (Deny, &[])
        };
        f.push(fall(
            "quelltext-schreiben",
            (Write, &p(daneben), "RUNNING"),
            wirkung,
            passend,
        ));
    }
    f.push(fall(
        "quelltext-schreiben",
        (Write, &unter(art, &nachbar, "src/a.c"), "RUNNING"),
        Deny,
        &[],
    ));

    // Regel, Werkzeuge, Zustand zum Treffen, daneben: Art, Name, Zustand
    type Zeile<'a> = (
        &'static str,
        &'a [&'a str],
        &'a str,
        (Category, &'a str, &'a str),
    );
    let werkzeuge: [Zeile; 7] = [
        (
            "dateiwerkzeuge",
            &["write", "edit", "tree"],
            "RUNNING",
            (Mcp, "shell", "RUNNING"),
        ),
        (
            "eigene-dateien-loeschen",
            &["proxy_files__delete"],
            "RUNNING",
            (Mcp, "proxy_files__delete", "PLANNING"),
        ),
        (
            "pruefen",
            &["proxy_verify__build"],
            "RUNNING",
            (Mcp, "proxy_verify__run", "RUNNING"),
        ),
        (
            "programm-starten",
            &["proxy_verify__start"],
            "RUNNING",
            (Mcp, "proxy_verify__start", "PLANNING"),
        ),
        (
            "plan-einreichen",
            &["proxy_plan__submit_plan"],
            "PLANNING",
            (Mcp, "proxy_plan__submit_plan", "RUNNING"),
        ),
        (
            "neuen-plan-verlangen",
            &["proxy_plan__request_replan"],
            "RUNNING",
            (Mcp, "proxy_plan__request_replan", "PLANNING"),
        ),
        (
            "lesewerkzeuge",
            &LESEWERKZEUGE,
            "PLANNING",
            (Mcp, "proxy_knowledge__memory", "RUNNING"),
        ),
    ];
    for (regel, namen, zustand, daneben) in werkzeuge {
        for n in namen {
            f.push(fall(regel, (Mcp, n, zustand), Allow, &[regel]));
        }
        f.push(fall(regel, daneben, Deny, &[]));
    }
    // Gleicher Name, andere Art: Ein Befehl ist kein Werkzeug. Und ohne Regel kein Netz.
    f.push(fall(
        "dateiwerkzeuge",
        (Execute, "write", "RUNNING"),
        Deny,
        &[],
    ));
    f.push(fall(
        "dateiwerkzeuge",
        (Network, "localhost:80", "RUNNING"),
        Deny,
        &[],
    ));
    f
}

/// Entscheidung der Richtlinie: Wirkung und alle passenden Regeln. Unter Posix liegt `.git` auf der
/// Platte, wer `.GIT` schreibt, trifft es auf einem Dateisystem ohne Groß- und Kleinschreibung.
fn wirkung_auf(text: &str, art: PathFlavor, proj: &str, f: &Fall) -> (Effect, Vec<String>) {
    let policy = Policy::from_toml(text, art).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let fs = FakeFs {
        misspelled: match art {
            PathFlavor::Posix => vec![unter(art, proj, ".GIT")],
            PathFlavor::Windows => Vec::new(),
        },
        ..FakeFs::default()
    };
    let d = Engine::new(policy, fs).evaluate(&f.aktion);
    (d.effect, d.matched_rules)
}

/// Eine Fassung der Regeln mit ihren Beispielen.
struct Fassung {
    name: String,
    art: PathFlavor,
    proj: String,
    text: String,
    faelle: Vec<Fall>,
}

impl Fassung {
    /// Beispiele, die nicht herauskommen wie erwartet, wenn `text` die Regeln sind.
    fn abweichungen(&self, text: &str) -> Vec<String> {
        self.faelle
            .iter()
            .filter_map(|f| {
                let (wirkung, passend) = wirkung_auf(text, self.art, &self.proj, f);
                (wirkung != f.wirkung || passend != f.passend).then(|| {
                    format!(
                        "{}, {}: {:?}\n  erwartet {:?} {:?}\n  ist      {wirkung:?} {passend:?}",
                        self.name, f.regel, f.aktion, f.wirkung, f.passend
                    )
                })
            })
            .collect()
    }

    /// Regeln in `text` ohne Beispiel, das trifft, oder ohne eines, das knapp verfehlt.
    fn ohne_beispiel(&self, text: &str) -> Vec<String> {
        let policy = Policy::from_toml(text, self.art).expect("regeln");
        policy
            .rules()
            .iter()
            .flat_map(|r| {
                [true, false].into_iter().filter_map(|trifft| {
                    let da = self
                        .faelle
                        .iter()
                        .any(|f| f.regel == r.id && f.passend.contains(&r.id.as_str()) == trifft);
                    (!da).then(|| {
                        let was = if trifft { "trifft" } else { "verfehlt knapp" };
                        format!("{}: kein Beispiel {was} {}", self.name, r.id)
                    })
                })
            })
            .collect()
    }
}

fn projekt_in(ordner: &str, arbeitsbereich: Option<&str>) -> Projekt {
    Projekt {
        ordner: PathBuf::from(ordner),
        name: "projekt".into(),
        arbeitsbereich: arbeitsbereich.map(PathBuf::from),
        laufwerk: false,
    }
}

/// Ohne Zugriff auf die Laufwerke: beide Pfadarten, mit und ohne Arbeitsordner.
fn fassungen_projekt() -> Vec<Fassung> {
    let mut aus = Vec::new();
    for (art, arbeit) in [
        (PathFlavor::Windows, r"E:\work"),
        (PathFlavor::Posix, "/work"),
    ] {
        let proj = unter(art, arbeit, "projekt");
        for ganz in [true, false] {
            let mut text = projekt::regeln(&projekt_in(&proj, ganz.then_some(arbeit)));
            // Der Proxy setzt das Trennzeichen des laufenden Systems ein. Windows liest beide, für
            // Posix-Pfade unter Windows muss es hier `/` werden.
            if art == PathFlavor::Posix {
                text = text.replace('\\', "/");
            }
            aus.push(Fassung {
                name: format!("{art:?}, Arbeitsordner {ganz}"),
                faelle: beispiele(art, &proj, ganz, false),
                art,
                proj: proj.clone(),
                text,
            });
        }
    }
    aus
}

/// Mit Zugriff auf die Laufwerke, einem gesperrten Ordner und einer Zustimmung. Die Ordner gibt es
/// nicht; das Laufwerk unter Windows ist ein echtes.
fn fassung_laufwerke() -> Fassung {
    let art = PathFlavor::native();
    let wurzel = match art {
        PathFlavor::Windows => {
            let l = local_drives();
            let l = l.first().expect("ein lokales Laufwerk");
            format!("{l}proxy-regelbeispiele")
        }
        PathFlavor::Posix => "/proxy-regelbeispiele".to_owned(),
    };
    let arbeit = unter(art, &wurzel, "arbeit");
    let a = |rel: &str| unter(art, &arbeit, rel);
    let proj = a("projekt");
    let bereiche = Bereiche::ermitteln(
        Path::new(&unter(art, &wurzel, "proxy/proxy-goose.exe")),
        Path::new(&arbeit),
        &Eigentum {
            gesperrt: vec![PathBuf::from(a("privat"))],
            ..Eigentum::default()
        },
    )
    .expect("bereiche");
    let mut p = projekt_in(&proj, Some(&arbeit));
    p.laufwerk = true;
    let text = projekt::regeln_mit(
        &p,
        &bereiche,
        &[WriteAccess {
            path: a("anderes"),
            folder: true,
        }],
    );
    let mut faelle = beispiele(art, &proj, true, true);
    faelle.extend([
        fall(
            "laufwerke-lesen",
            (Read, &a("anderes/a.c"), "PLANNING"),
            Allow,
            &["laufwerke-lesen"],
        ),
        // Lesen heißt nicht schreiben
        fall(
            "laufwerke-lesen",
            (Write, &a("fremd/a.c"), "RUNNING"),
            Deny,
            &[],
        ),
        fall(
            REGEL_GESPERRT,
            (Read, &a("privat/a.c"), "RUNNING"),
            Deny,
            &["laufwerke-lesen", REGEL_GESPERRT],
        ),
        fall(
            REGEL_GESPERRT,
            (Write, &a("privat/a.c"), "RUNNING"),
            Deny,
            &[REGEL_GESPERRT],
        ),
        fall(
            REGEL_GESPERRT,
            (Read, &a("privat-2/a.c"), "RUNNING"),
            Allow,
            &["laufwerke-lesen"],
        ),
        fall(
            "freigabe-1",
            (Write, &a("anderes/neu/a.c"), "RUNNING"),
            Allow,
            &["freigabe-1"],
        ),
        fall(
            "freigabe-1",
            (Write, &a("anderes-2/a.c"), "RUNNING"),
            Deny,
            &[],
        ),
        fall(
            "freigabe-1",
            (Write, &a("anderes/a.c"), "PLANNING"),
            Deny,
            &[],
        ),
    ]);
    // Außerhalb der lesbaren Bereiche: ein Laufwerk, das es nicht gibt, oder der Nachbar des
    // Arbeitsordners
    let fremd = match art {
        PathFlavor::Windows => {
            let da = local_drives();
            ('A'..='Z')
                .map(|b| format!("{b}:\\"))
                .find(|l| !da.contains(l))
                .map(|l| format!("{l}a.c"))
        }
        PathFlavor::Posix => Some(format!("{arbeit}-2/a.c")),
    };
    faelle.push(fall(
        "laufwerke-lesen",
        (Read, &fremd.expect("freier Buchstabe"), "RUNNING"),
        Deny,
        &[],
    ));
    Fassung {
        name: "mit Laufwerken".into(),
        art,
        proj,
        text,
        faelle,
    }
}

fn alle_fassungen() -> Vec<Fassung> {
    let mut f = fassungen_projekt();
    f.push(fassung_laufwerke());
    f
}

/// `text` je einmal ohne eine seiner Regeln, mit der Kennung der entfernten Regel.
fn je_ohne_eine(text: &str, art: PathFlavor) -> Vec<(String, String)> {
    const KOPF: &str = "[[rule]]";
    let teile: Vec<&str> = text.split(KOPF).collect();
    let ids: Vec<String> = Policy::from_toml(text, art)
        .expect("regeln")
        .rules()
        .iter()
        .map(|r| r.id.clone())
        .collect();
    assert_eq!(teile.len(), ids.len() + 1, "eine Regel je {KOPF}");
    ids.into_iter()
        .enumerate()
        .map(|(i, id)| {
            let mut rest = teile.clone();
            rest.remove(i + 1);
            let neu = rest.join(KOPF);
            let p = Policy::from_toml(&neu, art).expect("regeln ohne eine");
            assert!(p.rules().iter().all(|r| r.id != id), "{id} ist noch da");
            assert_eq!(p.rules().len(), teile.len() - 2);
            (id, neu)
        })
        .collect()
}

/// RB-1: Jedes Beispiel kommt in jeder Fassung heraus wie erwartet.
#[test]
fn rb_1_jedes_beispiel_wirkt_wie_erwartet() {
    let ab: Vec<String> = alle_fassungen()
        .iter()
        .flat_map(|f| f.abweichungen(&f.text))
        .collect();
    assert!(ab.is_empty(), "{}", ab.join("\n"));
}

/// RB-2: Jede Regel hat ein Beispiel, das trifft, und eines, das knapp verfehlt. Wer eine Regel
/// ergänzt, ergänzt auch ihre Beispiele.
#[test]
fn rb_2_jede_regel_hat_beispiele() {
    let fehlt: Vec<String> = alle_fassungen()
        .iter()
        .flat_map(|f| f.ohne_beispiel(&f.text))
        .collect();
    assert!(fehlt.is_empty(), "{}", fehlt.join("\n"));
}

/// RB-3: Die Vorlage hat ihre zehn Regeln, mit Laufwerken kommen die beiden festen und je Zustimmung
/// eine dazu.
#[test]
fn rb_3_bestand_der_regeln() {
    let zahl = |f: &Fassung| {
        Policy::from_toml(&f.text, f.art)
            .expect("regeln")
            .rules()
            .len()
    };
    for f in fassungen_projekt() {
        assert_eq!(zahl(&f), 10, "{}", f.name);
    }
    assert_eq!(zahl(&fassung_laufwerke()), 13);
}

/// RB-4, Gegenprobe: Fehlt eine Regel, kippt mindestens ein Beispiel, das von ihr handelt.
#[test]
fn rb_4_jede_entfernte_regel_faellt_auf() {
    for f in alle_fassungen() {
        let mut geprueft = BTreeSet::new();
        for (id, text) in je_ohne_eine(&f.text, f.art) {
            let gekippt = f
                .faelle
                .iter()
                .filter(|x| x.regel == id)
                .filter(|x| {
                    let (w, p) = wirkung_auf(&text, f.art, &f.proj, x);
                    w != x.wirkung || p != x.passend
                })
                .count();
            assert!(gekippt > 0, "{}: ohne {id} fällt nichts auf", f.name);
            geprueft.insert(id);
        }
        println!("{}: {} Regeln einzeln entfernt", f.name, geprueft.len());
    }
}

/// RB-5, Gegenprobe: Eine neue Regel ohne Beispiele fällt auf.
#[test]
fn rb_5_neue_regel_ohne_beispiel_faellt_auf() {
    for f in alle_fassungen() {
        let text = format!(
            "{}\n[[rule]]\nid = \"neu\"\neffect = \"allow\"\ncategories = [\"mcp\"]\ntools = \
             [\"neues_werkzeug\"]\n",
            f.text
        );
        assert_eq!(f.ohne_beispiel(&text).len(), 2, "{}", f.name);
    }
}

/// RB-6, Gegenprobe: Gelockerte Bedingungen fallen auf (Zustand, Werkzeugliste, Ordner, Wirkung).
#[test]
fn rb_6_gelockerte_regeln_fallen_auf() {
    for f in alle_fassungen() {
        for (alt, neu) in [
            ("task_states = [\"RUNNING\"]\n", ""),
            ("task_states = [\"PLANNING\"]\n", ""),
            ("tools = [\"write\", \"edit\", \"tree\"]\n", ""),
            ("tools = [\"proxy_verify__build\"]\n", ""),
            ("effect = \"deny\"", "effect = \"allow\""),
        ] {
            // Jede Stelle für sich
            let stellen: Vec<usize> = f.text.match_indices(alt).map(|(i, _)| i).collect();
            assert!(!stellen.is_empty(), "{}: {alt:?} fehlt", f.name);
            for i in stellen {
                let text = format!("{}{neu}{}", &f.text[..i], &f.text[i + alt.len()..]);
                assert!(
                    !f.abweichungen(&text).is_empty(),
                    "{}: {alt:?} an Stelle {i} gelockert, nichts fällt auf",
                    f.name
                );
            }
        }
    }
}
