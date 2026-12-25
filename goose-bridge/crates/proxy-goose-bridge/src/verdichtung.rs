//! AP 4.H, H-V1 (Plan `ap4/AP4_4H_PLAN.md`, IK-1b, D-H4, D-H5): Verdichtung für den kleinen
//! Kontext.
//!
//! **Werte (D-H4):** [`einstellungen`] setzt die Verdichtungswerte eines Zuges ausdrücklich, damit
//! weder Goose-Standard noch eine `config.yaml` im Goose-Ordner sie bestimmen (`Config::global()`
//! liest sonst auch diese Datei): Schwelle [`SCHWELLE`], Grenze = Kontext des Servers aus dem
//! Profil, Verdichtung im Gespräch (nicht eigenständig), keine Tool-Paar-Zusammenfassung.
//!
//! **Vorlagen (IK-1b):** Goose liest `compaction.md`, `compaction_summary.md` und
//! `compaction_request.md` zuerst aus `<Konfigurationsordner>/prompts/`
//! (`prompt_template::template_source`, Stand `9cb35ed`). [`vorlagen_ablegen`] legt dort vor jedem
//! Zug kürzere Fassungen ab (`vorlagen/` dieses Crates, aus den Goose-Vorlagen abgeleitet). Die
//! Zielgröße der Zusammenfassung folgt dem Kontext ([`woerter`]).
//!
//! **AP 4.K-e, E-V3 (ADR-031):** Die Vorlagen fragen zusätzlich nach Erkenntnissen mit Ort,
//! gescheiterten Versuchen, bis zu fünf wörtlichen Codezeilen je Datei und wörtlichen
//! Fehlermeldungen. Dafür nutzen sie nur Felder, die Goose schon kennt und nachsichtig einliest
//! (`technical_concepts`, `problem_solving`, `files[].key_code`, `errors_and_fixes`). Ein frei
//! erfundenes Feld verwirft Goose nicht, die Vorlage kann es aber nicht anzeigen.
//!
//! **Vorlagenordner (D-H5, fail closed):** Goose liest aus demselben Ordner jede registrierte
//! Vorlage, auch `system.md`. Ein Zug startet deshalb nur, wenn
//! - Goose seine Konfiguration wirklich aus dem Goose-Ordner dieses Event Store liest
//!   (`GOOSE_PATH_ROOT`, sonst etwa aus dem Home-Ordner des Benutzers),
//! - weder `config/` noch `config/prompts/` ein Link oder Reparse Point ist,
//! - in `config/prompts/` nichts außer den drei Vorlagen liegt und keine davon ein Link ist.
//!
//! Weicht eine der drei Vorlagen ab (anderer Kontext, andere Fassung der Bridge), ersetzt die
//! Bridge sie (neu schreiben, dann umbenennen) und prüft danach den SHA-256 jeder Datei.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use goose::agents::TurnSettings;
use goose::config::paths::Paths;
use proxy_policy::fs::{is_link, open_regular_file};
use proxy_sandbox::protokoll::Sha256Hex;

/// Anteil des Kontexts, ab dem Goose verdichtet (wie der Goose-Standard; Abstimmung erst mit
/// Messung, D-H4).
pub const SCHWELLE: f64 = 0.8;
/// Ordner der Vorlagen im Konfigurationsordner von Goose.
pub const VORLAGENORDNER: &str = "prompts";
/// Platzhalter für die Zielgröße in den Vorlagen.
pub const PLATZHALTER: &str = "@@WOERTER@@";
/// Größte Vorlage, die gelesen wird (alles darüber gilt als abweichend).
const MAX_VORLAGE: u64 = 64 * 1024;

/// Die drei Vorlagen (Dateiname, Text mit [`PLATZHALTER`]).
const QUELLEN: [(&str, &str); 3] = [
    ("compaction.md", include_str!("../vorlagen/compaction.md")),
    (
        "compaction_summary.md",
        include_str!("../vorlagen/compaction_summary.md"),
    ),
    (
        "compaction_request.md",
        include_str!("../vorlagen/compaction_request.md"),
    ),
];

