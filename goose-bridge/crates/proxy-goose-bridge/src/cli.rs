//! Befehlszeile `proxy-goose` (G-5): Goose-Sitzungen eines Task anlegen,
//! anzeigen und abmelden.
//!
//! ```text
//! proxy-goose projekt neu --ordner <ordner>
//! proxy-goose auftrag --projekt <ordner> [--einstellungen <datei>] [--auftrag-datei <datei>]
//!                     [--von <name>]
//! proxy-goose bericht (--projekt <ordner> | --task <id>) [--einstellungen <datei> | --db <datei>]
//! proxy-goose bereiche [--einstellungen <datei>]
//! proxy-goose zugriff zeigen --db <datei> --task <id>
//! proxy-goose zugriff freigeben --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose zugriff ablehnen --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose starten --db <datei> --task <id> --rolle <name> --arbeitsordner <ordner>
//!                     [--projekt <name>] [--kontext <tokens>]
//! proxy-goose sitzungen --db <datei>
//! proxy-goose abmelden --db <datei> --session <id>
//! proxy-goose pruefen --db <datei>
//! proxy-goose umgebung --db <datei> [--kontext <tokens>]
//! proxy-goose zug --db <datei> --task <id> --session <id> --arbeitsordner <ordner>
//!                 --regeln <datei> --profile <datei> [--auftrag <text>]
//!                 [--registry <datei>] [--max-schritte <n>]
//!                 [--frist-s <n>] [--mitschrift <datei>]
//!                 [--broker <exe> --broker-konfig <datei> [--pruefling <exe>]]
//! proxy-goose planen --db <datei> --task <id> --session <id> --arbeitsordner <ordner>
//!                    --regeln <datei> --profile <datei> [--auftrag <text>]
//!                    [--registry <datei>] [--max-schritte <n>]
//! proxy-goose schritt --db <datei> --task <workflow> --arbeitsordner <ordner>
//!                     --regeln <datei> --profile <datei> [--auftrag <text>] [--projekt <name>]
//!                     [--registry <datei>] [--max-schritte <n>]
//!                     [--frist-s <n>] [--mitschrift <datei>]
//!                     [--broker <exe> --broker-konfig <datei> [--pruefling <exe>]]
//! proxy-goose profil pruefen --profile <datei> [--profil <name>]
//! proxy-goose profil befehl --profile <datei> --profil <name>
//! proxy-goose store anlegen --db <datei>
//! proxy-goose plan vorlegen --db <datei> --task <id> (--plan <datei> | --vorlage <datei>
//!                           --broker <exe> --broker-konfig <datei>)
//! proxy-goose plan freigeben --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose plan ablehnen --db <datei> --task <id> --sha256 <hash> [--von <name>]
//! proxy-goose aufgabe anlegen --db <datei> --task <id> --titel <text> --auftrag-datei <datei>
//!                             [--projektordner <ordner> [--arbeitsbereich <ordner>
//!                             [--zugriff laufwerk]]]
//!                             [--von <name>]
//! proxy-goose aufgabe zeigen --db <datei> --task <id>
//! proxy-goose aufgabe freigeben --db <datei> --task <id> --sha256 <hash> --ohne-pruefplan
//!                               --von <name>
//! proxy-goose aufgabe beenden --db <datei> --task <id> --von <name> --grund <text>
//! proxy-goose aufgabe abbrechen --db <datei> --task <id> --von <name> --grund <text>
//! proxy-goose kennzahlen --db <datei> --task <id>
//! proxy-goose arbeitsplan zeigen --db <datei> --task <id>
//! proxy-goose arbeitsplan vorlegen --db <datei> --task <id> --datei <datei> --profile <datei>
//!                                  [--von <name>]
//! proxy-goose arbeitsplan freigeben --db <datei> --task <id> --sha256 <hash> --von <name>
//! proxy-goose arbeitsplan ablehnen --db <datei> --task <id> --sha256 <hash> --von <name>
//!                                  [--grund <text>]
//! proxy-goose arbeitsplan zurueckziehen --db <datei> --task <id> --sha256 <hash> --von <name>
//!                                       [--grund <text>]
//! proxy-goose arbeitsplan neu --db <datei> --task <id> --von <name> --grund <text>
//! proxy-goose broker zeigen --db <datei> --broker <exe> --broker-konfig <datei>
//! proxy-goose broker recover --db <datei> --von <name> --grund <text> --broker <exe>
//!                            --broker-konfig <datei> [--frist-s <n>]
//! proxy-goose broker einrichten --db <datei> --von <name> --grund <text> --broker <exe>
//!                               --broker-konfig <datei> [--frist-s <n>]
//! proxy-goose --version | --help
//! ```
//!
//! `starten` öffnet den Event Store über `proxy_sandbox::ablage::oeffnen`
//! (R-2), legt im Goose-Ordner neben dem Event Store eine Goose-Sitzung an
//! (`GooseMode::Auto`: entschieden wird nur über die Proxy-Richtlinie, der
//! Inspector beantwortet „Freigabe nötig“ mit Ablehnung) und verknüpft sie mit
//! dem Task (G-3). Lesende Befehle brauchen keine Sperre und legen nichts an.
//!
//! AP 4.G, D-G6: `plan vorlegen` legt einen Prüfplan (AP 4.E-1) für einen Task vor und zeigt
//! ihn kanonisch mit SHA-256, Läufen und Gültigkeit. `plan freigeben` und `plan ablehnen` tragen
//! die Entscheidung eines Menschen ein (`Principal::User`, Name aus `--von`, sonst `USERNAME`
//! bzw. `USER`), nur für den zuletzt vorgelegten Plan, dessen Hash genau angegeben ist, und nur
//! einmal; freigeben nur, solange der Plan gilt (RM-6). Das Modell erreicht die Befehlszeile nicht
//! (`shell` ist gesperrt).
//!
//! AP 4.G, G-V5: `zug` führt einen Zug von Goose für eine verknüpfte Sitzung aus
//! ([`crate::zug`]): Regeln (`--regeln`, `proxy-policy`) und Profile (`--profile`) liest
//! `proxy_sandbox::ablage::geschuetzt_lesen` (wie den Event Store: kein Link, nur für den eigenen
//! Benutzer beschreibbar). Den Broker startet nur das Programm `proxy-goose` unter Windows
//! ([`BrokerQuelle`]); ohne `--broker` gibt es keinen Prüflauf (Stop-Gate fail closed, D-E4).
//! `profil pruefen` prüft die Profildatei und mit `--profil` die laufenden Server (RM-2);
//! `profil befehl` zeigt die Befehlszeile für `llama-server` aus dem Profil und startet nichts
//! (D-G4). Kontext und Ausgabegrenze (IK-1a) kommen aus dem Profil.
//!
//! AP 4.I, I-V5 ([`crate::arbeitsplan`]): `aufgabe anlegen` legt einen Workflow-Task mit Auftrag
//! aus einer Datei an; `planen` nimmt dann den Auftrag aus dem Event Store (ohne `--auftrag`).
//! `aufgabe zeigen` und `arbeitsplan zeigen` lesen nur. `arbeitsplan vorlegen` legt einen Plan
//! vor, den ein Mensch als Datei geschrieben hat (D-I8). `arbeitsplan freigeben`, `ablehnen` und
//! `zurueckziehen` tragen die Entscheidung eines Menschen ein: nur mit `--von` und dem Hash des
//! zuletzt vorgelegten Plans; nach Ablehnen oder Zurückziehen führt das System einen wartenden
//! Workflow nach `PLANNING` zurück, der Grund geht als Daten in den nächsten PLAN-Zug.
//! AP 4.I, I-V7 ([`crate::planaenderung`]): `arbeitsplan neu` verlangt eine neue Version: Freigabe
//! zurückgezogen, offene Schritt-Tasks abgebrochen, Workflow zurück nach `PLANNING`.
//!
//! AP 4.J-a, J-V4: `broker zeigen` und `broker recover` (Modul `cli/broker.rs`,
//! [`BrokerQuelle::abgleichen`]): Recovery eines im Prüflauf verlorenen Auftrags mit der Freigabe
//! eines Menschen, bestätigt über die Standardeingabe ([`run_mit_eingabe`]).
//!
//! AP 4.K-a, K-V3 (F-K3 bis F-K6, ADR-028): `store anlegen` legt einen neuen Event Store an und
//! ersetzt nie etwas; `broker einrichten` legt das erste Journal des Brokers an, bestätigt wie
//! `broker recover`; `plan vorlegen --vorlage` füllt Ablaufzeit und Broker-Bindung einer Vorlage vom
//! laufenden Broker; `aufgabe freigeben --ohne-pruefplan` und `aufgabe beenden`
//! ([`crate::ohne_pruefplan`]) führen eine Aufgabe, die kein Prüfplan bauen kann; `zug` nimmt ohne
//! `--auftrag` den Auftrag aus dem Event Store ([`crate::zug::zugauftrag`]); `kennzahlen`
//! ([`crate::kennzahlen`]) liest nur.
//!
//! AP 4.K-a, K-V4 (F-K9): `--frist-s` und `--mitschrift` für `zug` und `schritt`
//! ([`crate::steuerung`]). Lesende Befehle öffnen den Event Store nur zum Lesen und laufen auch,
//! während ein anderer Prozess einen Zug ausführt.
//!
//! AP 4.L, L-1: `--spur` für `zug`, `planen` und `schritt` nimmt die Diagnosespur auf
//! ([`crate::spur`], Ordner außerhalb des Arbeitsordners, je Aufruf eine neue Datei). Sie enthält
//! keine Texte; `--spur-inhalte ja` legt Texte getrennt ab. Auswerten: `proxy diagnose auswerten`.
//!
//! AP 4, Schritt 5 (ADR-036, Modul [`auftrag`]): `projekt neu` legt die Vorlage eines eigenen
//! C-Projekts an, `auftrag` führt einen Auftrag darin von der Beschreibung bis zum Bericht und ruft
//! dafür die Befehle oben auf, `bericht` liest nur. `aufgabe abbrechen` gibt eine offene Aufgabe auf
//! ([`crate::arbeitsplan::abbrechen`]).
//!
//! AP 4, Schritt 6b (ADR-038, Modul [`zugriff`]): `bereiche` zeigt, was das Modell mit den jetzigen
//! Einstellungen lesen und ändern darf. `zugriff freigeben` und `zugriff ablehnen` tragen die
//! Entscheidung eines Menschen über einen Ordner oder eine Datei außerhalb des Projekts ein; `auftrag`
//! ruft sie nach seiner Rückfrage auf.
//!
//! ADR-049 (Modul [`shell`]): `shell vorlegen` und `shell freigeben` für die Projekt-Shell eines Auftrags,
//! `uebernahme zeigen` und `uebernahme freigeben` für Baudateien, Skripte und Löschungen aus seiner
//! Arbeitskopie.
//!
//! Exit-Codes: 0 in Ordnung, 1 Fehler, 3 `auftrag` endete nicht fertig und geprüft, 4 Event Store
//! oder Verknüpfung inkonsistent.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use goose::config::GooseMode;
use goose::session::session_manager::SessionType;
use goose::session::SessionManager;
use proxy_diagnostics::{Schritt, Spur};
use proxy_models::Profile;
use proxy_policy::fs::RealFs;
use proxy_policy::path::PathFlavor;
use proxy_policy::Policy;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_sandbox::prueflauf::vorgelegter_plan;
use proxy_sandbox::pruefplan::{PlanVorlage, Pruefplan, MAX_PLAN_BYTES};
use proxy_store::Store;
use proxy_tasks::{ApprovalStatus, Principal, TaskManager};
use serde_json::{json, Value};

