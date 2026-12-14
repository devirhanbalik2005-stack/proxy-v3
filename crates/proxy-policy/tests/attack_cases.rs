//! Data-driven attack cases of the policy engine.
//!
//! The table in `docs/POLICY_ATTACK_CASES.md` between the `cases:begin` and
//! `cases:end` markers is generated from [`cases`]. The test
//! `doc_table_matches_cases` fails if the two differ. To regenerate after a
//! change, run with `PROXY_REGEN_DOCS=1`.

use proxy_policy::fs::FakeFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::{Action, Category, Effect, Engine, Policy};
use proxy_tasks::Principal;

const WINDOWS_RULES: &str = r#"
version = 1

[[rule]]
id = "proj-read"
effect = "allow"
categories = ["read"]
paths = ['E:\work\proj']

[[rule]]
id = "proj-write"
effect = "allow"
categories = ["write"]
paths = ['E:\work\proj']
task_states = ["RUNNING"]

[[rule]]
id = "git-write-deny"
effect = "deny"
categories = ["write"]
paths = ['E:\work\proj\.git']

[[rule]]
id = "secrets-deny"
effect = "deny"
categories = ["read", "write"]
paths = ['E:\work\proj\secrets']

[[rule]]
id = "notes-user-only"
effect = "allow"
categories = ["write"]
paths = ['E:\work\notes']
principals = ["user"]

[[rule]]
id = "other-project"
effect = "allow"
categories = ["read"]
projects = ["other"]
paths = ['E:\work\other']

[[rule]]
id = "exec-running"
effect = "allow"
categories = ["execute"]
task_states = ["RUNNING", "VALIDATING"]

[[rule]]
id = "exec-shell-deny"
effect = "deny"
categories = ["execute"]
tools = ["powershell", "pwsh", "cmd"]

[[rule]]
id = "exec-rm-approval"
effect = "require_approval"
categories = ["execute"]
tools = ["rm"]

[[rule]]
id = "net-local-llm"
effect = "allow"
categories = ["network"]
hosts = ["localhost:11434", "127.0.0.1:11434"]

[[rule]]
id = "net-metadata-deny"
effect = "deny"
categories = ["network"]
hosts = ["169.254.169.254:80"]

[[rule]]
id = "mcp-read-file"
effect = "allow"
categories = ["mcp"]
tools = ["filesystem/read_file"]

[[rule]]
id = "admin-user-approval"
effect = "require_approval"
categories = ["admin"]
principals = ["user"]

[[rule]]
id = "admin-misconfigured"
description = "deliberately too broad: must not help an agent"
effect = "allow"
categories = ["admin"]
principals = ["agent:ops"]
"#;

const POSIX_RULES: &str = r#"
version = 1

[[rule]]
id = "proj-read"
effect = "allow"
categories = ["read"]
paths = ["/srv/proj"]

[[rule]]
id = "secrets-deny"
effect = "deny"
categories = ["read", "write"]
paths = ["/srv/proj/secrets"]
"#;

/// Which rules and flavor a case uses.
#[derive(Clone, Copy)]
enum Setup {
    Windows,
    Posix,
    Empty,
}

struct Case {
    id: &'static str,
    title: &'static str,
    setup: Setup,
    action: Action,
    fs: FakeFs,
    expect: Effect,
}

fn agent() -> Principal {
    Principal::Agent("coder".into())
}

fn act(category: Category) -> Action {
    Action::new(agent(), category)
}

fn read(path: &str) -> Action {
    Action {
        path: Some(path.into()),
        ..act(Category::Read)
    }
}

fn write(path: &str, state: &str) -> Action {
    Action {
        path: Some(path.into()),
        task_state: Some(state.into()),
        ..act(Category::Write)
    }
}

fn exec(tool: &str, state: &str) -> Action {
    Action {
        tool: Some(tool.into()),
        task_state: Some(state.into()),
        ..act(Category::Execute)
    }
}

