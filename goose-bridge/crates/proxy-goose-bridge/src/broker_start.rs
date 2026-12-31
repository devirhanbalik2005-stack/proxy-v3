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
//!
//! AP 4.J-a, J-V4: [`LauncherQuelle`] startet den Broker auch für `proxy-goose broker`
//! ([`BrokerQuelle::abgleichen`]): derselbe Start (eine Stelle, [`LauncherQuelle::broker_starten`]),
//! Abgleich ohne die Lage `Bereit` zu verlangen. Einen offenen Auftrag und (AP 4.K-a) ein fehlendes
//! Journal nennt der Fehler von `zug` mit diesen Befehlen.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use proxy_goose_bridge::cli::{AbgeglichenerBroker, BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::{BrokerZugang, Shellzugang, Verbindung};
use proxy_sandbox::abgleich::{anker_lesen, verbinden, Lage};
use proxy_sandbox::client::Client;
use proxy_sandbox::harness::{BrokerInfo, SandboxDienst};
use proxy_sandbox::launcher::{Broker, BrokerStart, PipeTransport};
use proxy_sandbox::protokoll::{Programmname, ShellGrenzen};
use proxy_sandbox::pruefling::{DateiAblage, PrueflingAblage};
use proxy_sandbox::rustpaket::RustOrt;
use proxy_sandbox::shelllauf::ShellOrt;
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
    /// T-1b: aus der Konfiguration, mit der dieser Broker läuft.
    rust: Result<Option<RustOrt>, String>,
    /// ADR-049: aus `hello` und derselben Konfiguration.
    shell: Result<(ShellOrt, ShellGrenzen), String>,
    /// SHA-256 der Werkzeuge der Shell, erst bestimmt, wenn jemand die Shell braucht.
    werkzeuge: OnceLock<Result<String, String>>,
    _broker: Broker,
}

impl BrokerZugang for Zugang {
    fn rust_ort(&self) -> Result<Option<RustOrt>, String> {
        self.rust.clone()
    }

    fn shell(&self) -> Result<Shellzugang, String> {
        let (ort, grenzen) = self.shell.clone()?;
        let sha = self
            .werkzeuge
            .get_or_init(|| ort.werkzeuge_sha256().map(|s| s.as_str().to_owned()))
            .clone()?;
        Ok(Shellzugang {
            ort,
            grenzen,
            werkzeuge_sha256: sha,
        })
    }

    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Ok(Verbindung {
            dienst: &mut self.client,
            programme: self.programme.clone(),
            info: self.info.clone(),
            ablage: self.ablage.as_mut().map(|a| a as &mut dyn PrueflingAblage),
        })
    }
}

/// J-V4: Ein gestarteter Broker nach dem Abgleich, in seiner Lage. Erst endet die Verbindung,
/// dann der Broker (Reihenfolge der Felder).
struct Abgeglichen {
    lage: Lage,
    client: Client<PipeTransport>,
    _broker: Broker,
}

impl AbgeglichenerBroker for Abgeglichen {
    fn lage(&self) -> &Lage {
        &self.lage
    }

    fn dienst(&mut self) -> &mut dyn SandboxDienst {
        &mut self.client
    }
}

fn absolut(p: &Path, was: &str) -> Result<(), String> {
    if p.is_absolute() {
        Ok(())
    } else {
        Err(format!("{was} {p:?} must be an absolute path"))
    }
}

impl LauncherQuelle {
    /// Die einzige Stelle, an der das Programm den Broker startet (`zug`, `schritt`, `broker`).
    fn broker_starten(&self, a: &BrokerAngaben) -> Result<Broker, String> {
        absolut(&a.exe, "--broker")?;
        absolut(&a.konfig, "--broker-konfig")?;
        Broker::starten(&BrokerStart {
            exe: a.exe.clone(),
            konfig: a.konfig.clone(),
            erhoeht_erlaubt_ci: self.erhoeht_erlaubt_ci,
            start_frist: START_FRIST,
        })
        .map_err(|e| format!("sandbox broker not started: {e}"))
    }
}

impl BrokerQuelle for LauncherQuelle {
    fn starten(
        &self,
        a: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        let ablage = a
            .pruefling
            .as_ref()
            .map(DateiAblage::neu)
            .transpose()
            .map_err(|e| format!("--pruefling: {e}"))?;
        let broker = self.broker_starten(a)?;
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
                        "the sandbox broker has no journal yet; creating it needs a human \
                         approval: proxy-goose broker einrichten --von <name> --grund <text>"
                            .into(),
                    )
                }
                Lage::Recovery { job_id, .. } => {
                    return Err(format!(
                        "the sandbox broker has an open job {job_id:?}; recovering it needs a \
                         human approval: proxy-goose broker zeigen, then proxy-goose broker \
                         recover --von <name> --grund <text>"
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
        let konfig =
            std::fs::read(&a.konfig).map_err(|e| format!("--broker-konfig not readable: {e}"));
        let sha = hello.konfig_sha256.as_str();
        let rust = konfig.clone().and_then(|k| RustOrt::aus_konfig(&k, sha));
        let shell = konfig.and_then(|k| {
            if !hello.shell.verfuegbar {
                return Err(format!(
                    "the project shell of the sandbox broker is not available: {}",
                    hello.shell.grund
                ));
            }
            let ort = ShellOrt::aus_konfig(&k, sha)?
                .ok_or("the configuration of the sandbox broker names no project shell")?;
            Ok((ort, hello.shell.grenzen.clone()))
        });
        Ok(Box::new(Zugang {
            rust,
            shell,
            werkzeuge: OnceLock::new(),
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

    fn abgleichen(
        &self,
        a: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn AbgeglichenerBroker>, String> {
        let broker = self.broker_starten(a)?;
        let mut client = broker
            .verbinden_ohne_hello()
            .map_err(|e| format!("sandbox broker not reachable: {e}"))?;
        let lage = verbinden(tm, &mut client, broker.token())
            .map_err(|e| format!("sandbox broker not reconciled: {e}"))?;
        Ok(Box::new(Abgeglichen {
            lage,
            client,
            _broker: broker,
        }))
    }
}
