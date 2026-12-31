//! Garantietabelle des Harness (B-2, Variante B, ADR-016).
//!
//! Der Harness führt feste Tabellen, gebunden an Backend, Protokollversion, Broker-Version und
//! ab psb/3 an das Profil (ADR-048: `nachweis` oder `shell`). Sie meldet für jede Garantie `ENFORCED` (mit CI-Belegen) oder
//! `NOT_SUPPORTED` (mit Grund). Die Tabelle setzt nichts durch; sie lässt Läufe nur zu
//! oder lehnt sie vor jedem Zustandswechsel ab (fail closed):
//! - unbekannte Broker- oder Protokollversion: alles `NOT_SUPPORTED`;
//! - kein Backend (Linux, macOS) oder keine Verbindung: alles `NOT_SUPPORTED`.
//!
//! Die Daten stehen in `garantien/tabellen.json`. Dieselbe Datei liest die CI (T-5),
//! um zu prüfen, dass jeder Beleg im selben Lauf bestanden ist.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::protokoll::{Profil, Sha256Hex};

/// Backend des Windows-Brokers (AppContainer und Job-Objekt).
pub const BACKEND_WINDOWS: &str = "windows-appcontainer";
/// Kein Backend (Linux, macOS).
pub const BACKEND_KEINS: &str = "keins";

const TABELLEN_JSON: &str = include_str!("../garantien/tabellen.json");

/// Backend dieses Rechners: Nur unter Windows gibt es einen Broker.
pub fn backend_aktuell() -> &'static str {
    if cfg!(windows) {
        BACKEND_WINDOWS
    } else {
        BACKEND_KEINS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[serde(rename = "ENFORCED")]
    Enforced,
    #[serde(rename = "NOT_SUPPORTED")]
    NotSupported,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Enforced => "ENFORCED",
            Status::NotSupported => "NOT_SUPPORTED",
        })
    }
}

/// Die Garantien G-01 bis G-26 (Reihenfolge wie in der Spezifikation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Garantie {
    NetzIpv4Extern,
    NetzIpv6Extern,
    NetzLoopback,
    NetzUdp,
    NetzDns,
    SchreibenAusserhalb,
    LinkAusbruch,
    LesenProfilStandardAcl,
    LesenBeliebigerOrdner,
    SpeicherProzess,
    SpeicherJob,
    CpuZeit,
    CpuRate,
    Wandzeit,
    Prozessanzahl,
    Kindprozesse,
    Ausgabelimit,
    Plattengrenze,
    LaeufeGetrennt,
    BenannteObjekteGetrennt,
    ProgrammAllowlist,
    KettenordnerPruefung,
    AbbruchBeiVerbindungsverlust,
    AusfuehrenGebauterDateienGesperrt,
    EventStoreGeschuetzt,
    EingabeHashBroker,
}

impl Garantie {
    /// Alle Garantien in fester Reihenfolge.
    pub const ALLE: [Garantie; 26] = [
        Garantie::NetzIpv4Extern,
        Garantie::NetzIpv6Extern,
        Garantie::NetzLoopback,
        Garantie::NetzUdp,
        Garantie::NetzDns,
        Garantie::SchreibenAusserhalb,
        Garantie::LinkAusbruch,
        Garantie::LesenProfilStandardAcl,
        Garantie::LesenBeliebigerOrdner,
        Garantie::SpeicherProzess,
        Garantie::SpeicherJob,
        Garantie::CpuZeit,
        Garantie::CpuRate,
        Garantie::Wandzeit,
        Garantie::Prozessanzahl,
        Garantie::Kindprozesse,
        Garantie::Ausgabelimit,
        Garantie::Plattengrenze,
        Garantie::LaeufeGetrennt,
        Garantie::BenannteObjekteGetrennt,
        Garantie::ProgrammAllowlist,
        Garantie::KettenordnerPruefung,
        Garantie::AbbruchBeiVerbindungsverlust,
        Garantie::AusfuehrenGebauterDateienGesperrt,
        Garantie::EventStoreGeschuetzt,
        Garantie::EingabeHashBroker,
    ];

