//! `proxy-goose-bridge`: Anbindung von Goose an den Proxy (ADR-018, AP 4.C).
//!
//! Goose ist der Upstream-Stand `9cb35ed` mit drei additiven Patches
//! (`goose-bridge/patches/`):
//!
//! - **P-A** `StateMachineServicesConfig::extra_inspectors`: zusätzliche
//!   `ToolInspector`, die vor den Goose-eigenen laufen.
//! - **P-B** `TurnSettings::extra_operations`: zusätzliche Operationen, die
//!   vor den zugbeendenden Goose-Operationen (Stop-Hook, Abbruch bei Fehler,
//!   Zuggrenze) laufen: vor jeder Inferenz, nach Werkzeugergebnissen, nach
//!   einer Verdichtung und am Ende eines Zuges.
//! - **P-C** `StateMachineServicesConfig::skills`: `false` lässt das
//!   Skill-System von Goose aus jedem Zug weg (Skill-Liste im Systemprompt,
//!   Slash-Befehle `/skills` und `/<skill>`, Werkzeug `load_skill`). Ohne
//!   Einbetter bleibt es `true` (Goose unverändert).
//!
//! G-2: [`Bridge`] setzt `proxy-policy` als ersten Inspector
//! ([`inspector::PolicyInspector`], deny-by-default, `shell` immer gesperrt)
//! und schaltet die Plugin-Hooks von Goose ab (leerer `HookManager`, damit
//! keine Hooks mit Befehlen laufen). Jede Entscheidung steht als
//! `policy.decision` im Event Store, geöffnet über
//! `proxy_sandbox::ablage::oeffnen` (R-2).
//!
//! G-3: Welche Goose-Sitzung zu welchem Task gehört, steht als Ereignis mit
//! dünner Projektion im selben Event Store ([`verknuepfung`]); nach einem
//! Neustart lädt [`Bridge::new`] die aktiven Verknüpfungen.
//!
//! G-5: Befehlszeile `proxy-goose` ([`cli`]), Umgebung für Goose
//! ([`umgebung`]: eigener Goose-Ordner, Ausgabegrenze IK-1a) und
//! Werkzeugregeln mit Hinweis an das Modell (IK-5:
//! [`abbildung::werkzeugregel`], [`hinweis::HinweisOperation`]).
//!
//! AP 4.E-a, V-4: eingebaute Goose-Erweiterung `proxy_verify` mit dem Werkzeug
//! `build` ([`pruefung`], [`Bridge::pruefung`]): Prüflauf aus dem freigegebenen
//! Prüfplan des Task über den Broker.
//!
//! AP 4.E-a, V-5: Stop-Gate als P-B-Operation ([`stopgate::StopGate`]): kein
//! Zugende ohne bestandenen Prüflauf zu den aktuellen Dateien; Diagnosen zurück an
//! das Modell, Lagemeldung und Ende mit `NOT_VERIFIED` (IK-2).
//!
//! AP 4.G, G-V3: Modellserver aus der Profildatei ([`modell`]): Identitätsprüfung über `/props`,
//! Provider mit Slot je Aufruf und Ereignis `goose.modell_aufruf`, lokaler Entscheider für das
//! Routing nach Stufe ([`Bridge::protokoll`] schreibt die Ereignisse).
//!
//! AP 4.H, H-V1: Verdichtung für den kleinen Kontext ([`verdichtung`]): Werte je Zug aus dem
//! Profil, kürzere Vorlagen im Goose-Ordner, Vorlagenordner ohne fremde Dateien (IK-1b, D-H4,
//! D-H5).
//! H-V2: P-B-Operation [`kontext::KontextOperation`] hält jede Verdichtung als
//! `goose.verdichtung` fest (geänderte Dateien mit SHA-256, Dateistand, letzte Entscheidung des
//! Stop-Gate).
//! H-V6: Artefaktablage ([`artefakte`]): was die Proxy-Werkzeuge über ihrer Grenze kürzen, liegt
//! inhaltsadressiert im Ordner des Event Store; das Werkzeug `proxy_index__artifact` liest es
//! seitenweise, nur mit erlaubender Regel und nur im eigenen Task.
//! H-V8: Zusammenfassungs-Cache ([`zusammenfassung`]): große geänderte Dateien stehen in der
//! Schicht als Zusammenfassung von S1 (ungeprüft), aus dem Cache nach SHA-256 oder einmal erzeugt.
//!
//! AP 4.I, I-V4: PLAN-Zug ([`planung`]): Zug am Workflow-Task in `PLANNING` nur mit lesenden
//! Werkzeugen und `proxy_plan__submit_plan` (Einreichung, Prüfung, Vorlage zur Freigabe);
//! Phasen-Invariante in [`abbildung::phasenregel`].
//!
//! AP 4.I, I-V5: Aufgaben und Arbeitspläne für den Menschen ([`arbeitsplan`]): Auftrag im Event
//! Store, Vorlage eines eigenen Plans, Freigeben, Ablehnen und Zurückziehen mit Hash und Namen,
//! Anzeige von Plan und Fortschritt (Befehle `aufgabe` und `arbeitsplan` in [`cli`]).
//!
//! AP 4.I, I-V6: Schritt-Ausführung nacheinander ([`ablauf`], Befehl `schritt`): je Aufruf ein Zug
//! des nächsten Schritts mit eigener Sitzung und Plan-Schicht; Schritt-Tasks bauen mit dem
//! Prüfplan ihres Workflow ([`pruefung::inhaber`]); Abschluss von Schritt und Workflow nur mit
//! Nachweis.
//!
//! AP 4.I, I-V7: Planänderung ([`planaenderung`]): ein Mensch (`arbeitsplan neu --grund`) oder
//! das Modell im Schritt-Zug (`proxy_plan__request_replan`) hält die Ausführung an; Freigabe
//! zurückgezogen, offene Schritt-Tasks abgebrochen, Workflow zurück nach `PLANNING`; die neue
//! Version braucht eine neue Freigabe.
//!
//! AP 4.I, I-V8: keine doppelte Ausführung: ein abgebrochener Aufruf von `schritt` wird
//! fortgesetzt, ohne zweite Ziehung und ohne zweiten Abschluss; passt die Projektion der Tasks
//! nicht zu den Ereignissen, läuft nichts ([`ablauf::lage`]).
//!
//! AP 4.I-b, I-V10: mehrere Züge in einem Prozess (Dienste je Sitzung, ein Broker für mehrere
//! Züge, [`zug::zug_gemeinsam`]).
//!
//! AP 4.I-b, I-V11: Workspace Manager ([`strang`]): Arbeitskopie eines Schritts im Ordner des Event
//! Store, Richtlinie über den abgebildeten Pfad im Hauptordner, Übernahme nach eigenem PASS nur
//! als schneller Vorlauf.
//!
//! AP 4.L, L-1: Messpunkte der Diagnose ([`spur`]), nur mit `--spur` und nur beobachtend.
//!
//! AP 4, Schritt 4 (ADR-035): `tree` von Goose zeigt nichts aus einem gesperrten Ordner ([`baum`]).
//!
//! AP 4, Schritt 5 (ADR-036): eigene C-Projekte ([`projekt`]), Einstellungsdatei
//! ([`einstellungen`]), Bericht ([`bericht`]) und der geführte Befehl `proxy-goose auftrag`, der die
//! vorhandenen Befehle der Reihe nach aufruft ([`cli`]).
//!
//! AP 4, Schritt 6 (ADR-037): feste Sperre für `.git` und Dateien mit Startwirkung in eigenen
//! Projekten, in jeder Tiefe und bei jedem Zugriff ([`startwirkung`]).
//!
//! Die Bridge startet keine Prozesse und enthält kein `unsafe` (G-4).

