//! GCC-Einzelschritt-Controller (AP 4, Grundlage ADR-012; Spezifikation `docs/GCC_EINZELSCHRITTE.md`).
//!
//! Unter der Kind-Richtlinie (ADR-012) kann der GCC-Treiber keine Unterprogramme starten. Der
//! Controller zerlegt einen Bauauftrag deshalb in Einzelschritte und startet **jeden** Schritt als
//! eigenen Broker-Auftrag (eigene `job_id`, Journalzeile `start`, AppContainer, Job Object). Die
//! Schritte teilen sich den Arbeitsordner einer Kette (psb/2, Broker 0.5.0, PROTOCOL.md 8a).
//!
//! Ablauf je Phase: eine Sonde `gcc -###` (laeuft selbst als Broker-Auftrag) liefert die Befehlszeilen;
//! sie werden streng geprueft (fail closed) und dann einzeln ausgefuehrt:
//!
//! 1. `gcc -### -S <quellen> <optionen>` -> je Quelle `cc1`/`cc1plus` mit `-o <stamm>.s`
//! 2. `gcc -### -c <stamm>.s ...` -> je Quelle `as` mit `-o <stamm>.o`
//! 3. nur Programm: `gcc -### <stamm>.o ... -o <prog> <link-optionen>` -> `ld` statt `collect2`,
//!    ohne `-plugin`/`-plugin-opt*`
//!
//! Fehler werden nie automatisch wiederholt: jeder neue Versuch braucht `READY` und damit eine neue
//! menschliche Freigabe; eine Freigabe gilt fuer genau eine Kette.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use proxy_tasks::{Principal, TaskManager, TaskState, TransitionInput};
use serde_json::{json, Value};

use crate::client::SandboxFehler;
use crate::garantien::{Garantie, KETTE_ZUSAETZLICH, MINDESTGARANTIEN};
use crate::harness::{
    auftrag_ausfuehren, ende_name, lauf_vorpruefen, warten_text, Ablauf, BrokerInfo, HarnessFehler,
    SandboxDienst,
};
use crate::protokoll::{
    dateiname_gueltig, eingabename_gueltig, Ende, Grenzen, JobId, Programmname, Sha256Hex,
    StartAuftrag, Warten, ENDUNGEN_EINGABE, MAX_ARGV, MAX_ARG_BYTES, MAX_DATEI_BYTES,
    MAX_KETTE_BYTES, MAX_KETTE_DATEIEN, MAX_NAME_SEGMENTE,
};

/// Sprache des Auftrags (bestimmt Treiber und Compiler).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sprache {
    /// `gcc`, `cc1`; Quellen `.c`
    C,
    /// `g++` (Allowlist-Name `gxx`), `cc1plus`; Quellen `.cpp`, `.cc`, `.cxx`
    Cxx,
}

impl Sprache {
    fn text(self) -> &'static str {
        match self {
            Sprache::C => "c",
            Sprache::Cxx => "c++",
        }
    }
    /// Allowlist-Name des Treibers.
    pub fn treiber(self) -> &'static str {
        match self {
            Sprache::C => "gcc",
            Sprache::Cxx => "gxx",
        }
    }
    fn compiler(self) -> &'static str {
        match self {
            Sprache::C => "cc1",
            Sprache::Cxx => "cc1plus",
        }
    }
    pub(crate) fn endungen(self) -> &'static [&'static str] {
        match self {
            Sprache::C => &[".c"],
            Sprache::Cxx => &[".cpp", ".cc", ".cxx"],
        }
    }
}

/// Was entstehen soll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ziel {
    /// Je Quelle `<stamm>.o`.
    Objekte,
    /// Ein gelinktes Programm mit diesem Namen (ein Segment, endet auf `.exe`).
    Programm(String),
}

/// Ein Bauauftrag.
#[derive(Debug, Clone)]
pub struct GccAuftrag {
    pub sprache: Sprache,
    /// Alle Dateien (Quellen und Header), relativ zum Arbeitsordner der Kette.
    pub dateien: Vec<(String, Vec<u8>)>,
    /// Zu uebersetzende Quellen (Namen aus `dateien`).
    pub quellen: Vec<String>,
    /// Optionen fuer das Uebersetzen (Allowlist, [`optionen_pruefen`]).
    pub optionen: Vec<String>,
    /// Optionen fuer das Linken (Allowlist, [`link_optionen_pruefen`]).
    pub link_optionen: Vec<String>,
    pub ziel: Ziel,
    /// Grenzen je Schritt (Obergrenzen des Brokers, wenn `None`).
    pub grenzen: Option<Grenzen>,
    /// Frist des Harness je Schritt.
    pub max_dauer_schritt: Duration,
    /// P-5: Gesamtfrist der Kette ab dem Oeffnen; `None` = nur die Frist je Schritt. Jeder Schritt
    /// bekommt hoechstens die Restzeit; ist sie abgelaufen, startet kein weiterer Schritt.
    pub max_dauer_kette: Option<Duration>,
    /// Erwartete GCC-Version (`gcc version X` in der Sonde); `None` = nur festhalten.
    pub gcc_version: Option<String>,
}

/// Ein ausgefuehrter Schritt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchrittBericht {
    pub schritt: usize,
    pub rolle: String,
    pub programm: String,
    pub job_id: JobId,
    pub exit_code: u32,
}

/// Ergebnis einer erfolgreichen Kette (Aufgabe danach in `VALIDATING`).
#[derive(Debug, Clone)]
pub struct GccBericht {
    pub kette_id: JobId,
    pub gcc_version: String,
    pub schritte: Vec<SchrittBericht>,
    /// Erzeugte Dateien mit SHA-256 (vom Broker berechnet und vom Client nachgerechnet).
    pub ergebnisse: Vec<(String, Vec<u8>, Sha256Hex)>,
    pub endzustand: TaskState,
}

// ---------------------------------------------------------------------------------------------
// Pruefung des Auftrags (vor jedem Zustandswechsel)

const F_ERLAUBT: &[&str] = &[
    "-fno-exceptions",
    "-fexceptions",
    "-fno-rtti",
    "-fwrapv",
    "-fno-strict-aliasing",
    "-fno-omit-frame-pointer",
    "-ffunction-sections",
    "-fdata-sections",
];

fn makro_gueltig(s: &str) -> bool {
    let (name, wert) = match s.split_once('=') {
        Some((n, w)) => (n, Some(w)),
        None => (s, None),
    };
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
        && wert.is_none_or(|w| {
            w.len() <= 128
                && w.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
        })
}

/// Optionen fuer das Uebersetzen: nur eine feste Allowlist. Abgelehnt wird insbesondere alles, was
/// Code nachladen, Unterprogramme waehlen, Pfade ausserhalb setzen oder Kinder brauchen kann
/// (`-fplugin`, `-wrapper`, `-specs`, `-B`, `@datei`, `-flto`, `-pipe`, `-save-temps`, `-Wl,` ...).
pub fn optionen_pruefen(optionen: &[String]) -> Result<(), String> {
    for o in optionen {
        let ok = match o.as_str() {
            "-O0" | "-O1" | "-O2" | "-O3" | "-Os" | "-Og" | "-Oz" | "-g" | "-g0" | "-g1"
            | "-g2" | "-g3" | "-Wall" | "-Wextra" | "-Werror" | "-Wpedantic" | "-pedantic"
            | "-pedantic-errors" | "-w" => true,
            x if F_ERLAUBT.contains(&x) => true,
            x if x.starts_with("-std=") => {
                let v = &x[5..];
                !v.is_empty()
                    && v.len() <= 16
                    && v.bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'+')
            }
            x if x.starts_with("-W") => {
                let v = &x[2..];
                !v.is_empty()
                    && v.len() <= 48
                    && !v.contains(',')
                    && v.as_bytes()[0].is_ascii_lowercase()
                    && v.bytes().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'='
                    })
            }
            x if x.starts_with("-D") => makro_gueltig(&x[2..]),
            x if x.starts_with("-U") => makro_gueltig(&x[2..]) && !x.contains('='),
            x if x.starts_with("-I") => dateiname_gueltig(&x[2..], MAX_NAME_SEGMENTE),
            _ => false,
        };
        if !ok {
            return Err(format!("Option {o:?} ist nicht erlaubt"));
        }
    }
    Ok(())
}

/// Optionen fuer das Linken: `-l<name>`, `-static`, `-s`.
pub fn link_optionen_pruefen(optionen: &[String]) -> Result<(), String> {
    for o in optionen {
        let ok = match o.as_str() {
            "-static" | "-s" => true,
            x if x.starts_with("-l") => {
                let v = &x[2..];
                !v.is_empty()
                    && v.len() <= 32
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'+' || c == b'-')
            }
            _ => false,
        };
        if !ok {
            return Err(format!("Link-Option {o:?} ist nicht erlaubt"));
        }
    }
    Ok(())
}

/// Stamm einer Quelle (`src/a.c` -> `a`).
fn stamm(quelle: &str) -> &str {
    let basis = quelle.rsplit('/').next().unwrap_or(quelle);
    basis.rsplit_once('.').map_or(basis, |(s, _)| s)
}

