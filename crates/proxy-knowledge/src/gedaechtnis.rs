//! AP 4.J-b, J-V7 (Spezifikation `ap4/AP4_4J_B_SPEZIFIKATION_MEMORY.md`, ADR-027): Format und Regeln
//! eines Memory-Eintrags.
//!
//! Ein Eintrag hält fest, was in einem Arbeitsordner geprüft wurde: Titel, SHA-256 des Textes (der
//! Text selbst liegt als Artefakt bei der Bridge), einen Nachweis und die Dateien, für die er gilt,
//! mit ihrem SHA-256. Es gibt nur zwei Quellen ([`Nachweis`]): das System aus den Nachweisen eines
//! abgeschlossenen Workflow und einen Menschen. Für ein Modell gibt es keine.
//!
//! **Ein Eintrag gewährt keine Rechte.** Er hat keine Felder für Befehle, Werkzeuge, Rechte oder
//! Modelle; unbekannte Felder werden abgelehnt ([`Eintrag::lesen`]).
//!
//! **Reine Logik:** Dieses Modul liest keine Dateien, kennt den Event Store nicht und greift nicht
//! aufs Netz zu (Architekturtest KJ-7.8). Aus `proxy-store` nutzt es nur
//! [`proxy_store::canonical_json`], damit der Hash dieselbe kanonische Form hat wie Arbeitsplan und
//! Prüfplan. Ob ein Eintrag gilt, prüft die Bridge bei jedem Abruf (GW-1 bis GW-6).
//!
//! Fehlertexte sind englisch wie alle Ausgaben der Befehlszeile.

use serde_json::{json, Value};

/// Version des Formats.
pub const FORMAT: u64 = 1;
/// Höchstlänge des Titels in Zeichen.
pub const MAX_TITEL: usize = 80;
/// Höchstlänge des Textes in Zeichen.
pub const MAX_TEXT: usize = 2_000;
/// Höchstzahl der gebundenen Dateien.
pub const MAX_DATEIEN: usize = 32;
/// Höchstlänge der übrigen Angaben (Arbeitsordner, Referenzen, Namen) in Zeichen.
const MAX_ANGABE: usize = 4_096;
/// Höchstzahl der Referenzen auf bestandene Prüfläufe.
const MAX_PRUEFUNGEN: usize = 64;
/// Höchstlänge der Zeile mit den Dateien im Text des Systems.
const MAX_DATEIZEILE: usize = 600;

/// Eine gebundene Datei: Pfad relativ zum Arbeitsordner (`/`) und SHA-256 ihres Inhalts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bindung {
    /// Pfad wie im Arbeitsplan (ADR-005).
    pub pfad: String,
    /// 64 Zeichen `0-9a-f`.
    pub sha256: String,
}

/// Worauf sich ein Eintrag stützt; zugleich seine Quelle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nachweis {
    /// Vom System beim Abschluss eines Workflow geschrieben.
    System {
        /// Id des Workflow-Task.
        workflow: String,
        /// SHA-256 des freigegebenen Arbeitsplans.
        arbeitsplan: String,
        /// Bestandene Prüfläufe (`<prüf-task>:<dateistand>`), wie im Abschluss des Workflow.
        pruefplan: Vec<String>,
    },
    /// Von einem Menschen eingetragen (seine Freigabe steht im Event Store).
    Mensch {
        /// Name aus `--von`.
        von: String,
    },
}

impl Nachweis {
    /// Name der Quelle im Format (`system`, `mensch`).
    pub fn quelle(&self) -> &'static str {
        match self {
            Nachweis::System { .. } => "system",
            Nachweis::Mensch { .. } => "mensch",
        }
    }
}

/// Ein Eintrag (Format 1), ohne Id: die vergibt die Bridge beim Eintragen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eintrag {
    /// Eine Zeile, höchstens [`MAX_TITEL`] Zeichen.
    pub titel: String,
    /// SHA-256 des Textes.
    pub text_sha256: String,
    /// Länge des Textes in Zeichen (1 bis [`MAX_TEXT`]).
    pub text_zeichen: usize,
    /// Nachweis und Quelle.
    pub nachweis: Nachweis,
    /// Gebundene Dateien, nach Pfad sortiert und eindeutig; leer nur bei einem Menschen (F-M3).
    pub dateien: Vec<Bindung>,
    /// Hauptordner, für den der Eintrag gilt, wie ihn der Prüfplan nennt.
    pub arbeitsordner: String,
    /// Projekt (`--projekt`), nur Anzeige.
    pub projekt: Option<String>,
}