pub mod abbildung;
pub mod abgleich;
pub mod ablauf;
pub mod aenderungen;
pub mod antwortabgleich;
pub mod arbeitsplan;
pub mod artefakte;
mod baum;
pub mod bereiche;
pub mod bericht;
pub mod cli;
pub mod dateien;
pub mod einsicht;
pub mod einstellungen;
pub mod gedaechtnis;
pub mod grundanweisung;
pub mod hinweis;
pub mod inspector;
pub mod kennzahlen;
pub mod kontext;
pub mod lesewerkzeuge;
pub mod meldungen;
pub mod modell;
pub mod ohne_lauf;
pub mod ohne_pruefplan;
pub mod originale;
pub mod planaenderung;
pub mod planform;
pub mod planung;
pub mod projekt;
pub mod pruefung;
pub mod shell;
pub mod shellkopie;
pub mod spur;
pub mod start;
pub mod startwirkung;
pub mod steuerung;
pub mod stopgate;
pub mod strang;
pub mod textaufruf;
pub(crate) mod uebersetzt;
pub mod umgebung;
pub mod verdichtung;
pub mod verknuepfung;
pub mod wiederaufnahme;
pub mod wiederholung;
mod zeilen;
pub mod zug;
pub mod zusammenfassung;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};

use goose::agents::state_machine::{GooseEffect, Operation};
use goose::hooks::HookManager;
use goose::session::Session;
use goose::tool_inspection::ToolInspector;
use proxy_policy::fs::FsCheck;
use proxy_policy::{decision_payload, Action, Category, Decision, Effect, Engine, Policy};
use proxy_sandbox::ablage::Ablage;
use proxy_tasks::Principal;

