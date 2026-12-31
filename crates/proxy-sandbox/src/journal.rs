//! Zeilen des Broker-Journals (Format 2, psb/2 und psb/3) lesen und die Hash-Kette pruefen (AP 3, S3-1 E).
//!
//! Das Harness vertraut dem Broker nicht blind: jede Zeile, die es verankert, liest es mit
//! `journal_lesen`, prueft Nummer, Hash-Kette, Feldmenge und Formate und ordnet sie danach einem
//! Ereignis im Event Store zu ([`crate::abgleich`]). Die Feldmengen sind dieselben wie im Broker
//! (`JZeile` in `psb_broker.c`); unbekannte oder fehlende Felder machen die Zeile ungueltig.

use serde_json::{Map, Value};

use crate::protokoll::{
    approval_id_gueltig, Hex32, JobId, JournalPos, Programmname, Sha256Hex, Warten, JOURNAL_FORMAT,
    PROGRAMM_SHELL,
};

/// Zusaetzliche Felder eines Starts im Profil `shell` (ADR-048).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellStart {
    pub kopie_id: JobId,
    pub skript_sha256: Sha256Hex,
}

/// Inhalt einer Journalzeile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zeile {
    Genesis {
        broker_id: Hex32,
        approval_id: String,
        nonce: Hex32,
        befund_sha256: Sha256Hex,
        konfig_sha256: Sha256Hex,
        vorgaenger_n: u64,
        vorgaenger_sha256: Sha256Hex,
    },
    Oeffnen {
        konfig_sha256: Sha256Hex,
    },
    Start {
        job_id: JobId,
        approval_id: String,
        programm: Programmname,
        warten: Warten,
        /// `None` im Profil `nachweis`.
        shell: Option<ShellStart>,
    },
    Ende {
        job_id: JobId,
        ende: String,
        abbruch: String,
        exit_code: u64,
        ausgabe_sha256: Sha256Hex,
    },
    Release {
        job_id: JobId,
    },
    Recover {
        job_id: JobId,
        grund: String,
        approval_id: String,
        nonce: Hex32,
        befund_sha256: Sha256Hex,
    },
    IntegritaetAufgehoben {
        approval_id: String,
        nonce: Hex32,
        befund_sha256: Sha256Hex,
        anker_n: u64,
        anker_sha256: Sha256Hex,
    },
}

impl Zeile {
    /// Art wie im Journal.
    pub fn art(&self) -> &'static str {
        match self {
            Zeile::Genesis { .. } => "genesis",
            Zeile::Oeffnen { .. } => "oeffnen",
            Zeile::Start { .. } => "start",
            Zeile::Ende { .. } => "ende",
            Zeile::Release { .. } => "release",
            Zeile::Recover { .. } => "recover",
            Zeile::IntegritaetAufgehoben { .. } => "integritaet_aufgehoben",
        }
    }

    /// Auftrag, auf den sich die Zeile bezieht.
    pub fn job_id(&self) -> Option<&JobId> {
        match self {
            Zeile::Start { job_id, .. }
            | Zeile::Ende { job_id, .. }
            | Zeile::Release { job_id }
            | Zeile::Recover { job_id, .. } => Some(job_id),
            _ => None,
        }
    }
}

/// Eine gepruefte Zeile mit Nummer und SHA-256 (der Zeile ohne Zeilenende).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GepruefteZeile {
    pub n: u64,
    pub sha256: Sha256Hex,
    pub zeile: Zeile,
}

impl GepruefteZeile {
    pub fn position(&self) -> JournalPos {
        JournalPos {
            n: self.n,
            sha256: self.sha256.clone(),
        }
    }
}

const KOPF: [&str; 4] = ["n", "vor", "zeit", "art"];
const ENDEN: [&str; 7] = [
    "normal",
    "wandzeit",
    "cpuzeit",
    "abbruch",
    "fehler",
    "startfehler",
    "platte",
];
const ABBRUECHE: [&str; 4] = ["keiner", "auftrag", "verbindung", "beenden"];

fn feldmenge(m: &Map<String, Value>, eigene: &[&str]) -> Result<(), String> {
    let soll: Vec<&str> = KOPF.iter().chain(eigene).copied().collect();
    if m.len() != soll.len() || !soll.iter().all(|k| m.contains_key(*k)) {
        return Err("Feldmenge passt nicht zur Art".into());
    }
    Ok(())
}

fn text<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a str, String> {
    m.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{k} ist kein Text"))
}

fn zahl(m: &Map<String, Value>, k: &str) -> Result<u64, String> {
    m.get(k)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{k} ist keine nicht negative Ganzzahl"))
}

