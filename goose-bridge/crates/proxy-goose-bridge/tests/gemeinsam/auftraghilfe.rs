//! Schritt 5: Aufbau für `proxy-goose auftrag`: das Gespräch mit dem Menschen nach Drehbuch
//! ([`Gespraech`]), ein Testbroker, der wie ein echter Prozess bei jedem Start sein Journal liest
//! ([`Journalquelle`]), und eine Umgebung mit Projekt, Einstellungsdatei und Event Store
//! ([`Werkstatt`]). Das Modell ist der Skript-Server (**kein Modell**).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use proxy_goose_bridge::cli::{AbgeglichenerBroker, BrokerAngaben, BrokerQuelle};
use proxy_goose_bridge::pruefung::{BrokerZugang, Shellzugang, Verbindung};
use proxy_sandbox::abgleich::{verbinden, Lage};
use proxy_sandbox::harness::SandboxDienst;
use proxy_sandbox::pruefling::{PrueflingAblage, SpeicherAblage};
use proxy_sandbox::pruefplan::PRUEFLING;
use proxy_sandbox::testbroker::{TestBroker, TOKEN};
use proxy_tasks::{TaskManager, TaskState};
use serde_json::{json, Value};

use super::bestaetigung::{bestaetigen, rufen_mit_mensch};
use super::pruefaufbau::{info, pruefling_modell, real, s};
use super::shellhilfe::TestShell;
use super::skriptserver::Chat;
use super::zugaufbau::goose_ordner_setzen;
use super::zughilfe::{pfad, profiltext, rufen};

// ---------------------------------------------------------------------------------------------
// Gespräch