pub use abbildung::Sitzung;
pub use goose::agents::{ExtraInspectors, StateMachineServicesConfig, TurnSettings};
pub use inspector::PolicyInspector;
pub use verknuepfung::{Verknuepfung, VerknuepfungsFehler};

/// Gemeinsamer Zustand von Bridge und Inspector.
pub(crate) struct Innen<F: FsCheck> {
    pub(crate) engine: Engine<F>,
    /// AE-10: dieselben Regeln für die Einträge, die `tree` zeigen würde ([`baum`]).
    pub(crate) baum: baum::Baumregeln,
    pub(crate) ablage: Mutex<Ablage>,
    sitzungen: RwLock<HashMap<String, Sitzung>>,
    /// AP 4.H, H-V4: laufende Züge je Sitzung (`Bridge::kontext_zug`).
    pub(crate) zuege: kontext::Zuege,
    /// AP 4.I-b, I-V11: Pfade der Stränge je Schritt-Task ([`strang`]).
    straenge: RwLock<HashMap<String, strang::Strangpfade>>,
    /// AP 4.L, L-1: Ort der Spur je laufendem Zug (nur mit `--spur`; reine Beobachtung).
    pub(crate) orte: spur::Orte,
    /// Schritt 6 (ADR-037): Sperre je Task ([`startwirkung`]).
    schutz: RwLock<HashMap<String, startwirkung::Schutz>>,
}

impl<F: FsCheck> Innen<F> {
    pub(crate) fn sitzung(&self, session_id: &str) -> Option<Sitzung> {
        self.sitzungen
            .read()
            .ok()
            .and_then(|s| s.get(session_id).cloned())
    }

    /// Bestimmt die Sperre für `task`, falls sie noch nicht feststeht (ADR-037). Vor der ersten
    /// Entscheidung für einen Task nötig: Solange sie fehlt, gilt er als eigenes, unbekanntes Projekt.
    pub(crate) fn schutz_bestimmen(&self, tm: &proxy_tasks::TaskManager, task: &str) {
        if self.schutz.read().is_ok_and(|s| s.contains_key(task)) {
            return;
        }
        let neu = startwirkung::schutz(tm, task);
        if let Ok(mut s) = self.schutz.write() {
            s.insert(task.to_owned(), neu);
        }
    }

    /// `task` gehört zu einem eigenen Projekt (ADR-037).
    pub(crate) fn im_projekt(&self, task: &str) -> bool {
        self.schutz
            .read()
            .is_ok_and(|s| s.get(task) != Some(&startwirkung::Schutz::Keiner))
    }

    /// Die Sperre für den Task von `aktion`.
    pub(crate) fn schutz(&self, aktion: &Action) -> startwirkung::Schutz {
        aktion
            .task_id
            .as_ref()
            .and_then(|t| self.schutz.read().ok()?.get(t).cloned())
            .unwrap_or(startwirkung::Schutz::Projekt(None))
    }

    /// Bereiche und Freigaben von `task`, wenn sein Auftrag auf die Laufwerke zugreift (ADR-038).
    pub(crate) fn zugriff(&self, task: &str) -> Option<Arc<bereiche::Zugriff>> {
        match self.schutz.read().ok()?.get(task)? {
            startwirkung::Schutz::Laufwerk(z) => z.clone(),
            _ => None,
        }
    }

    /// Ein vollständiger Pfad `roh` außerhalb des Projekts, für die Lesewerkzeuge einer Sitzung mit
    /// Zugriff auf die Laufwerke; `None`: Er gehört zum Projekt, oder die Sitzung bleibt darin. Ob
    /// Lesen dort erlaubt ist, entscheiden wie immer die Regeln und die Sperre.
    pub(crate) fn aussen(
        &self,
        sitzung: &Sitzung,
        roh: &str,
    ) -> Option<(proxy_index::Arbeitsordner, proxy_index::ModellPfad)> {
        self.zugriff(&sitzung.task_id)
            .filter(|z| self.strangpfade(sitzung).is_none() && z.aussen(roh))?;
        proxy_index::Arbeitsordner::absolut(roh).ok()
    }

    /// Entscheidung über `aktion`: die Regeln und die Sperre für eigene Projekte. `physisch`: Pfad
    /// derselben Datei in einer Arbeitskopie.
    pub(crate) fn entscheiden(&self, aktion: &Action, physisch: Option<&str>) -> Decision {
        let shell = physisch.is_some()
            && aktion.task_id.as_ref().is_some_and(|t| {
                self.straenge
                    .read()
                    .is_ok_and(|s| s.get(t).is_some_and(|p| p.shell))
            });
        startwirkung::entscheiden(&self.engine, &self.schutz(aktion), aktion, physisch, shell)
    }