mod aufgaben;
pub mod auftrag;
mod broker;
mod shell;
mod wissen;
mod zugriff;

use crate::abbildung::Sitzung;
use crate::arbeitsplan::Art;
use crate::modell::{prozessumgebung, server_pruefen, Modellzugang, PROPS_FRIST};
use crate::pruefung::{BrokerZugang, KeinBroker};
use crate::steuerung::{Mitschrift, Zugsteuerung};
use crate::umgebung::{self, Umgebung};
use crate::verknuepfung::{self, Verknuepfung};
use crate::zug::{self as zugmodul, Zugangaben};
use crate::Bridge;

pub const USAGE: &str = "\
usage:
  proxy-goose projekt neu --ordner <dir>
  proxy-goose auftrag --projekt <dir> [--einstellungen <file>] [--auftrag-datei <file>]
                      [--von <name>]
                      (guided: assignment, work plan, check plan, steps, report)
  proxy-goose bericht (--projekt <dir> | --task <id>) [--einstellungen <file> | --db <file>]
  proxy-goose bereiche [--einstellungen <file>]
  proxy-goose zugriff zeigen --db <file> --task <id>
  proxy-goose zugriff freigeben --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose zugriff ablehnen --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose shell vorlegen --db <file> --task <id> --broker <exe> --broker-konfig <file>
  proxy-goose shell zeigen --db <file> --task <id>
  proxy-goose shell freigeben --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose shell ablehnen --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose uebernahme zeigen --db <file> --task <id>
  proxy-goose uebernahme freigeben --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose uebernahme ablehnen --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose starten --db <file> --task <id> --rolle <name> --arbeitsordner <dir>
                      [--projekt <name>] [--kontext <tokens>]
  proxy-goose sitzungen --db <file>
  proxy-goose abmelden --db <file> --session <id>
  proxy-goose pruefen --db <file>
  proxy-goose umgebung --db <file> [--kontext <tokens>]
  proxy-goose zug --db <file> --task <id> --session <id> --arbeitsordner <dir>
                  --regeln <file> --profile <file> [--auftrag <text>]
                  [--registry <file>] [--max-schritte <n>]
                  [--frist-s <seconds>] [--mitschrift <new file>]
                  [--spur <dir> [--spur-inhalte ja]]
                  [--broker <exe> --broker-konfig <file> [--pruefling <exe>]]
  proxy-goose planen --db <file> --task <id> --session <id> --arbeitsordner <dir>
                     --regeln <file> --profile <file> [--auftrag <text>]
                     [--registry <file>] [--max-schritte <n>]
                     [--spur <dir> [--spur-inhalte ja]]
  proxy-goose schritt --db <file> --task <workflow> --arbeitsordner <dir>
                      --regeln <file> --profile <file> [--auftrag <text>]
                      [--projekt <name>] [--registry <file>] [--max-schritte <n>]
                      [--straenge <n>] [--frist-s <seconds>] [--mitschrift <new file>]
                      [--spur <dir> [--spur-inhalte ja]]
                      [--broker <exe> --broker-konfig <file> [--pruefling <exe>]]
  proxy-goose profil pruefen --profile <file> [--profil <name>]
  proxy-goose profil befehl --profile <file> --profil <name>
  proxy-goose store anlegen --db <file>
  proxy-goose plan vorlegen --db <file> --task <id> (--plan <file> | --vorlage <file>
                            --broker <exe> --broker-konfig <file>)
  proxy-goose plan freigeben --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose plan ablehnen --db <file> --task <id> --sha256 <hash> [--von <name>]
  proxy-goose aufgabe anlegen --db <file> --task <id> --titel <text> --auftrag-datei <file>
                              [--projektordner <dir> [--arbeitsbereich <dir>
                              [--zugriff laufwerk]]]
                              [--von <name>]
  proxy-goose aufgabe zeigen --db <file> --task <id>
  proxy-goose aufgabe freigeben --db <file> --task <id> --sha256 <hash of the assignment>
                                --ohne-pruefplan --von <name>
                                (runs without any check; the task can only end NOT_VERIFIED)
  proxy-goose aufgabe beenden --db <file> --task <id> --von <name> --grund <text>
  proxy-goose aufgabe abbrechen --db <file> --task <id> --von <name> --grund <text>
  proxy-goose kennzahlen --db <file> --task <id>
  proxy-goose arbeitsplan zeigen --db <file> --task <id>
  proxy-goose arbeitsplan vorlegen --db <file> --task <id> --datei <file> --profile <file>
                                   [--von <name>]
  proxy-goose arbeitsplan freigeben --db <file> --task <id> --sha256 <hash> --von <name>
  proxy-goose arbeitsplan ablehnen --db <file> --task <id> --sha256 <hash> --von <name>
                                   [--grund <text>]
  proxy-goose arbeitsplan zurueckziehen --db <file> --task <id> --sha256 <hash> --von <name>
                                        [--grund <text>]
  proxy-goose arbeitsplan neu --db <file> --task <id> --von <name> --grund <text>
  proxy-goose broker zeigen --db <file> --broker <exe> --broker-konfig <file>
  proxy-goose broker recover --db <file> --von <name> --grund <text>
                             --broker <exe> --broker-konfig <file> [--frist-s <n>]
                             (asks for a typed confirmation on standard input)
  proxy-goose broker einrichten --db <file> --von <name> --grund <text>
                                --broker <exe> --broker-konfig <file> [--frist-s <n>]
                                (first journal only; asks for a typed confirmation)
  proxy-goose wissen anlegen --db <file> --arbeitsordner <dir> --von <name> --titel <text>
                             --datei <file> (--dateien <a,b> | --ohne-dateien)
                             [--projekt <name>]
                             (the model reads this text and it is kept: no keys or passwords)
  proxy-goose wissen zeigen --db <file> --arbeitsordner <dir> [--id <id>]
  proxy-goose wissen zurueckziehen --db <file> --id <id> --von <name> [--grund <text>]
  proxy-goose --version | --help