fn sha(m: &Map<String, Value>, k: &str) -> Result<Sha256Hex, String> {
    Sha256Hex::neu(text(m, k)?).map_err(|_| format!("{k} ist kein SHA-256"))
}

fn hex32(m: &Map<String, Value>, k: &str) -> Result<Hex32, String> {
    Hex32::neu(text(m, k)?).map_err(|_| format!("{k} ist keine 32-Hex-Kennung"))
}

fn approval(m: &Map<String, Value>) -> Result<String, String> {
    let a = text(m, "approval_id")?;
    if approval_id_gueltig(a) {
        Ok(a.to_owned())
    } else {
        Err("approval_id ungueltig".into())
    }
}

fn job(m: &Map<String, Value>) -> Result<JobId, String> {
    JobId::neu(text(m, "job_id")?).map_err(|e| e.0)
}

fn zeit_gueltig(s: &str) -> bool {
    const MUSTER: &[u8] = b"0000-00-00T00:00:00.000Z";
    s.len() == MUSTER.len()
        && s.bytes().zip(MUSTER).all(|(c, &m)| {
            if m == b'0' {
                c.is_ascii_digit()
            } else {
                c == m
            }
        })
}

/// Liest eine Zeile; `nr` ist die erwartete Nummer, `vor` der SHA-256 der Zeile davor.
pub fn zeile_lesen(text_zeile: &str, nr: u64, vor: &Sha256Hex) -> Result<GepruefteZeile, String> {
    let fehler = |t: String| format!("Journal Zeile {nr}: {t}");
    let v: Value = serde_json::from_str(text_zeile).map_err(|e| fehler(e.to_string()))?;
    let Value::Object(m) = v else {
        return Err(fehler("kein JSON-Objekt".into()));
    };
    if zahl(&m, "n").map_err(fehler)? != nr {
        return Err(fehler("Nummer passt nicht".into()));
    }
    if text(&m, "vor").map_err(fehler)? != vor.as_str() {
        return Err(fehler("Hash-Kette unterbrochen".into()));
    }
    if !zeit_gueltig(text(&m, "zeit").map_err(fehler)?) {
        return Err(fehler("Zeit ungueltig".into()));
    }
    let art = text(&m, "art").map_err(fehler)?;
    let zeile = (|| -> Result<Zeile, String> {
        Ok(match art {
            "genesis" => {
                feldmenge(
                    &m,
                    &[
                        "proto",
                        "broker_id",
                        "approval_id",
                        "nonce",
                        "befund_sha256",
                        "konfig_sha256",
                        "broker",
                        "vorgaenger_n",
                        "vorgaenger_sha256",
                    ],
                )?;
                if nr != 1 {
                    return Err("genesis nur in Zeile 1".into());
                }
                if zahl(&m, "proto")? != u64::from(JOURNAL_FORMAT) {
                    return Err("genesis: proto ist nicht 2".into());
                }
                text(&m, "broker")?;
                Zeile::Genesis {
                    broker_id: hex32(&m, "broker_id")?,
                    approval_id: approval(&m)?,
                    nonce: hex32(&m, "nonce")?,
                    befund_sha256: sha(&m, "befund_sha256")?,
                    konfig_sha256: sha(&m, "konfig_sha256")?,
                    vorgaenger_n: zahl(&m, "vorgaenger_n")?,
                    vorgaenger_sha256: sha(&m, "vorgaenger_sha256")?,
                }
            }
            _ if nr == 1 => return Err("Zeile 1 ist keine genesis (psb/1-Journal?)".into()),
            "oeffnen" => {
                feldmenge(&m, &["konfig_sha256", "broker"])?;
                text(&m, "broker")?;
                Zeile::Oeffnen {
                    konfig_sha256: sha(&m, "konfig_sha256")?,
                }
            }
            "start" => {
                // ADR-048: im Profil shell nennt die Zeile zusaetzlich Arbeitskopie und Skript
                let shell = if m.contains_key("profil") {
                    feldmenge(
                        &m,
                        &[
                            "job_id",
                            "approval_id",
                            "programm",
                            "warten",
                            "profil",
                            "kopie_id",
                            "skript_sha256",
                        ],
                    )?;
                    if text(&m, "profil")? != "shell" || text(&m, "programm")? != PROGRAMM_SHELL {
                        return Err("start: Profil oder Programm unbekannt".into());
                    }
                    Some(ShellStart {
                        kopie_id: JobId::neu(text(&m, "kopie_id")?).map_err(|e| e.0)?,
                        skript_sha256: sha(&m, "skript_sha256")?,
                    })
                } else {
                    feldmenge(&m, &["job_id", "approval_id", "programm", "warten"])?;
                    None
                };
                Zeile::Start {
                    shell,
                    job_id: job(&m)?,
                    approval_id: approval(&m)?,
                    programm: Programmname::neu(text(&m, "programm")?).map_err(|e| e.0)?,
                    warten: match text(&m, "warten")? {
                        "job" => Warten::Job,
                        "hauptprozess" => Warten::Hauptprozess,
                        _ => return Err("warten unbekannt".into()),
                    },
                }
            }
            "ende" => {
                feldmenge(
                    &m,
                    &["job_id", "ende", "abbruch", "exit_code", "ausgabe_sha256"],
                )?;
                let ende = text(&m, "ende")?;
                let abbruch = text(&m, "abbruch")?;
                if !ENDEN.contains(&ende) || !ABBRUECHE.contains(&abbruch) {
                    return Err("ende oder abbruch unbekannt".into());
                }
                let exit_code = zahl(&m, "exit_code")?;
                if exit_code > u64::from(u32::MAX) {
                    return Err("exit_code zu gross".into());
                }
                Zeile::Ende {
                    job_id: job(&m)?,
                    ende: ende.to_owned(),
                    abbruch: abbruch.to_owned(),
                    exit_code,
                    ausgabe_sha256: sha(&m, "ausgabe_sha256")?,
                }
            }
            "release" => {
                feldmenge(&m, &["job_id"])?;
                Zeile::Release { job_id: job(&m)? }
            }
            "recover" => {
                // psb/1-recover ohne Bindung ist in einem psb/2-Journal ungueltig.
                feldmenge(
                    &m,
                    &["job_id", "grund", "approval_id", "nonce", "befund_sha256"],
                )?;
                Zeile::Recover {
                    job_id: job(&m)?,
                    grund: text(&m, "grund")?.to_owned(),
                    approval_id: approval(&m)?,
                    nonce: hex32(&m, "nonce")?,
                    befund_sha256: sha(&m, "befund_sha256")?,
                }
            }
            "integritaet_aufgehoben" => {
                feldmenge(
                    &m,
                    &[
                        "approval_id",
                        "nonce",
                        "befund_sha256",
                        "anker_n",
                        "anker_sha256",
                    ],
                )?;
                Zeile::IntegritaetAufgehoben {
                    approval_id: approval(&m)?,
                    nonce: hex32(&m, "nonce")?,
                    befund_sha256: sha(&m, "befund_sha256")?,
                    anker_n: zahl(&m, "anker_n")?,
                    anker_sha256: sha(&m, "anker_sha256")?,
                }
            }
            _ => return Err(format!("Art {art:?} unbekannt")),
        })
    })()
    .map_err(fehler)?;
    Ok(GepruefteZeile {
        n: nr,
        sha256: Sha256Hex::von_bytes(text_zeile.as_bytes()),
        zeile,
    })
}