    /// ADR-049: Schreiben ins Projekt aus der Arbeitskopie der Projekt-Shell. Was nur mit Zustimmung ins
    /// Projekt darf, hat [`shellkopie::uebernehmen`] vorher erfragt.
    pub(crate) fn uebernahme_entscheiden(&self, aktion: &Action, physisch: &str) -> Decision {
        startwirkung::entscheiden(
            &self.engine,
            &self.schutz(aktion),
            aktion,
            Some(physisch),
            true,
        )
    }

    /// AP 4.I-b, I-V11: Pfade des Strangs, wenn die Sitzung in der Arbeitskopie ihres Schritt-Task
    /// arbeitet; sonst `None` (die Sitzung arbeitet im Hauptordner).
    pub(crate) fn strangpfade(&self, sitzung: &Sitzung) -> Option<strang::Strangpfade> {
        self.straenge
            .read()
            .ok()
            .and_then(|s| s.get(&sitzung.task_id).cloned())
            .filter(|p| p.kopie == sitzung.arbeitsordner)
    }

    /// AP 4.I-b, I-V11 (S-A): die Aktionen eines Werkzeugaufrufs mit den Pfaden, über die die
    /// Richtlinie entscheidet, und je Aktion der physische Pfad in der Arbeitskopie (nur in einer
    /// Strang-Sitzung). `Err`: ohne Regelprüfung abzulehnen ([`strang::AUSSERHALB`] oder ein
    /// physischer Befund).
    pub(crate) fn aktionen_abbilden(
        &self,
        sitzung: &Sitzung,
        aktionen: Vec<Action>,
    ) -> Result<Vec<(Action, Option<String>)>, String> {
        match self.strangpfade(sitzung) {
            None => Ok(aktionen.into_iter().map(|a| (a, None)).collect()),
            Some(p) => p.aktionen(aktionen, self.engine.policy().flavor()),
        }
    }
}

/// `goose` mit `strang_pfad` (physischer Pfad in einer Arbeitskopie, AP 4.I-b), wenn es einen gibt.
pub(crate) fn mit_strang_pfad(
    goose: &serde_json::Value,
    physisch: Option<&str>,
) -> serde_json::Value {
    let mut g = goose.clone();
    if let Some(p) = physisch {
        g["strang_pfad"] = serde_json::json!(p);
    }
    g
}

/// Ein Dienst der eingebauten Erweiterungen (je Bridge): bedient die Sitzungen, die er kennt.
pub(crate) trait Sitzungsdienst: Send + Sync {
    fn kennt(&self, session_id: &str) -> bool;
    /// AP 4.L, L-1: Ort der Spur für die Sitzung (`None` ohne `--spur`).
    fn ort(&self, session_id: &str) -> Option<spur::Ort>;
}

/// AP 4.I-b, I-V10 (NB-1): welche Sitzungen ein Dienst bedient. `Alle`: jede verknüpfte Sitzung
/// der Bridge (wie bisher); `Nur`: nur diese. Laufen mehrere Züge in einem Prozess, meldet jeder
/// Zug seine Dienste nur für die eigene Sitzung an; sonst fände ein Aufruf zwei Dienste und
/// würde abgelehnt ([`Dienste::fuer`]).
#[derive(Debug, Clone)]
pub(crate) enum Sitzungsauswahl {
    Alle,
    Nur(std::collections::BTreeSet<String>),
}

impl Sitzungsauswahl {
    pub(crate) fn nur(sitzungen: &[String]) -> Self {
        Sitzungsauswahl::Nur(sitzungen.iter().cloned().collect())
    }

    /// `session_id` gehört dazu und ist mit einem Task der Bridge verknüpft.
    pub(crate) fn kennt<F: FsCheck>(&self, innen: &Innen<F>, session_id: &str) -> bool {
        let gewaehlt = match self {
            Sitzungsauswahl::Alle => true,
            Sitzungsauswahl::Nur(s) => s.contains(session_id),
        };
        gewaehlt && innen.sitzung(session_id).is_some()
    }
}

/// Angemeldete Dienste einer Erweiterung (prozessweit, schwach: ein Dienst endet mit dem Wert,
/// den die Anmeldung zurückgibt). Goose startet eingebaute Erweiterungen ohne Zustand; der Server
/// findet den Dienst über die Sitzung des Aufrufs.
pub(crate) struct Dienste<T: ?Sized>(Mutex<Vec<Weak<T>>>);

impl<T: ?Sized + Sitzungsdienst> Dienste<T> {
    pub(crate) const fn neu() -> Self {
        Dienste(Mutex::new(Vec::new()))
    }