exit codes: 0 ok, 1 error, 3 auftrag ended without a finished and checked result,
            4 store or links inconsistent
";

type Optionen<'a> = Vec<(&'a str, &'a str)>;

const STARTEN: &[&str] = &["db", "task", "rolle", "arbeitsordner", "projekt", "kontext"];
const ZUG: &[&str] = &[
    "db",
    "task",
    "session",
    "arbeitsordner",
    "regeln",
    "profile",
    "auftrag",
    "registry",
    "max-schritte",
    "frist-s",
    "mitschrift",
    "spur",
    "spur-inhalte",
    "broker",
    "broker-konfig",
    "pruefling",
];
/// AP 4.I, I-V4: Optionen von `planen` (wie `zug`, ohne Broker).
const PLANEN: &[&str] = &[
    "db",
    "task",
    "session",
    "arbeitsordner",
    "regeln",
    "profile",
    "auftrag",
    "registry",
    "max-schritte",
    "spur",
    "spur-inhalte",
];
/// AP 4.I, I-V6: Optionen von `schritt` (Sitzungen legt der Ablauf je Schritt selbst an);
/// AP 4.I-b, I-V12: `straenge`.
const SCHRITT: &[&str] = &[
    "db",
    "task",
    "arbeitsordner",
    "regeln",
    "profile",
    "auftrag",
    "projekt",
    "registry",
    "max-schritte",
    "frist-s",
    "mitschrift",
    "spur",
    "spur-inhalte",
    "straenge",
    "broker",
    "broker-konfig",
    "pruefling",
];
/// Größte Regeldatei für `zug`.
pub const MAX_REGELN_BYTES: u64 = 256 * 1024;

/// Broker für einen Zug: wie er gestartet und mit dem Event Store abgeglichen wird.
#[derive(Debug, Clone)]
pub struct BrokerAngaben {
    pub exe: PathBuf,
    pub konfig: PathBuf,
    /// Pfad von `programm.pruefling` der Broker-Konfiguration (AP 4.E-b); ohne: Rezepte mit
    /// Testschritt werden abgelehnt.
    pub pruefling: Option<PathBuf>,
}

/// Startet den Broker für `zug`. Die Bibliothek startet keine Prozesse (G-4): das Programm
/// `proxy-goose` bringt unter Windows eine Quelle über `proxy_sandbox::launcher` mit.
pub trait BrokerQuelle {
    fn starten(
        &self,
        angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String>;

    /// AP 4.J-a, J-V4: Startet den Broker und gleicht ihn mit dem Event Store ab
    /// (`proxy_sandbox::abgleich::verbinden`), ohne die Lage `Bereit` zu verlangen; nur für
    /// `proxy-goose broker`. Ohne eigene Umsetzung: nicht möglich.
    fn abgleichen(
        &self,
        angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn AbgeglichenerBroker>, String> {
        let _ = (angaben, tm);
        Err("this program cannot start the sandbox broker (only proxy-goose on Windows)".into())
    }
}

/// AP 4.J-a, J-V4: Ein gestarteter, abgeglichener Broker in seiner Lage (auch Recovery, ohne
/// Journal oder Integrität). Endet der Wert, endet der Broker.
pub trait AbgeglichenerBroker {
    /// Lage nach dem Abgleich.
    fn lage(&self) -> &proxy_sandbox::abgleich::Lage;
    /// Verbindung für eine Aktion mit Freigabe (`recover`).
    fn dienst(&mut self) -> &mut dyn proxy_sandbox::harness::SandboxDienst;
}

/// Ohne Broker: `--broker` wird abgelehnt.
pub struct OhneBroker;

impl BrokerQuelle for OhneBroker {
    fn starten(
        &self,
        _angaben: &BrokerAngaben,
        _tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        Err("this program cannot start the sandbox broker (only proxy-goose on Windows)".into())
    }
}

/// `--name wert`; jede Option muss bekannt sein und darf nur einmal vorkommen.
fn optionen<'a>(args: &'a [String], bekannt: &[&str]) -> Result<Optionen<'a>, String> {
    let mut aus: Optionen<'a> = Vec::new();
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let name = k
            .strip_prefix("--")
            .filter(|n| bekannt.contains(n))
            .ok_or_else(|| format!("unknown argument {k:?}"))?;
        let v = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
        if aus.iter().any(|(n, _)| *n == name) {
            return Err(format!("--{name} given twice"));
        }
        aus.push((name, v));
    }
    Ok(aus)
}

