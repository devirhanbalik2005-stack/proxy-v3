//! `proxy-goose-bridge`: Anbindung von Goose an den Proxy (ADR-018, AP 4.C).
//!
//! Goose ist der Upstream-Stand `9cb35ed` mit zwei additiven Patches
//! (`goose-bridge/patches/`):
//!
//! - **P-A** `StateMachineServicesConfig::extra_inspectors`: zusätzliche
//!   `ToolInspector`, die vor den Goose-eigenen laufen.
//! - **P-B** `TurnSettings::extra_operations`: zusätzliche Operationen, die
//!   vor den zugbeendenden Goose-Operationen (Stop-Hook, Abbruch bei Fehler,
//!   Zuggrenze) laufen: vor jeder Inferenz, nach Werkzeugergebnissen, nach
//!   einer Verdichtung und am Ende eines Zuges.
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
//! Die Bridge startet keine Prozesse und enthält kein `unsafe` (G-4).

pub mod abbildung;
pub mod cli;
pub mod hinweis;
pub mod inspector;
pub mod pruefung;
pub mod stopgate;
pub mod umgebung;
pub mod verknuepfung;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use goose::agents::state_machine::{GooseEffect, Operation};
use goose::hooks::HookManager;
use goose::session::Session;
use goose::tool_inspection::ToolInspector;
use proxy_policy::fs::FsCheck;
use proxy_policy::{Engine, Policy};
use proxy_sandbox::ablage::Ablage;

pub use abbildung::Sitzung;
pub use goose::agents::{ExtraInspectors, StateMachineServicesConfig, TurnSettings};
pub use inspector::PolicyInspector;
pub use verknuepfung::{Verknuepfung, VerknuepfungsFehler};

/// Gemeinsamer Zustand von Bridge und Inspector.
pub(crate) struct Innen<F: FsCheck> {
    pub(crate) engine: Engine<F>,
    pub(crate) ablage: Mutex<Ablage>,
    sitzungen: RwLock<HashMap<String, Sitzung>>,
}

impl<F: FsCheck> Innen<F> {
    pub(crate) fn sitzung(&self, session_id: &str) -> Option<Sitzung> {
        self.sitzungen
            .read()
            .ok()
            .and_then(|s| s.get(session_id).cloned())
    }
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
        let aktiv = verknuepfung::lesen(ablage.tm(), None)?
            .into_iter()
            .filter(|v| v.aktiv)
            .map(|v| (v.session_id, v.sitzung))
            .collect();
        Ok(Bridge {
            innen: Arc::new(Innen {
                engine: Engine::new(policy, fs),
                ablage: Mutex::new(ablage),
                sitzungen: RwLock::new(aktiv),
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
        self.mit_tm(|tm| verknuepfung::anmelden(tm, session_id, &sitzung))?;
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
    /// als erster Inspector, keine Plugin-Hooks (leerer `HookManager`) und,
    /// wenn `turn_settings` gesetzt ist, die Operationen der Bridge
    /// ([`Bridge::zugeinstellungen`]). Ohne `turn_settings` liest Goose die
    /// Zugeinstellungen bei jedem Zug aus der Konfiguration, dann fehlen die
    /// Hinweise an das Modell (die Sperren selbst gelten trotzdem).
    pub fn dienste(&self, mut config: StateMachineServicesConfig) -> StateMachineServicesConfig {
        config.extra_inspectors = Some(self.extra_inspectors());
        config.hooks = Some(HookManager::default());
        config.turn_settings = config.turn_settings.map(|s| self.zugeinstellungen(s));
        config
    }

    /// Operationen der Bridge für `TurnSettings::extra_operations` (P-B):
    /// [`hinweis::HinweisOperation`] (IK-5) und [`stopgate::StopGate`] (V-5).
    pub fn operationen(&self) -> Vec<Arc<dyn Operation<Session, GooseEffect>>> {
        vec![
            Arc::new(hinweis::HinweisOperation),
            Arc::new(stopgate::StopGate::new(self.clone())),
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
                settings.extra_operations.push(op);
            }
        }
        settings
    }

    /// Zugriff auf den Event Store (gemeinsam mit dem Inspector).
    pub fn mit_ablage<T>(&self, f: impl FnOnce(&mut Ablage) -> T) -> Option<T> {
        self.innen.ablage.lock().ok().map(|mut a| f(&mut a))
    }
}