/// Namen der Vorlagen, die die Bridge ablegt.
pub fn namen() -> [&'static str; 3] {
    QUELLEN.map(|(n, _)| n)
}

/// Zielgröße der Zusammenfassung in Wörtern: 10 % des Kontexts in Token (AP 4.K-e, E-V3; vorher
/// 5 %), etwa drei Wörter je vier Token (32.768 Token ergeben 2.457 Wörter).
pub fn woerter(kontext_tokens: usize) -> usize {
    (kontext_tokens * 3 / 40).clamp(100, 5_000)
}

/// Die Vorlagen für `kontext_tokens` (Dateiname, Inhalt).
pub fn vorlagen(kontext_tokens: usize) -> Vec<(&'static str, String)> {
    let w = woerter(kontext_tokens).to_string();
    QUELLEN
        .iter()
        .map(|(n, t)| (*n, t.replace(PLATZHALTER, &w)))
        .collect()
}

/// D-H4: Verdichtungswerte eines Zuges aus dem Kontext des Servers, alles andere aus `basis`.
pub fn einstellungen(basis: TurnSettings, kontext_tokens: usize) -> TurnSettings {
    TurnSettings {
        compaction_threshold: SCHWELLE,
        compaction_token_limit: kontext_tokens,
        standalone_compaction: false,
        tool_pair_summarization: false,
        tool_call_cutoff: None,
        ..basis
    }
}

/// Abgelegte Vorlage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abgelegt {
    pub name: &'static str,
    pub sha256: String,
    /// Die Datei wurde in diesem Aufruf (neu) geschrieben.
    pub geschrieben: bool,
}

/// Prüft, dass Goose seine Konfiguration aus `<goose_wurzel>/config` liest (`GOOSE_PATH_ROOT`).
pub fn goose_ordner_pruefen(goose_wurzel: &Path) -> Result<PathBuf, String> {
    let erwartet = goose_wurzel.join("config");
    let tatsaechlich = Paths::config_dir();
    if tatsaechlich != erwartet {
        return Err(format!(
            "Goose reads its configuration from {tatsaechlich:?}, not from the Goose folder of \
             this event store ({erwartet:?}); set GOOSE_PATH_ROOT to {goose_wurzel:?}"
        ));
    }
    Ok(erwartet)
}

/// Ein Ordner ohne Link: vorhanden oder neu angelegt (nur dieser Ordner, unter Unix `0700`).
fn ordner(p: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if is_link(&m) => Err(format!("{p:?} is a link or reparse point")),
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(format!("{p:?} is not a folder")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = std::fs::DirBuilder::new();
            b.recursive(false);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(p).map_err(|e| format!("{p:?} not created: {e}"))
        }
        Err(e) => Err(format!("{p:?} not readable: {e}")),
    }
}

/// Inhalt einer vorhandenen Vorlage als normale Datei (kein Link, ein Hardlink), höchstens
/// [`MAX_VORLAGE`] Bytes; `None`, wenn sie fehlt oder größer ist.
fn lesen(p: &Path) -> Result<Option<Vec<u8>>, String> {
    let text = p
        .to_str()
        .ok_or_else(|| format!("{p:?} is not valid Unicode"))?;
    let datei = match open_regular_file(text) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        // Mehr als ein Hardlink: wird ersetzt (Umbenennen trennt den Eintrag)
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => return Ok(None),
        Err(e) => return Err(format!("{p:?} not readable: {e}")),
    };
    let mut inhalt = Vec::new();
    datei
        .take(MAX_VORLAGE + 1)
        .read_to_end(&mut inhalt)
        .map_err(|e| format!("{p:?} not readable: {e}"))?;
    Ok((inhalt.len() as u64 <= MAX_VORLAGE).then_some(inhalt))
}