fn wert<'a>(o: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    o.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn noetig<'a>(o: &[(&str, &'a str)], name: &str) -> Result<&'a str, String> {
    wert(o, name).ok_or_else(|| format!("--{name} is required"))
}

fn kontext(o: &[(&str, &str)]) -> Result<u32, String> {
    match wert(o, "kontext") {
        None => Ok(umgebung::STANDARD_KONTEXT),
        Some(k) => k
            .parse::<u32>()
            .ok()
            .filter(|k| *k >= 1_024)
            .ok_or_else(|| format!("--kontext {k:?}: whole number of tokens, at least 1024")),
    }
}

/// Umgebung zum Event Store `--db` (für `main`, vor dem Start des Laufzeitsystems). Für `zug`
/// kommt der Kontext aus der Profildatei: der kleinste Kontext je Slot unter den Servern, die das
/// Routing erreicht (die Ausgabegrenze gilt für den ganzen Prozess, IK-1a).
pub fn umgebung_fuer(args: &[String]) -> Result<Option<Umgebung>, String> {
    match args.first().map(String::as_str) {
        Some("starten") => {
            let o = optionen(&args[1..], STARTEN)?;
            Ok(Some(Umgebung {
                goose_wurzel: umgebung::goose_wurzel(Path::new(noetig(&o, "db")?))?,
                kontext_tokens: kontext(&o)?,
            }))
        }
        // Schritt 5: der geführte Befehl plant und führt Schritte im selben Prozess aus
        Some("auftrag") => {
            let e = auftrag::einstellungen_aus(&optionen(&args[1..], auftrag::AUFTRAG)?)?;
            let p = profile_lesen(&e.modellprofil.to_string_lossy())?;
            Ok(Some(Umgebung {
                goose_wurzel: umgebung::goose_wurzel(&e.event_store)?,
                kontext_tokens: kleinster_kontext(&p)?,
            }))
        }
        Some(befehl @ ("zug" | "planen" | "schritt")) => {
            let o = optionen(
                &args[1..],
                match befehl {
                    "zug" => ZUG,
                    "planen" => PLANEN,
                    _ => SCHRITT,
                },
            )?;
            let p = profile_lesen(noetig(&o, "profile")?)?;
            Ok(Some(Umgebung {
                goose_wurzel: umgebung::goose_wurzel(Path::new(noetig(&o, "db")?))?,
                kontext_tokens: kleinster_kontext(&p)?,
            }))
        }
        _ => Ok(None),
    }
}

/// Liest die Profildatei geschützt (RM-4) und prüft sie (RM-1, RM-3).
pub fn profile_lesen(pfad: &str) -> Result<Profile, String> {
    let text = proxy_sandbox::ablage::geschuetzt_lesen(Path::new(pfad), proxy_models::MAX_BYTES)
        .map_err(|e| format!("profile file {pfad:?}: {e}"))?;
    Profile::aus_toml(&text).map_err(|e| e.to_string())
}

/// Kleinster Kontext je Slot unter den gerouteten Servern.
fn kleinster_kontext(p: &Profile) -> Result<u32, String> {
    p.optionen()
        .into_iter()
        .filter_map(|s| p.ziel(s).map(|(_, server)| server.kontext))
        .min()
        .ok_or_else(|| "the profile file routes no stage".to_owned())
}

fn ausgeben(out: &mut dyn Write, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    writeln!(out, "{text}").map_err(|e| e.to_string())
}

/// Führt die Befehlszeile aus und gibt den Exit-Code zurück (ohne Broker, siehe [`run_mit`]).
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run_mit(args, out, err, &OhneBroker)
}

/// Wie [`run`], mit einer Quelle für den Broker von `zug`.
pub fn run_mit(
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
    broker: &dyn BrokerQuelle,
) -> i32 {
    run_mit_schrittoptionen(
        args,
        out,
        err,
        broker,
        crate::ablauf::Schrittoptionen::default(),
    )
}

/// Wie [`run_mit`], mit Optionen für `schritt` (AP 4.I-b, I-V11: Arbeitskopie auch bei K = 1).
/// Das Programm `proxy-goose` ruft [`run_mit`]: Kopien gibt es dort nur in einer Runde (Planfeld
/// `parallel` > 1, I-V12); diese Fassung ist für Tests. `--straenge` setzt
/// [`crate::ablauf::Schrittoptionen::straenge`].
pub fn run_mit_schrittoptionen(
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
    broker: &dyn BrokerQuelle,
    schrittoptionen: crate::ablauf::Schrittoptionen,
) -> i32 {
    ausfuehren(args, None, out, err, broker, schrittoptionen)
}

/// AP 4.J-a, J-V4: Wie [`run_mit`], mit der Standardeingabe für die Bestätigung von
/// `broker recover`. Das Programm `proxy-goose` ruft diese Fassung.
pub fn run_mit_eingabe(
    args: &[String],
    eingabe: &mut dyn std::io::BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
    broker: &dyn BrokerQuelle,
) -> i32 {
    ausfuehren(
        args,
        Some(eingabe),
        out,
        err,
        broker,
        crate::ablauf::Schrittoptionen::default(),
    )
}

/// Stapelgröße des Arbeitsthreads von [`programm`] (8 MiB, wie `RUST_MIN_STACK` der Goose-CI).
const ARBEITSSTAPEL: usize = 8 * 1024 * 1024;

/// Das ganze Programm `proxy-goose` mit seinen Argumenten, Ein- und Ausgaben; liefert den Exit-Code.
/// Als Erstes in `main` aufrufen: setzt die Umgebung für Goose, solange nur dieser Thread läuft.
pub fn programm(quelle: &(dyn BrokerQuelle + Sync)) -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Vor allem anderen: eigener Goose-Ordner, Ausgabegrenze IK-1a, fremde GOOSE_* entfernt
    if let Err(e) = umgebung_fuer(&args).and_then(|u| u.map(|u| u.anwenden()).transpose()) {
        let _ = writeln!(std::io::stderr(), "error: {e}");
        return 1;
    }
    // Die Arbeit läuft in einem eigenen Thread mit größerem Stapel: Goose baut tiefe
    // async-Stapel, und der Hauptthread hat unter Windows nur 1 MiB (I-V8, Befund aus der
    // Windows-CI: Debug-Build lief im ersten Modellaufruf über).
    std::thread::scope(|s| {
        let arbeit = std::thread::Builder::new()
            .name("proxy-goose".to_owned())
            .stack_size(ARBEITSSTAPEL)
            .spawn_scoped(s, || {
                // AP 4.J-a, J-V4: Standardeingabe für die Bestätigung von `broker recover`
                run_mit_eingabe(
                    &args,
                    &mut std::io::stdin().lock(),
                    &mut std::io::stdout().lock(),
                    &mut std::io::stderr().lock(),
                    quelle,
                )
            });
        match arbeit.map(|t| t.join()) {
            Ok(Ok(code)) => code,
            // Panik im Arbeitsthread: die Meldung hat Rust schon ausgegeben
            Ok(Err(_)) => 101,
            Err(e) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "error: cannot start the worker thread: {e}"
                );
                1
            }
        }
    })
}

fn ausfuehren(
    args: &[String],
    eingabe: Option<&mut dyn std::io::BufRead>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    broker: &dyn BrokerQuelle,
    schrittoptionen: crate::ablauf::Schrittoptionen,
) -> i32 {
    let woerter: Vec<&str> = args.iter().map(String::as_str).collect();
    let ergebnis = match woerter.as_slice() {
        ["--version"] => writeln!(out, "proxy-goose {}", env!("CARGO_PKG_VERSION"))
            .map(|_| 0)
            .map_err(|e| e.to_string()),
        ["--help"] | ["-h"] => write!(out, "{USAGE}").map(|_| 0).map_err(|e| e.to_string()),
        ["starten", ..] => starten(&args[1..], out),
        ["sitzungen", ..] => sitzungen(&args[1..], out),
        ["abmelden", ..] => abmelden(&args[1..], out),
        ["pruefen", ..] => pruefen(&args[1..], out),
        ["umgebung", ..] => umgebung_zeigen(&args[1..], out),
        ["zug", ..] => zug(&args[1..], out, broker),
        ["planen", ..] => planen(&args[1..], out),
        ["schritt", ..] => schritt(&args[1..], out, broker, schrittoptionen),
        ["profil", "pruefen", ..] => profil_pruefen(&args[2..], out),
        ["profil", "befehl", ..] => profil_befehl(&args[2..], out),
        ["store", "anlegen", ..] => store_anlegen(&args[2..], out),
        ["plan", "vorlegen", ..] => plan_vorlegen(&args[2..], out, broker),
        ["plan", "freigeben", ..] => plan_entscheiden(&args[2..], true, out),
        ["plan", "ablehnen", ..] => plan_entscheiden(&args[2..], false, out),
        ["aufgabe", "anlegen", ..] => aufgaben::aufgabe_anlegen(&args[2..], out),
        ["aufgabe", "zeigen", ..] => aufgaben::aufgabe_zeigen(&args[2..], out),
        ["aufgabe", "freigeben", ..] => aufgaben::aufgabe_freigeben(&args[2..], out),
        ["aufgabe", "beenden", ..] => aufgaben::aufgabe_beenden(&args[2..], out),
        ["aufgabe", "abbrechen", ..] => aufgaben::aufgabe_abbrechen(&args[2..], out),
        ["projekt", "neu", ..] => auftrag::projekt_neu(&args[2..], out),
        ["auftrag", ..] => auftrag::auftrag(&args[1..], eingabe, out, err, broker),
        ["bericht", ..] => auftrag::bericht(&args[1..], out),
        ["bereiche", ..] => zugriff::bereiche(&args[1..], out),
        ["zugriff", "zeigen", ..] => zugriff::zeigen(&args[2..], out),
        ["zugriff", "freigeben", ..] => zugriff::entscheiden(&args[2..], true, out),
        ["zugriff", "ablehnen", ..] => zugriff::entscheiden(&args[2..], false, out),
        ["shell", "vorlegen", ..] => shell::vorlegen(&args[2..], out, broker),
        ["shell", "zeigen", ..] => shell::zeigen(&args[2..], out),
        ["shell", "freigeben", ..] => shell::entscheiden(&args[2..], true, out),
        ["shell", "ablehnen", ..] => shell::entscheiden(&args[2..], false, out),
        ["uebernahme", "zeigen", ..] => shell::uebernahme_zeigen(&args[2..], out),
        ["uebernahme", "freigeben", ..] => shell::uebernahme_entscheiden(&args[2..], true, out),
        ["uebernahme", "ablehnen", ..] => shell::uebernahme_entscheiden(&args[2..], false, out),
        ["kennzahlen", ..] => aufgaben::kennzahlen(&args[1..], out),
        ["arbeitsplan", "zeigen", ..] => aufgaben::arbeitsplan_zeigen(&args[2..], out),
        ["arbeitsplan", "vorlegen", ..] => aufgaben::arbeitsplan_vorlegen(&args[2..], out),
        ["arbeitsplan", "freigeben", ..] => aufgaben::arbeitsplan_freigeben(&args[2..], out),
        ["arbeitsplan", "ablehnen", ..] => {
            aufgaben::arbeitsplan_zuruecknehmen(&args[2..], Art::Abgelehnt, out)
        }
        ["arbeitsplan", "zurueckziehen", ..] => {
            aufgaben::arbeitsplan_zuruecknehmen(&args[2..], Art::Zurueckgezogen, out)
        }
        ["arbeitsplan", "neu", ..] => aufgaben::arbeitsplan_neu(&args[2..], out),
        ["wissen", "anlegen", ..] => wissen::anlegen(&args[2..], out),
        ["wissen", "zeigen", ..] => wissen::zeigen(&args[2..], out),
        ["wissen", "zurueckziehen", ..] => wissen::zurueckziehen(&args[2..], out),
        ["broker", "zeigen", ..] => broker::zeigen(&args[2..], out, broker),
        ["broker", "recover", ..] => broker::recover(&args[2..], eingabe, out, err, broker),
        ["broker", "einrichten", ..] => broker::einrichten(&args[2..], eingabe, out, err, broker),
        _ => Err(format!("unknown command\n{USAGE}")),
    };
    match ergebnis {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            1
        }
    }
}