fn ist_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// SHA-256 als Kleinbuchstaben-Hex.
pub fn sha256_hex(daten: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(daten)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Regel für den Text eines Eintrags (mehrzeilig, höchstens [`MAX_TEXT`] Zeichen).
pub fn text_pruefen(text: &str) -> Result<(), String> {
    match proxy_plan::text_fehler(text, MAX_TEXT, true) {
        None => Ok(()),
        Some(g) => Err(format!("text: {g}")),
    }
}

impl Eintrag {
    /// Prüft alle Regeln des Formats; der erste Verstoß als Text.
    pub fn pruefen(&self) -> Result<(), String> {
        let angabe = |was: &str, t: &str| match proxy_plan::text_fehler(t, MAX_ANGABE, false) {
            None => Ok(()),
            Some(g) => Err(format!("{was}: {g}")),
        };
        let hash = |was: &str, h: &str| {
            if ist_sha256(h) {
                Ok(())
            } else {
                Err(format!("{was}: 64 lowercase hex digits expected"))
            }
        };
        if let Some(g) = proxy_plan::text_fehler(&self.titel, MAX_TITEL, false) {
            return Err(format!("title: {g}"));
        }
        hash("text", &self.text_sha256)?;
        if self.text_zeichen == 0 || self.text_zeichen > MAX_TEXT {
            return Err(format!(
                "text: {} characters, 1 to {MAX_TEXT} are allowed",
                self.text_zeichen
            ));
        }
        match &self.nachweis {
            Nachweis::System {
                workflow,
                arbeitsplan,
                pruefplan,
            } => {
                angabe("evidence workflow", workflow)?;
                hash("evidence work plan", arbeitsplan)?;
                if pruefplan.is_empty() || pruefplan.len() > MAX_PRUEFUNGEN {
                    return Err(format!(
                        "evidence: {} passed check runs, 1 to {MAX_PRUEFUNGEN} are allowed",
                        pruefplan.len()
                    ));
                }
                for p in pruefplan {
                    angabe("evidence check run", p)?;
                }
                if self.dateien.is_empty() {
                    return Err("an entry of the system needs at least one file".into());
                }
            }
            Nachweis::Mensch { von } => angabe("evidence name", von)?,
        }
        if self.dateien.len() > MAX_DATEIEN {
            return Err(format!(
                "{} files, at most {MAX_DATEIEN} are allowed",
                self.dateien.len()
            ));
        }
        for d in &self.dateien {
            if let Some(g) = proxy_plan::pfad_fehler(&d.pfad) {
                return Err(format!("file {:?}: {g}", d.pfad));
            }
            hash(&format!("file {:?}", d.pfad), &d.sha256)?;
        }
        if self.dateien.windows(2).any(|w| w[0].pfad >= w[1].pfad) {
            return Err("files must be sorted by path and unique".into());
        }
        angabe("working directory", &self.arbeitsordner)?;
        if let Some(p) = &self.projekt {
            angabe("project", p)?;
        }
        Ok(())
    }

    /// Vollständige Form (alle Felder, `projekt` auch leer).
    pub fn to_value(&self) -> Value {
        let nachweis = match &self.nachweis {
            Nachweis::System {
                workflow,
                arbeitsplan,
                pruefplan,
            } => json!({ "workflow": workflow, "arbeitsplan": arbeitsplan,
                         "pruefplan": pruefplan }),
            Nachweis::Mensch { von } => json!({ "von": von }),
        };
        json!({
            "format": FORMAT,
            "titel": self.titel,
            "text_sha256": self.text_sha256,
            "text_zeichen": self.text_zeichen,
            "quelle": self.nachweis.quelle(),
            "nachweis": nachweis,
            "dateien": self.dateien.iter()
                .map(|d| json!({ "pfad": d.pfad, "sha256": d.sha256 }))
                .collect::<Vec<_>>(),
            "arbeitsordner": self.arbeitsordner,
            "projekt": self.projekt,
        })
    }

    /// Eintrags-Hash: SHA-256 der kanonischen Form.
    pub fn sha256(&self) -> String {
        sha256_hex(proxy_store::canonical_json(&self.to_value()).as_bytes())
    }

    /// Liest und prüft einen gespeicherten Eintrag. Fehlende, falsch geschriebene oder unbekannte
    /// Felder sind ein Fehler: Die Form muss genau [`Eintrag::to_value`] sein.
    pub fn lesen(v: &Value) -> Result<Eintrag, String> {
        let text = |v: &Value, feld: &str| {
            v[feld]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("field {feld:?} is missing or not a text"))
        };
        if v["format"].as_u64() != Some(FORMAT) {
            return Err(format!("format {} is not supported", v["format"]));
        }
        let n = &v["nachweis"];
        let nachweis = match v["quelle"].as_str() {
            Some("system") => Nachweis::System {
                workflow: text(n, "workflow")?,
                arbeitsplan: text(n, "arbeitsplan")?,
                pruefplan: n["pruefplan"]
                    .as_array()
                    .ok_or("field \"pruefplan\" is missing or not a list")?
                    .iter()
                    .map(|p| p.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .ok_or("field \"pruefplan\" must hold texts")?,
            },
            Some("mensch") => Nachweis::Mensch {
                von: text(n, "von")?,
            },
            _ => return Err("field \"quelle\" must be \"system\" or \"mensch\"".into()),
        };
        let dateien = v["dateien"]
            .as_array()
            .ok_or("field \"dateien\" is missing or not a list")?
            .iter()
            .map(|d| {
                Ok(Bindung {
                    pfad: text(d, "pfad")?,
                    sha256: text(d, "sha256")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let e = Eintrag {
            titel: text(v, "titel")?,
            text_sha256: text(v, "text_sha256")?,
            text_zeichen: v["text_zeichen"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("field \"text_zeichen\" is missing or not a number")?,
            nachweis,
            dateien,
            arbeitsordner: text(v, "arbeitsordner")?,
            projekt: v["projekt"].as_str().map(str::to_owned),
        };
        e.pruefen()?;
        if e.to_value() != *v {
            return Err("unknown fields or a different form".into());
        }
        Ok(e)
    }
}

/// Id eines Eintrags zur laufenden Nummer: `w7`.
pub fn id(nr: u32) -> String {
    format!("w{nr}")
}

/// Laufende Nummer zu einer Id (`w` und eine Zahl ab 1 ohne führende Null).
pub fn nummer(id: &str) -> Option<u32> {
    let z = id.strip_prefix('w')?;
    if z.is_empty() || z.starts_with('0') || !z.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    z.parse().ok()
}

/// Kürzt einen Titel auf [`MAX_TITEL`] Zeichen (mit `…`).
pub fn titel_kuerzen(titel: &str) -> String {
    if titel.chars().count() <= MAX_TITEL {
        return titel.to_owned();
    }
    let t: String = titel.chars().take(MAX_TITEL - 1).collect();
    format!("{}…", t.trim_end())
}

/// Datum `JJJJ-MM-TT` (UTC) zu einer Zeit des Event Store in Millisekunden seit 1970.
pub fn datum(ts_ms: i64) -> String {
    // Tage seit 1970-01-01 in ein Datum des gregorianischen Kalenders (Rechnung in Ären zu 400
    // Jahren, Jahresbeginn im März)
    let z = ts_ms.div_euclid(86_400_000) + 719_468;
    let aera = z.div_euclid(146_097);
    let tag_der_aera = z.rem_euclid(146_097);
    let jahr_der_aera = (tag_der_aera - tag_der_aera / 1_460 + tag_der_aera / 36_524
        - tag_der_aera / 146_096)
        / 365;
    let tag_im_jahr =
        tag_der_aera - (365 * jahr_der_aera + jahr_der_aera / 4 - jahr_der_aera / 100);
    let m = (5 * tag_im_jahr + 2) / 153;
    let tag = tag_im_jahr - (153 * m + 2) / 5 + 1;
    let monat = if m < 10 { m + 3 } else { m - 9 };
    let jahr = jahr_der_aera + aera * 400 + i64::from(monat <= 2);
    format!("{jahr:04}-{monat:02}-{tag:02}")
}

/// Angaben für den Text eines Eintrags des Systems. Alles stammt aus Nachweisen oder aus dem von
/// einem Menschen freigegebenen Plan, nie aus einer Antwort des Modells (AJ-14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Systemangaben {
    /// Workflow-Task.
    pub workflow: String,
    /// Endzustand (`COMPLETED`, `COMPLETED_WITH_WARNINGS`).
    pub zustand: String,
    /// Tag des Abschlusses ([`datum`]).
    pub datum: String,
    /// Titel der Schritte in Planreihenfolge.
    pub schritte: Vec<String>,
    /// Bestandene Prüfläufe: Rezept und Prüf-Task.
    pub pruefungen: Vec<(String, String)>,
    /// Geänderte Dateien.
    pub dateien: Vec<String>,
}

/// Text eines Eintrags des Systems: feste englische Vorlage, höchstens [`MAX_TEXT`] Zeichen. Passt
/// nicht alles, entfallen Zeilen am Ende, mit Vermerk.
pub fn systemtext(a: &Systemangaben) -> String {
    let mut zeilen = vec![
        format!(
            "Task {} completed on {} ({}).",
            a.workflow, a.datum, a.zustand
        ),
        dateizeile(&a.dateien),
    ];
    for (rezept, lauf) in &a.pruefungen {
        zeilen.push(format!("Check passed: recipe {rezept} (run {lauf})"));
    }
    zeilen.push("Steps of the approved work plan:".into());
    for (i, s) in a.schritte.iter().enumerate() {
        zeilen.push(format!("{}. {s}", i + 1));
    }
    let gesamt = zeilen.len();
    let vermerk = |n: usize| format!("[shortened by Proxy: {n} more lines]");
    let reserve = vermerk(gesamt).chars().count() + 1;
    let laenge: usize = zeilen.iter().map(|z| z.chars().count() + 1).sum();
    if laenge <= MAX_TEXT + 1 {
        return zeilen.join("\n");
    }
    let mut platz = MAX_TEXT - reserve;
    let mut aus = Vec::new();
    for z in zeilen {
        let l = z.chars().count() + 1;
        if l > platz {
            break;
        }
        platz -= l;
        aus.push(z);
    }
    aus.push(vermerk(gesamt - aus.len()));
    aus.join("\n")
}

/// `Files: a, b (+n more)`, höchstens etwa [`MAX_DATEIZEILE`] Zeichen.
fn dateizeile(dateien: &[String]) -> String {
    let mut t = String::from("Files: ");
    for (i, d) in dateien.iter().enumerate() {
        let trenner = if i == 0 { "" } else { ", " };
        if i > 0 && t.chars().count() + trenner.len() + d.chars().count() > MAX_DATEIZEILE {
            t.push_str(&format!(" (+{} more)", dateien.len() - i));
            break;
        }
        t.push_str(trenner);
        t.push_str(d);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system() -> Eintrag {
        Eintrag {
            titel: "Bounds check in registry lookup".into(),
            text_sha256: "a".repeat(64),
            text_zeichen: 120,
            nachweis: Nachweis::System {
                workflow: "wf".into(),
                arbeitsplan: "b".repeat(64),
                pruefplan: vec!["wf.pruef-1:sha".into()],
            },
            dateien: vec![
                Bindung {
                    pfad: "src/a.c".into(),
                    sha256: "c".repeat(64),
                },
                Bindung {
                    pfad: "src/b.c".into(),
                    sha256: "d".repeat(64),
                },
            ],
            arbeitsordner: "/w/clib".into(),
            projekt: None,
        }
    }

    fn mensch() -> Eintrag {
        Eintrag {
            nachweis: Nachweis::Mensch { von: "Dana".into() },
            dateien: Vec::new(),
            projekt: Some("clib".into()),
            ..system()
        }
    }

    #[test]
    fn hin_und_zurueck() {
        for e in [system(), mensch()] {
            assert_eq!(e.pruefen(), Ok(()));
            let v = e.to_value();
            assert_eq!(Eintrag::lesen(&v), Ok(e.clone()));
            // Der Hash hängt an jedem Feld, nicht an der Reihenfolge der Schlüssel
            let mut anders = e.clone();
            anders.titel.push('!');
            assert_ne!(anders.sha256(), e.sha256());
            assert_eq!(e.sha256().len(), 64);
        }
    }

    /// KJ-7.2 (Format): zu lang, ohne Nachweis, unbekannte Felder, falsche Pfade.
    #[test]
    fn kj_7_2_format_streng() {
        let falsch = |f: &dyn Fn(&mut Eintrag)| {
            let mut e = system();
            f(&mut e);
            e.pruefen().expect_err("muss scheitern")
        };
        assert!(falsch(&|e| e.titel = "x".repeat(MAX_TITEL + 1)).starts_with("title"));
        assert!(falsch(&|e| e.titel = "a\nb".into()).starts_with("title"));
        assert!(falsch(&|e| e.titel = " ".into()).starts_with("title"));
        assert!(falsch(&|e| e.text_zeichen = MAX_TEXT + 1).starts_with("text"));
        assert!(falsch(&|e| e.text_zeichen = 0).starts_with("text"));
        assert!(falsch(&|e| e.text_sha256 = "A".repeat(64)).starts_with("text"));
        assert!(falsch(&|e| e.dateien.clear()).contains("at least one file"));
        assert!(falsch(&|e| e.dateien.reverse()).contains("sorted"));
        assert!(falsch(&|e| e.dateien[1] = e.dateien[0].clone()).contains("unique"));
        assert!(falsch(&|e| e.dateien[0].pfad = "../x".into()).contains("'..'"));
        assert!(falsch(&|e| e.dateien[0].sha256 = "fehlt".into()).contains("hex"));
        assert!(falsch(&|e| e.arbeitsordner.clear()).starts_with("working directory"));
        assert!(falsch(&|e| {
            e.dateien = (0..=MAX_DATEIEN)
                .map(|i| Bindung {
                    pfad: format!("f{i:03}.c"),
                    sha256: "e".repeat(64),
                })
                .collect();
        })
        .contains("at most 32"));
        assert!(falsch(&|e| {
            e.nachweis = Nachweis::System {
                workflow: "wf".into(),
                arbeitsplan: "b".repeat(64),
                pruefplan: Vec::new(),
            };
        })
        .contains("check runs"));
        assert!(
            falsch(&|e| e.nachweis = Nachweis::Mensch { von: String::new() })
                .starts_with("evidence name")
        );

        // gespeicherte Form: jedes fehlende oder zusätzliche Feld ist ein Fehler
        let gut = system().to_value();
        for feld in gut.as_object().expect("o").keys() {
            let mut v = gut.clone();
            v.as_object_mut().expect("o").remove(feld);
            assert!(Eintrag::lesen(&v).is_err(), "ohne {feld}");
        }
        for (ort, wert) in [
            ("/befehl", json!("rm")),
            ("/nachweis/von", json!("Dana")),
            ("/dateien/0/recht", json!("write")),
        ] {
            let mut v = gut.clone();
            let (eltern, name) = ort.rsplit_once('/').expect("ort");
            v.pointer_mut(eltern).expect("eltern")[name] = wert;
            assert_eq!(
                Eintrag::lesen(&v),
                Err("unknown fields or a different form".into()),
                "{ort}"
            );
        }
        let mut v = gut.clone();
        v["quelle"] = json!("modell");
        assert!(Eintrag::lesen(&v).is_err());
        v = gut;
        v["format"] = json!(2);
        assert!(Eintrag::lesen(&v).is_err());
    }

    #[test]
    fn ids() {
        assert_eq!(id(7), "w7");
        assert_eq!(nummer("w7"), Some(7));
        assert_eq!(nummer("w120"), Some(120));
        for f in [
            "",
            "w",
            "7",
            "w0",
            "w07",
            "w-1",
            "W7",
            "w7 ",
            "w99999999999",
            "w7a",
        ] {
            assert_eq!(nummer(f), None, "{f:?}");
        }
    }

    #[test]
    fn daten_in_utc() {
        for (ms, d) in [
            (0, "1970-01-01"),
            (86_399_999, "1970-01-01"),
            (951_782_400_000, "2000-02-29"),
            (1_735_689_599_000, "2024-12-31"),
            (1_798_000_000_000, "2026-12-23"),
        ] {
            assert_eq!(datum(ms), d, "{ms}");
        }
    }

    #[test]
    fn titel_und_text_begrenzt() {
        assert_eq!(titel_kuerzen("kurz"), "kurz");
        let lang = titel_kuerzen(&"ä".repeat(120));
        assert_eq!(lang.chars().count(), MAX_TITEL);
        assert!(lang.ends_with('…'));

        let mut a = Systemangaben {
            workflow: "shop-17".into(),
            zustand: "COMPLETED".into(),
            datum: "2026-12-22".into(),
            schritte: vec!["Bounds check".into(), "Test for empty registry".into()],
            pruefungen: vec![("build-tests".into(), "shop-17.pruef-3".into())],
            dateien: vec!["src/registry.c".into(), "tests/registry_test.c".into()],
        };
        assert_eq!(
            systemtext(&a),
            "Task shop-17 completed on 2026-12-22 (COMPLETED).\n\
             Files: src/registry.c, tests/registry_test.c\n\
             Check passed: recipe build-tests (run shop-17.pruef-3)\n\
             Steps of the approved work plan:\n\
             1. Bounds check\n\
             2. Test for empty registry"
        );
        // größter Plan mit längsten Titeln und Pfaden: begrenzt, mit Vermerk, gültig
        a.schritte = vec!["t".repeat(120); 16];
        a.dateien = (0..32)
            .map(|i| format!("{}{i}.c", "p".repeat(250)))
            .collect();
        let t = systemtext(&a);
        assert!(t.chars().count() <= MAX_TEXT, "{}", t.chars().count());
        assert!(t.contains(" more)\n"), "{t}");
        assert!(t.ends_with(" more lines]"), "{t}");
        assert_eq!(text_pruefen(&t), Ok(()));
        assert!(text_pruefen(&"x".repeat(MAX_TEXT + 1)).is_err());
        assert!(text_pruefen("a\u{202E}b").is_err());
    }
}