/// Schreibt `inhalt` nach `ziel`: erst in eine neue Datei in `hilf` (nicht im Vorlagenordner),
/// dann umbenennen.
fn schreiben(hilf: &Path, ziel: &Path, name: &str, inhalt: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let neu = hilf.join(format!(".proxy-vorlage-{name}.neu"));
    match std::fs::symlink_metadata(&neu) {
        Ok(m) if is_link(&m) || !m.is_file() => {
            return Err(format!("{neu:?} is not a regular file"));
        }
        Ok(_) => std::fs::remove_file(&neu).map_err(|e| format!("{neu:?} not removed: {e}"))?,
        Err(_) => {}
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o
        .open(&neu)
        .map_err(|e| format!("{neu:?} not created: {e}"))?;
    f.write_all(inhalt)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{neu:?} not written: {e}"))?;
    drop(f);
    std::fs::rename(&neu, ziel).map_err(|e| format!("{ziel:?} not replaced: {e}"))
}

/// D-H5: prüft den Goose-Ordner und den Vorlagenordner (siehe Modul), legt fehlende Ordner an
/// und gibt `(config, config/prompts)` zurück. Fehler heißt: kein Zug.
pub fn vorlagenordner_pruefen(goose_wurzel: &Path) -> Result<(PathBuf, PathBuf), String> {
    match std::fs::symlink_metadata(goose_wurzel) {
        Ok(m) if is_link(&m) => {
            return Err(format!("Goose folder {goose_wurzel:?} is a link"));
        }
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("Goose folder {goose_wurzel:?} is not a folder")),
        Err(e) => return Err(format!("Goose folder {goose_wurzel:?}: {e}")),
    }
    let konfig = goose_ordner_pruefen(goose_wurzel)?;
    ordner(&konfig)?;
    let prompts = konfig.join(VORLAGENORDNER);
    ordner(&prompts)?;
    let eigene = namen();
    let eintraege =
        std::fs::read_dir(&prompts).map_err(|e| format!("{prompts:?} not readable: {e}"))?;
    for e in eintraege {
        let e = e.map_err(|e| format!("{prompts:?} not readable: {e}"))?;
        let name = e.file_name();
        let md = std::fs::symlink_metadata(e.path())
            .map_err(|x| format!("{:?} not readable: {x}", e.path()))?;
        let eigen = name.to_str().is_some_and(|n| eigene.contains(&n));
        if !eigen {
            return Err(format!(
                "foreign file {name:?} in the Goose prompt folder {prompts:?}; Goose would use it \
                 in this session (remove it)"
            ));
        }
        if is_link(&md) || !md.is_file() {
            return Err(format!(
                "{:?} in the Goose prompt folder is not a regular file",
                e.path()
            ));
        }
    }
    Ok((konfig, prompts))
}

/// D-H5: legt die drei Vorlagen für `kontext_tokens` in `<goose_wurzel>/config/prompts/` ab,
/// nachdem [`vorlagenordner_pruefen`] bestanden ist, und prüft danach jede Datei. Fehler heißt:
/// kein Zug.
pub fn vorlagen_ablegen(
    goose_wurzel: &Path,
    kontext_tokens: usize,
) -> Result<Vec<Abgelegt>, String> {
    let (konfig, prompts) = vorlagenordner_pruefen(goose_wurzel)?;
    let soll = vorlagen(kontext_tokens);
    let mut ergebnis = Vec::new();
    for (name, inhalt) in &soll {
        let ziel = prompts.join(name);
        let vorhanden = lesen(&ziel)?;
        let geschrieben = vorhanden.as_deref() != Some(inhalt.as_bytes());
        if geschrieben {
            schreiben(&konfig, &ziel, name, inhalt.as_bytes())?;
        }
        let jetzt = lesen(&ziel)?.ok_or_else(|| format!("{ziel:?} missing after writing"))?;
        let sha = Sha256Hex::von_bytes(&jetzt);
        if sha != Sha256Hex::von_bytes(inhalt.as_bytes()) {
            return Err(format!("{ziel:?} does not have the expected content"));
        }
        ergebnis.push(Abgelegt {
            name,
            sha256: sha.as_str().to_owned(),
            geschrieben,
        });
    }
    Ok(ergebnis)
}

/// AP 4.I-b, I-V10 (NB-4): Kontextgröße der Vorlagen je Goose-Ordner und Zahl der Züge, die sie in
/// diesem Prozess gerade nutzen.
static BELEGT: Mutex<BTreeMap<PathBuf, (usize, usize)>> = Mutex::new(BTreeMap::new());