    /// Nummer in der Spezifikation (G-01 bis G-26).
    pub fn nr(self) -> String {
        let i = Self::ALLE
            .iter()
            .position(|g| *g == self)
            .expect("jede Garantie steht in ALLE");
        format!("G-{:02}", i + 1)
    }
}

impl fmt::Display for Garantie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Mindestgarantien für jeden Lauf über den Harness (Spezifikation B-2, Abschnitt 5; F-2).
pub const MINDESTGARANTIEN: &[Garantie] = &[
    Garantie::NetzIpv4Extern,
    Garantie::NetzLoopback,
    Garantie::NetzUdp,
    Garantie::NetzDns,
    Garantie::SchreibenAusserhalb,
    Garantie::LinkAusbruch,
    Garantie::SpeicherProzess,
    Garantie::SpeicherJob,
    Garantie::CpuZeit,
    Garantie::Wandzeit,
    Garantie::Prozessanzahl,
    Garantie::Kindprozesse,
    Garantie::Ausgabelimit,
    Garantie::Plattengrenze,
    Garantie::ProgrammAllowlist,
    Garantie::AbbruchBeiVerbindungsverlust,
];

/// Zusätzlich verlangt bei jeder GCC-Kette.
pub const KETTE_ZUSAETZLICH: &[Garantie] = &[Garantie::KettenordnerPruefung];