/// Was der Mensch auf eine Frage tippt.
#[derive(Debug, Clone, Copy)]
pub enum Tippt {
    Zeile(&'static str),
    /// `ja`, wie die Frage es verlangt: gelesen und getippt, oder mit den angezeigten vier Zeichen.
    Ja,
    /// `ja` mit den vier Zeichen, auch wenn die Frage sie nicht verlangt.
    JaMitCode,
    /// `ja`, bevor die Frage zu lesen war.
    JaVorab,
    /// `ja` mit vier anderen Zeichen.
    FalschesJa,
    /// Die vier Zeichen ohne `ja`.
    NurZeichen,
    /// Ende der Eingabe.
    Ende,
}

/// Drehbuch: je Frage ein Text, der seit der letzten Eingabe erschienen sein muss, und die Antwort.
pub struct Gespraech {
    pub folge: VecDeque<(&'static str, Tippt)>,
    gesehen: usize,
}

impl Gespraech {
    pub fn neu(folge: &[(&'static str, Tippt)]) -> Gespraech {
        Gespraech {
            folge: folge.iter().copied().collect(),
            gesehen: 0,
        }
    }

    /// Antwort auf die Fehlerausgabe `err` (für [`rufen_mit_mensch`]).
    pub fn antwort(&mut self, err: &str) -> Option<String> {
        let neu = &err[self.gesehen..];
        self.gesehen = err.len();
        let (marke, tippt) = self
            .folge
            .pop_front()
            .unwrap_or_else(|| panic!("unerwartete Frage: {neu}"));
        assert!(neu.contains(marke), "{marke:?} fehlt in: {neu}");
        // Der Code steht am Anfang des letzten SHA-256 über der Frage
        let code = || -> String {
            let i = err.rfind("\nSHA-256: ").expect("Frage mit SHA-256") + 10;
            err[i..i + 4].to_owned()
        };
        match tippt {
            Tippt::Zeile(z) => Some(z.to_owned()),
            Tippt::Ja if neu.contains(&format!("\n  ja {}", code())) => {
                Some(format!("ja {}", code()))
            }
            Tippt::Ja => {
                std::thread::sleep(proxy_goose_bridge::cli::auftrag::BEDENKZEIT * 2);
                Some("ja".to_owned())
            }
            Tippt::JaVorab => Some("ja".to_owned()),
            Tippt::JaMitCode => Some(format!("ja {}", code())),
            Tippt::FalschesJa => {
                let falsch = if code() == "0000" { "1111" } else { "0000" };
                Some(format!("ja {falsch}"))
            }
            Tippt::NurZeichen => Some(code()),
            Tippt::Ende => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Broker

/// Ausgabe eines Laufs, in dem `tests/test_mal.c` abstürzt.
const ABSTURZ_AUSGABE: &[u8] = b"[ RUN  ] tests/test_beispiel.c\n[  OK  ] tests/test_beispiel.c\n\
[ RUN  ] tests/test_mal.c\n";

/// Testbroker je Start neu aus dem Journal des vorigen, mit GCC-Modell und ausführbarem Prüfling.
#[derive(Default)]
pub struct Journalquelle {
    journal: Arc<Mutex<Option<Vec<String>>>>,
    /// Beim nächsten Start für einen Zug geht die Verbindung bei diesem Programmstart verloren.
    pub verloren_bei: Mutex<Option<usize>>,
    /// ADR-049: Projekt-Shell des Brokers; ohne sie hat er keine.
    pub shell: Mutex<Option<TestShell>>,
}

struct Heimkehrer {
    broker: TestBroker,
    ablage: SpeicherAblage,
    lage: Lage,
    shell: Option<Shellzugang>,
    journal: Arc<Mutex<Option<Vec<String>>>>,
}

impl Drop for Heimkehrer {
    fn drop(&mut self) {
        let zeilen = std::mem::take(&mut self.broker.zeilen);
        *self.journal.lock().unwrap_or_else(|e| e.into_inner()) =
            (!zeilen.is_empty()).then_some(zeilen);
    }
}

impl BrokerZugang for Heimkehrer {
    fn verbinden(&mut self, _tm: &mut TaskManager) -> Result<Verbindung<'_>, String> {
        Ok(Verbindung {
            programme: self.broker.programmnamen(),
            dienst: &mut self.broker,
            info: info(),
            ablage: Some(&mut self.ablage as &mut dyn PrueflingAblage),
        })
    }

    fn shell(&self) -> Result<Shellzugang, String> {
        self.shell
            .clone()
            .ok_or_else(|| "die Konfiguration nennt kein shell.kopie_basis".to_owned())
    }
}

impl AbgeglichenerBroker for Heimkehrer {
    fn lage(&self) -> &Lage {
        &self.lage
    }
    fn dienst(&mut self) -> &mut dyn SandboxDienst {
        &mut self.broker
    }
}

impl Journalquelle {
    fn start(&self, tm: &mut TaskManager) -> Result<Heimkehrer, String> {
        let journal = self.journal.lock().expect("journal").take();
        let mut broker = TestBroker::neu(journal);
        broker.mit_gcc();
        broker.programme.push(s(PRUEFLING));
        let ablage = SpeicherAblage::default();
        let inhalt = ablage.inhalt();
        broker.einzellauf = Some(Box::new(move |_| {
            let prog = inhalt.lock().expect("ablage").clone().unwrap_or_default();
            // CX-B: Absturz wie in Windows (0xC0000005), mit den Zeilen des Gerüsts `alle.c` davor
            if String::from_utf8_lossy(&prog).contains("TEST_ABSTURZ") {
                return (0xC000_0005, ABSTURZ_AUSGABE.to_vec());
            }
            match pruefling_modell(&prog) {
                (0, _) => (0, b"test programs passed: 2\n".to_vec()),
                rot => rot,
            }
        }));
        let shell = self.shell.lock().expect("shell").as_mut().map(|t| {
            broker.shell = Some(t.modell());
            t.zugang()
        });
        let mut h = Heimkehrer {
            shell,
            broker,
            ablage,
            lage: Lage::Bereit,
            journal: Arc::clone(&self.journal),
        };
        h.lage = verbinden(tm, &mut h.broker, TOKEN).map_err(|e| e.to_string())?;
        Ok(h)
    }
}

impl BrokerQuelle for Journalquelle {
    fn abgleichen(
        &self,
        _angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn AbgeglichenerBroker>, String> {
        Ok(Box::new(self.start(tm)?))
    }

    fn starten(
        &self,
        angaben: &BrokerAngaben,
        tm: &mut TaskManager,
    ) -> Result<Box<dyn BrokerZugang>, String> {
        let mut h = self.start(tm)?;
        if h.lage != Lage::Bereit {
            return Err(format!("sandbox broker is {:?}", h.lage));
        }
        // nur ein Zug nennt den Prüfling; `plan vorlegen` startet nichts im Broker
        if angaben.pruefling.is_some() {
            h.broker.verloren_bei_start = self.verloren_bei.lock().expect("verloren").take();
        }
        Ok(Box::new(h))
    }
}

// ---------------------------------------------------------------------------------------------
// Umgebung

pub struct Werkstatt<Q = Journalquelle> {
    pub _ordner: tempfile::TempDir,
    pub wurzel: PathBuf,
    pub db: PathBuf,
    pub proj: PathBuf,
    pub einstellungen: String,
    pub quelle: Q,
    /// `--broker` und `--broker-konfig`.
    broker: [String; 2],
}

/// Profildatei wie [`profiltext`] mit den Rollen `coder` und `planer`.
pub fn profil_mit_planer(port: u16) -> String {
    profiltext(port, 1, true).replace(
        "rollen = { coder = \"S2\" }",
        "rollen = { coder = \"S2\", planer = \"S3\" }",
    )
}

impl Werkstatt {
    /// Mit dem Testbroker (die Pfade der Einstellungen gibt es dann nicht), ohne Event Store.
    pub fn leer(port: u16) -> Werkstatt {
        Werkstatt::mit_broker(port, Journalquelle::default(), |v| {
            ["broker.exe", "broker.conf", "pruefling.exe"].map(|n| v.join(n))
        })
    }

    /// Wie [`Werkstatt::leer`], dazu Event Store und eingerichteter Broker.
    pub fn neu(port: u16) -> Werkstatt {
        let w = Self::leer(port);
        w.einrichten();
        w
    }
}

impl<Q: BrokerQuelle> Werkstatt<Q> {
    /// Projekt aus der Vorlage (`projekt neu`), Einstellungen und Profil, noch ohne Event Store.
    /// `pfade` nennt Broker, Konfiguration und Prüfling zum Ordner der Verwaltung.
    pub fn mit_broker(
        port: u16,
        quelle: Q,
        pfade: impl FnOnce(&Path) -> [PathBuf; 3],
    ) -> Werkstatt<Q> {
        Self::mit_broker_in(&std::env::temp_dir(), port, quelle, pfade)
    }

    /// Wie [`Werkstatt::mit_broker`], in einem neuen Ordner unter `basis`.
    pub fn mit_broker_in(
        basis: &Path,
        port: u16,
        quelle: Q,
        pfade: impl FnOnce(&Path) -> [PathBuf; 3],
    ) -> Werkstatt<Q> {
        let ordner = tempfile::tempdir_in(basis).expect("tempdir");
        let wurzel = real(ordner.path());
        let proj = wurzel.join("rechner");
        let verwaltung = wurzel.join("verwaltung");
        std::fs::create_dir(&verwaltung).expect("mkdir");
        // zuerst: `pfade` darf die Rechte des noch leeren Ordners setzen
        let [exe, konfig, pruefling] = pfade(&verwaltung).map(|p| pfad(&p));
        let profil = verwaltung.join("profile.toml");
        std::fs::write(&profil, profil_mit_planer(port)).expect("profil");
        let datei = verwaltung.join("einstellungen.conf");
        let db = verwaltung.join("events.db");
        std::fs::write(
            &datei,
            format!(
                "event_store = {}\nmodellprofil = {}\nbroker = {exe}\nbroker_konfig = {konfig}\n\
                 pruefling = {pruefling}\nvon = alice\n",
                pfad(&db),
                pfad(&profil),
            ),
        )
        .expect("einstellungen");
        let (code, out, err) = rufen(&["projekt", "neu", "--ordner", &pfad(&proj)]);
        assert_eq!(code, 0, "{out}{err}");
        Werkstatt {
            _ordner: ordner,
            wurzel,
            db,
            proj,
            einstellungen: pfad(&datei),
            quelle,
            broker: [exe, konfig],
        }
    }

    /// Event Store und Broker über die vorhandenen Befehle.
    pub fn einrichten(&self) {
        let (code, _, err) = rufen(&["store", "anlegen", "--db", &pfad(&self.db)]);
        assert_eq!(code, 0, "{err}");
        let (code, _, err) = self.broker_befehl("einrichten");
        assert_eq!(code, 0, "{err}");
        goose_ordner_setzen(&self.db);
    }

    /// `broker einrichten` oder `recover`, vom Menschen mit 16 Zeichen bestätigt.
    pub fn broker_befehl(&self, name: &str) -> (i32, String, String) {
        let args = [
            "broker",
            name,
            "--db",
            &pfad(&self.db),
            "--von",
            "alice",
            "--grund",
            "Test",
            "--broker",
            &self.broker[0],
            "--broker-konfig",
            &self.broker[1],
        ]
        .map(str::to_owned);
        rufen_mit_mensch(&args, &self.quelle, bestaetigen)
    }

    /// `auftrag --projekt …` mit dem Drehbuch; Exit-Code, Bericht, Gespräch. Das Drehbuch muss ganz
    /// gespielt sein.
    pub fn auftrag(&self, folge: &[(&'static str, Tippt)]) -> (i32, String, String) {
        self.auftrag_mit(&[], folge)
    }

    pub fn auftrag_mit(
        &self,
        extra: &[&str],
        folge: &[(&'static str, Tippt)],
    ) -> (i32, String, String) {
        let mut args: Vec<String> = [
            "auftrag",
            "--projekt",
            &pfad(&self.proj),
            "--einstellungen",
            &self.einstellungen,
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        args.extend(extra.iter().map(|s| (*s).to_owned()));
        let mut g = Gespraech::neu(folge);
        let r = rufen_mit_mensch(&args, &self.quelle, |err| g.antwort(err));
        assert!(g.folge.is_empty(), "nicht gefragt: {:?}\n{}", g.folge, r.2);
        r
    }

    pub fn tm<T>(&self, f: impl FnOnce(&mut TaskManager) -> T) -> T {
        let mut a = proxy_sandbox::ablage::oeffnen(&self.db).expect("ablage");
        f(a.tm())
    }

    pub fn zustand(&self, task: &str) -> TaskState {
        self.tm(|tm| tm.get(task).expect("task").state)
    }

    pub fn anzahl_ereignisse(&self) -> usize {
        self.tm(|tm| tm.store().events().expect("events").len())
    }

    /// Payloads aller Ereignisse `art`.
    pub fn ereignisse(&self, art: &str) -> Vec<Value> {
        self.tm(|tm| {
            tm.store()
                .events()
                .expect("events")
                .into_iter()
                .filter(|e| e.kind == art)
                .map(|e| e.payload_value().expect("payload"))
                .collect()
        })
    }

    /// Bericht des neuesten Auftrags über den eigenen Befehl.
    pub fn bericht(&self) -> String {
        let (code, out, err) = rufen(&[
            "bericht",
            "--projekt",
            &pfad(&self.proj),
            "--einstellungen",
            &self.einstellungen,
        ]);
        assert_eq!(code, 0, "{err}");
        out
    }

    pub fn auftragsordner(&self, wf: &str) -> PathBuf {
        self.db.parent().expect("ordner").join("auftraege").join(wf)
    }

    /// Schreibaufruf des Modells auf eine Datei im Projekt.
    pub fn w(&self, rel: &str, inhalt: &str) -> Chat {
        schreiben_in(&self.proj, rel, inhalt)
    }
}

pub fn schreiben_in(proj: &Path, rel: &str, inhalt: &str) -> Chat {
    let ziel = rel.split('/').fold(proj.to_path_buf(), |p, t| p.join(t));
    super::zughilfe::schreibaufruf(&ziel, inhalt, 42)
}

/// Das Modell reicht einen Arbeitsplan mit diesen Schritten ein (Id, Titel).
pub fn plan_einreichen(task: &str, ziel: &str, schritte: &[(&str, &str)]) -> Chat {
    let mut vorher: Vec<&str> = Vec::new();
    let schritte: Vec<Value> = schritte
        .iter()
        .map(|(id, titel)| {
            let dep = vorher.clone();
            vorher = vec![*id];
            json!({ "id": id, "titel": titel, "beschreibung": format!("Do: {titel}"),
                    "abhaengig_von": dep, "dateien": [], "kriterien": ["the tests pass"],
                    "rolle": "coder" })
        })
        .collect();
    Chat {
        werkzeug: Some((
            proxy_goose_bridge::planung::WERKZEUG_VOLL.to_owned(),
            json!({ "plan": { "format": 1, "task": task, "ziel": ziel, "schritte": schritte } }),
        )),
        ..Chat::default()
    }
}