/// AP 4.K-a (F-K4): der einzige Befehl, der einen Event Store anlegt; er ersetzt nie etwas
/// (`proxy_sandbox::ablage::anlegen`: Ordner und Datei nur für den eigenen Benutzer beschreibbar,
/// kein Link, keine vorhandene Datei).
fn store_anlegen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db"])?;
    let db = Path::new(noetig(&o, "db")?);
    let mut ablage = proxy_sandbox::ablage::anlegen(db).map_err(|e| e.to_string())?;
    verknuepfung::einrichten(ablage.tm()).map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "db": db.to_string_lossy(),
            "ordner": ablage.ordner().to_string_lossy(),
            "naechster_schritt": "proxy-goose aufgabe anlegen; for check runs first proxy-goose \
                                  broker einrichten",
        }),
    )?;
    Ok(0)
}

/// Der Event Store muss existieren: kein Befehl außer `store anlegen` legt einen neuen an.
fn vorhandene_db(o: &[(&str, &str)]) -> Result<PathBuf, String> {
    let db = PathBuf::from(noetig(o, "db")?);
    if !db.is_file() {
        return Err(format!("database {db:?} does not exist"));
    }
    Ok(db)
}

/// Nur lesen: ohne Sperre und ohne eine Änderung am Event Store, auch während ein anderer Prozess
/// schreibt; ein Stand für die ganze Ausgabe.
fn lesend(db: &Path) -> Result<TaskManager, String> {
    let store = Store::open_read_only(db).map_err(|e| e.to_string())?;
    TaskManager::new(store).map_err(|e| e.to_string())
}

fn als_json(v: &Verknuepfung) -> Value {
    json!({
        "session_id": v.session_id,
        "task_id": v.sitzung.task_id,
        "rolle": v.sitzung.rolle,
        "projekt": v.sitzung.projekt,
        "arbeitsordner": v.sitzung.arbeitsordner.to_string_lossy(),
        "aktiv": v.aktiv,
    })
}

fn starten(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, STARTEN)?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let rolle = noetig(&o, "rolle")?;
    let arbeitsordner = PathBuf::from(noetig(&o, "arbeitsordner")?);
    if !arbeitsordner.is_absolute() || !arbeitsordner.is_dir() {
        return Err(format!(
            "--arbeitsordner {arbeitsordner:?} must be an existing absolute directory"
        ));
    }
    let u = Umgebung {
        goose_wurzel: umgebung::goose_wurzel(&db)?,
        kontext_tokens: kontext(&o)?,
    };
    let sitzung = Sitzung {
        task_id: task_id.to_owned(),
        rolle: rolle.to_owned(),
        projekt: wert(&o, "projekt").map(str::to_owned),
        arbeitsordner: arbeitsordner.clone(),
    };

    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let task = ablage.tm().get(task_id).map_err(|e| e.to_string())?;
    if task.state.is_final() {
        return Err(format!(
            "task {task_id} is {}; no new Goose session",
            task.state.as_str()
        ));
    }
    verknuepfung::einrichten(ablage.tm()).map_err(|e| e.to_string())?;
    u.ordner_anlegen()?;

    let laufzeit = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let goose = SessionManager::new(u.goose_wurzel.join("data"));
    let session = laufzeit
        .block_on(goose.create_session(
            arbeitsordner,
            format!("proxy:{task_id}"),
            SessionType::User,
            GooseMode::Auto,
        ))
        .map_err(|e| format!("Goose session not created: {e}"))?;
    verknuepfung::anmelden(ablage.tm(), &session.id, &sitzung).map_err(|e| {
        format!(
            "Goose session {} created but not linked (all its tool calls are denied): {e}",
            session.id
        )
    })?;

    ausgeben(
        out,
        &json!({
            "session_id": session.id,
            "task_id": task_id,
            "rolle": rolle,
            "projekt": sitzung.projekt,
            "arbeitsordner": sitzung.arbeitsordner.to_string_lossy(),
            "goose_wurzel": u.goose_wurzel.to_string_lossy(),
            "goose_mode": "auto",
        }),
    )?;
    Ok(0)
}

fn sitzungen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let liste = verknuepfung::lesen(&tm, None).map_err(|e| e.to_string())?;
    ausgeben(out, &Value::Array(liste.iter().map(als_json).collect()))?;
    Ok(0)
}

fn abmelden(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "session"])?;
    let db = vorhandene_db(&o)?;
    let session = noetig(&o, "session")?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    verknuepfung::einrichten(ablage.tm()).map_err(|e| e.to_string())?;
    verknuepfung::abmelden(ablage.tm(), session).map_err(|e| e.to_string())?;
    let v = verknuepfung::lesen(ablage.tm(), Some(session)).map_err(|e| e.to_string())?;
    ausgeben(out, &Value::Array(v.iter().map(als_json).collect()))?;
    Ok(0)
}

fn pruefen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    let kette = tm.store().verify_chain();
    let projektion = tm.projection_matches_events().map_err(|e| e.to_string())?;
    let verknuepfung = verknuepfung::pruefen(&tm).map_err(|e| e.to_string())?;
    let ok = kette.is_ok() && projektion && verknuepfung;
    ausgeben(
        out,
        &json!({
            "ok": ok,
            "chain": match &kette {
                Ok(n) => json!({ "ok": true, "events": n }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            "projection_matches_events": projektion,
            "goose_links_match_events": verknuepfung,
        }),
    )?;
    Ok(if ok { 0 } else { 4 })
}

fn umgebung_zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "kontext"])?;
    let u = Umgebung {
        goose_wurzel: umgebung::goose_wurzel(Path::new(noetig(&o, "db")?))?,
        kontext_tokens: kontext(&o)?,
    };
    let namen: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .collect();
    let setzen: serde_json::Map<String, Value> = u
        .variablen()?
        .into_iter()
        .map(|(k, v)| (k.to_owned(), Value::String(v)))
        .collect();
    ausgeben(
        out,
        &json!({
            "kontext_tokens": u.kontext_tokens,
            "setzen": setzen,
            "entfernen": u.zu_entfernen(namen.iter().map(String::as_str)),
        }),
    )?;
    Ok(0)
}