/// Prueft den ganzen Auftrag ohne Broker. `programme`: Allowlist des Brokers (aus `hello`).
pub fn auftrag_pruefen(a: &GccAuftrag, programme: &[Programmname]) -> Result<(), String> {
    if a.dateien.is_empty() || a.dateien.len() > MAX_KETTE_DATEIEN {
        return Err(format!("1..{MAX_KETTE_DATEIEN} Dateien erlaubt"));
    }
    let mut namen = BTreeSet::new();
    let mut summe: u64 = 0;
    for (n, d) in &a.dateien {
        // P-1: nur Quellen und Header (cc1 laedt DLLs aus dem Kettenordner vor PATH)
        if !eingabename_gueltig(n) {
            return Err(format!(
                "Dateiname {n:?} ungueltig: nur Quellen und Header ({})",
                ENDUNGEN_EINGABE.join(" ")
            ));
        }
        if d.is_empty() || d.len() as u64 > MAX_DATEI_BYTES {
            return Err(format!("Datei {n}: leer oder zu gross"));
        }
        if !namen.insert(n.to_ascii_lowercase()) {
            return Err(format!(
                "Datei {n} doppelt (Gross-/Kleinschreibung beachtet Windows nicht)"
            ));
        }
        summe += d.len() as u64;
    }
    if summe > MAX_KETTE_BYTES {
        return Err("Dateien zusammen groesser als 64 MiB".into());
    }
    if a.quellen.is_empty() || a.quellen.len() > 32 {
        return Err("1..32 Quellen erlaubt".into());
    }
    let mut staemme = BTreeSet::new();
    for q in &a.quellen {
        if !a.dateien.iter().any(|(n, _)| n == q) {
            return Err(format!("Quelle {q} fehlt in den Dateien"));
        }
        if !a.sprache.endungen().iter().any(|e| q.ends_with(e)) {
            return Err(format!(
                "Quelle {q} passt nicht zur Sprache {}",
                a.sprache.text()
            ));
        }
        let s = stamm(q).to_ascii_lowercase();
        if s.is_empty() || !staemme.insert(s) {
            return Err(format!("Stammname von {q} leer oder doppelt"));
        }
    }
    for (n, _) in &a.dateien {
        // erzeugte Namen duerfen nicht schon als Eingabe existieren
        let l = n.to_ascii_lowercase();
        if staemme
            .iter()
            .any(|s| l == format!("{s}.s") || l == format!("{s}.o"))
        {
            return Err(format!("Datei {n} wuerde von einem Schritt ueberschrieben"));
        }
    }
    optionen_pruefen(&a.optionen)?;
    link_optionen_pruefen(&a.link_optionen)?;
    if let Ziel::Programm(p) = &a.ziel {
        let l = p.to_ascii_lowercase();
        if !dateiname_gueltig(p, 1)
            || !l.ends_with(".exe")
            || namen.contains(&l)
            || staemme
                .iter()
                .any(|s| l == format!("{s}.s") || l == format!("{s}.o"))
        {
            return Err(format!("Programmname {p:?} ungueltig"));
        }
    } else if !a.link_optionen.is_empty() {
        return Err("Link-Optionen nur fuer ein Programm".into());
    }
    let mut noetig = vec![a.sprache.treiber(), a.sprache.compiler(), "as"];
    if matches!(a.ziel, Ziel::Programm(_)) {
        noetig.push("ld");
    }
    for n in noetig {
        if !programme.iter().any(|p| p.as_str() == n) {
            return Err(format!("Programm {n} fehlt in der Allowlist des Brokers"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Sonde `gcc -###`

/// Zerlegt eine Befehlszeile aus `gcc -###` (wie `messphase/messung.py: gcc_zeile_zerlegen`): Leerraum
/// trennt ausserhalb von Anfuehrungszeichen, `\\` und `\"` in Anfuehrungszeichen werden entschaerft.
pub fn zeile_zerlegen(zeile: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut akt = String::new();
    let (mut in_q, mut hat) = (false, false);
    let mut it = zeile.chars().peekable();
    while let Some(c) = it.next() {
        if in_q && c == '\\' && matches!(it.peek(), Some('\\') | Some('"')) {
            akt.push(it.next().unwrap_or('\\'));
            continue;
        }
        match c {
            '"' => {
                in_q = !in_q;
                hat = true;
            }
            ' ' | '\t' if !in_q => {
                if hat || !akt.is_empty() {
                    args.push(std::mem::take(&mut akt));
                }
                hat = false;
            }
            _ => akt.push(c),
        }
    }
    if hat || !akt.is_empty() {
        args.push(akt);
    }
    args
}

/// Phase einer Sonde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Uebersetzen,
    Assemblieren,
    Linken,
}

impl Phase {
    fn text(self) -> &'static str {
        match self {
            Phase::Uebersetzen => "uebersetzen",
            Phase::Assemblieren => "assemblieren",
            Phase::Linken => "linken",
        }
    }
}

/// Ein geprueft auszufuehrender Schritt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schritt {
    /// Allowlist-Name (`cc1`, `cc1plus`, `as`, `ld`).
    pub programm: String,
    pub argv: Vec<String>,
    /// Datei, die der Schritt erzeugen muss.
    pub ausgabe: String,
}

/// Name des Programms aus dem Pfad in der Sonde (`.../cc1.exe` -> `cc1`).
fn bildname(pfad: &str) -> String {
    let basis = pfad
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(pfad)
        .to_ascii_lowercase();
    basis.strip_suffix(".exe").unwrap_or(&basis).to_owned()
}

fn temp_pfad(a: &str) -> bool {
    let l = a.to_ascii_lowercase().replace('/', "\\");
    l.contains("\\temp\\") || l.contains("\\tmp\\") || l.contains("%temp%")
}

/// Wertet die Ausgabe einer Sonde aus. `erwartet`: je Schritt (Eingabe, Ausgabe) in Reihenfolge.
/// Liefert die GCC-Version und die geprueften Schritte; jede Abweichung ist ein Fehler.
pub fn sonde_auswerten(
    ausgabe: &str,
    phase: Phase,
    sprache: Sprache,
    erwartet: &[(String, String)],
    version_soll: Option<&str>,
) -> Result<(String, Vec<Schritt>), String> {
    let mut version = None;
    let mut zeilen = Vec::new();
    for z in ausgabe.lines() {
        let z = z.trim_end_matches('\r');
        if let Some(r) = z.strip_prefix("gcc version ") {
            version = r.split_whitespace().next().map(str::to_owned);
        } else if z.starts_with(" \"") || z.starts_with('"') {
            zeilen.push(zeile_zerlegen(z));
        }
    }
    let version = version.ok_or("Sonde: keine Zeile 'gcc version'")?;
    if let Some(soll) = version_soll {
        if version != soll {
            return Err(format!("Sonde: GCC {version}, erwartet {soll}"));
        }
    }
    let (bild_soll, programm): (&[&str], &str) = match phase {
        Phase::Uebersetzen => (
            if sprache == Sprache::C {
                &["cc1"]
            } else {
                &["cc1plus"]
            },
            sprache.compiler(),
        ),
        Phase::Assemblieren => (&["as"], "as"),
        Phase::Linken => (&["collect2", "ld"], "ld"),
    };
    if zeilen.len() != erwartet.len() {
        return Err(format!(
            "Sonde {}: {} Schritte, erwartet {}",
            phase.text(),
            zeilen.len(),
            erwartet.len()
        ));
    }
    let mut schritte = Vec::new();
    for (args, (ein, aus)) in zeilen.into_iter().zip(erwartet) {
        let Some((pfad, rest)) = args.split_first() else {
            return Err("Sonde: leere Befehlszeile".into());
        };
        let bild = bildname(pfad);
        if !bild_soll.contains(&bild.as_str()) {
            return Err(format!(
                "Sonde {}: unerwartetes Programm {bild}",
                phase.text()
            ));
        }
        // ld statt collect2: Plugin-Argumente entfallen (LTO ist ohnehin nicht moeglich)
        let mut argv = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let a = &rest[i];
            if phase == Phase::Linken && a == "-plugin" {
                i += 2;
                continue;
            }
            if phase == Phase::Linken && a.starts_with("-plugin-opt") {
                i += 1;
                continue;
            }
            argv.push(a.clone());
            i += 1;
        }
        for a in &argv {
            if a.starts_with("-fplugin")
                || a.starts_with("-plugin")
                || a.starts_with("-wrapper")
                || a.starts_with('@')
                || a.contains("lto-wrapper")
                || a.contains("lto1")
                || a.starts_with("-flto")
                || temp_pfad(a)
                || a.len() > MAX_ARG_BYTES
                || a.contains('\0')
            {
                return Err(format!("Sonde {}: Argument {a:?} abgelehnt", phase.text()));
            }
        }
        if argv.len() > MAX_ARGV {
            return Err(format!(
                "Sonde {}: {} Argumente, hoechstens {MAX_ARGV}",
                phase.text(),
                argv.len()
            ));
        }
        let ziele: Vec<&String> = argv
            .windows(2)
            .filter(|w| w[0] == "-o")
            .map(|w| &w[1])
            .collect();
        if ziele.len() != 1 || ziele[0] != aus {
            return Err(format!(
                "Sonde {}: Ausgabe {ziele:?}, erwartet {aus}",
                phase.text()
            ));
        }
        if !argv.iter().any(|a| a == ein) {
            return Err(format!("Sonde {}: Eingabe {ein} fehlt", phase.text()));
        }
        schritte.push(Schritt {
            programm: programm.to_owned(),
            argv,
            ausgabe: aus.clone(),
        });
    }
    Ok((version, schritte))
}

// ---------------------------------------------------------------------------------------------
// Ablauf

fn uebergang(reason: String) -> TransitionInput {
    TransitionInput {
        reason,
        ..Default::default()
    }
}

fn auszug(d: &[u8]) -> String {
    let n = d.len().min(4096);
    String::from_utf8_lossy(&d[..n]).into_owned()
}

struct Kette<'a, 'b> {
    ab: Ablauf<'a>,
    kette: JobId,
    approval: String,
    grenzen: Option<Grenzen>,
    max_dauer: Duration,
    /// P-5: Ende der Gesamtfrist.
    frist: Option<Instant>,
    abbruch: &'b AtomicBool,
    schritte: Vec<SchrittBericht>,
    /// B-2: Nachweis der Garantietabelle fuer jedes `sandbox.angefordert` (F-3).
    garantien: Value,
}

impl Kette<'_, '_> {
    /// Kette scheitert ohne neue Journalzeile: Ereignis und Uebergang in einer Transaktion, dann
    /// best effort schliessen.
    fn scheitern(
        &mut self,
        dienst: &mut dyn SandboxDienst,
        ziel: TaskState,
        grund: &str,
    ) -> HarnessFehler {
        let (task, kette) = (self.ab.task, self.kette.clone());
        let schritte = self.schritte.len();
        let r = self.ab.tm.atomic(|t| {
            t.record(
                task,
                "sandbox.kette_beendet",
                json!({ "kette_id": kette.as_str(), "erfolg": false, "grund": grund,
                        "schritte": schritte }),
                &Principal::System,
            )?;
            if t.get(task)?.state == TaskState::Running {
                t.transition(
                    task,
                    ziel,
                    uebergang(format!("GCC-Kette {kette} gescheitert: {grund}")),
                    &Principal::System,
                )?;
            }
            Ok(())
        });
        let _ = dienst.kette_schliessen(&self.kette);
        match r {
            Ok(()) => HarnessFehler::Kette {
                grund: grund.to_owned(),
                endzustand: ziel,
            },
            Err(e) => e.into(),
        }
    }

    /// Fehler einer Kettenoperation (oeffnen, schreiben, lesen): Ablehnung -> FAILED/BLOCKED,
    /// Verlust -> RECOVERY_REQUIRED.
    fn op_fehler(
        &mut self,
        dienst: &mut dyn SandboxDienst,
        op: &str,
        e: SandboxFehler,
    ) -> HarnessFehler {
        match e {
            SandboxFehler::Broker(f) if !f.code.trennt() => {
                let ziel = crate::harness::ablehnung_ziel(f.code);
                self.scheitern(dienst, ziel, &format!("{op}: {:?} ({})", f.code, f.detail))
            }
            SandboxFehler::Lokal(t) => {
                self.scheitern(dienst, TaskState::Failed, &format!("{op}: {t}"))
            }
            e => self.ab.verloren(op, &e),
        }
    }

    /// Ein Schritt als Broker-Auftrag. `Ok(ausgabe)` nur bei Ende `normal` und Exit 0.
    /// `vollstaendig`: Die Ausgabe wird ausgewertet (Sonde) und muss deshalb ungekuerzt sein.
    fn schritt(
        &mut self,
        dienst: &mut dyn SandboxDienst,
        rolle: &str,
        programm: &str,
        argv: Vec<String>,
        vollstaendig: bool,
    ) -> Result<Vec<u8>, HarnessFehler> {
        let nr = self.schritte.len() + 1;
        // P-2: Abbruch vor dem Start pruefen (kein weiterer Prozess, keine Journalzeile)
        if self.abbruch.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(self.scheitern(
                dienst,
                TaskState::Cancelled,
                &format!("Abbruch vor Schritt {nr} ({rolle})"),
            ));
        }
        // P-5: Gesamtfrist vor dem Start pruefen; der Schritt bekommt hoechstens die Restzeit
        let max_dauer = match self.frist {
            None => self.max_dauer,
            Some(f) => {
                let rest = f.saturating_duration_since(Instant::now());
                if rest.is_zero() {
                    return Err(self.scheitern(
                        dienst,
                        TaskState::Failed,
                        &format!("Gesamtfrist der Kette vor Schritt {nr} ({rolle}) abgelaufen"),
                    ));
                }
                self.max_dauer.min(rest)
            }
        };
        let job = JobId::zufaellig()
            .map_err(|e| HarnessFehler::NichtZulaessig(format!("kein Zufall: {e}")))?;
        let programm_n = Programmname::neu(programm)
            .map_err(|e| HarnessFehler::NichtZulaessig(e.to_string()))?;
        let auftrag = StartAuftrag {
            job_id: job.clone(),
            approval_id: self.approval.clone(),
            programm: programm_n,
            argv,
            grenzen: self.grenzen.clone(),
            warten: Warten::Job,
            kette_id: Some(self.kette.clone()),
        };
        self.ab.job = job.clone();
        self.ab.ereignis(
            "angefordert",
            json!({
                "approval_id": self.approval,
                "programm": programm,
                "argv": auftrag.argv,
                "grenzen": crate::harness::grenzen_wert(&self.grenzen),
                "warten": warten_text(Warten::Job),
                "kette_id": self.kette.as_str(),
                "schritt": nr,
                "rolle": rolle,
                "garantien": self.garantien,
            }),
        )?;
        let kette = self.kette.clone();
        let schritte = self.schritte.len();
        let rolle_t = rolle.to_owned();
        let r = auftrag_ausfuehren(
            &mut self.ab,
            dienst,
            &auftrag,
            max_dauer,
            self.abbruch,
            &|f, _| {
                vec![(
                    "sandbox.kette_beendet",
                    json!({ "kette_id": kette.as_str(), "erfolg": false, "schritte": schritte,
                            "grund": format!("Schritt {nr} ({rolle_t}) abgelehnt: {:?}", f.code) }),
                )]
            },
            &|e, aus, abgebrochen| {
                let ok = !abgebrochen && e.ende == Ende::Normal && e.exit_code == 0;
                if ok {
                    return (None, Vec::new());
                }
                let ziel = if abgebrochen {
                    TaskState::Cancelled
                } else {
                    TaskState::Failed
                };
                let grund = format!(
                    "Schritt {nr} ({rolle_t}): {} Exit 0x{:08X}",
                    ende_name(e.ende),
                    e.exit_code
                );
                (
                    Some((ziel, format!("GCC-Kette {kette}: {grund}"))),
                    vec![
                        (
                            "sandbox.kette_ausgabe",
                            json!({ "kette_id": kette.as_str(), "schritt": nr,
                                    "ausgabe_auszug": auszug(&aus.daten) }),
                        ),
                        (
                            "sandbox.kette_beendet",
                            json!({ "kette_id": kette.as_str(), "erfolg": false,
                                    "schritte": schritte + 1, "grund": grund }),
                        ),
                    ],
                )
            },
        );
        let (ergebnis, ausgabe, abgebrochen) = match r {
            Ok(x) => x,
            Err(e) => {
                if matches!(e, HarnessFehler::Abgelehnt { .. }) {
                    let _ = dienst.kette_schliessen(&self.kette);
                }
                return Err(e);
            }
        };
        self.schritte.push(SchrittBericht {
            schritt: nr,
            rolle: rolle.to_owned(),
            programm: programm.to_owned(),
            job_id: job,
            exit_code: ergebnis.exit_code,
        });
        if abgebrochen || ergebnis.ende != Ende::Normal || ergebnis.exit_code != 0 {
            // Zustand, kette_ausgabe und kette_beendet stehen bereits (bei_ende, eine Transaktion)
            let _ = dienst.kette_schliessen(&self.kette);
            return Err(HarnessFehler::Kette {
                grund: format!(
                    "Schritt {nr} ({rolle}) Exit 0x{:08X}: {}",
                    ergebnis.exit_code,
                    auszug(&ausgabe.daten)
                ),
                endzustand: if abgebrochen {
                    TaskState::Cancelled
                } else {
                    TaskState::Failed
                },
            });
        }
        if ausgabe.gekuerzt {
            if vollstaendig {
                return Err(self.scheitern(
                    dienst,
                    TaskState::Failed,
                    &format!("Schritt {nr} ({rolle}): Ausgabe gekuerzt"),
                ));
            }
            // P-3: Werkzeugausgabe (Diagnosen) ist nur Information; die Ergebnisse kommen ueber
            // datei_lesen mit SHA-256. Die Kuerzung wird festgehalten, der Schritt gilt.
            self.ab.tm.record(
                self.ab.task,
                "sandbox.kette_ausgabe",
                json!({ "kette_id": self.kette.as_str(), "schritt": nr, "gekuerzt": true,
                        "ausgabe_auszug": auszug(&ausgabe.daten) }),
                &Principal::System,
            )?;
        }
        Ok(ausgabe.daten)
    }

    /// Sonde und danach ihre Schritte.
    fn phase(
        &mut self,
        dienst: &mut dyn SandboxDienst,
        a: &GccAuftrag,
        phase: Phase,
        sonde_argv: Vec<String>,
        erwartet: &[(String, String)],
    ) -> Result<String, HarnessFehler> {
        let roh = self.schritt(
            dienst,
            &format!("sonde_{}", phase.text()),
            a.sprache.treiber(),
            sonde_argv,
            true,
        )?;
        let text = String::from_utf8_lossy(&roh).into_owned();
        let (version, schritte) =
            match sonde_auswerten(&text, phase, a.sprache, erwartet, a.gcc_version.as_deref()) {
                Ok(x) => x,
                Err(g) => return Err(self.scheitern(dienst, TaskState::Failed, &g)),
            };
        for s in schritte {
            self.schritt(dienst, phase.text(), &s.programm, s.argv, false)?;
        }
        Ok(version)
    }
}

