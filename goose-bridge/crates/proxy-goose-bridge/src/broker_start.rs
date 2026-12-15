//! AP 4.G, G-V5 (D-G5, G-4 präzisiert): Broker für `proxy-goose zug` unter Windows.
//!
//! Nur das Programm `proxy-goose` bindet diese Datei ein (`src/main.rs`), nie die Bibliothek: die
//! Bibliothek startet keine Prozesse, das Programm startet nur den Broker und nur über
//! `proxy_sandbox::launcher` (Job Object, Zufalls-Token, Pipe). Der Architekturtest
//! (`proxy-sandbox/tests/architektur.rs`) prüft das. Der Windows-E2E-Test bindet die Datei
//! ebenfalls ein, damit er denselben Weg prüft.
//!
//! Der Broker muss mit dem Event Store abgeglichen sein (`Lage::Bereit`). Fehlt das Journal oder
//! ist ein Auftrag offen, braucht es die Entscheidung eines Menschen (`proxy_sandbox::abgleich`);
//! `zug` bricht dann ab, ohne etwas zu ändern.

use std::path::Path;
use std::time::Duration;

use proxy_goose_bridge::cli::{BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::{BrokerZugang, Verbindung};
use proxy_sandbox::abgleich::{anker_lesen, verbinden, Lage};
use proxy_sandbox::client::Client;
use proxy_sandbox::harness::BrokerInfo;
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::Programmname;
use proxy_sandbox::pruefling::{DateiAblage, PrueflingAblage};
use proxy_tasks::TaskManager;

/// Frist bis `BEREIT` des Brokers.
pub const START_FRIST: Duration = Duration::from_secs(20);

/// Startet den Broker über den Launcher. `erhoeht_erlaubt_ci` nur im Test der Windows-CI (der
/// Runner läuft erhöht); das Programm setzt es nie.
pub struct LauncherQuelle {
    pub erhoeht_erlaubt_ci: bool,
}

/// Ein laufender, abgeglichener Broker für die Prüfläufe eines Zuges. Endet der Zug, endet mit dem
/// Wert auch der Broker (Job Object).
struct Zugang {
    client: Client<PipeTransport>,
    programme: Vec<Programmname>,
    info: BrokerInfo,
    ablage: Option<DateiAblage>,
    _broker: Broker,
}

impl BrokerZugang for Zugang {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Ok(Verbindung {
            dienst: &mut self.client,
            programme: self.programme.clone(),
            info: self.info.clone(),
            ablage: self.ablage.as_mut().map(|a| a as &mut dyn PrueflingAblage),
        })
    }
}

fn absolut(p: &Path, was: &str) -> Result<(), String> {
    if p.is_absolute() {
        Ok(())
    } else {
        Err(format!("{was} {p:?} must be an absolute path"))
    }
}

impl BrokerQuelle for LauncherQuelle {
    fn starten(
        &self,
        a: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        absolut(&a.exe, "--broker")?;
        absolut(&a.konfig, "--broker-konfig")?;
        let ablage = a
            .pruefling
            .as_ref()
            .map(DateiAblage::neu)
            .transpose()
            .map_err(|e| format!("--pruefling: {e}"))?;
        let broker = Broker::starten(&BrokerStart {
            exe: a.exe.clone(),
            konfig: a.konfig.clone(),
            erhoeht_erlaubt_ci: self.erhoeht_erlaubt_ci,
            start_frist: START_FRIST,
        })
        .map_err(|e| format!("sandbox broker not started: {e}"))?;
        {
            let mut c0 = broker
                .verbinden_ohne_hello()
                .map_err(|e| format!("sandbox broker not reachable: {e}"))?;
            match verbinden(tm, &mut c0, broker.token())
                .map_err(|e| format!("sandbox broker not reconciled: {e}"))?
            {
                Lage::Bereit => {}
                Lage::OhneJournal { .. } => {
                    return Err(
                        "the sandbox broker has no journal yet; creating it needs a \
                                human approval (journal genesis), not part of proxy-goose zug"
                            .into(),
                    )
                }
                Lage::Recovery { job_id, .. } => {
                    return Err(format!(
                        "the sandbox broker has an open job {job_id:?}; recovering it needs a \
                         human approval, not part of proxy-goose zug"
                    ))
                }
                andere => {
                    return Err(format!(
                        "journal of the sandbox broker and event store do not match: {andere:?}"
                    ))
                }
            }
        }
        let anker = anker_lesen(tm)
            .map_err(|e| e.to_string())?
            .ok_or("the event store has no journal anchor of the sandbox broker")?;
        let (client, hello) = broker
            .verbinden(Some(&anker.anker()))
            .map_err(|e| format!("sandbox broker not reachable: {e}"))?;
        Ok(Box::new(Zugang {
            info: BrokerInfo {
                version: hello.broker.clone(),
                konfig_sha256: hello.konfig_sha256.as_str().to_owned(),
            },
            programme: hello.programme,
            client,
            ablage,
            _broker: broker,
        }))
    }
}