/// Liest höchstens `max` Bytes UTF-8 aus `pfad`; größer: Fehler.
fn begrenzt_lesen(pfad: &Path, max: usize) -> Result<String, String> {
    use std::io::Read;
    let datei = std::fs::File::open(pfad).map_err(|e| format!("{pfad:?}: {e}"))?;
    let mut text = String::new();
    datei
        .take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|e| format!("{pfad:?}: {e}"))?;
    if text.len() > max {
        return Err(format!("{pfad:?} is larger than {max} bytes"));
    }
    Ok(text)
}

/// Prüfplan vorlegen: fertig aus `--plan` oder (AP 4.K-a, F-K6) aus `--vorlage`, dann mit Ablaufzeit
/// und Broker-Bindung vom laufenden, abgeglichenen Broker. Freigegeben wird immer der ganze Plan.
fn plan_vorlegen(
    args: &[String],
    out: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
) -> Result<i32, String> {
    let o = optionen(
        args,
        &["db", "task", "plan", "vorlage", "broker", "broker-konfig"],
    )?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let lesen = |pfad: &str| begrenzt_lesen(Path::new(pfad), MAX_PLAN_BYTES);
    let broker = broker_angaben(&o)?;
    let (fertig, vorlage) =
        match (wert(&o, "plan"), wert(&o, "vorlage"), broker) {
            (Some(p), None, None) => (Some(Pruefplan::aus_json(&lesen(p)?)?), None),
            (None, Some(v), Some(b)) => (None, Some((PlanVorlage::aus_json(&lesen(v)?)?, b))),
            _ => return Err(
                "give either --plan <file>, or --vorlage <file> with --broker and --broker-konfig"
                    .into(),
            ),
        };
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let tm = ablage.tm();
    // ohne die Aufgabe startet kein Broker
    tm.get(task_id).map_err(|e| e.to_string())?;
    let plan = match (fertig, vorlage) {
        (Some(p), _) => p,
        (None, Some((mut v, angaben))) => {
            // AP 4.K-d, V5: ohne Angabe 8 Läufe je Schritt des vorgelegten Arbeitsplans, höchstens
            // 32; die Zahl steht im Plan, den der Mensch freigibt
            if v.max_laeufe.is_none() {
                v.max_laeufe = Some(tm.check_run_limit(task_id).map_err(|e| e.to_string())?);
            }
            let mut zugang = quelle.starten(&angaben, tm)?;
            let (info, tabelle, programme) = {
                let c = zugang.verbinden(tm)?;
                (
                    c.info.clone(),
                    c.dienst.garantien().tabelle_version,
                    c.programme.clone(),
                )
            };
            drop(zugang);
            let mut p = v.plan(tm.store().now_ms(), &info, tabelle, &programme)?;
            // ADR-043: Programmstarts zählen für sich, mit derselben Grenze wie die Prüfläufe
            if crate::start::rezept(&p).is_some() {
                p.max_starts = Some(tm.check_run_limit(task_id).map_err(|e| e.to_string())?);
            }
            p
        }
        (None, None) => return Err("--plan or --vorlage is required".into()),
    };
    plan.pruefen(tm.store().now_ms())?;
    let sha = plan.sha256();
    let wert = serde_json::to_value(&plan).map_err(|e| e.to_string())?;
    let a = tm
        .present_check_plan(task_id, sha.as_str(), &wert, &Principal::System)
        .map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": sha.as_str(),
            "approval_id": a.id,
            "status": a.status.as_str(),
            "max_laeufe": plan.max_laeufe,
            "max_starts": plan.max_starts,
            "gueltig_bis_ms": plan.gueltig_bis_ms,
            "fuehrt_programme_aus": plan.fuehrt_programme_aus(),
            "zusammenfassung": plan.zusammenfassung(),
            "kanonisch": plan.kanonisch(),
            "entscheidung": "a human reviews the plan and runs `proxy-goose plan freigeben` or \
                             `plan ablehnen` with this sha256",
        }),
    )?;
    Ok(0)
}

/// Name des Menschen, der entscheidet: `--von`, sonst `USERNAME` (Windows) bzw. `USER`.
fn mensch(von: Option<&str>) -> Result<String, String> {
    let name = von
        .map(str::to_owned)
        .or_else(|| std::env::var("USERNAME").ok())
        .or_else(|| std::env::var("USER").ok())
        .ok_or("--von <name> is required (USERNAME and USER are not set)")?;
    let name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(format!(
            "name {name:?}: 1 to 64 characters, no control characters"
        ));
    }
    Ok(name)
}

/// RM-6: Entscheidung über den zuletzt vorgelegten Plan, nur mit seinem Hash und nur einmal.
fn plan_entscheiden(args: &[String], frei: bool, out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let sha = noetig(&o, "sha256")?;
    Sha256Hex::neu(sha).map_err(|_| format!("--sha256 {sha:?}: 64 lowercase hex digits"))?;
    let von = mensch(wert(&o, "von"))?;
    let mut ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let tm = ablage.tm();
    let (plan, approval_id) = vorgelegter_plan(tm, task_id)?;
    let neu = plan.sha256();
    if neu.as_str() != sha {
        return Err(format!(
            "--sha256 {sha} is not the latest check plan of task {task_id} (latest: {}); review \
             the latest plan",
            neu.as_str()
        ));
    }
    let a = tm.approval(approval_id).map_err(|e| e.to_string())?;
    if a.status != ApprovalStatus::Pending {
        return Err(format!(
            "check plan approval {approval_id} is already {}",
            a.status.as_str()
        ));
    }
    if frei && tm.store().now_ms() >= plan.gueltig_bis_ms {
        return Err(format!("check plan {sha} expired; present a new plan"));
    }
    let a = tm
        .decide(approval_id, frei, &Principal::User(von.clone()))
        .map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": sha,
            "approval_id": a.id,
            "status": a.status.as_str(),
            "von": von,
            "max_laeufe": plan.max_laeufe,
            "gueltig_bis_ms": plan.gueltig_bis_ms,
        }),
    )?;
    Ok(0)
}

/// `--max-schritte` (1 bis 1000).
fn max_schritte(o: &[(&str, &str)]) -> Result<Option<u32>, String> {
    wert(o, "max-schritte")
        .map(|n| {
            n.parse::<u32>()
                .ok()
                .filter(|n| (1..=1000).contains(n))
                .ok_or_else(|| format!("--max-schritte {n:?}: 1 to 1000"))
        })
        .transpose()
}

/// AP 4.K-a, K-V4: `--frist-s` (1 bis 86.400, ab `beginn` des Befehls) und `--mitschrift`.
fn steuerung(
    o: &[(&str, &str)],
    beginn: Instant,
    arbeitsordner: &Path,
) -> Result<Zugsteuerung, String> {
    let frist = wert(o, "frist-s")
        .map(|n| {
            n.parse::<u64>()
                .ok()
                .filter(|n| (1..=86_400).contains(n))
                .map(|n| beginn + Duration::from_secs(n))
                .ok_or_else(|| format!("--frist-s {n:?}: 1 to 86400 seconds"))
        })
        .transpose()?;
    let mitschrift = wert(o, "mitschrift")
        .map(|d| Mitschrift::anlegen(Path::new(d), arbeitsordner))
        .transpose()?;
    Ok(Zugsteuerung { frist, mitschrift })
}