/// Fuehrt einen GCC-Bauauftrag als Kette von Einzelschritten fuer eine Aufgabe in `READY` aus.
/// `programme`: Allowlist des Brokers (aus `hello`).
pub fn gcc_kette_ausfuehren(
    tm: &mut TaskManager,
    task_id: &str,
    dienst: &mut dyn SandboxDienst,
    a: &GccAuftrag,
    programme: &[Programmname],
    broker: &BrokerInfo,
    abbruch: &AtomicBool,
) -> Result<GccBericht, HarnessFehler> {
    auftrag_pruefen(a, programme).map_err(HarnessFehler::NichtZulaessig)?;
    // B-2: Mindestgarantien und Pruefung des Kettenordners (G-22)
    let verlangt: Vec<Garantie> = MINDESTGARANTIEN
        .iter()
        .chain(KETTE_ZUSAETZLICH)
        .copied()
        .collect();
    let (approval, anker, g) = lauf_vorpruefen(tm, task_id, dienst, &verlangt)?;
    // Eine Freigabe gilt fuer genau eine Kette (keine Wiederholung mit derselben Freigabe)
    let schon = tm
        .store()
        .task_events(task_id)
        .map_err(|e| HarnessFehler::Task(e.into()))?
        .into_iter()
        .any(|e| {
            e.kind == "sandbox.kette_begonnen"
                && serde_json::from_str::<Value>(&e.payload)
                    .ok()
                    .and_then(|p| {
                        p.get("approval_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .as_deref()
                    == Some(approval.to_string().as_str())
        });
    if schon {
        return Err(HarnessFehler::NichtZulaessig(format!(
            "Freigabe {approval} wurde bereits fuer eine GCC-Kette verwendet"
        )));
    }
    // AP 4.E-1: Pruefplan, Broker (W-8) und Rezept bei einer Ziehung, vor dem ersten Schritt
    let ziehung = match tm.ready_draw(task_id)? {
        Some(z) => {
            let (rezept, stand) =
                crate::pruefplan::ziehung_pruefen(tm, &z, a, broker, g.tabelle_version).map_err(
                    |grund| {
                        HarnessFehler::NichtZulaessig(format!(
                            "Pruefplan-Ziehung {}/{}: {grund}",
                            z.k, z.max_runs
                        ))
                    },
                )?;
            Some(
                json!({ "approval_id": z.approval_id, "k": z.k, "max_laeufe": z.max_runs,
                         "sha256": z.plan_sha256, "rezept": rezept,
                         "dateistand": stand.as_str() }),
            )
        }
        None => None,
    };
    let kette_id = JobId::zufaellig()
        .map_err(|e| HarnessFehler::NichtZulaessig(format!("kein Zufall: {e}")))?;
    let dateien: Vec<Value> = a
        .dateien
        .iter()
        .map(|(n, d)| json!({ "name": n, "groesse": d.len(), "sha256": Sha256Hex::von_bytes(d).as_str() }))
        .collect();
    let ziel_text = match &a.ziel {
        Ziel::Objekte => json!({ "art": "objekte" }),
        Ziel::Programm(p) => json!({ "art": "programm", "name": p }),
    };
    let mut begonnen = json!({
        "kette_id": kette_id.as_str(),
        "approval_id": approval.to_string(),
        "sprache": a.sprache.text(),
        "quellen": a.quellen,
        "optionen": a.optionen,
        "link_optionen": a.link_optionen,
        "ziel": ziel_text,
        "dateien": dateien,
        "broker": broker.version,
        "konfig_sha256": broker.konfig_sha256,
    });
    if let (Some(z), Value::Object(m)) = (ziehung, &mut begonnen) {
        m.insert("pruefplan".into(), z);
    }
    tm.atomic(|t| {
        t.record(
            task_id,
            "sandbox.kette_begonnen",
            begonnen,
            &Principal::System,
        )?;
        t.transition(
            task_id,
            TaskState::Running,
            uebergang(format!("GCC-Kette {kette_id} gestartet")),
            &Principal::System,
        )?;
        Ok(())
    })?;
    let mut k = Kette {
        ab: Ablauf {
            tm,
            task: task_id,
            job: kette_id.clone(),
            anker,
        },
        kette: kette_id.clone(),
        approval: approval.to_string(),
        grenzen: a.grenzen.clone(),
        max_dauer: a.max_dauer_schritt,
        frist: a.max_dauer_kette.map(|d| Instant::now() + d),
        abbruch,
        schritte: Vec::new(),
        garantien: g.nachweis(&verlangt),
    };

    // Kette oeffnen und Dateien bereitstellen
    if let Err(e) = dienst.kette_oeffnen(&kette_id) {
        return Err(k.op_fehler(dienst, "kette_oeffnen", e));
    }
    for (n, d) in &a.dateien {
        if let Err(e) = dienst.datei_schreiben(&kette_id, n, d) {
            return Err(k.op_fehler(dienst, "datei_schreiben", e));
        }
    }
    k.ab.tm.record(
        task_id,
        "sandbox.kette_bereitgestellt",
        json!({ "kette_id": kette_id.as_str(), "dateien": a.dateien.len() }),
        &Principal::System,
    )?;

    // 1. Uebersetzen
    let staemme: Vec<String> = a.quellen.iter().map(|q| stamm(q).to_owned()).collect();
    let mut sonde = vec!["-###".to_owned(), "-S".to_owned()];
    sonde.extend(a.optionen.iter().cloned());
    sonde.extend(a.quellen.iter().cloned());
    let erwartet: Vec<(String, String)> = a
        .quellen
        .iter()
        .zip(&staemme)
        .map(|(q, s)| (q.clone(), format!("{s}.s")))
        .collect();
    let version = k.phase(dienst, a, Phase::Uebersetzen, sonde, &erwartet)?;

    // 2. Assemblieren (ohne Optionen: -g u. a. wuerden bei .s-Eingaben doppelte Debug-Angaben erzeugen)
    let mut sonde = vec!["-###".to_owned(), "-c".to_owned()];
    sonde.extend(staemme.iter().map(|s| format!("{s}.s")));
    let erwartet: Vec<(String, String)> = staemme
        .iter()
        .map(|s| (format!("{s}.s"), format!("{s}.o")))
        .collect();
    k.phase(dienst, a, Phase::Assemblieren, sonde, &erwartet)?;

    // 3. Linken
    let ziele: Vec<String> = match &a.ziel {
        Ziel::Objekte => staemme.iter().map(|s| format!("{s}.o")).collect(),
        Ziel::Programm(p) => {
            let mut sonde = vec!["-###".to_owned()];
            sonde.extend(staemme.iter().map(|s| format!("{s}.o")));
            sonde.push("-o".into());
            sonde.push(p.clone());
            sonde.extend(a.link_optionen.iter().cloned());
            let erwartet = vec![(format!("{}.o", staemme[0]), p.clone())];
            k.phase(dienst, a, Phase::Linken, sonde, &erwartet)?;
            vec![p.clone()]
        }
    };

    // Ergebnisse einsammeln (Broker prueft Reparse Points, harte Links, Pfad; SHA-256 doppelt)
    let mut ergebnisse = Vec::new();
    for n in &ziele {
        match dienst.datei_lesen(&kette_id, n) {
            Ok((d, sha)) => ergebnisse.push((n.clone(), d, sha)),
            Err(e) => return Err(k.op_fehler(dienst, "datei_lesen", e)),
        }
    }
    if let Err(e) = dienst.kette_schliessen(&kette_id) {
        match e {
            SandboxFehler::Broker(f) if !f.code.trennt() => {
                // Ergebnisse sind gelesen; den Rest entfernt das naechste Aufraeumen (fail closed)
                k.ab.tm.record(
                    task_id,
                    "sandbox.kette_schliessen_fehler",
                    json!({ "kette_id": kette_id.as_str(), "code": format!("{:?}", f.code),
                            "detail": f.detail }),
                    &Principal::System,
                )?;
            }
            e => return Err(k.ab.verloren("kette_schliessen", &e)),
        }
    }
    let liste: Vec<Value> = ergebnisse
        .iter()
        .map(|(n, d, s)| json!({ "name": n, "groesse": d.len(), "sha256": s.as_str() }))
        .collect();
    let schritte: Vec<Value> = k
        .schritte
        .iter()
        .map(|s| {
            json!({ "schritt": s.schritt, "rolle": s.rolle, "programm": s.programm,
                         "job_id": s.job_id.as_str(), "exit_code": s.exit_code })
        })
        .collect();
    let anzahl = k.schritte.len();
    k.ab.tm.atomic(|t| {
        t.record(
            task_id,
            "sandbox.kette_beendet",
            json!({ "kette_id": kette_id.as_str(), "erfolg": true, "gcc_version": version,
                    "ergebnisse": liste, "schritte": schritte }),
            &Principal::System,
        )?;
        t.transition(
            task_id,
            TaskState::Validating,
            uebergang(format!(
                "GCC-Kette {kette_id} beendet: {anzahl} Schritte, GCC {version}"
            )),
            &Principal::System,
        )?;
        Ok(())
    })?;
    Ok(GccBericht {
        kette_id,
        gcc_version: version,
        schritte: k.schritte,
        ergebnisse,
        endzustand: TaskState::Validating,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abgleich::verbinden;
    use crate::harness::tests::{arten, bereiter_broker, bis_ready, info, manager};
    use crate::testbroker::{TestBroker, TOKEN};
    use std::collections::BTreeMap;

    const VERSION: &str = "gcc version 15.2.0 (Rev8, Built by MSYS2 project)";
    const GCC: &str = "C:/Program Files/proxy-gcc-ucrt64";

    fn q(a: &str) -> String {
        format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""))
    }

    fn zeile(teile: &[String]) -> String {
        let z: Vec<String> = teile.iter().map(|t| q(t)).collect();
        format!(" {}\n", z.join(" "))
    }

    fn s(x: &str) -> String {
        x.to_owned()
    }

    /// Modell des GCC-Treibers (`-###`) und der Werkzeuge; schreibt Dateien in die Kette.
    fn gcc_modell(a: &StartAuftrag, dateien: &mut BTreeMap<String, Vec<u8>>) -> (u32, Vec<u8>) {
        let argv = &a.argv;
        let ausgabe_nach = |argv: &[String]| {
            argv.windows(2)
                .find(|w| w[0] == "-o")
                .map(|w| w[1].clone())
                .expect("-o")
        };
        match a.programm.as_str() {
            "gcc" | "gxx" => {
                assert_eq!(argv[0], "-###");
                let mut t = format!(
                    "Using built-in specs.\nCOLLECT_GCC={GCC}/bin/gcc.exe\nTarget: x86_64-w64-mingw32\nThread model: posix\n{VERSION}\n"
                );
                let cc = if a.programm.as_str() == "gcc" {
                    "cc1"
                } else {
                    "cc1plus"
                };
                let libexec = format!("{GCC}/lib/gcc/x86_64-w64-mingw32/15.2.0");
                if argv[1] == "-S" {
                    let opts: Vec<&String> =
                        argv[2..].iter().filter(|x| x.starts_with('-')).collect();
                    for src in argv[2..].iter().filter(|x| !x.starts_with('-')) {
                        let st = stamm(src);
                        let mut z = vec![
                            format!("{libexec}/{cc}.exe"),
                            s("-quiet"),
                            s("-iprefix"),
                            format!("{GCC}/bin/../lib/gcc/x86_64-w64-mingw32/15.2.0/"),
                            s("-D_REENTRANT"),
                            src.clone(),
                            s("-quiet"),
                            s("-dumpbase"),
                            src.clone(),
                        ];
                        z.extend(opts.iter().map(|o| (*o).clone()));
                        z.extend([s("-o"), format!("{st}.s")]);
                        t += &zeile(&z);
                    }
                } else if argv[1] == "-c" {
                    for src in &argv[2..] {
                        let st = stamm(src);
                        t += &zeile(&[
                            format!("{GCC}/x86_64-w64-mingw32/bin/as.exe"),
                            s("-o"),
                            format!("{st}.o"),
                            src.clone(),
                        ]);
                    }
                } else {
                    let mut z =
                        vec![format!("{libexec}/collect2.exe"), s("-plugin"),
                        format!("{libexec}/liblto_plugin.dll"),
                        format!("-plugin-opt={libexec}/lto-wrapper.exe"),
                        s("-plugin-opt=-fresolution=C:\\Users\\x\\AppData\\Local\\Temp\\ccA.res"),
                        s("-m"), s("i386pep"), s("-Bdynamic")];
                    z.extend(argv[1..].iter().cloned());
                    t += &zeile(&z);
                }
                (0, t.into_bytes())
            }
            "cc1" | "cc1plus" => {
                let ein = argv
                    .iter()
                    .find(|x| x.ends_with(".c") || x.ends_with(".cpp"))
                    .expect("quelle");
                let quelle = dateien
                    .get(ein.as_str())
                    .expect("Quelle in der Kette")
                    .clone();
                if String::from_utf8_lossy(&quelle).contains("FEHLER") {
                    return (1, format!("{ein}:1:1: error: FEHLER\n").into_bytes());
                }
                let aus = ausgabe_nach(argv);
                dateien.insert(aus, [b"asm:".as_slice(), &quelle].concat());
                (0, Vec::new())
            }
            "as" => {
                let ein = argv.last().expect("ein");
                let d = dateien.get(ein.as_str()).expect(".s in der Kette").clone();
                dateien.insert(ausgabe_nach(argv), [b"obj:".as_slice(), &d].concat());
                (0, Vec::new())
            }
            "ld" => {
                assert!(!argv.iter().any(|x| x.contains("plugin")), "{argv:?}");
                let mut prog = b"MZ".to_vec();
                for o in argv.iter().filter(|x| x.ends_with(".o")) {
                    prog.extend(dateien.get(o.as_str()).expect(".o in der Kette"));
                }
                dateien.insert(ausgabe_nach(argv), prog);
                (0, Vec::new())
            }
            p => panic!("unerwartetes Programm {p}"),
        }
    }

    fn broker_mit_gcc(tm: &mut TaskManager) -> TestBroker {
        let mut b = bereiter_broker(tm);
        b.programme = ["gcc", "gxx", "cc1", "cc1plus", "as", "ld"]
            .iter()
            .map(|x| s(x))
            .collect();
        b.simulator = Some(Box::new(gcc_modell));
        b
    }

    fn programme(b: &TestBroker) -> Vec<Programmname> {
        b.programme
            .iter()
            .map(|p| Programmname::neu(p).expect("name"))
            .collect()
    }

    fn auftrag_c() -> GccAuftrag {
        GccAuftrag {
            sprache: Sprache::C,
            dateien: vec![
                (s("a.c"), b"int a(void){return 1;}".to_vec()),
                (s("src/b.c"), b"int main(void){return 0;}".to_vec()),
                (s("p1.h"), b"#pragma once".to_vec()),
            ],
            quellen: vec![s("a.c"), s("src/b.c")],
            optionen: vec![s("-O2"), s("-Wall"), s("-std=c17"), s("-DN=3"), s("-Isrc")],
            link_optionen: vec![s("-lm")],
            ziel: Ziel::Programm(s("p1.exe")),
            grenzen: None,
            max_dauer_schritt: Duration::from_secs(60),
            max_dauer_kette: None,
            gcc_version: Some(s("15.2.0")),
        }
    }

    fn ausfuehren(
        tm: &mut TaskManager,
        id: &str,
        b: &mut dyn SandboxDienst,
        a: &GccAuftrag,
        p: &[Programmname],
    ) -> Result<GccBericht, HarnessFehler> {
        gcc_kette_ausfuehren(tm, id, b, a, p, &info(), &AtomicBool::new(false))
    }

    #[test]
    fn zeile_wie_gcc() {
        assert_eq!(
            zeile_zerlegen(
                r#" "C:/Program Files/x/cc1.exe" "-quiet" "a b.c" "-DX=\"y\"" "C:\\t\\x""#
            ),
            vec![
                "C:/Program Files/x/cc1.exe",
                "-quiet",
                "a b.c",
                "-DX=\"y\"",
                "C:\\t\\x"
            ]
        );
        assert_eq!(zeile_zerlegen(r#" "" "a""#), vec!["", "a"]);
    }

    #[test]
    fn optionen_allowlist() {
        let ok = [
            "-O2",
            "-g",
            "-std=c++17",
            "-Wall",
            "-Wno-unused-parameter",
            "-DX",
            "-DX=1",
            "-UX",
            "-Iinc/sub",
            "-fno-exceptions",
        ];
        assert!(optionen_pruefen(&ok.map(s)).is_ok());
        for o in [
            "-fplugin=x.dll",
            "-wrapper",
            "-specs=x",
            "-B.",
            "@resp",
            "-flto",
            "-pipe",
            "-save-temps",
            "-Wl,-x",
            "-Wa,-x",
            "-Xlinker",
            "-I..",
            "-IC:/x",
            "-I/abs",
            "-o",
            "-DX=$(y)",
            "-D1X",
            "-UX=1",
            "-fdump-tree-all",
            "--param",
            "-x",
            "-E",
            "-M",
            "-iquote",
            "-include",
            "-W",
            "-WAll",
        ] {
            assert!(optionen_pruefen(&[s(o)]).is_err(), "{o}");
        }
        assert!(link_optionen_pruefen(&["-lm", "-lstdc++", "-static", "-s"].map(s)).is_ok());
        for o in [
            "-L.",
            "-l",
            "-Wl,--x",
            "-lfoo/bar",
            "-shared",
            "-T",
            "-nostdlib",
        ] {
            assert!(link_optionen_pruefen(&[s(o)]).is_err(), "{o}");
        }
    }

    #[test]
    fn auftrag_wird_vor_dem_lauf_geprueft() {
        let p: Vec<Programmname> = ["gcc", "cc1", "as", "ld"]
            .iter()
            .map(|x| Programmname::neu(x).expect("n"))
            .collect();
        assert!(auftrag_pruefen(&auftrag_c(), &p).is_ok());
        type Aenderung = Box<dyn Fn(&mut GccAuftrag)>;
        let faelle: Vec<Aenderung> = vec![
            Box::new(|a| a.quellen.push(s("fehlt.c"))),
            Box::new(|a| a.quellen = vec![s("p1.h")]),
            Box::new(|a| a.dateien.push((s("../x.c"), b"x".to_vec()))),
            Box::new(|a| a.dateien.push((s("A.C"), b"x".to_vec()))),
            Box::new(|a| a.dateien.push((s("a.o"), b"x".to_vec()))),
            Box::new(|a| a.dateien.push((s("leer.c"), Vec::new()))),
            Box::new(|a| a.dateien.push((s("con.c"), b"x".to_vec()))),
            Box::new(|a| a.ziel = Ziel::Programm(s("p1"))),
            Box::new(|a| a.ziel = Ziel::Programm(s("a.c"))),
            Box::new(|a| a.ziel = Ziel::Programm(s("x/p.exe"))),
            Box::new(|a| a.ziel = Ziel::Objekte),
            Box::new(|a| a.optionen.push(s("-fplugin=x"))),
            Box::new(|a| a.link_optionen.push(s("-Wl,-x"))),
            Box::new(|a| a.sprache = Sprache::Cxx),
            Box::new(|a| {
                a.dateien.push((s("x/a.c"), b"x".to_vec()));
                a.quellen.push(s("x/a.c"));
            }),
        ];
        for (i, f) in faelle.iter().enumerate() {
            let mut a = auftrag_c();
            f(&mut a);
            assert!(auftrag_pruefen(&a, &p).is_err(), "Fall {i}");
        }
        // ld fehlt in der Allowlist
        assert!(auftrag_pruefen(&auftrag_c(), &p[..3]).is_err());
    }

    fn sonde(zeilen: &[Vec<String>]) -> String {
        let mut t = format!("Target: x\n{VERSION}\n");
        for z in zeilen {
            t += &zeile(z);
        }
        t
    }

    #[test]
    fn sonde_streng() {
        let e = vec![(s("a.c"), s("a.s"))];
        let gut = vec![s("C:/g/cc1.exe"), s("a.c"), s("-o"), s("a.s")];
        let (v, st) = sonde_auswerten(
            &sonde(std::slice::from_ref(&gut)),
            Phase::Uebersetzen,
            Sprache::C,
            &e,
            Some("15.2.0"),
        )
        .expect("ok");
        assert_eq!(v, "15.2.0");
        assert_eq!(st[0].programm, "cc1");
        assert_eq!(st[0].argv, vec!["a.c", "-o", "a.s"]);
        let schlecht: Vec<(&str, String)> = vec![
            (
                "version",
                sonde(std::slice::from_ref(&gut)).replace("15.2.0", "14.1.0"),
            ),
            ("ohne version", zeile(&gut)),
            (
                "lto",
                sonde(&[vec![s("C:/g/lto-wrapper.exe"), s("a.c"), s("-o"), s("a.s")]]),
            ),
            (
                "cc1plus",
                sonde(&[vec![s("C:/g/cc1plus.exe"), s("a.c"), s("-o"), s("a.s")]]),
            ),
            (
                "falsches -o",
                sonde(&[vec![s("C:/g/cc1.exe"), s("a.c"), s("-o"), s("b.s")]]),
            ),
            (
                "zwei -o",
                sonde(&[vec![
                    s("C:/g/cc1.exe"),
                    s("a.c"),
                    s("-o"),
                    s("a.s"),
                    s("-o"),
                    s("a.s"),
                ]]),
            ),
            (
                "temp",
                sonde(&[vec![
                    s("C:/g/cc1.exe"),
                    s("a.c"),
                    s("-o"),
                    s("C:\\Users\\x\\AppData\\Local\\Temp\\a.s"),
                ]]),
            ),
            (
                "temp-arg",
                sonde(&[vec![
                    s("C:/g/cc1.exe"),
                    s("a.c"),
                    s("-auxbase"),
                    s("C:/tmp/x"),
                    s("-o"),
                    s("a.s"),
                ]]),
            ),
            (
                "plugin",
                sonde(&[vec![
                    s("C:/g/cc1.exe"),
                    s("-fplugin=x"),
                    s("a.c"),
                    s("-o"),
                    s("a.s"),
                ]]),
            ),
            (
                "antwortdatei",
                sonde(&[vec![
                    s("C:/g/cc1.exe"),
                    s("@x"),
                    s("a.c"),
                    s("-o"),
                    s("a.s"),
                ]]),
            ),
            (
                "eingabe fehlt",
                sonde(&[vec![s("C:/g/cc1.exe"), s("b.c"), s("-o"), s("a.s")]]),
            ),
            (
                "zusatzschritt",
                sonde(&[
                    gut.clone(),
                    vec![s("C:/g/as.exe"), s("-o"), s("a.o"), s("a.s")],
                ]),
            ),
            ("kein schritt", sonde(&[])),
        ];
        for (name, t) in schlecht {
            assert!(
                sonde_auswerten(&t, Phase::Uebersetzen, Sprache::C, &e, Some("15.2.0")).is_err(),
                "{name}"
            );
        }
        // Linken: collect2 -> ld, Plugin-Argumente entfallen
        let link = sonde(&[vec![
            s("C:/g/collect2.exe"),
            s("-plugin"),
            s("C:/g/liblto_plugin.dll"),
            s("-plugin-opt=C:/g/lto-wrapper.exe"),
            s("-plugin-opt=-fresolution=C:/Temp/x.res"),
            s("a.o"),
            s("-o"),
            s("p.exe"),
        ]]);
        let (_, st) = sonde_auswerten(
            &link,
            Phase::Linken,
            Sprache::C,
            &[(s("a.o"), s("p.exe"))],
            None,
        )
        .expect("ok");
        assert_eq!(st[0].programm, "ld");
        assert_eq!(st[0].argv, vec!["a.o", "-o", "p.exe"]);
        // zu viele Argumente
        let mut lang = vec![s("C:/g/cc1.exe"), s("a.c"), s("-o"), s("a.s")];
        lang.extend((0..MAX_ARGV).map(|i| format!("-DX{i}")));
        assert!(
            sonde_auswerten(&sonde(&[lang]), Phase::Uebersetzen, Sprache::C, &e, None).is_err()
        );
    }

    fn rollen(tm: &TaskManager, id: &str) -> Vec<String> {
        tm.store()
            .task_events(id)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "sandbox.angefordert")
            .map(|e| {
                let p: Value = serde_json::from_str(&e.payload).expect("json");
                format!(
                    "{}:{}",
                    p["rolle"].as_str().expect("rolle"),
                    p["programm"].as_str().expect("p")
                )
            })
            .collect()
    }

    #[test]
    fn c_programm_in_einzelschritten() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "c");
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "c", &mut b, &auftrag_c(), &p).expect("kette");
        assert_eq!(r.endzustand, TaskState::Validating);
        assert_eq!(tm.get("c").expect("t").state, TaskState::Validating);
        assert_eq!(r.gcc_version, "15.2.0");
        // 3 Sonden + 2 cc1 + 2 as + 1 ld, jeder ein eigener Broker-Auftrag
        assert_eq!(b.starts, 8);
        assert_eq!(r.schritte.len(), 8);
        let jobs: BTreeSet<&str> = r.schritte.iter().map(|x| x.job_id.as_str()).collect();
        assert_eq!(jobs.len(), 8);
        assert_eq!(
            rollen(&tm, "c"),
            [
                "sonde_uebersetzen:gcc",
                "uebersetzen:cc1",
                "uebersetzen:cc1",
                "sonde_assemblieren:gcc",
                "assemblieren:as",
                "assemblieren:as",
                "sonde_linken:gcc",
                "linken:ld"
            ]
        );
        // jede Journalzeile start hat ihr Ereignis gestartet
        let starts = b
            .zeilen
            .iter()
            .filter(|z| z.contains("\"art\":\"start\""))
            .count();
        assert_eq!(starts, 8);
        let ev = arten(&tm, "c");
        assert_eq!(
            ev.first().map(String::as_str),
            Some("sandbox.kette_begonnen")
        );
        assert_eq!(ev.last().map(String::as_str), Some("sandbox.kette_beendet"));
        assert_eq!(ev.iter().filter(|e| *e == "sandbox.gestartet").count(), 8);
        assert_eq!(ev.iter().filter(|e| *e == "sandbox.beendet").count(), 8);
        let (name, daten, sha) = &r.ergebnisse[0];
        assert_eq!(name, "p1.exe");
        assert!(daten.starts_with(b"MZobj:asm:int a"));
        assert_eq!(*sha, Sha256Hex::von_bytes(daten));
        assert_eq!(b.geschlossen, 1);
        assert!(b.kette.is_none());
        assert!(crate::harness::tests::anker_ist_position(&tm, &b));
        // dieselbe Freigabe traegt keine zweite Kette (Task steht nicht mehr in READY)
        assert!(ausfuehren(&mut tm, "c", &mut b, &auftrag_c(), &p).is_err());
        assert_eq!(b.starts, 8);
    }

    #[test]
    fn cpp_objekte() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "x");
        let a = GccAuftrag {
            sprache: Sprache::Cxx,
            dateien: vec![(s("x.cpp"), b"int x(){return 2;}".to_vec())],
            quellen: vec![s("x.cpp")],
            optionen: vec![s("-std=c++17")],
            link_optionen: vec![],
            ziel: Ziel::Objekte,
            grenzen: None,
            max_dauer_schritt: Duration::from_secs(60),
            max_dauer_kette: None,
            gcc_version: None,
        };
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "x", &mut b, &a, &p).expect("kette");
        assert_eq!(
            rollen(&tm, "x"),
            [
                "sonde_uebersetzen:gxx",
                "uebersetzen:cc1plus",
                "sonde_assemblieren:gxx",
                "assemblieren:as"
            ]
        );
        assert_eq!(r.ergebnisse.len(), 1);
        assert_eq!(r.ergebnisse[0].0, "x.o");
    }

    #[test]
    fn uebersetzungsfehler_beendet_die_kette() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "f");
        let mut a = auftrag_c();
        a.dateien[1].1 = b"FEHLER".to_vec();
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "f", &mut b, &a, &p);
        let Err(HarnessFehler::Kette { endzustand, grund }) = r else {
            panic!("Kettenfehler erwartet: {r:?}");
        };
        assert_eq!(endzustand, TaskState::Failed);
        assert!(grund.contains("error: FEHLER"), "{grund}");
        assert_eq!(tm.get("f").expect("t").state, TaskState::Failed);
        // Sonde, cc1 a.c, cc1 src/b.c (Fehler); danach nichts mehr
        assert_eq!(b.starts, 3);
        assert_eq!(b.geschlossen, 1);
        let ev = arten(&tm, "f");
        assert_eq!(
            &ev[ev.len() - 3..],
            [
                "sandbox.beendet",
                "sandbox.kette_ausgabe",
                "sandbox.kette_beendet"
            ]
        );
        assert!(crate::harness::tests::anker_ist_position(&tm, &b));
        // kein automatischer Neuversuch: FAILED ist final
        assert!(ausfuehren(&mut tm, "f", &mut b, &auftrag_c(), &p).is_err());
        assert_eq!(b.starts, 3);
    }

    #[test]
    fn verbotene_option_startet_nichts() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "v");
        let mut a = auftrag_c();
        a.optionen.push(s("-fplugin=boese.dll"));
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "v", &mut b, &a, &p);
        assert!(matches!(r, Err(HarnessFehler::NichtZulaessig(_))), "{r:?}");
        assert_eq!(tm.get("v").expect("t").state, TaskState::Ready);
        assert_eq!(b.starts, 0);
        assert!(b.ketten.is_empty());
        assert!(arten(&tm, "v").is_empty());
    }

    /// B-2 T-4 fuer Ketten: Ohne Pruefung des Kettenordners (G-22) beginnt keine Kette, auch
    /// wenn alle Mindestgarantien gelten. Mit voller Tabelle traegt jeder Schritt den Nachweis
    /// mit den verlangten Garantien der Kette (F-3).
    #[test]
    fn t4_kette_verlangt_kettenordnerpruefung() {
        use crate::garantien::{Garantie, Status, KETTE_ZUSAETZLICH, MINDESTGARANTIEN};
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "k");
        let voll = b.garantien();
        b.garantien = Some(voll.clone().mit_status(
            Garantie::KettenordnerPruefung,
            Status::NotSupported,
            Some("Test"),
        ));
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "k", &mut b, &auftrag_c(), &p);
        match r {
            Err(HarnessFehler::NichtZulaessig(t)) => assert!(
                t.contains("Garantie KettenordnerPruefung: NOT_SUPPORTED (Test)"),
                "{t}"
            ),
            x => panic!("{x:?}"),
        }
        assert_eq!(tm.get("k").expect("t").state, TaskState::Ready);
        assert_eq!(b.starts, 0);
        assert!(b.ketten.is_empty());
        assert!(arten(&tm, "k").is_empty());
        // volle Tabelle: Kette laeuft, jeder Schritt mit Nachweis
        b.garantien = None;
        ausfuehren(&mut tm, "k", &mut b, &auftrag_c(), &p).expect("kette");
        let verlangt: Vec<Garantie> = MINDESTGARANTIEN
            .iter()
            .chain(KETTE_ZUSAETZLICH)
            .copied()
            .collect();
        let schritte: Vec<Value> = tm
            .store()
            .task_events("k")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "sandbox.angefordert")
            .map(|e| serde_json::from_str(&e.payload).expect("json"))
            .collect();
        assert!(!schritte.is_empty());
        for s in &schritte {
            assert_eq!(s["garantien"], voll.nachweis(&verlangt));
        }
    }

    #[test]
    fn manipulierte_sonde_scheitert_geschlossen() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "m");
        b.simulator = Some(Box::new(|a, d| {
            if a.programm.as_str() == "gcc" && a.argv[1] == "-S" {
                let t = format!(
                    "{VERSION}\n{}",
                    zeile(&[s("C:/g/lto-wrapper.exe"), s("a.c"), s("-o"), s("a.s")])
                );
                return (0, t.into_bytes());
            }
            gcc_modell(a, d)
        }));
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "m", &mut b, &auftrag_c(), &p);
        assert!(
            matches!(
                r,
                Err(HarnessFehler::Kette {
                    endzustand: TaskState::Failed,
                    ..
                })
            ),
            "{r:?}"
        );
        assert_eq!(b.starts, 1);
        assert_eq!(b.geschlossen, 1);
    }

    #[test]
    fn broker_verloren_mitten_in_der_kette() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "l");
        b.verloren_bei_start = Some(3);
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "l", &mut b, &auftrag_c(), &p);
        assert!(matches!(r, Err(HarnessFehler::BrokerVerloren(_))), "{r:?}");
        assert_eq!(tm.get("l").expect("t").state, TaskState::RecoveryRequired);
        assert_eq!(b.starts, 3);
    }

    #[test]
    fn abbruch_beendet_die_kette() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "a");
        b.waits_bis_ende = 100;
        let p = programme(&b);
        let r = gcc_kette_ausfuehren(
            &mut tm,
            "a",
            &mut b,
            &auftrag_c(),
            &p,
            &info(),
            &AtomicBool::new(true),
        );
        assert!(
            matches!(
                r,
                Err(HarnessFehler::Kette {
                    endzustand: TaskState::Cancelled,
                    ..
                })
            ),
            "{r:?}"
        );
        assert_eq!(tm.get("a").expect("t").state, TaskState::Cancelled);
        // P-2: Abbruch vor einem Schritt startet keinen Prozess mehr
        assert_eq!(b.starts, 0);
        assert_eq!(b.geschlossen, 1);
        assert!(arten(&tm, "a").contains(&s("sandbox.kette_beendet")));
    }

    /// P-3: Eine gekuerzte Compiler-Ausgabe laesst den Schritt gelten und wird festgehalten; eine
    /// gekuerzte Sonde scheitert weiter geschlossen.
    #[test]
    fn gekuerzte_ausgabe_nur_bei_der_sonde_fatal() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        b.gekuerzt_bei = Some(s("cc1"));
        bis_ready(&mut tm, "g");
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "g", &mut b, &auftrag_c(), &p).expect("kette");
        assert_eq!(r.endzustand, TaskState::Validating);
        let gekuerzt = tm
            .store()
            .task_events("g")
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "sandbox.kette_ausgabe")
            .filter(|e| {
                serde_json::from_str::<Value>(&e.payload).expect("json")["gekuerzt"] == json!(true)
            })
            .count();
        assert_eq!(gekuerzt, 2, "beide cc1-Schritte festgehalten");

        let (_d2, mut tm2) = manager();
        let mut b2 = broker_mit_gcc(&mut tm2);
        b2.gekuerzt_bei = Some(s("gcc"));
        bis_ready(&mut tm2, "h");
        let r2 = ausfuehren(&mut tm2, "h", &mut b2, &auftrag_c(), &p);
        assert!(
            matches!(
                r2,
                Err(HarnessFehler::Kette {
                    endzustand: TaskState::Failed,
                    ..
                })
            ),
            "{r2:?}"
        );
        assert_eq!(
            b2.starts, 1,
            "nach der gekuerzten Sonde startet nichts mehr"
        );
        assert_eq!(tm2.get("h").expect("t").state, TaskState::Failed);
    }

    /// P-5: Ist die Gesamtfrist abgelaufen, startet kein weiterer Schritt.
    #[test]
    fn gesamtfrist_beendet_die_kette() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "f");
        let p = programme(&b);
        let mut a = auftrag_c();
        a.max_dauer_kette = Some(Duration::ZERO);
        let r = ausfuehren(&mut tm, "f", &mut b, &a, &p);
        assert!(
            matches!(&r, Err(HarnessFehler::Kette { endzustand: TaskState::Failed, grund })
                if grund.contains("Gesamtfrist")),
            "{r:?}"
        );
        assert_eq!(b.starts, 0);
        assert_eq!(b.geschlossen, 1);
        assert_eq!(tm.get("f").expect("t").state, TaskState::Failed);
        // reichliche Frist aendert nichts am Ablauf
        let (_d2, mut tm2) = manager();
        let mut b2 = broker_mit_gcc(&mut tm2);
        bis_ready(&mut tm2, "g");
        let mut a2 = auftrag_c();
        a2.max_dauer_kette = Some(Duration::from_secs(600));
        let r2 = ausfuehren(&mut tm2, "g", &mut b2, &a2, &p).expect("kette");
        assert_eq!(r2.schritte.len(), 8);
    }

    /// P-1: DLL, EXE und andere Endungen als Eingabe werden vor jedem Start abgelehnt.
    #[test]
    fn dll_als_eingabe_abgelehnt() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "d");
        let p = programme(&b);
        for n in [
            "zlib1.dll",
            "libgmp-10.DLL",
            "cc1.exe",
            "cc1.exe.local",
            "x.manifest",
            "a.o",
            "x.dll/y.h",
        ] {
            let mut a = auftrag_c();
            a.dateien.push((s(n), b"MZ".to_vec()));
            let r = ausfuehren(&mut tm, "d", &mut b, &a, &p);
            assert!(
                matches!(r, Err(HarnessFehler::NichtZulaessig(_))),
                "{n}: {r:?}"
            );
        }
        assert_eq!(tm.get("d").expect("t").state, TaskState::Ready);
        assert_eq!(b.starts, 0);
        assert!(b.ketten.is_empty());
        // auch der Modell-Broker (wie psb_broker.c) nimmt keine DLL an
        let k = JobId::zufaellig().expect("z");
        b.kette_oeffnen(&k).expect("oeffnen");
        assert!(b.datei_schreiben(&k, "zlib1.dll", b"MZ").is_err());
        assert!(b.datei_schreiben(&k, "a.c", b"int a;").is_ok());
    }

    #[test]
    fn abgelehnter_start_beendet_die_kette() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "r");
        // as fehlt in der Allowlist des Brokers, obwohl der Harness es fuer erlaubt haelt
        let p = programme(&b);
        b.programme.retain(|x| x != "as");
        let r = ausfuehren(&mut tm, "r", &mut b, &auftrag_c(), &p);
        assert!(matches!(r, Err(HarnessFehler::Abgelehnt { .. })), "{r:?}");
        let st = tm.get("r").expect("t").state;
        assert!(
            matches!(st, TaskState::Failed | TaskState::Blocked),
            "{st:?}"
        );
        assert!(arten(&tm, "r").contains(&s("sandbox.kette_beendet")));
        assert_eq!(b.geschlossen, 1);
    }

    /// Absturz des Harness zwischen zwei Schritten (Luecke S7): nach dem Neustart wird die Kette
    /// nie fortgesetzt, die Aufgabe geht nach RECOVERY_REQUIRED.
    #[test]
    fn absturz_zwischen_schritten() {
        struct Absturz<'a>(&'a mut TestBroker);
        impl SandboxDienst for Absturz<'_> {
            fn hello(
                &mut self,
                t: &str,
                a: Option<&crate::protokoll::Anker>,
            ) -> Result<crate::protokoll::HelloErgebnis, SandboxFehler> {
                self.0.hello(t, a)
            }
            fn position(&self) -> Option<crate::protokoll::JournalPos> {
                self.0.position()
            }
            fn journal_zeilen(&mut self, ab: u64, bis: u64) -> Result<Vec<String>, SandboxFehler> {
                self.0.journal_zeilen(ab, bis)
            }
            fn abgleich_ende(
                &mut self,
                z: &crate::protokoll::JournalPos,
            ) -> Result<crate::protokoll::ModusErgebnis, SandboxFehler> {
                self.0.abgleich_ende(z)
            }
            fn integritaet_melden(
                &mut self,
                b: &Sha256Hex,
            ) -> Result<crate::protokoll::ModusErgebnis, SandboxFehler> {
                self.0.integritaet_melden(b)
            }
            fn journal_anlegen(
                &mut self,
                b: &crate::protokoll::Bindung,
            ) -> Result<crate::protokoll::ModusErgebnis, SandboxFehler> {
                self.0.journal_anlegen(b)
            }
            fn integritaet_aufheben(
                &mut self,
                b: &crate::protokoll::Bindung,
            ) -> Result<crate::protokoll::ModusErgebnis, SandboxFehler> {
                self.0.integritaet_aufheben(b)
            }
            fn recover(
                &mut self,
                j: &JobId,
                g: &str,
                b: &crate::protokoll::Bindung,
            ) -> Result<crate::protokoll::RecoverErgebnis, SandboxFehler> {
                self.0.recover(j, g, b)
            }
            fn start(
                &mut self,
                a: &StartAuftrag,
            ) -> Result<crate::protokoll::ZustandErgebnis, SandboxFehler> {
                if self.0.starts == 4 {
                    panic!("Absturz des Harness vor Schritt 5");
                }
                self.0.start(a)
            }
            fn wait(
                &mut self,
                j: &JobId,
                t: u32,
            ) -> Result<crate::protokoll::ZustandErgebnis, SandboxFehler> {
                self.0.wait(j, t)
            }
            fn cancel(
                &mut self,
                j: &JobId,
            ) -> Result<crate::protokoll::ZustandErgebnis, SandboxFehler> {
                self.0.cancel(j)
            }
            fn ausgabe(&mut self, j: &JobId) -> Result<crate::client::Ausgabe, SandboxFehler> {
                self.0.ausgabe(j)
            }
            fn release(
                &mut self,
                j: &JobId,
            ) -> Result<crate::protokoll::ZustandErgebnis, SandboxFehler> {
                self.0.release(j)
            }
            fn kette_oeffnen(&mut self, k: &JobId) -> Result<(), SandboxFehler> {
                self.0.kette_oeffnen(k)
            }
            fn datei_schreiben(
                &mut self,
                k: &JobId,
                n: &str,
                d: &[u8],
            ) -> Result<(), SandboxFehler> {
                self.0.datei_schreiben(k, n, d)
            }
            fn datei_lesen(
                &mut self,
                k: &JobId,
                n: &str,
            ) -> Result<(Vec<u8>, Sha256Hex), SandboxFehler> {
                self.0.datei_lesen(k, n)
            }
            fn kette_schliessen(&mut self, k: &JobId) -> Result<(), SandboxFehler> {
                self.0.kette_schliessen(k)
            }
            fn garantien(&self) -> crate::garantien::Garantien {
                self.0.garantien()
            }
        }
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        bis_ready(&mut tm, "s");
        let p = programme(&b);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut w = Absturz(&mut b);
            ausfuehren(&mut tm, "s", &mut w, &auftrag_c(), &p)
        }));
        assert!(r.is_err());
        assert_eq!(tm.get("s").expect("t").state, TaskState::Running);
        assert!(b.kette.is_some());
        // Neustart des Harness (Broker laeuft weiter): verbinden gleicht ab und raeumt auf
        verbinden(&mut tm, &mut b, TOKEN).expect("verbinden");
        assert_eq!(tm.get("s").expect("t").state, TaskState::RecoveryRequired);
        assert!(arten(&tm, "s").contains(&s("sandbox.kette_abgebrochen")));
        // Die verwaiste Kette wird vom Broker verworfen; nichts laeuft weiter
        assert_eq!(b.starts, 4);
        assert!(ausfuehren(&mut tm, "s", &mut b, &auftrag_c(), &p).is_err());
        assert_eq!(b.starts, 4);
        // zweites Verbinden schreibt kein weiteres kette_abgebrochen
        verbinden(&mut tm, &mut b, TOKEN).expect("verbinden");
        assert_eq!(
            arten(&tm, "s")
                .iter()
                .filter(|e| *e == "sandbox.kette_abgebrochen")
                .count(),
            1
        );
    }

    // -----------------------------------------------------------------------------------------
    // AP 4.E-1: Laeufe aus einer Ziehung (A-8, A-13, Rezeptbindung)

    use crate::pruefplan::{BrokerBindung, PlanSprache, PlanZiel, Pruefplan, Rezept};

    fn jetzt_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }

    fn rezept_c() -> Rezept {
        Rezept {
            name: s("prog"),
            sprache: PlanSprache::C,
            dateien: vec![s("*.c"), s("src/*.c"), s("*.h")],
            quellen: vec![s("*.c"), s("src/*.c")],
            optionen: auftrag_c().optionen,
            link_optionen: vec![s("-lm")],
            ziel: PlanZiel::Programm(s("p1.exe")),
        }
    }

    fn plan_fuer(b: &TestBroker, max: u32) -> Pruefplan {
        let p = Pruefplan {
            version: 1,
            projekt: s("clib"),
            arbeitsordner: s("C:\\w\\clib"),
            rezepte: vec![rezept_c()],
            max_laeufe: max,
            gueltig_bis_ms: jetzt_ms() + 3_600_000,
            broker: BrokerBindung::from(&info()),
            tabelle_version: b.garantien().tabelle_version,
        };
        p.pruefen(jetzt_ms()).expect("Plan gueltig");
        p
    }

    /// Haupt-Task `h` RUNNING, Plan vorgelegt und freigegeben.
    fn plan_freigegeben(tm: &mut TaskManager, p: &Pruefplan) -> i64 {
        if tm.get("h").is_err() {
            bis_ready(tm, "h");
            tm.transition(
                "h",
                TaskState::Running,
                uebergang("arbeit".into()),
                &Principal::System,
            )
            .expect("running");
        }
        let wert = serde_json::to_value(p).expect("json");
        let a = tm
            .present_check_plan("h", p.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        tm.decide(a.id, true, &crate::harness::tests::mensch())
            .expect("freigeben");
        a.id
    }

    fn ziehen(tm: &mut TaskManager, kind: &str, aid: i64) -> proxy_tasks::CheckDraw {
        let sys = Principal::System;
        tm.create(kind, "pruefung", Some("h"), &[], &sys)
            .expect("create");
        for z in [
            TaskState::Analyzing,
            TaskState::Planning,
            TaskState::AwaitingApproval,
        ] {
            tm.transition(kind, z, uebergang("t".into()), &sys)
                .expect("t");
        }
        tm.draw_check_run(kind, aid, "pruefung", &sys)
            .expect("ziehen")
            .1
    }

    fn begonnen(tm: &TaskManager, id: &str) -> Value {
        let e = tm
            .store()
            .task_events(id)
            .expect("ev")
            .into_iter()
            .find(|e| e.kind == "sandbox.kette_begonnen")
            .expect("kette_begonnen");
        e.payload_value().expect("json")
    }

    #[test]
    fn pruefplan_ziehung_baut_ein_rezept_und_haelt_es_fest() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let plan = plan_fuer(&b, 8);
        let aid = plan_freigegeben(&mut tm, &plan);
        assert_eq!(ziehen(&mut tm, "c1", aid).k, 1);
        let p = programme(&b);
        let r = ausfuehren(&mut tm, "c1", &mut b, &auftrag_c(), &p).expect("kette");
        assert_eq!(r.endzustand, TaskState::Validating);
        let v = begonnen(&tm, "c1");
        assert_eq!(v["approval_id"], aid.to_string());
        assert_eq!(v["pruefplan"]["k"], 1);
        assert_eq!(v["pruefplan"]["max_laeufe"], 8);
        assert_eq!(v["pruefplan"]["rezept"], "prog");
        assert_eq!(v["pruefplan"]["sha256"], plan.sha256().as_str());
        assert_eq!(
            v["pruefplan"]["dateistand"],
            crate::pruefplan::dateistand(&auftrag_c().dateien).as_str()
        );
        // A-8: dieselbe Ziehung traegt keine zweite Kette
        let vorher = b.starts;
        assert!(ausfuehren(&mut tm, "c1", &mut b, &auftrag_c(), &p).is_err());
        assert_eq!(b.starts, vorher);
        // naechste Ziehung, naechste Kette
        assert_eq!(ziehen(&mut tm, "c2", aid).k, 2);
        ausfuehren(&mut tm, "c2", &mut b, &auftrag_c(), &p).expect("zweite kette");
        assert_eq!(begonnen(&tm, "c2")["pruefplan"]["k"], 2);
        // normale Ketten bleiben ohne Pruefplan-Angaben
        bis_ready(&mut tm, "normal");
        ausfuehren(&mut tm, "normal", &mut b, &auftrag_c(), &p).expect("normal");
        assert!(begonnen(&tm, "normal").get("pruefplan").is_none());
        assert!(tm.projection_matches_events().expect("proj"));
    }

    /// A-13: Broker-Konfiguration (oder Version, Tabelle) nach der Freigabe geaendert.
    #[test]
    fn a13_broker_geaendert_bricht_vor_dem_ersten_schritt_ab() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = programme(&b);
        let mut faelle = Vec::new();
        let mut x = plan_fuer(&b, 8);
        x.broker.konfig_sha256 = "f".repeat(64);
        faelle.push((x, "Konfiguration"));
        let mut x = plan_fuer(&b, 8);
        x.broker.version = s("0.3.9");
        faelle.push((x, "Broker-Version"));
        let mut x = plan_fuer(&b, 8);
        x.tabelle_version += 1;
        faelle.push((x, "Garantietabelle"));
        for (i, (plan, teil)) in faelle.into_iter().enumerate() {
            let aid = plan_freigegeben(&mut tm, &plan);
            let kind = format!("k{i}");
            ziehen(&mut tm, &kind, aid);
            let r = ausfuehren(&mut tm, &kind, &mut b, &auftrag_c(), &p);
            assert!(
                matches!(&r, Err(HarnessFehler::NichtZulaessig(g)) if g.contains(teil)),
                "{teil}: {r:?}"
            );
            assert_eq!(b.starts, 0, "kein Schritt");
            assert_eq!(tm.get(&kind).expect("t").state, TaskState::Ready);
        }
    }

    #[test]
    fn ziehung_nur_fuer_auftraege_eines_rezepts() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = programme(&b);
        let aid = plan_freigegeben(&mut tm, &plan_fuer(&b, 8));
        ziehen(&mut tm, "c1", aid);
        let mut falsch = Vec::new();
        let mut a = auftrag_c();
        a.optionen.push(s("-O3"));
        falsch.push(a);
        let mut a = auftrag_c();
        a.dateien.push((s("lib/x.c"), b"int x;".to_vec()));
        falsch.push(a);
        let mut a = auftrag_c();
        a.quellen.retain(|q| q != "a.c");
        falsch.push(a);
        let mut a = auftrag_c();
        a.ziel = Ziel::Programm(s("anders.exe"));
        falsch.push(a);
        let mut a = auftrag_c();
        a.link_optionen.clear();
        falsch.push(a);
        for a in &falsch {
            let r = ausfuehren(&mut tm, "c1", &mut b, a, &p);
            assert!(
                matches!(&r, Err(HarnessFehler::NichtZulaessig(g)) if g.contains("Rezept")),
                "{r:?}"
            );
        }
        assert_eq!(b.starts, 0);
        ausfuehren(&mut tm, "c1", &mut b, &auftrag_c(), &p).expect("passender Auftrag");
    }

    #[test]
    fn plan_nach_der_ziehung_geaendert() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = programme(&b);
        let aid = plan_freigegeben(&mut tm, &plan_fuer(&b, 8));
        ziehen(&mut tm, "c1", aid);
        let neu = plan_fuer(&b, 7);
        let wert = serde_json::to_value(&neu).expect("json");
        tm.present_check_plan("h", neu.sha256().as_str(), &wert, &Principal::System)
            .expect("neuer plan");
        let r = ausfuehren(&mut tm, "c1", &mut b, &auftrag_c(), &p);
        assert!(
            matches!(&r, Err(HarnessFehler::NichtZulaessig(g)) if g.contains("seit der Ziehung")),
            "{r:?}"
        );
        assert_eq!(b.starts, 0);
    }

    /// Der Hash im Ereignis gehoert nicht zum vorgelegten Plan (Fehler des Systems): kein Lauf.
    #[test]
    fn plan_und_hash_muessen_zusammenpassen() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let p = programme(&b);
        let plan = plan_fuer(&b, 8);
        let anderer = plan_fuer(&b, 7);
        bis_ready(&mut tm, "h");
        tm.transition(
            "h",
            TaskState::Running,
            uebergang("arbeit".into()),
            &Principal::System,
        )
        .expect("running");
        let wert = serde_json::to_value(&plan).expect("json");
        let a = tm
            .present_check_plan("h", anderer.sha256().as_str(), &wert, &Principal::System)
            .expect("vorlegen");
        tm.decide(a.id, true, &crate::harness::tests::mensch())
            .expect("freigeben");
        ziehen(&mut tm, "c1", a.id);
        let r = ausfuehren(&mut tm, "c1", &mut b, &auftrag_c(), &p);
        assert!(
            matches!(&r, Err(HarnessFehler::NichtZulaessig(g)) if g.contains("Hash")),
            "{r:?}"
        );
        assert_eq!(b.starts, 0);
    }

    /// Spezifikation 4.E-1, Abschnitt 1: eine Ziehung startet keine beliebigen Programme.
    #[test]
    fn ziehung_traegt_keinen_einzellauf() {
        let (_d, mut tm) = manager();
        let mut b = broker_mit_gcc(&mut tm);
        let aid = plan_freigegeben(&mut tm, &plan_fuer(&b, 8));
        ziehen(&mut tm, "c1", aid);
        let r = crate::harness::im_sandbox_ausfuehren(
            &mut tm,
            "c1",
            &mut b,
            &crate::harness::tests::lauf_mit(crate::harness::tests::JOB),
            &info(),
            &AtomicBool::new(false),
        );
        assert!(
            matches!(&r, Err(HarnessFehler::NichtZulaessig(g)) if g.contains("nur fuer GCC-Ketten")),
            "{r:?}"
        );
        assert_eq!(b.starts, 0);
        assert_eq!(tm.get("c1").expect("t").state, TaskState::Ready);
    }
}