/// Meldung, wenn ein Zug Vorlagen einer anderen Kontextgröße bräuchte als ein laufender Zug.
pub const VORLAGEN_BELEGT: &str = "another turn of this process uses the compaction templates \
     for a different context size; turns with different context sizes run one after the other";

/// Belegung der Vorlagen durch einen Zug; endet mit dem Wert.
#[derive(Debug)]
pub struct Vorlagenbelegung {
    wurzel: PathBuf,
}

impl Drop for Vorlagenbelegung {
    fn drop(&mut self) {
        let mut b = BELEGT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = b.get_mut(&self.wurzel) {
            e.1 = e.1.saturating_sub(1);
            if e.1 == 0 {
                b.remove(&self.wurzel);
            }
        }
    }
}

/// AP 4.I-b, I-V10 (NB-4): legt die Vorlagen wie [`vorlagen_ablegen`] ab und belegt sie für die
/// Dauer eines Zuges. Die Vorlagen liegen im gemeinsamen Goose-Ordner; läuft in diesem Prozess
/// schon ein Zug mit Vorlagen einer anderen Kontextgröße, startet dieser Zug nicht
/// ([`VORLAGEN_BELEGT`]). Das Ablegen selbst läuft je Prozess nacheinander.
pub fn vorlagen_belegen(
    goose_wurzel: &Path,
    kontext_tokens: usize,
) -> Result<Vorlagenbelegung, String> {
    let mut b = BELEGT
        .lock()
        .map_err(|_| "compaction templates not available".to_owned())?;
    let wurzel = goose_wurzel.to_path_buf();
    if let Some((k, n)) = b.get(&wurzel) {
        if *n > 0 && *k != kontext_tokens {
            return Err(VORLAGEN_BELEGT.to_owned());
        }
    }
    vorlagen_ablegen(goose_wurzel, kontext_tokens)?;
    let e = b.entry(wurzel.clone()).or_insert((kontext_tokens, 0));
    e.0 = kontext_tokens;
    e.1 += 1;
    Ok(Vorlagenbelegung { wurzel })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Z3: die Zielgröße folgt dem Kontext.
    #[test]
    fn woerter_folgen_dem_kontext() {
        assert_eq!(woerter(32_768), 2_457);
        assert_eq!(woerter(4_096), 307);
        assert_eq!(woerter(1_000), 100);
        assert_eq!(woerter(1_000_000), 5_000);
    }

    #[test]
    fn vorlagen_setzen_die_zielgroesse_ein() {
        let v = vorlagen(32_768);
        assert_eq!(
            v.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            [
                "compaction.md",
                "compaction_summary.md",
                "compaction_request.md"
            ]
        );
        for (n, t) in &v {
            assert!(!t.contains(PLATZHALTER), "{n}");
        }
        assert!(v[0].1.contains("under 2457 words"));
        assert!(v[0].1.contains("{{ messages }}"));
        assert!(v[2].1.contains("under 2457 words"));
        // Die Anfrage geht roh an das Modell: kein Kommentar der Vorlagensprache
        assert!(!v[2].1.contains("{#"));
        assert!(v[1].1.contains("# Conversation Summary"));
    }

    /// Zusammenfassung, wie Goose sie einliest und mit der Vorlage der Bridge anzeigt.
    fn anzeige(antwort: &str) -> String {
        goose::context_mgmt::structured::StructuredSummary::parse(antwort)
            .expect("Zusammenfassung")
            .render_with(&vorlagen(32_768)[1].1)
            .expect("Vorlage")
    }

    /// E-V3, Z1: Beide Anfragen fragen nach den neuen Angaben, die Anzeige zeigt sie; leere Felder
    /// fehlen samt Überschrift. Code bleibt in seinem Block, auch wenn er selbst Zäune enthält.
    #[test]
    fn z1_neue_felder_in_anfrage_und_anzeige() {
        for i in [0, 2] {
            let t = &vorlagen(32_768)[i].1;
            for feld in [
                "\"technical_concepts\"",
                "\"key_code\"",
                "\"errors_and_fixes\"",
                "\"problem_solving\"",
            ] {
                assert_eq!(t.matches(feld).count(), 1, "{feld}");
            }
            for text in [
                "path:line - fact",
                "at most five lines",
                "up to three lines",
            ] {
                assert!(t.contains(text), "{text}");
            }
        }
        let a = anzeige(
            r#"```json
{"user_intent": ["Bauen"],
 "technical_concepts": ["src/a.c:12 - n zählt ab 1"],
 "files": [{"path": "src/a.c", "summary": "Grenze geändert", "key_code": "```\nint a;\n```"},
           {"path": "src/b.c", "summary": "nur gelesen"}],
 "errors_and_fixes": ["src/a.c:3:1: error: x\n  3 | int\n    | ^"],
 "problem_solving": ["memmove statt memcpy: Test 4 scheiterte weiter"]}
```"#,
        );
        assert_eq!(
            a,
            "# Conversation Summary\n\n\
             ## Task\n- Bauen\n\n\
             ## Findings\n- src/a.c:12 - n zählt ab 1\n\n\
             ## Files\n- src/a.c: Grenze geändert\n````\n```\nint a;\n```\n````\n\
             - src/b.c: nur gelesen\n\n\
             ## Errors + Fixes\n- src/a.c:3:1: error: x\n  3 | int\n    | ^\n\n\
             ## Failed Attempts\n- memmove statt memcpy: Test 4 scheiterte weiter"
        );
        assert_eq!(
            anzeige(r#"{"current_work": "Test 4"}"#),
            "# Conversation Summary\n\n## Current Work\nTest 4"
        );
    }

    /// Z2: unsaubere Antworten: Text statt Liste, Objekt statt Text, eine Liste von Codezeilen,
    /// Dateien als Text. Jede Angabe in einem bekannten Feld bleibt; ein unbekanntes Feld macht die
    /// übrigen nicht unbrauchbar.
    #[test]
    fn z2_unsaubere_antworten_bleiben_erhalten() {
        let a = anzeige(
            r#"{"user_intent": "AA bauen",
 "technical_concepts": "BB src/a.c:12 - n ab 1",
 "files": ["CC src/c.c", {"path": "src/a.c", "summary": 7, "key_code": ["DD int a;", "EE int b;"]}],
 "errors_and_fixes": [{"error": "FF kaputt", "fix": "GG heil"}],
 "problem_solving": {"attempt": "HH", "why": "II"},
 "user_messages": ["JJ weiter"],
 "pending_tasks": [42],
 "current_work": {"task": "KK"},
 "erfunden": "LL"}"#,
        );
        for t in [
            "AA", "BB", "CC", "DD", "EE", "FF", "GG", "HH", "II", "JJ", "42", "KK",
        ] {
            assert!(a.contains(t), "{t} fehlt: {a}");
        }
        // Grenze von Goose: ein erfundenes Feld kann die Vorlage nicht anzeigen
        assert!(!a.contains("LL"));
        // Ohne lesbares JSON behält Goose den ganzen Text der Antwort
        assert!(goose::context_mgmt::structured::StructuredSummary::parse("Nur Text").is_none());
    }

    #[test]
    fn einstellungen_ersetzen_die_verdichtungswerte() {
        let basis = TurnSettings {
            max_turns: 7,
            retry_timeout: std::time::Duration::from_secs(1),
            on_failure_timeout: std::time::Duration::from_secs(1),
            stop_hook_block_cap: 3,
            tool_pair_summarization: true,
            defer_tools: false,
            always_load_tools: Vec::new(),
            compaction_threshold: 0.99,
            compaction_token_limit: 1,
            standalone_compaction: true,
            tool_call_cutoff: Some(3),
            auto_effort: None,
            context_relevance: None,
            extra_operations: Vec::new(),
        };
        let s = einstellungen(basis, 32_768);
        assert_eq!(s.compaction_threshold, SCHWELLE);
        assert_eq!(s.compaction_token_limit, 32_768);
        assert!(!s.standalone_compaction);
        assert!(!s.tool_pair_summarization);
        assert_eq!(s.tool_call_cutoff, None);
        assert_eq!(s.max_turns, 7);
    }
}