/// AP 4.L, L-1: Spur des Befehls aus `--spur` und `--spur-inhalte`; `None` ohne `--spur`. Die
/// Schlüssel der Modellserver gelangen in keine Datei der Spur.
fn spur(
    o: &[(&str, &str)],
    bridge: &Bridge<RealFs>,
    profile: &Profile,
    befehl: &'static str,
    task_id: &str,
    arbeitsordner: &Path,
) -> Result<Option<(Spur, String)>, String> {
    let inhalte = match wert(o, "spur-inhalte") {
        None => false,
        Some("ja") => true,
        Some(x) => return Err(format!("--spur-inhalte {x:?}: only \"ja\" is possible")),
    };
    let Some(ordner) = wert(o, "spur") else {
        return if inhalte {
            Err("--spur-inhalte needs --spur".into())
        } else {
            Ok(None)
        };
    };
    let umgebung = prozessumgebung();
    let geheim = profile
        .profile()
        .iter()
        .flat_map(|p| &p.server)
        .filter_map(|s| umgebung(s.api_key_env.as_deref()?))
        .map(|w| w.trim().to_owned())
        .collect();
    let angaben = crate::spur::Angaben {
        ordner: Path::new(ordner),
        inhalte,
        arbeitsordner,
        task_id,
        befehl,
        geheim,
    };
    bridge
        .mit_ablage(|a| crate::spur::einrichten(a.tm(), &angaben))
        .ok_or("event store not available")?
        .map(Some)
}

/// Regeln (geschützt gelesen), Profile und Angaben eines Zuges aus den Optionen.
/// Ohne `--auftrag` bleibt der Auftrag leer, und der Zug nimmt ihn aus dem Event Store (PLAN-Zug
/// AP 4.I; Ausführungszug AP 4.K-a, [`zugmodul::zugauftrag`]).
fn zug_vorbereiten(o: &[(&str, &str)]) -> Result<(PathBuf, Policy, Profile, Zugangaben), String> {
    let db = vorhandene_db(o)?;
    let regeln =
        proxy_sandbox::ablage::geschuetzt_lesen(Path::new(noetig(o, "regeln")?), MAX_REGELN_BYTES)
            .map_err(|e| format!("rules file: {e}"))?;
    let policy = Policy::from_toml(&regeln, PathFlavor::native()).map_err(|e| e.to_string())?;
    let profile = profile_lesen(noetig(o, "profile")?)?;
    let angaben = Zugangaben {
        task_id: noetig(o, "task")?.to_owned(),
        session_id: noetig(o, "session")?.to_owned(),
        arbeitsordner: PathBuf::from(noetig(o, "arbeitsordner")?),
        auftrag: match wert(o, "auftrag") {
            None => String::new(),
            Some(a) if a.trim().is_empty() => return Err("--auftrag must not be empty".into()),
            Some(a) => a.to_owned(),
        },
        max_schritte: max_schritte(o)?,
        registry: wert(o, "registry").map(str::to_owned),
        goose_wurzel: umgebung::goose_wurzel(&db)?,
    };
    Ok((db, policy, profile, angaben))
}

/// AP 4.I, I-V4: PLAN-Zug am Workflow-Task (ohne Broker: im PLAN-Zug wird nichts gebaut).
fn planen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let beginn = Instant::now();
    let o = optionen(args, PLANEN)?;
    let (db, policy, profile, angaben) = zug_vorbereiten(&o)?;
    let ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let bridge = Bridge::new(policy, RealFs, ablage).map_err(|e| e.to_string())?;
    let laufzeit = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let spur = spur(
        &o,
        &bridge,
        &profile,
        "planen",
        &angaben.task_id,
        &angaben.arbeitsordner,
    )?;
    let zugang = Modellzugang::neu(profile, prozessumgebung());
    let e = crate::spur::befehl(spur, beginn, || {
        laufzeit.block_on(crate::planung::planzug(&bridge, &zugang, &angaben))
    })?;
    ausgeben(out, &crate::planung::als_json(&angaben.task_id, &e))?;
    Ok(0)
}

/// `--broker`, `--broker-konfig` und `--pruefling` (nur zusammen).
fn broker_angaben(o: &[(&str, &str)]) -> Result<Option<BrokerAngaben>, String> {
    match (wert(o, "broker"), wert(o, "broker-konfig")) {
        (Some(exe), Some(konfig)) => Ok(Some(BrokerAngaben {
            exe: PathBuf::from(exe),
            konfig: PathBuf::from(konfig),
            pruefling: wert(o, "pruefling").map(PathBuf::from),
        })),
        (None, None) if wert(o, "pruefling").is_none() => Ok(None),
        _ => Err("--broker and --broker-konfig go together (--pruefling only with them)".into()),
    }
}

/// Broker für einen Zug: gestartet über `quelle` oder [`KeinBroker`].
fn broker_fuer(
    bridge: &Bridge<RealFs>,
    angaben: Option<&BrokerAngaben>,
    quelle: &dyn BrokerQuelle,
) -> Result<Box<dyn BrokerZugang>, String> {
    match angaben {
        Some(b) => crate::spur::messen_sync(
            Schritt::neu("cli", "BrokerQuelle::starten", "broker.starten"),
            || {
                bridge
                    .mit_ablage(|a| quelle.starten(b, a.tm()))
                    .ok_or("event store not available")?
            },
        ),
        None => Ok(Box::new(KeinBroker::plattform())),
    }
}

fn zug(args: &[String], out: &mut dyn Write, quelle: &dyn BrokerQuelle) -> Result<i32, String> {
    let beginn = Instant::now();
    let o = optionen(args, ZUG)?;
    let broker_angaben = broker_angaben(&o)?;
    let (db, policy, profile, angaben) = zug_vorbereiten(&o)?;
    let task_id = angaben.task_id.as_str();

    let ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let bridge = Bridge::new(policy, RealFs, ablage).map_err(|e| e.to_string())?;
    let laufzeit = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    // RM-7 und der Auftrag vor dem Start des Brokers
    laufzeit.block_on(zugmodul::sitzung_pruefen(&bridge, &angaben))?;
    zugmodul::zugauftrag(&bridge, &angaben)?;
    let steuerung = steuerung(&o, beginn, &angaben.arbeitsordner)?;
    let spur = spur(
        &o,
        &bridge,
        &profile,
        "zug",
        task_id,
        &angaben.arbeitsordner,
    )?;
    let zugang = Modellzugang::neu(profile, prozessumgebung());
    let e = crate::spur::befehl(spur, beginn, || {
        let zugang_broker = broker_fuer(&bridge, broker_angaben.as_ref(), quelle)?;
        laufzeit.block_on(zugmodul::zug_gesteuert(
            &bridge,
            &zugang,
            zugang_broker,
            &angaben,
            steuerung,
        ))
    })?;
    ausgeben(out, &zugmodul::als_json(task_id, &e))?;
    Ok(0)
}

/// AP 4.I-b, I-V12: `--straenge` (1 bis [`proxy_plan::MAX_PARALLEL`]).
fn straenge(o: &[(&str, &str)]) -> Result<Option<u32>, String> {
    wert(o, "straenge")
        .map(|n| {
            n.parse::<u32>()
                .ok()
                .filter(|n| (1..=proxy_plan::MAX_PARALLEL).contains(n))
                .ok_or_else(|| {
                    format!(
                        "--straenge {n:?}: 1 to {} (it only lowers the limit of the work plan)",
                        proxy_plan::MAX_PARALLEL
                    )
                })
        })
        .transpose()
}