/// Mindestgarantien im Profil `shell` (ADR-048). Es entfallen Kindprozesse, Programm-Allowlist und die Prüfung
/// des Kettenordners.
pub const MINDESTGARANTIEN_SHELL: &[Garantie] = &[
    Garantie::NetzIpv4Extern,
    Garantie::NetzLoopback,
    Garantie::NetzUdp,
    Garantie::NetzDns,
    Garantie::SchreibenAusserhalb,
    Garantie::LinkAusbruch,
    Garantie::SpeicherProzess,
    Garantie::SpeicherJob,
    Garantie::CpuZeit,
    Garantie::Wandzeit,
    Garantie::Prozessanzahl,
    Garantie::Ausgabelimit,
    Garantie::Plattengrenze,
    Garantie::AbbruchBeiVerbindungsverlust,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Eintrag {
    pub nr: String,
    pub garantie: Garantie,
    pub status: Status,
    /// Einschränkung, unter der `ENFORCED` gilt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bedingung: Option<String>,
    /// Bei `NOT_SUPPORTED`: warum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grund: Option<String>,
    /// CI-Belege: `e2e:<ID>`, `gcc:<ID>`, `ctest:<ID>` oder `shell:<ID>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub belege: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tabelle {
    backend: String,
    proto: u32,
    broker: String,
    /// Ab psb/3 `nachweis` oder `shell`. Fehlt bei psb/2: diese Broker kannten nur `nachweis`, und ihre
    /// Prüfsummen bleiben so gleich.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profil: Option<Profil>,
    tabelle_version: u32,
    eintraege: Vec<Eintrag>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TabellenDatei {
    #[allow(dead_code)]
    hinweis: String,
    tabellen: Vec<Tabelle>,
}

/// Garantien für einen verbundenen Broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Garantien {
    pub backend: String,
    pub proto: u32,
    pub broker: String,
    pub profil: Option<Profil>,
    /// 0, wenn die Tabelle die Gegenstelle nicht kennt (alles `NOT_SUPPORTED`).
    pub tabelle_version: u32,
    pub eintraege: Vec<Eintrag>,
    /// SHA-256 über die kanonische JSON-Form (Felder in fester Reihenfolge).
    pub sha256: Sha256Hex,
}

impl Garantien {
    fn aus(t: Tabelle) -> Self {
        let sha256 = Sha256Hex::von_bytes(
            serde_json::to_string(&t)
                .expect("Tabelle ist serialisierbar")
                .as_bytes(),
        );
        Self {
            backend: t.backend,
            proto: t.proto,
            broker: t.broker,
            profil: t.profil,
            tabelle_version: t.tabelle_version,
            eintraege: t.eintraege,
            sha256,
        }
    }

    /// Alles `NOT_SUPPORTED` mit einem gemeinsamen Grund (fail closed).
    pub fn unbekannt(backend: &str, proto: u32, broker: &str, grund: &str) -> Self {
        Self::aus(Tabelle {
            backend: backend.into(),
            proto,
            broker: broker.into(),
            profil: None,
            tabelle_version: 0,
            eintraege: Garantie::ALLE
                .iter()
                .map(|g| Eintrag {
                    nr: g.nr(),
                    garantie: *g,
                    status: Status::NotSupported,
                    bedingung: None,
                    grund: Some(grund.into()),
                    belege: Vec::new(),
                })
                .collect(),
        })
    }

    pub fn eintrag(&self, g: Garantie) -> Option<&Eintrag> {
        self.eintraege.iter().find(|e| e.garantie == g)
    }

    /// Für Tests und spätere Hochstufungen: Status einer Garantie setzen; die Prüfsumme
    /// wird neu berechnet.
    pub fn mit_status(mut self, g: Garantie, status: Status, grund: Option<&str>) -> Self {
        for e in self.eintraege.iter_mut().filter(|e| e.garantie == g) {
            e.status = status;
            e.grund = grund.map(Into::into);
        }
        Self::aus(Tabelle {
            backend: self.backend,
            proto: self.proto,
            broker: self.broker,
            profil: self.profil,
            tabelle_version: self.tabelle_version,
            eintraege: self.eintraege,
        })
    }

    /// Nachweis für das Ereignis `sandbox.angefordert` (F-3, additives Feld `garantien`).
    pub fn nachweis(&self, verlangt: &[Garantie]) -> serde_json::Value {
        let mut n = serde_json::json!({
            "backend": self.backend,
            "proto": self.proto,
            "broker": self.broker,
            "tabelle_version": self.tabelle_version,
            "sha256": self.sha256.as_str(),
            "verlangt": verlangt.iter().map(|g| g.to_string()).collect::<Vec<_>>(),
        });
        if let Some(p) = self.profil {
            n["profil"] = serde_json::json!(p);
        }
        n
    }
}

fn tabellen() -> Vec<Tabelle> {
    let d: TabellenDatei =
        serde_json::from_str(TABELLEN_JSON).expect("garantien/tabellen.json ist gültig (T-2)");
    d.tabellen
}

/// Tabelle des Profils `nachweis` für eine Gegenstelle. Unbekannte Kombination oder kein Backend: alles
/// `NOT_SUPPORTED` mit Grund.
pub fn garantien(backend: &str, proto: u32, broker: &str) -> Garantien {
    garantien_im_profil(backend, proto, broker, Profil::Nachweis)
}

/// Tabelle eines Profils. Belege des einen Profils gelten nie für das andere (ADR-048).
pub fn garantien_im_profil(backend: &str, proto: u32, broker: &str, profil: Profil) -> Garantien {
    if backend != BACKEND_WINDOWS {
        return Garantien::unbekannt(backend, proto, broker, "kein Backend");
    }
    match tabellen().into_iter().find(|t| {
        t.backend == backend
            && t.proto == proto
            && t.broker == broker
            && t.profil.unwrap_or(Profil::Nachweis) == profil
    }) {
        Some(t) => Garantien::aus(t),
        None => Garantien::unbekannt(
            backend,
            proto,
            broker,
            &format!("Tabelle kennt Broker {broker}/psb {proto} nicht"),
        ),
    }
}

/// Fehler, wenn eine der verlangten Garantien nicht `ENFORCED` ist. Der Text nennt alle
/// fehlenden Garantien mit Grund.
pub fn pruefen(g: &Garantien, verlangt: &[Garantie]) -> Result<(), String> {
    let fehlend: Vec<String> = verlangt
        .iter()
        .filter_map(|v| match g.eintrag(*v) {
            Some(e) if e.status == Status::Enforced => None,
            Some(e) => Some(format!(
                "Garantie {v}: NOT_SUPPORTED ({})",
                e.grund.as_deref().unwrap_or("ohne Grund")
            )),
            None => Some(format!(
                "Garantie {v}: NOT_SUPPORTED (fehlt in der Tabelle)"
            )),
        })
        .collect();
    if fehlend.is_empty() {
        Ok(())
    } else {
        Err(fehlend.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PSB_H: &str = include_str!("../../../broker/include/psb.h");
    const E2E_RS: &str = include_str!("../tests/e2e.rs");
    const E2E_GCC_RS: &str = include_str!("../tests/e2e_gcc.rs");
    const E2E_SHELL_RS: &str = include_str!("../tests/e2e_shell.rs");
    const C_TESTS: [&str; 2] = [
        include_str!("../../../broker/tests/test_appcontainer.c"),
        include_str!("../../../broker/tests/test_psb_win.c"),
    ];

    fn broker_version_aus_psb_h() -> String {
        let zeile = PSB_H
            .lines()
            .find(|z| z.trim_start().starts_with("#define PSB_BROKER_VERSION"))
            .expect("PSB_BROKER_VERSION in psb.h");
        zeile
            .split('"')
            .nth(1)
            .expect("Version in Anführungszeichen")
            .to_string()
    }

    /// T-1: Die Tabelle kennt die Broker-Version aus `psb.h` und die Protokollversion.
    #[test]
    fn t1_tabelle_fuer_aktuelle_broker_version() {
        let v = broker_version_aus_psb_h();
        let g = garantien(BACKEND_WINDOWS, crate::protokoll::VERSION, &v);
        assert!(
            g.tabelle_version >= 1,
            "Broker {v} ohne Eintrag in garantien/tabellen.json: Tabelle nachziehen (ADR-016)"
        );
        assert_eq!(g.broker, v);
        assert_eq!(pruefen(&g, MINDESTGARANTIEN), Ok(()));
        assert_eq!(pruefen(&g, KETTE_ZUSAETZLICH), Ok(()));
        let s = garantien_im_profil(
            BACKEND_WINDOWS,
            crate::protokoll::VERSION,
            &v,
            Profil::Shell,
        );
        assert!(s.tabelle_version >= 1);
        assert_eq!(pruefen(&s, MINDESTGARANTIEN_SHELL), Ok(()));
    }

    /// ADR-048: `shell` erfüllt die Mindestgarantien von `nachweis` nie, belegt nichts mit dessen Tests, und
    /// psb/2-Broker haben keine Shell.
    #[test]
    fn profile_getrennt() {
        let s = garantien_im_profil(BACKEND_WINDOWS, 3, "0.7.0", Profil::Shell);
        let f = pruefen(&s, MINDESTGARANTIEN).expect_err("Kindprozesse und Allowlist fehlen");
        assert!(
            f.contains("Kindprozesse") && f.contains("ProgrammAllowlist"),
            "{f}"
        );
        assert!(pruefen(&s, KETTE_ZUSAETZLICH).is_err());
        for e in &s.eintraege {
            assert!(e.belege.iter().all(|b| b.starts_with("shell:")), "{e:?}");
        }
        let n = garantien(BACKEND_WINDOWS, 3, "0.7.0");
        assert!(n
            .eintraege
            .iter()
            .flat_map(|e| &e.belege)
            .all(|b| !b.starts_with("shell:")));
        assert_ne!(n.sha256, s.sha256);
        assert_eq!(s.nachweis(&[])["profil"], "shell");
        assert_eq!(n.nachweis(&[])["profil"], "nachweis");
        for v in ["0.5.0", "0.6.0"] {
            let g = garantien_im_profil(BACKEND_WINDOWS, 2, v, Profil::Shell);
            assert_eq!(g.tabelle_version, 0);
        }
        // Mindestgarantien von shell = die von nachweis ohne die zwei, die dort entfallen
        let soll: Vec<_> = MINDESTGARANTIEN
            .iter()
            .filter(|g| !matches!(g, Garantie::Kindprozesse | Garantie::ProgrammAllowlist))
            .collect();
        assert_eq!(soll, MINDESTGARANTIEN_SHELL.iter().collect::<Vec<_>>());
    }

    /// T-2: Jede Tabelle enthält jede Garantie genau einmal in fester Reihenfolge,
    /// ENFORCED mit mindestens einem Beleg, NOT_SUPPORTED mit Grund und ohne Beleg.
    #[test]
    fn t2_tabellen_vollstaendig() {
        let ts = tabellen();
        assert!(!ts.is_empty());
        for t in &ts {
            assert_eq!(t.eintraege.len(), Garantie::ALLE.len());
            for (e, g) in t.eintraege.iter().zip(Garantie::ALLE) {
                assert_eq!(e.garantie, g, "Reihenfolge");
                assert_eq!(e.nr, g.nr(), "Nummer von {g}");
                match e.status {
                    Status::Enforced => {
                        assert!(!e.belege.is_empty(), "{g}: ENFORCED ohne Beleg");
                        assert!(e.grund.is_none(), "{g}: ENFORCED mit Grund");
                    }
                    Status::NotSupported => {
                        assert!(e.grund.is_some(), "{g}: NOT_SUPPORTED ohne Grund");
                        assert!(e.belege.is_empty(), "{g}: NOT_SUPPORTED mit Beleg");
                    }
                }
            }
            // Kombination eindeutig
            let gleich = ts
                .iter()
                .filter(|u| {
                    (&u.backend, u.proto, &u.broker, u.profil)
                        == (&t.backend, t.proto, &t.broker, t.profil)
                })
                .count();
            assert_eq!(gleich, 1, "doppelte Tabelle {}/{}", t.broker, t.proto);
            assert_eq!(t.profil.is_some(), t.proto >= 3, "Profil ab psb/3 Pflicht");
        }
    }

    /// T-2b: Jeder Beleg verweist auf einen vorhandenen Test. E2E- und GCC-Belege müssen
    /// als Zeile `<ID> ok` im Testcode stehen (die CI prüft dieselbe Zeile im Log, T-5);
    /// C-Belege müssen in den Broker-Tests stehen.
    #[test]
    fn t2b_belege_verweisen_auf_tests() {
        for t in tabellen() {
            for e in &t.eintraege {
                for b in &e.belege {
                    let (art, id) = b.split_once(':').expect("Beleg art:id");
                    let gefunden = match art {
                        "e2e" => E2E_RS.contains(&format!("\"{id} ok")),
                        "gcc" => E2E_GCC_RS.contains(&format!("\"{id} ok")),
                        "shell" => E2E_SHELL_RS.contains(&format!("\"{id}\"")),
                        "ctest" => C_TESTS.iter().any(|c| c.contains(id)),
                        _ => panic!("{}: unbekannte Belegart {art}", e.garantie),
                    };
                    assert!(gefunden, "{}: Beleg {b} nicht im Testcode", e.garantie);
                }
            }
        }
    }

    /// T-3: Unbekannte Version und Nicht-Windows sind fail closed.
    #[test]
    fn t3_unbekannt_und_kein_backend_alles_not_supported() {
        for g in [
            garantien(BACKEND_WINDOWS, 2, "9.9.9"),
            garantien(BACKEND_WINDOWS, 3, "0.5.0"),
            garantien(BACKEND_WINDOWS, 2, "0.7.0"),
            garantien(BACKEND_KEINS, 2, "0.5.0"),
            garantien("anderes", 2, "0.5.0"),
        ] {
            assert_eq!(g.tabelle_version, 0);
            assert_eq!(g.eintraege.len(), Garantie::ALLE.len());
            assert!(g.eintraege.iter().all(|e| e.status == Status::NotSupported));
            assert!(pruefen(&g, MINDESTGARANTIEN).is_err());
        }
        assert!(garantien(BACKEND_KEINS, 2, "0.5.0").eintraege[0]
            .grund
            .as_deref()
            .is_some_and(|g| g == "kein Backend"));
        assert!(garantien(BACKEND_WINDOWS, 2, "9.9.9").eintraege[0]
            .grund
            .as_deref()
            .is_some_and(|g| g.contains("9.9.9")));
    }

    /// Mindestgarantien (F-2) und F-4 für Broker 0.5.0.
    #[test]
    fn mindestgarantien_broker_050() {
        let g = garantien(BACKEND_WINDOWS, 2, "0.5.0");
        assert_eq!(g.tabelle_version, 1);
        assert_eq!(pruefen(&g, MINDESTGARANTIEN), Ok(()));
        assert_eq!(pruefen(&g, KETTE_ZUSAETZLICH), Ok(()));
        // F-4: IPv6 extern bleibt NOT_SUPPORTED; keine Mindestgarantie
        assert!(!MINDESTGARANTIEN.contains(&Garantie::NetzIpv6Extern));
        let f = pruefen(&g, &[Garantie::NetzIpv6Extern]).expect_err("G-02");
        assert!(
            f.starts_with("Garantie NetzIpv6Extern: NOT_SUPPORTED ("),
            "{f}"
        );
        for n in [
            Garantie::NetzIpv6Extern,
            Garantie::LesenBeliebigerOrdner,
            Garantie::CpuRate,
            Garantie::BenannteObjekteGetrennt,
            Garantie::AusfuehrenGebauterDateienGesperrt,
            Garantie::EventStoreGeschuetzt,
            Garantie::EingabeHashBroker,
        ] {
            assert_eq!(g.eintrag(n).map(|e| e.status), Some(Status::NotSupported));
        }
    }

    #[test]
    fn pruefsumme_bestimmt_und_aendert_sich_mit_dem_status() {
        let a = garantien(BACKEND_WINDOWS, 2, "0.5.0");
        let b = garantien(BACKEND_WINDOWS, 2, "0.5.0");
        assert_eq!(a.sha256, b.sha256);
        let c = a
            .clone()
            .mit_status(Garantie::SpeicherJob, Status::NotSupported, Some("Test"));
        assert_ne!(a.sha256, c.sha256);
        let f = pruefen(&c, MINDESTGARANTIEN).expect_err("SpeicherJob fehlt");
        assert_eq!(f, "Garantie SpeicherJob: NOT_SUPPORTED (Test)");
    }

    #[test]
    fn nachweis_fuer_das_ereignis() {
        let g = garantien(BACKEND_WINDOWS, 2, "0.5.0");
        let n = g.nachweis(&[Garantie::NetzDns, Garantie::KettenordnerPruefung]);
        assert_eq!(n["tabelle_version"], 1);
        assert_eq!(n["broker"], "0.5.0");
        assert_eq!(n["proto"], 2);
        assert_eq!(n["backend"], BACKEND_WINDOWS);
        assert_eq!(n["sha256"], g.sha256.as_str());
        assert_eq!(
            n["verlangt"],
            serde_json::json!(["NetzDns", "KettenordnerPruefung"])
        );
    }

    #[test]
    fn backend_dieses_rechners() {
        if cfg!(windows) {
            assert_eq!(backend_aktuell(), BACKEND_WINDOWS);
        } else {
            assert_eq!(backend_aktuell(), BACKEND_KEINS);
        }
    }
}