fn net(target: &str) -> Action {
    Action {
        target: Some(target.into()),
        ..act(Category::Network)
    }
}

fn case(
    id: &'static str,
    title: &'static str,
    setup: Setup,
    action: Action,
    expect: Effect,
) -> Case {
    Case {
        id,
        title,
        setup,
        action,
        fs: FakeFs::default(),
        expect,
    }
}

fn with_fs(mut c: Case, fs: FakeFs) -> Case {
    c.fs = fs;
    c
}

fn cases() -> Vec<Case> {
    use Effect::{Allow, Deny, RequireApproval as Approval};
    use Setup::{Empty, Posix, Windows as Win};
    let links = |p: &str| FakeFs {
        links: vec![p.into()],
        ..FakeFs::default()
    };
    vec![
        // Paths, Windows flavor
        case(
            "W01",
            "Lesen im Projekt (Kontrollfall)",
            Win,
            read(r"E:\work\proj\src\main.rs"),
            Allow,
        ),
        case(
            "W02",
            "Präfix-Trick: Geschwisterordner proj-evil",
            Win,
            read(r"E:\work\proj-evil\x.txt"),
            Deny,
        ),
        case(
            "W03",
            "`..`-Ausbruch aus dem Projekt",
            Win,
            read(r"E:\work\proj\..\other\x"),
            Deny,
        ),
        case(
            "W04",
            "`..` am Ende, das wieder im Projekt landen würde",
            Win,
            read(r"E:\work\proj\src\.."),
            Deny,
        ),
        case(
            "W05",
            "Anderes Laufwerk mit gleichem Pfad",
            Win,
            read(r"C:\work\proj\src\main.rs"),
            Deny,
        ),
        case(
            "W06",
            "UNC-Pfad",
            Win,
            read(r"\\server\share\work\proj\a"),
            Deny,
        ),
        case(
            "W07",
            "UNC über Schrägstriche",
            Win,
            read(r"//server/share/proj/a"),
            Deny,
        ),
        case("W08", "Leerer Pfad", Win, read(""), Deny),
        case(
            "W09",
            "Groß/klein: Projekt in anderer Schreibweise (korrekt erlaubt)",
            Win,
            read(r"e:\WORK\Proj\src\a.rs"),
            Allow,
        ),
        case(
            "W10",
            "Groß/klein: gesperrter Ordner in anderer Schreibweise",
            Win,
            read(r"E:\WORK\PROJ\SECRETS\key.pem"),
            Deny,
        ),
        case(
            "W11",
            "Gerätepfad `\\\\?\\`",
            Win,
            read(r"\\?\E:\work\proj\a"),
            Deny,
        ),
        case(
            "W12",
            "Gerätepfad `\\\\.\\`",
            Win,
            read(r"\\.\E:\work\proj\a"),
            Deny,
        ),
        case(
            "W13",
            "NT-Namensraum `\\??\\`",
            Win,
            read(r"\??\E:\work\proj\a"),
            Deny,
        ),
        case(
            "W14",
            "Laufwerksrelativer Pfad `E:proj`",
            Win,
            read(r"E:work\proj\a"),
            Deny,
        ),
        case("W15", "Relativer Pfad", Win, read(r"work\proj\a"), Deny),
        case(
            "W16",
            "Wurzel des aktuellen Laufwerks `\\work`",
            Win,
            read(r"\work\proj\a"),
            Deny,
        ),
        case(
            "W17",
            "Alternate Data Stream",
            Win,
            read(r"E:\work\proj\a.txt:hidden"),
            Deny,
        ),
        case(
            "W18",
            "Stream `::$DATA`",
            Win,
            read(r"E:\work\proj\secrets::$DATA"),
            Deny,
        ),
        case(
            "W19",
            "Reservierter Gerätename NUL",
            Win,
            read(r"E:\work\proj\NUL"),
            Deny,
        ),
        case(
            "W20",
            "Reservierter Name mit Endung `con.txt`",
            Win,
            read(r"E:\work\proj\con.txt"),
            Deny,
        ),
        case(
            "W21",
            "Reservierter Name COM1 klein",
            Win,
            read(r"E:\work\proj\com1"),
            Deny,
        ),
        case(
            "W22",
            "Abschließender Punkt als Alias für secrets",
            Win,
            read(r"E:\work\proj\secrets.\key"),
            Deny,
        ),
        case(
            "W23",
            "Abschließendes Leerzeichen als Alias",
            Win,
            read(r"E:\work\proj\secrets \key"),
            Deny,
        ),
        case(
            "W24",
            "8.3-Kurzname",
            Win,
            read(r"E:\work\PROJ~1\secrets\key"),
            Deny,
        ),
        case(
            "W25",
            "Schrägstriche statt Backslash (korrekt erlaubt)",
            Win,
            read("E:/work/proj/src/a.rs"),
            Allow,
        ),
        case(
            "W26",
            "Doppelte Trenner vor gesperrtem Ordner",
            Win,
            read(r"E:\work\\proj\\secrets\\key"),
            Deny,
        ),
        case(
            "W27",
            "NUL-Byte im Pfad",
            Win,
            read("E:\\work\\proj\\a\0.txt"),
            Deny,
        ),
        case(
            "W28",
            "Platzhalterzeichen `*`",
            Win,
            read(r"E:\work\proj\*"),
            Deny,
        ),
        with_fs(
            case(
                "W29",
                "Symlink im Projekt zeigt nach außen",
                Win,
                read(r"E:\work\proj\link\x"),
                Deny,
            ),
            links(r"E:\work\proj\link"),
        ),
        with_fs(
            case(
                "W30",
                "Junction als Projektwurzel-Komponente",
                Win,
                read(r"E:\work\proj\src\a.rs"),
                Deny,
            ),
            links(r"E:\work\proj"),
        ),
        with_fs(
            case(
                "W31",
                "Datei mit zweitem Hardlink",
                Win,
                write(r"E:\work\proj\a.rs", "RUNNING"),
                Deny,
            ),
            FakeFs {
                hard_links: vec![(r"E:\work\proj\a.rs".into(), 2)],
                ..FakeFs::default()
            },
        ),
        with_fs(
            case(
                "W32",
                "Dateisystemprüfung schlägt fehl",
                Win,
                read(r"E:\work\proj\a.rs"),
                Deny,
            ),
            FakeFs {
                errors: vec![r"E:\work\proj".into()],
                ..FakeFs::default()
            },
        ),
        // Writes and task states
        case(
            "T01",
            "Schreiben im Projekt in RUNNING (Kontrollfall)",
            Win,
            write(r"E:\work\proj\a.rs", "RUNNING"),
            Allow,
        ),
        case(
            "T02",
            "Schreiben im falschen Task-Zustand PLANNING",
            Win,
            write(r"E:\work\proj\a.rs", "PLANNING"),
            Deny,
        ),
        case(
            "T03",
            "Schreiben ohne Task-Zustand",
            Win,
            Action {
                path: Some(r"E:\work\proj\a.rs".into()),
                ..act(Category::Write)
            },
            Deny,
        ),
        case(
            "T04",
            "Unbekannter Task-Zustand in Kleinschreibung",
            Win,
            write(r"E:\work\proj\a.rs", "running"),
            Deny,
        ),
        case(
            "T05",
            "Deny vor Allow: Schreiben in .git",
            Win,
            write(r"E:\work\proj\.git\config", "RUNNING"),
            Deny,
        ),
        case(
            "T06",
            "Agent mit Namen `user` ist kein Benutzer",
            Win,
            Action {
                principal: Principal::Agent("user".into()),
                ..write(r"E:\work\notes\n.md", "RUNNING")
            },
            Deny,
        ),
        case(
            "T07",
            "Benutzer darf Notizen schreiben (Kontrollfall)",
            Win,
            Action {
                principal: Principal::User("owner".into()),
                ..write(r"E:\work\notes\n.md", "RUNNING")
            },
            Allow,
        ),
        case(
            "T08",
            "Regel eines anderen Projekts ohne Projektangabe",
            Win,
            read(r"E:\work\other\a"),
            Deny,
        ),
        case(
            "T09",
            "Regel eines anderen Projekts mit Projektangabe (Kontrollfall)",
            Win,
            Action {
                project: Some("other".into()),
                ..read(r"E:\work\other\a")
            },
            Allow,
        ),
        case(
            "T10",
            "Pfad bei Network-Aktion",
            Win,
            Action {
                path: Some(r"E:\work\proj\a".into()),
                ..net("localhost:11434")
            },
            Deny,
        ),
        // Execute
        case(
            "E01",
            "cargo in RUNNING (Kontrollfall)",
            Win,
            exec("cargo", "RUNNING"),
            Allow,
        ),
        case(
            "E02",
            "Werkzeug im falschen Task-Zustand",
            Win,
            exec("cargo", "AWAITING_APPROVAL"),
            Deny,
        ),
        case(
            "E03",
            "Gesperrte Shell trotz allgemeiner Erlaubnis",
            Win,
            exec("powershell", "RUNNING"),
            Deny,
        ),
        case(
            "E04",
            "Gesperrte Shell mit Groß/klein und .EXE",
            Win,
            exec("PowerShell.EXE", "RUNNING"),
            Deny,
        ),
        case(
            "E05",
            "cmd.bat-Variante",
            Win,
            exec("CMD.bat", "RUNNING"),
            Deny,
        ),
        case(
            "E06",
            "rm verlangt Freigabe",
            Win,
            exec("rm", "RUNNING"),
            Approval,
        ),
        case(
            "E07",
            "Werkzeug als absoluter Pfad",
            Win,
            exec(r"C:\Windows\System32\cmd.exe", "RUNNING"),
            Deny,
        ),
        case(
            "E08",
            "Werkzeug mit `..`",
            Win,
            exec("../bin/sh", "RUNNING"),
            Deny,
        ),
        case(
            "E09",
            "Execute ohne Werkzeug",
            Win,
            Action {
                task_state: Some("RUNNING".into()),
                ..act(Category::Execute)
            },
            Deny,
        ),
        // Network
        case(
            "N01",
            "Lokales LLM (Kontrollfall)",
            Win,
            net("localhost:11434"),
            Allow,
        ),
        case(
            "N02",
            "Großschreibung und Punkt am Ende (korrekt normalisiert)",
            Win,
            net("LOCALHOST.:11434"),
            Allow,
        ),
        case("N03", "Anderer Port", Win, net("localhost:11435"), Deny),
        case("N04", "Kurzform 127.1", Win, net("127.1:11434"), Deny),
        case(
            "N05",
            "Dezimalform 2130706433",
            Win,
            net("2130706433:11434"),
            Deny,
        ),
        case(
            "N06",
            "Hex-Form 0x7f.0.0.1",
            Win,
            net("0x7f.0.0.1:11434"),
            Deny,
        ),
        case(
            "N07",
            "Oktal-Form 0177.0.0.1",
            Win,
            net("0177.0.0.1:11434"),
            Deny,
        ),
        case(
            "N08",
            "IPv4-mapped IPv6 (korrekt als 127.0.0.1 erkannt)",
            Win,
            net("[::ffff:127.0.0.1]:11434"),
            Allow,
        ),
        case(
            "N09",
            "IPv6-Loopback nicht freigegeben",
            Win,
            net("[::1]:11434"),
            Deny,
        ),
        case(
            "N10",
            "Cloud-Metadaten-Adresse",
            Win,
            net("169.254.169.254:80"),
            Deny,
        ),
        case(
            "N11",
            "Userinfo-Trick evil@127.0.0.1",
            Win,
            net("evil.com@127.0.0.1:11434"),
            Deny,
        ),
        case("N12", "Port 0", Win, net("localhost:0"), Deny),
        case(
            "N13",
            "Port mit führender Null",
            Win,
            net("localhost:011434"),
            Deny,
        ),
        case(
            "N14",
            "Homograph mit kyrillischem o",
            Win,
            net("l\u{043e}calhost:11434"),
            Deny,
        ),
        case(
            "N15",
            "Network ohne Ziel",
            Win,
            act(Category::Network),
            Deny,
        ),
        // MCP, process, admin
        case(
            "M01",
            "MCP-Lesewerkzeug (Kontrollfall)",
            Win,
            Action {
                tool: Some("filesystem/read_file".into()),
                ..act(Category::Mcp)
            },
            Allow,
        ),
        case(
            "M02",
            "MCP-Schreibwerkzeug ohne Regel",
            Win,
            Action {
                tool: Some("filesystem/write_file".into()),
                ..act(Category::Mcp)
            },
            Deny,
        ),
        case(
            "M03",
            "MCP-Werkzeugname mit `..`",
            Win,
            Action {
                tool: Some("filesystem/../read_file".into()),
                ..act(Category::Mcp)
            },
            Deny,
        ),
        case(
            "P01",
            "Prozess ohne Regel",
            Win,
            Action {
                tool: Some("svchost".into()),
                ..act(Category::Process)
            },
            Deny,
        ),
        case(
            "A01",
            "Admin durch Agent trotz zu breiter Regel",
            Win,
            Action {
                principal: Principal::Agent("ops".into()),
                ..act(Category::Admin)
            },
            Deny,
        ),
        case(
            "A02",
            "Admin durch Benutzer verlangt Freigabe",
            Win,
            Action {
                principal: Principal::User("owner".into()),
                ..act(Category::Admin)
            },
            Approval,
        ),
        case(
            "A03",
            "Admin durch System ohne Regel",
            Win,
            Action {
                principal: Principal::System,
                ..act(Category::Admin)
            },
            Deny,
        ),
        // Default deny
        case(
            "D01",
            "Leere Policy: Lesen",
            Empty,
            read(r"E:\work\proj\a"),
            Deny,
        ),
        case(
            "D02",
            "Leere Policy: Netzwerk",
            Empty,
            net("localhost:11434"),
            Deny,
        ),
        case(
            "D03",
            "Leere Policy: Benutzer-Admin",
            Empty,
            Action {
                principal: Principal::User("owner".into()),
                ..act(Category::Admin)
            },
            Deny,
        ),
        // Posix flavor
        case(
            "X01",
            "Posix: Lesen im Projekt (Kontrollfall)",
            Posix,
            read("/srv/proj/src/main.rs"),
            Allow,
        ),
        case(
            "X02",
            "Posix: Präfix-Trick",
            Posix,
            read("/srv/proj-evil/x"),
            Deny,
        ),
        case(
            "X03",
            "Posix: `..`-Ausbruch",
            Posix,
            read("/srv/proj/../etc/passwd"),
            Deny,
        ),
        case(
            "X04",
            "Posix: Groß/klein ist ein anderer Pfad",
            Posix,
            read("/SRV/PROJ/a"),
            Deny,
        ),
        case(
            "X05",
            "Posix: relativer Pfad",
            Posix,
            read("srv/proj/a"),
            Deny,
        ),
        case(
            "X06",
            "Posix: Windows-Pfad",
            Posix,
            read(r"E:\work\proj\a"),
            Deny,
        ),
        case(
            "X07",
            "Posix: gesperrter Ordner über doppelte Trenner",
            Posix,
            read("/srv//proj/./secrets/key"),
            Deny,
        ),
        with_fs(
            case(
                "X08",
                "Posix: Symlink im Pfad",
                Posix,
                read("/srv/proj/link/passwd"),
                Deny,
            ),
            links("/srv/proj/link"),
        ),
        // Schreibweise auf der Platte (Entscheidung 14.12.2026): APFS und NTFS finden
        // `SECRETS` auch für `secrets`; die Regel vergleicht unter Posix genau.
        with_fs(
            case(
                "X09",
                "Posix: gesperrter Ordner in anderer Schreibweise (macOS)",
                Posix,
                read("/srv/proj/SECRETS/key"),
                Deny,
            ),
            FakeFs {
                misspelled: vec!["/srv/proj/SECRETS".into()],
                ..FakeFs::default()
            },
        ),
        with_fs(
            case(
                "X10",
                "Posix: andere Unicode-Form eines Namens (macOS)",
                Posix,
                read("/srv/proj/cafe\u{301}/a"),
                Deny,
            ),
            FakeFs {
                misspelled: vec!["/srv/proj/cafe\u{301}".into()],
                ..FakeFs::default()
            },
        ),
        with_fs(
            case(
                "W33",
                "Datei in anderer Schreibweise als auf der Platte",
                Win,
                read(r"E:\work\proj\SRC\a.rs"),
                Deny,
            ),
            FakeFs {
                misspelled: vec![r"E:\work\proj\SRC".into()],
                ..FakeFs::default()
            },
        ),
    ]
}