/// Prueft die Zeilen `basis.n + 1 ..` gegen die Kette ab `basis` und gegen das erwartete Ende.
pub fn zeilen_pruefen(
    basis: &JournalPos,
    texte: &[String],
    ziel: &JournalPos,
) -> Result<Vec<GepruefteZeile>, String> {
    if ziel.n < basis.n || ziel.n - basis.n != texte.len() as u64 {
        return Err(format!(
            "Journal: {} Zeilen gelesen, erwartet {}",
            texte.len(),
            ziel.n.saturating_sub(basis.n)
        ));
    }
    let mut vor = basis.sha256.clone();
    let mut aus = Vec::with_capacity(texte.len());
    for (i, t) in texte.iter().enumerate() {
        let z = zeile_lesen(t, basis.n + 1 + i as u64, &vor)?;
        vor = z.sha256.clone();
        aus.push(z);
    }
    if vor != ziel.sha256 {
        return Err("Journal: letzte Zeile passt nicht zur gemeldeten Position".into());
    }
    Ok(aus)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testbroker::{zeile, ZEIT};

    const JOB: &str = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f";
    const SHA: &str = "753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e";
    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn genesis() -> String {
        zeile(
            1,
            &Sha256Hex::null(),
            "genesis",
            &[
                ("proto", 2.into()),
                ("broker_id", ID.into()),
                ("approval_id", "9".into()),
                ("nonce", ID.into()),
                ("befund_sha256", SHA.into()),
                ("konfig_sha256", SHA.into()),
                ("broker", "0.4.0".into()),
                ("vorgaenger_n", 0.into()),
                ("vorgaenger_sha256", Sha256Hex::null().as_str().into()),
            ],
        )
    }

    #[test]
    fn kette_und_arten() {
        let g = genesis();
        let h1 = Sha256Hex::von_bytes(g.as_bytes());
        let s = zeile(
            2,
            &h1,
            "start",
            &[
                ("job_id", JOB.into()),
                ("approval_id", "17".into()),
                ("programm", "hallo".into()),
                ("warten", "job".into()),
            ],
        );
        let h2 = Sha256Hex::von_bytes(s.as_bytes());
        let ziel = JournalPos { n: 2, sha256: h2 };
        let z =
            zeilen_pruefen(&JournalPos::leer(), &[g.clone(), s.clone()], &ziel).expect("gueltig");
        assert_eq!(z.len(), 2);
        assert_eq!(z[1].zeile.art(), "start");
        assert_eq!(z[1].zeile.job_id().map(JobId::as_str), Some(JOB));
        // Reihenfolge vertauscht, Zeile fehlt, falsches Ende
        assert!(zeilen_pruefen(&JournalPos::leer(), &[s.clone(), g.clone()], &ziel).is_err());
        assert!(zeilen_pruefen(&JournalPos::leer(), std::slice::from_ref(&g), &ziel).is_err());
        let falsch = JournalPos {
            n: 2,
            sha256: h1.clone(),
        };
        assert!(zeilen_pruefen(&JournalPos::leer(), &[g.clone(), s], &falsch).is_err());
    }

    /// ADR-048: Startzeile im Profil shell. Feldmenge, Profil und Programm sind fest.
    #[test]
    fn start_im_profil_shell() {
        let g = genesis();
        let h1 = Sha256Hex::von_bytes(g.as_bytes());
        let lesen = |felder: &[(&str, Value)]| {
            let s = zeile(2, &h1, "start", felder);
            let ziel = JournalPos {
                n: 2,
                sha256: Sha256Hex::von_bytes(s.as_bytes()),
            };
            zeilen_pruefen(&JournalPos::leer(), &[g.clone(), s], &ziel)
        };
        let felder: Vec<(&str, Value)> = vec![
            ("job_id", JOB.into()),
            ("approval_id", "17".into()),
            ("programm", "cmd".into()),
            ("warten", "hauptprozess".into()),
            ("profil", "shell".into()),
            ("kopie_id", "cccccccc-dddd-4eee-8fff-000000000000".into()),
            ("skript_sha256", SHA.into()),
        ];
        let z = lesen(&felder).expect("gueltig");
        assert!(matches!(
            &z[1].zeile,
            Zeile::Start { shell: Some(s), .. } if s.skript_sha256.as_str() == SHA
        ));
        for i in 5..7 {
            let mut f = felder.clone();
            f.remove(i);
            assert!(lesen(&f).is_err(), "ohne {}", felder[i].0);
        }
        for (i, wert) in [(2, "hallo"), (4, "nachweis"), (5, "x"), (6, "ab")] {
            let mut f = felder.clone();
            f[i].1 = wert.into();
            assert!(lesen(&f).is_err(), "{} = {wert}", felder[i].0);
        }
    }

    #[test]
    fn ungueltige_zeilen() {
        let null = Sha256Hex::null();
        // psb/1: erste Zeile oeffnen
        let v1 = zeile(
            1,
            &null,
            "oeffnen",
            &[("konfig_sha256", SHA.into()), ("broker", "0.3.0".into())],
        );
        assert!(zeile_lesen(&v1, 1, &null).is_err());
        // zusaetzliches Feld, fehlendes Feld
        let g = genesis();
        let mehr = g.replacen('{', "{\"x\":1,", 1);
        assert!(zeile_lesen(&mehr, 1, &null).is_err());
        let rel = zeile(2, &null, "release", &[]);
        assert!(zeile_lesen(&rel, 2, &null).is_err());
        // genesis nicht in Zeile 1
        let g2 = g.replacen("\"n\":1", "\"n\":2", 1);
        assert!(zeile_lesen(&g2, 2, &null).is_err());
        // recover ohne Bindung (psb/1)
        let r1 = zeile(
            2,
            &null,
            "recover",
            &[("job_id", JOB.into()), ("grund", "x".into())],
        );
        assert!(zeile_lesen(&r1, 2, &null).is_err());
        // ende mit unbekanntem Wert
        let e = zeile(
            2,
            &null,
            "ende",
            &[
                ("job_id", JOB.into()),
                ("ende", "irgendwie".into()),
                ("abbruch", "keiner".into()),
                ("exit_code", 0.into()),
                ("ausgabe_sha256", SHA.into()),
            ],
        );
        assert!(zeile_lesen(&e, 2, &null).is_err());
        // Zeit
        let z = g.replace(ZEIT, "2026-12-08 12:00:00");
        assert!(zeile_lesen(&z, 1, &null).is_err());
        assert!(zeile_lesen(&g, 1, &null).is_ok());
    }
}