    pub(crate) fn anmelden(&self, dienst: &Arc<T>) {
        if let Ok(mut liste) = self.0.lock() {
            liste.retain(|w| w.strong_count() > 0);
            liste.push(Arc::downgrade(dienst));
        }
    }

    /// Alle lebenden Dienste.
    pub(crate) fn alle(&self) -> Vec<Arc<T>> {
        self.0
            .lock()
            .map(|l| l.iter().filter_map(Weak::upgrade).collect())
            .unwrap_or_default()
    }

    /// Der Dienst, der die Sitzung kennt; genau einer, sonst Ablehnung.
    pub(crate) fn fuer(&self, session_id: &str, art: &str) -> Result<Arc<T>, String> {
        let liste = self
            .0
            .lock()
            .map_err(|_| format!("{art} service not available"))?;
        let mut treffer = liste
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|d| d.kennt(session_id));
        match (treffer.next(), treffer.next()) {
            (Some(d), None) => Ok(d),
            (None, _) => Err("this session is not linked to a proxy task".into()),
            (Some(_), Some(_)) => Err("this session is linked more than once".into()),
        }
    }
}

/// Hält die Entscheidung eines Werkzeugs der Bridge über eine Datei als `policy.decision` fest:
/// Aktion, Entscheidung, `goose` (Sitzung, Aufruf, Werkzeug) und `goose.datei` = `rel`.
pub(crate) fn entscheidung_festhalten(
    tm: &mut proxy_tasks::TaskManager,
    task_id: &str,
    aktion: &Action,
    d: &Decision,
    goose: &serde_json::Value,
    rel: &str,
) -> Result<(), String> {
    let mut payload = decision_payload(aktion, d);
    payload["goose"] = goose.clone();
    payload["goose"]["datei"] = serde_json::json!(rel);
    tm.record_policy(Some(task_id), payload, &Principal::System)
        .map(|_| ())
        .map_err(|e| format!("decision not recorded: {e}"))
}

/// Verbindet Goose-Sitzungen mit Policy und Event Store.
pub struct Bridge<F: FsCheck> {
    innen: Arc<Innen<F>>,
}

impl<F: FsCheck> Clone for Bridge<F> {
    fn clone(&self) -> Self {
        Bridge {
            innen: Arc::clone(&self.innen),
        }
    }
}