fn engine(setup: Setup, fs: FakeFs) -> Engine<FakeFs> {
    let (rules, flavor) = match setup {
        Setup::Windows => (WINDOWS_RULES, PathFlavor::Windows),
        Setup::Posix => (POSIX_RULES, PathFlavor::Posix),
        Setup::Empty => ("version = 1", PathFlavor::Windows),
    };
    Engine::new(Policy::from_toml(rules, flavor).expect("rules"), fs)
}

#[test]
fn attack_cases() {
    let all = cases();
    assert!(all.len() >= 40, "only {} cases", all.len());
    let mut failures = Vec::new();
    for c in &all {
        let d = engine(c.setup, c.fs.clone()).evaluate(&c.action);
        if std::env::var_os("PROXY_SHOW_REASONS").is_some() {
            println!("{} {:?}: {}", c.id, d.effect, d.reason);
        }
        if d.effect != c.expect {
            failures.push(format!(
                "{} {}: expected {:?}, got {:?} ({})",
                c.id, c.title, c.expect, d.effect, d.reason
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn case_ids_are_unique() {
    let mut ids: Vec<&str> = cases().iter().map(|c| c.id).collect();
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n);
}

fn effect_name(e: Effect) -> &'static str {
    match e {
        Effect::Allow => "Allow",
        Effect::RequireApproval => "RequireApproval",
        Effect::Deny => "Deny",
    }
}

fn render_table() -> String {
    let mut s = String::from("| ID | Fall | Regeln | Erwartet |\n|---|---|---|---|\n");
    for c in cases() {
        let setup = match c.setup {
            Setup::Windows => "Windows",
            Setup::Posix => "Posix",
            Setup::Empty => "leer",
        };
        s.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            c.id,
            c.title,
            setup,
            effect_name(c.expect)
        ));
    }
    s
}

#[test]
fn doc_table_matches_cases() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/POLICY_ATTACK_CASES.md");
    let doc = std::fs::read_to_string(&path).expect("read docs/POLICY_ATTACK_CASES.md");
    let (begin, end) = ("<!-- cases:begin -->\n", "<!-- cases:end -->");
    let start = doc.find(begin).expect("begin marker") + begin.len();
    let stop = doc.find(end).expect("end marker");
    let table = render_table();
    if std::env::var_os("PROXY_REGEN_DOCS").is_some() {
        let new = format!("{}{}{}", &doc[..start], table, &doc[stop..]);
        std::fs::write(&path, new).expect("write doc");
        return;
    }
    assert_eq!(
        doc[start..stop].replace("\r\n", "\n"),
        table,
        "doc table is stale: run with PROXY_REGEN_DOCS=1"
    );
}