/// AP 4.I, I-V6: ein Zug des nächsten Schritts (siehe [`crate::ablauf`]). Erst prüfen (ohne
/// Änderung), dann den Broker starten, dann der Aufruf; ohne Zug (Workflow fertig oder gerade
/// fertig geworden) startet kein Broker. AP 4.I-b, I-V12: mit `parallel` > 1 im freigegebenen Plan
/// eine Runde des Koordinators ([`crate::ablauf::runde`]); Exit-Code 1, wenn ein Strang einen
/// Fehler hatte (die Ausgabe nennt ihn).
fn schritt(
    args: &[String],
    out: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
    schrittoptionen: crate::ablauf::Schrittoptionen,
) -> Result<i32, String> {
    use crate::ablauf::Schrittangaben;
    let beginn = Instant::now();
    let o = optionen(args, SCHRITT)?;
    let schrittoptionen = crate::ablauf::Schrittoptionen {
        straenge: straenge(&o)?.or(schrittoptionen.straenge),
        ..schrittoptionen
    };
    let broker_angaben = broker_angaben(&o)?;
    let db = vorhandene_db(&o)?;
    let regeln =
        proxy_sandbox::ablage::geschuetzt_lesen(Path::new(noetig(&o, "regeln")?), MAX_REGELN_BYTES)
            .map_err(|e| format!("rules file: {e}"))?;
    let policy = Policy::from_toml(&regeln, PathFlavor::native()).map_err(|e| e.to_string())?;
    let profile = profile_lesen(noetig(&o, "profile")?)?;
    let arbeitsordner = PathBuf::from(noetig(&o, "arbeitsordner")?);
    if !arbeitsordner.is_absolute() || !arbeitsordner.is_dir() {
        return Err(format!(
            "--arbeitsordner {arbeitsordner:?} must be an existing absolute directory"
        ));
    }
    let schrittoptionen = crate::ablauf::Schrittoptionen {
        steuerung: steuerung(&o, beginn, &arbeitsordner)?,
        ..schrittoptionen
    };
    let u = Umgebung {
        goose_wurzel: umgebung::goose_wurzel(&db)?,
        kontext_tokens: kleinster_kontext(&profile)?,
    };
    let angaben = Schrittangaben {
        workflow: noetig(&o, "task")?.to_owned(),
        arbeitsordner,
        auftrag: match wert(&o, "auftrag") {
            None => String::new(),
            Some(a) if a.trim().is_empty() => return Err("--auftrag must not be empty".into()),
            Some(a) => a.to_owned(),
        },
        projekt: wert(&o, "projekt").map(str::to_owned),
        max_schritte: max_schritte(&o)?,
        registry: wert(&o, "registry").map(str::to_owned),
        goose_wurzel: u.goose_wurzel.clone(),
    };
    let ablage = proxy_sandbox::ablage::oeffnen(&db).map_err(|e| e.to_string())?;
    let bridge = Bridge::new(policy, RealFs, ablage).map_err(|e| e.to_string())?;
    let spur = spur(
        &o,
        &bridge,
        &profile,
        "schritt",
        &angaben.workflow,
        &angaben.arbeitsordner,
    )?;
    crate::spur::befehl(spur, beginn, || {
        schritt_ausfuehren(
            out,
            quelle,
            schrittoptionen,
            broker_angaben.as_ref(),
            profile,
            &u,
            &bridge,
            &angaben,
        )
    })
}

/// Der Aufruf selbst, nach dem Prüfen der Angaben (AP 4.L: unter der Spur des Befehls).
#[allow(clippy::too_many_arguments)]
fn schritt_ausfuehren(
    out: &mut dyn Write,
    quelle: &dyn BrokerQuelle,
    schrittoptionen: crate::ablauf::Schrittoptionen,
    broker_angaben: Option<&BrokerAngaben>,
    profile: Profile,
    u: &Umgebung,
    bridge: &Bridge<RealFs>,
    angaben: &crate::ablauf::Schrittangaben,
) -> Result<i32, String> {
    use crate::ablauf::{self, Lage, Rundenlage};
    let k = bridge
        .mit_ablage(|a| ablauf::k_des_plans(a.tm(), &angaben.workflow))
        .ok_or("event store not available")?;
    if k > 1 {
        let lage = bridge
            .mit_ablage(|a| ablauf::runde_lage(a.tm(), angaben))
            .ok_or("event store not available")?;
        let zugang_broker: Box<dyn BrokerZugang> = match lage {
            Ok(Rundenlage::Runde { .. }) => {
                u.ordner_anlegen()?;
                broker_fuer(bridge, broker_angaben, quelle)?
            }
            Ok(_) => Box::new(KeinBroker::plattform()),
            Err(e) => return Err(e),
        };
        // NB-11: mindestens K + 1 Threads (blockierende Aufrufe belegen Threads)
        let k_runde = k.min(schrittoptionen.straenge.unwrap_or(k)) as usize;
        let threads = std::thread::available_parallelism()
            .map_or(2, std::num::NonZeroUsize::get)
            .max(k_runde + 1);
        let laufzeit = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let zugang = Modellzugang::neu(profile, prozessumgebung());
        let e = laufzeit.block_on(ablauf::runde(
            bridge,
            &zugang,
            zugang_broker,
            angaben,
            schrittoptionen,
        ))?;
        ausgeben(out, &ablauf::runde_als_json(&e))?;
        return Ok(i32::from(e.mit_fehler()));
    }
    let lage = bridge
        .mit_ablage(|a| ablauf::lage(a.tm(), angaben))
        .ok_or("event store not available")?;
    let zugang_broker: Box<dyn BrokerZugang> = match lage {
        Ok(Lage::Zug { .. }) => {
            u.ordner_anlegen()?;
            broker_fuer(bridge, broker_angaben, quelle)?
        }
        // ADR-049: Vor der Übernahme prüft der Broker den ganzen Stand
        Ok(Lage::Fertig)
            if bridge
                .mit_ablage(|a| crate::shellkopie::mit_shell(a.tm(), &angaben.workflow))
                .ok_or("event store not available")?? =>
        {
            broker_fuer(bridge, broker_angaben, quelle)?
        }
        // kein Zug: der Ablauf schließt ab, hält an oder meldet nur
        Ok(_) => Box::new(KeinBroker::plattform()),
        Err(e) => return Err(e),
    };
    let laufzeit = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let zugang = Modellzugang::neu(profile, prozessumgebung());
    let e = laufzeit.block_on(ablauf::schritt_mit(
        bridge,
        &zugang,
        zugang_broker,
        angaben,
        schrittoptionen,
    ))?;
    ausgeben(out, &ablauf::als_json(&e))?;
    Ok(0)
}

fn profil_pruefen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["profile", "profil"])?;
    let p = profile_lesen(noetig(&o, "profile")?)?;
    let mut aus = json!({
        "ok": true,
        "profile": p.profile().iter().map(|x| json!({
            "name": x.name,
            "server": x.server.iter().map(|s| json!({
                "name": s.name,
                "url": s.adresse.basis_url(),
                "stufen": s.stufen.iter().map(|st| st.als_str()).collect::<Vec<_>>(),
                "modell_alias": s.modell_alias,
                "kontext_je_slot": s.kontext,
                "slots": s.slots,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    let Some(name) = wert(&o, "profil") else {
        ausgeben(out, &aus)?;
        return Ok(0);
    };
    let profil = p
        .profil(name)
        .ok_or_else(|| format!("unknown profile {name:?}"))?;
    let umgebung = prozessumgebung();
    let laufzeit = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let mut alle = true;
    let mut server = Vec::new();
    for s in &profil.server {
        let r = laufzeit.block_on(server_pruefen(s, &umgebung, PROPS_FRIST));
        alle &= r.is_ok();
        server.push(match r {
            Ok(a) => json!({ "server": s.name, "ok": true, "seed": a.seed }),
            Err(e) => json!({ "server": s.name, "ok": false, "fehler": e }),
        });
    }
    aus["ok"] = json!(alle);
    aus["laufende_server"] = json!(server);
    ausgeben(out, &aus)?;
    Ok(if alle { 0 } else { 4 })
}

/// D-G4: zeigt die Befehlszeile je Server; startet nichts. Der Schlüssel steht nie darin.
fn profil_befehl(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["profile", "profil"])?;
    let p = profile_lesen(noetig(&o, "profile")?)?;
    let name = noetig(&o, "profil")?;
    let profil = p
        .profil(name)
        .ok_or_else(|| format!("unknown profile {name:?}"))?;
    let befehle: Vec<Value> = profil
        .server
        .iter()
        .map(|s| {
            let mut b = json!({
                "server": s.name,
                "programm": s.server_programm.clone().unwrap_or_else(|| "llama-server".into()),
                "argumente": s.argumente(),
                "modell_sha256": s.modell_sha256,
            });
            if let Some(v) = &s.api_key_env {
                b["umgebung"] = json!({
                    "LLAMA_API_KEY": format!("same value as the environment variable {v} of proxy-goose"),
                });
            }
            b
        })
        .collect();
    ausgeben(out, &json!({ "profil": name, "befehle": befehle }))?;
    Ok(0)
}