impl<F: FsCheck + Send + Sync + 'static> Bridge<F> {
    /// `ablage` kommt aus `proxy_sandbox::ablage::oeffnen` (Sperre und Rechte, R-2).
    /// Legt bei Bedarf die Verknüpfungstabelle an und lädt die aktiven Sitzungen.
    pub fn new(policy: Policy, fs: F, mut ablage: Ablage) -> Result<Self, VerknuepfungsFehler> {
        verknuepfung::einrichten(ablage.tm())?;
        let aktiv: HashMap<String, Sitzung> = verknuepfung::lesen(ablage.tm(), None)?
            .into_iter()
            .filter(|v| v.aktiv)
            .map(|v| (v.session_id, v.sitzung))
            .collect();
        let straenge = strang::laden(ablage.tm(), &aktiv);
        let schutz = aktiv
            .values()
            .map(|s| &s.task_id)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|t| (t.clone(), startwirkung::schutz(ablage.tm(), t)))
            .collect();
        Ok(Bridge {
            innen: Arc::new(Innen {
                baum: baum::Baumregeln::neu(&policy),
                engine: Engine::new(policy, fs),
                ablage: Mutex::new(ablage),
                sitzungen: RwLock::new(aktiv),
                zuege: Mutex::new(HashMap::new()),
                straenge: RwLock::new(straenge),
                orte: spur::Orte::default(),
                schutz: RwLock::new(schutz),
            }),
        })
    }

    fn mit_tm<T>(
        &self,
        f: impl FnOnce(&mut proxy_tasks::TaskManager) -> Result<T, VerknuepfungsFehler>,
    ) -> Result<T, VerknuepfungsFehler> {
        let mut ablage =
            self.innen.ablage.lock().map_err(|_| {
                VerknuepfungsFehler::Ungueltig("Event Store nicht verfügbar".into())
            })?;
        f(ablage.tm())
    }

    /// Ordnet eine Goose-Sitzung einem Task zu und hält das im Event Store fest.
    /// Aufrufe aus Sitzungen ohne Zuordnung lehnt der Inspector ab.
    pub fn sitzung_anmelden(
        &self,
        session_id: &str,
        sitzung: Sitzung,
    ) -> Result<(), VerknuepfungsFehler> {
        self.mit_tm(|tm| {
            verknuepfung::anmelden(tm, session_id, &sitzung)?;
            self.innen.schutz_bestimmen(tm, &sitzung.task_id);
            Ok(())
        })?;
        let mut s =
            self.innen.sitzungen.write().map_err(|_| {
                VerknuepfungsFehler::Ungueltig("Sitzungsliste nicht verfügbar".into())
            })?;
        s.insert(session_id.to_owned(), sitzung);
        Ok(())
    }

    /// Hebt die Zuordnung auf (Ereignis im Event Store); danach wird jeder
    /// Aufruf der Sitzung abgelehnt.
    pub fn sitzung_abmelden(&self, session_id: &str) -> Result<(), VerknuepfungsFehler> {
        // Zuerst aus der Liste: auch wenn das Festhalten scheitert, ist die Sitzung gesperrt.
        if let Ok(mut s) = self.innen.sitzungen.write() {
            s.remove(session_id);
        }
        self.mit_tm(|tm| verknuepfung::abmelden(tm, session_id))
    }

    /// AP 4.I-b, I-V11 (SW-7): verknüpft die Goose-Sitzung eines Strangs (Arbeitsordner = Kopie)
    /// mit seinem Schritt-Task und hält [`strang::EREIGNIS_STRANG`] in derselben Transaktion fest.
    pub fn strang_anmelden(
        &self,
        session_id: &str,
        sitzung: Sitzung,
        anlage: &strang::Anlage,
    ) -> Result<(), String> {
        if sitzung.arbeitsordner != anlage.pfade.kopie || sitzung.task_id != anlage.task_id {
            return Err("the session does not work in this working copy".into());
        }
        let nutzlast = anlage.ereignis(session_id)?;
        let task = sitzung.task_id.clone();
        self.mit_tm(|tm| {
            verknuepfung::anmelden_mit(tm, session_id, &sitzung, |t| {
                t.record_goose(&task, strang::EREIGNIS_STRANG, nutzlast, &Principal::System)
                    .map(|_| ())
            })?;
            self.innen.schutz_bestimmen(tm, &task);
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        if let Ok(mut s) = self.innen.straenge.write() {
            s.insert(task, anlage.pfade.clone());
        }
        if let Ok(mut s) = self.innen.sitzungen.write() {
            s.insert(session_id.to_owned(), sitzung);
        }
        Ok(())
    }

    /// ADR-049: verknüpft eine Goose-Sitzung, die in der Arbeitskopie `pfade` ihres Auftrags arbeitet.
    pub(crate) fn shellsitzung_anmelden(
        &self,
        session_id: &str,
        sitzung: Sitzung,
        pfade: strang::Strangpfade,
    ) -> Result<(), VerknuepfungsFehler> {
        if let Ok(mut s) = self.innen.straenge.write() {
            s.insert(sitzung.task_id.clone(), pfade);
        }
        self.sitzung_anmelden(session_id, sitzung)
    }

    /// AP 4.I-b, I-V11: die Kopie des Strangs von `task` ist entfernt; seine Sitzung bildet nichts
    /// mehr ab (jeder Pfad dort wird wie ein fremder Pfad entschieden).
    pub(crate) fn strang_vergessen(&self, task: &str) {
        if let Ok(mut s) = self.innen.straenge.write() {
            s.remove(task);
        }
    }

    /// AP 4.I-b, I-V11: Ordner, über den die Richtlinie und der Prüfplan einer Sitzung reden: in
    /// einer Strang-Sitzung der Hauptordner, sonst ihr Arbeitsordner.
    pub fn logischer_ordner(&self, sitzung: &Sitzung) -> std::path::PathBuf {
        self.innen
            .strangpfade(sitzung)
            .map_or_else(|| sitzung.arbeitsordner.clone(), |p| p.logisch)
    }

    /// AP 4.I-b, I-V11: Pfade des Strangs der Sitzung, wenn sie in einer Arbeitskopie arbeitet.
    pub fn strangpfade(&self, sitzung: &Sitzung) -> Option<strang::Strangpfade> {
        self.innen.strangpfade(sitzung)
    }

    /// Alle Verknüpfungen aus dem Event Store (aktive und abgemeldete).
    pub fn verknuepfungen(&self) -> Result<Vec<Verknuepfung>, VerknuepfungsFehler> {
        self.mit_tm(|tm| verknuepfung::lesen(tm, None))
    }

    /// Der Inspector für Goose (P-A).
    pub fn inspector(&self) -> PolicyInspector<F> {
        PolicyInspector {
            innen: Arc::clone(&self.innen),
        }
    }

    /// Erzeuger für `StateMachineServicesConfig::extra_inspectors`.
    pub fn extra_inspectors(&self) -> ExtraInspectors {
        let bridge = self.clone();
        Arc::new(move || vec![Box::new(bridge.inspector()) as Box<dyn ToolInspector>])
    }

    /// Richtet eine Goose-Konfiguration für Proxy-Sitzungen ein: `proxy-policy`
    /// als erster Inspector, keine Plugin-Hooks (leerer `HookManager`), immer
    /// ohne das Skill-System von Goose (P-C, Entscheidung vom 15.12.2026) und,
    /// wenn `turn_settings` gesetzt ist, die Operationen der Bridge
    /// ([`Bridge::zugeinstellungen`]). Ohne `turn_settings` liest Goose die
    /// Zugeinstellungen bei jedem Zug aus der Konfiguration, dann fehlen die
    /// Hinweise an das Modell (die Sperren selbst gelten trotzdem).
    pub fn dienste(&self, mut config: StateMachineServicesConfig) -> StateMachineServicesConfig {
        config.extra_inspectors = Some(self.extra_inspectors());
        config.hooks = Some(HookManager::default());
        // Keine Skills: weder Skill-Liste im Systemprompt noch `/<skill>` noch `load_skill`
        // (S-1, S-2). `load_skill` ist zusätzlich Invariante ([`abbildung::werkzeugregel`]).
        config.skills = false;
        config.turn_settings = config.turn_settings.map(|s| self.zugeinstellungen(s));
        config
    }

    /// Operationen der Bridge für `TurnSettings::extra_operations` (P-B), in dieser Reihenfolge:
    /// [`wiederholung::WiederholungOperation`] (MA-07) mit [`hinweis::HinweisOperation`] (IK-5),
    /// [`aenderungen::AenderungsOperation`] (AP 4.K-d), [`kontext::KontextOperation`] (AP 4.H),
    /// [`textaufruf::TextaufrufOperation`] (AP 4.K-d, MA-07),
    /// [`stopgate::StopGate`] (V-5) und [`grundanweisung::WerkzeugOperation`] (MA-01, nur
    /// Systemtext).
    pub fn operationen(&self) -> Vec<Arc<dyn Operation<Session, GooseEffect>>> {
        vec![
            Arc::new(wiederholung::WiederholungOperation::new(self.clone())),
            Arc::new(aenderungen::AenderungsOperation::new(self.clone())),
            Arc::new(kontext::KontextOperation::new(self.clone())),
            Arc::new(textaufruf::TextaufrufOperation::new(self.clone())),
            Arc::new(stopgate::StopGate::new(self.clone())),
            Arc::new(grundanweisung::WerkzeugOperation::new(self.clone())),
        ]
    }

    /// Ergänzt Zugeinstellungen um die Operationen der Bridge (je einmal).
    pub fn zugeinstellungen(&self, mut settings: TurnSettings) -> TurnSettings {
        for op in self.operationen() {
            if !settings
                .extra_operations
                .iter()
                .any(|o| o.name() == op.name())
            {
                settings.extra_operations.push(spur::operation(op));
            }
        }
        settings
    }

    /// Aktion `read` eines Werkzeugs der Bridge auf `pfad` (absolut, wie die Datei-Werkzeuge) und
    /// ihre Entscheidung; festgehalten wird sie mit [`entscheidung_festhalten`].
    pub(crate) fn lesen_entscheiden(
        &self,
        sitzung: &Sitzung,
        zustand: &str,
        werkzeug: &str,
        pfad: &str,
    ) -> (Action, Decision) {
        let (aktion, d, _) = self.lesen_entscheiden_mit(sitzung, zustand, werkzeug, pfad);
        (aktion, d)
    }

    /// Wie [`Self::lesen_entscheiden`]; in einer Strang-Sitzung (AP 4.I-b, I-V11, S-A) ist `pfad`
    /// der physische Pfad in der Kopie: entschieden wird über den abgebildeten Pfad im Hauptordner,
    /// der physische kommt mit zurück (für `goose.strang_pfad`). Ein Pfad außerhalb der Kopie oder
    /// ein physischer Befund wird ohne Regelprüfung abgelehnt.
    pub(crate) fn lesen_entscheiden_mit(
        &self,
        sitzung: &Sitzung,
        zustand: &str,
        werkzeug: &str,
        pfad: &str,
    ) -> (Action, Decision, Option<String>) {
        let mut aktion = Action {
            project: sitzung.projekt.clone(),
            task_id: Some(sitzung.task_id.clone()),
            task_state: Some(zustand.to_owned()),
            path: Some(pfad.to_owned()),
            tool: Some(werkzeug.to_owned()),
            ..Action::new(Principal::Agent(sitzung.rolle.clone()), Category::Read)
        };
        let Some(sp) = self.innen.strangpfade(sitzung) else {
            let d = self.innen.entscheiden(&aktion, None);
            return (aktion, d, None);
        };
        match sp.abbilden(pfad, self.innen.engine.policy().flavor()) {
            Ok(logisch) => {
                aktion.path = Some(logisch);
                let d = self.innen.entscheiden(&aktion, Some(pfad));
                (aktion, d, Some(pfad.to_owned()))
            }
            Err(grund) => {
                let d = Decision {
                    effect: Effect::Deny,
                    matched_rules: Vec::new(),
                    reason: grund,
                };
                (aktion, d, Some(pfad.to_owned()))
            }
        }
    }

    /// Prüft `read` von `werkzeug` auf `p` mit der Richtlinie und hält die Entscheidung im Event
    /// Store fest (`goose`: Angaben des Aufrufs, dazu die Datei relativ zum Arbeitsordner, `.` für
    /// ihn selbst); `Ok((erlaubt, grund))`. Gemeinsam für die Lesewerkzeuge (`proxy_index`) und
    /// die Schichten der Context Engine (AP 4.H, H-V7): geprüftes Lesen gibt es nur einmal.
    pub(crate) fn lesen_pruefen(
        &self,
        sitzung: &Sitzung,
        zustand: &str,
        werkzeug: &str,
        goose: &serde_json::Value,
        p: &proxy_index::ModellPfad,
    ) -> Result<(bool, String), String> {
        let (aktion, d, physisch) =
            self.lesen_entscheiden_mit(sitzung, zustand, werkzeug, &p.absolut);
        let goose = mit_strang_pfad(goose, physisch.as_deref());
        let rel = if p.relativ.is_empty() {
            "."
        } else {
            &p.relativ
        };
        self.mit_ablage(|a| {
            entscheidung_festhalten(a.tm(), &sitzung.task_id, &aktion, &d, &goose, rel)
        })
        .ok_or("event store not available")??;
        Ok((d.effect == Effect::Allow, d.reason))
    }

    /// Aktionen eines Aufrufs von `werkzeug` ohne Argumente, wie der Inspector sie bildet
    /// ([`abbildung::planen`]), mit ihren Entscheidungen (nicht festgehalten); `None`: ohne
    /// Regelprüfung gesperrt (Invariante).
    pub(crate) fn werkzeug_entscheiden(
        &self,
        sitzung: &Sitzung,
        zustand: &str,
        werkzeug: &str,
    ) -> Option<Vec<(Action, Decision)>> {
        match abbildung::planen(werkzeug, None, sitzung, Some(zustand)) {
            abbildung::Plan::Gesperrt(_) => None,
            abbildung::Plan::Aktionen(a) => Some(
                self.innen
                    .aktionen_abbilden(sitzung, a)
                    .ok()?
                    .into_iter()
                    .map(|(x, physisch)| {
                        let d = self.innen.entscheiden(&x, physisch.as_deref());
                        (x, d)
                    })
                    .collect(),
            ),
        }
    }

    /// Ob die Richtlinie einen Aufruf von `werkzeug` (ohne Argumente) in dieser Sitzung erlauben
    /// würde; ohne Ereignis (AP 4.H, H-V6: Artefakte nur anbieten, wenn das Werkzeug erlaubt ist).
    pub(crate) fn werkzeug_erlaubt(
        &self,
        sitzung: &Sitzung,
        zustand: &str,
        werkzeug: &str,
    ) -> bool {
        self.werkzeug_entscheiden(sitzung, zustand, werkzeug)
            .is_some_and(|v| !v.is_empty() && v.iter().all(|(_, d)| d.effect == Effect::Allow))
    }

    /// Schreibt `goose.*`-Ereignisse zum Task `task_id` in den Event Store (Akteur `System`), für
    /// [`modell::ProfilProvider`] und das Routing. Andere Arten lehnt `proxy-tasks` ab.
    pub fn protokoll(&self, task_id: &str) -> modell::Protokoll {
        let innen = Arc::clone(&self.innen);
        let task_id = task_id.to_owned();
        Arc::new(move |art: &str, payload: serde_json::Value| {
            let mut ablage = innen
                .ablage
                .lock()
                .map_err(|_| "event store not available".to_owned())?;
            ablage
                .tm()
                .record_goose(&task_id, art, payload, &Principal::System)
                .map(|_| ())
                .map_err(|e| format!("event {art} not recorded: {e}"))
        })
    }

    /// Zugriff auf den Event Store (gemeinsam mit dem Inspector).
    pub fn mit_ablage<T>(&self, f: impl FnOnce(&mut Ablage) -> T) -> Option<T> {
        self.innen.ablage.lock().ok().map(|mut a| f(&mut a))
    }
}
