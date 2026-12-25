//! Befunde: Fehler, Wiederholungen, Wartezeiten und Lücken eines Laufs.
//!
//! Jeder Befund trennt zwei Dinge: die **Tatsache** (gemessen oder aus Messwerten berechnet, mit
//! Belegen) und **mögliche Ursachen** (Vermutungen, nie als Ergebnis ausgegeben). Schwellen stehen
//! mit ihrer Grundlage in `schwellen.toml`; ein Befund löst nie eine Aktion aus.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::abgleich::{Baum, Lauf};
use crate::eintrag::Status;
use crate::vorgang::Vorgang;
use crate::zeiten::{laenge, vereinigen, Zeitart, Zeiten, Zeitraum};

/// Meiste Belege je Befund.
const MAX_BELEGE: usize = 20;

/// Eine Schwelle mit ihrer Grundlage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schwelle {
    pub wert: f64,
    pub einheit: String,
    pub grundlage: String,
}

/// Alle Schwellen nach Namen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Schwellen(BTreeMap<String, Schwelle>);

const VORGABE: &str = include_str!("../schwellen.toml");

impl Schwellen {
    /// Die mitgelieferten Schwellen.
    pub fn vorgabe() -> Result<Schwellen, String> {
        toml::from_str(VORGABE)
            .map(Schwellen)
            .map_err(|e| format!("schwellen.toml: {e}"))
    }

    /// Vorgabe, überschrieben mit den Abschnitten aus `text`; unbekannte Namen sind ein Fehler.
    pub fn mit(text: &str) -> Result<Schwellen, String> {
        let mut aus = Schwellen::vorgabe()?;
        let eigene: BTreeMap<String, Schwelle> =
            toml::from_str(text).map_err(|e| format!("--schwellen: {e}"))?;
        for (name, s) in eigene {
            if !s.wert.is_finite() || s.wert < 0.0 {
                return Err(format!("--schwellen: [{name}] wert must not be negative"));
            }
            match aus.0.get_mut(&name) {
                Some(alt) => *alt = s,
                None => return Err(format!("--schwellen: unknown section [{name}]")),
            }
        }
        Ok(aus)
    }

    pub fn schwelle(&self, name: &str) -> Option<&Schwelle> {
        self.0.get(name)
    }

    pub fn wert_von(&self, name: &str) -> Option<f64> {
        self.0.get(name).map(|s| s.wert)
    }

    fn wert(&self, name: &str) -> f64 {
        debug_assert!(self.0.contains_key(name), "Schwelle {name} fehlt");
        self.0.get(name).map_or(f64::INFINITY, |s| s.wert)
    }
}

/// Fehlerarten des Konzepts (Abschnitt 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Befundart {
    Modulfehler,
    Uebergabefehler,
    Modellfehler,
    Netzwerkproblem,
    Werkzeugfehler,
    BuildTestfehler,
    Frist,
    Abbruch,
    Ablehnung,
    Ressourcenengpass,
    Wiederholung,
    LangsamerSchritt,
    LangeWartezeit,
    UnvollstaendigerKontext,
    NichtVerifiziert,
    /// Die Aufzeichnung selbst ist unvollständig.
    Diagnoseluecke,
}

impl Befundart {
    pub fn name(self) -> &'static str {
        match self {
            Befundart::Modulfehler => "Modulfehler",
            Befundart::Uebergabefehler => "Übergabefehler",
            Befundart::Modellfehler => "Modellfehler",
            Befundart::Netzwerkproblem => "Netzwerkproblem",
            Befundart::Werkzeugfehler => "Werkzeugfehler",
            Befundart::BuildTestfehler => "Build- oder Testfehler",
            Befundart::Frist => "Zeitüberschreitung",
            Befundart::Abbruch => "Abbruch",
            Befundart::Ablehnung => "Abgelehnt durch die Richtlinie",
            Befundart::Ressourcenengpass => "Ressourcengrenze",
            Befundart::Wiederholung => "Wiederholung",
            Befundart::LangsamerSchritt => "Langsamer Schritt",
            Befundart::LangeWartezeit => "Lange Wartezeit",
            Befundart::UnvollstaendigerKontext => "Unvollständiger Kontext",
            Befundart::NichtVerifiziert => "Nicht verifiziert",
            Befundart::Diagnoseluecke => "Lücke in der Aufzeichnung",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Schwere {
    Fehler,
    Warnung,
    Hinweis,
}

/// Ein Befund.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Befund {
    pub art: Befundart,
    pub schwere: Schwere,
    /// Modul, dem der Befund zuzuordnen ist.
    pub modul: String,
    /// Was gemessen wurde.
    pub tatsache: String,
    /// Name der Schwelle, wenn eine überschritten wurde.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schwelle: Option<&'static str>,
    /// Vermutungen, nicht geprüft.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moegliche_ursachen: Vec<&'static str>,
    pub anzahl: usize,
    /// Ereignis-IDs, die ersten zwanzig.
    pub belege: Vec<String>,
}

/// Sammelt Befunde.
struct Sammler<'a> {
    lauf: &'a Lauf,
    baum: Baum<'a>,
    schwellen: &'a Schwellen,
    aus: Vec<Befund>,
}

/// Angaben zu einem Befund ohne Belege.
struct Satz<'s> {
    art: Befundart,
    schwere: Schwere,
    modul: &'s str,
    tatsache: String,
    schwelle: Option<&'static str>,
    ursachen: &'static [&'static str],
}

/// Zahl mit deutschem Komma, höchstens eine Nachkommastelle.
pub fn zahl(z: f64) -> String {
    let t = format!("{z:.1}").replace('.', ",");
    t.strip_suffix(",0").map(str::to_owned).unwrap_or(t)
}

/// Einzahl oder Mehrzahl mit der Anzahl davor.
pub(crate) fn anzahl(n: usize, einzahl: &str, mehrzahl: &str) -> String {
    format!("{n} {}", if n == 1 { einzahl } else { mehrzahl })
}

/// Dauer mit passender Einheit.
pub fn dauer(us: u64) -> String {
    let ms = us as f64 / 1000.0;
    if us < 1000 {
        format!("{us} µs")
    } else if ms < 1000.0 {
        format!("{} ms", zahl(ms))
    } else if ms < 120_000.0 {
        format!("{} s", zahl(ms / 1000.0))
    } else {
        format!("{} min", zahl(ms / 60_000.0))
    }
}

impl<'a> Sammler<'a> {
    fn dazu(&mut self, satz: Satz<'_>, belege: &[&Vorgang]) {
        if belege.is_empty() {
            return;
        }
        self.aus.push(Befund {
            art: satz.art,
            schwere: satz.schwere,
            modul: satz.modul.to_owned(),
            tatsache: satz.tatsache,
            schwelle: satz.schwelle,
            moegliche_ursachen: satz.ursachen.to_vec(),
            anzahl: belege.len(),
            belege: belege
                .iter()
                .take(MAX_BELEGE)
                .map(|v| v.id.clone())
                .collect(),
        });
    }

    fn mit_schritt(&self, schritt: &'a str) -> impl Iterator<Item = &'a Vorgang> + 'a {
        self.lauf
            .vorgaenge
            .iter()
            .filter(move |v| v.schritt == schritt)
    }

    fn modell(&mut self) {
        let mut arten: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
        for v in self.mit_schritt("modell.aufruf") {
            if v.status == Status::Fehler {
                let art = v.text("fehlerart").unwrap_or("unbekannt");
                arten.entry(art).or_default().push(v);
            }
        }
        for (art, v) in arten {
            self.dazu(
                Satz {
                    art: match art {
                        "network" => Befundart::Netzwerkproblem,
                        "kein_slot" => Befundart::LangeWartezeit,
                        _ => Befundart::Modellfehler,
                    },
                    schwere: Schwere::Fehler,
                    modul: "modell",
                    tatsache: format!(
                        "{} mit einem Fehler (Art: {art})",
                        anzahl(v.len(), "Modellaufruf endete", "Modellaufrufe endeten")
                    ),
                    schwelle: None,
                    ursachen: match art {
                        "network" => &[
                            "Modellserver beendet oder nicht erreichbar",
                            "Verbindung während der Antwort unterbrochen",
                        ],
                        "context_length" => &["Kontext größer als das Fenster des Modells"],
                        "kein_slot" => &["andere Anfragen belegten den Modellserver"],
                        _ => &["Der Grund steht im Log des Modellservers"],
                    },
                },
                &v,
            );
        }
        let v: Vec<_> = self.mit_schritt("modell.wiederholung").collect();
        self.dazu(
            Satz {
                art: Befundart::Wiederholung,
                schwere: Schwere::Warnung,
                modul: "modell",
                tatsache: format!(
                    "{} innerhalb eines Modellaufrufs erneut gesendet",
                    anzahl(v.len(), "Anfrage wurde", "Anfragen wurden")
                ),
                schwelle: None,
                ursachen: &["vorübergehender Fehler des Modellservers oder der Verbindung"],
            },
            &v,
        );
        self.zu_lang(
            "modell.aufruf",
            "modellaufruf_lang",
            1_000_000.0,
            |v| v.dauer_us,
            ("Modellaufruf", "Modellaufrufe"),
            &[
                "lange Antwort",
                "großer Kontext ohne Zwischenspeicher",
                "Grafikkarte ausgelastet oder gedrosselt",
            ],
        );
        self.zu_lang(
            "modell.aufruf",
            "prefill_lang",
            1_000_000.0,
            |v| v.menge("prefill_us"),
            ("Verarbeitung der Eingabe", "Verarbeitungen der Eingabe"),
            &["Der Anfang des Gesprächs änderte sich, der Zwischenspeicher half nicht"],
        );
        let ab = self.schwellen.wert("generierung_ab_tokens");
        let grenze = self.schwellen.wert("generierung_langsam");
        let langsam: Vec<(&Vorgang, f64)> = self
            .mit_schritt("modell.aufruf")
            .filter_map(|v| {
                let t = v.menge("ausgabe_tokens")? as f64;
                let us = v.menge("generierung_us").filter(|u| *u > 0)? as f64;
                (t >= ab).then_some((v, t * 1e6 / us))
            })
            .filter(|(_, r)| *r < grenze)
            .collect();
        let kleinste = langsam.iter().map(|(_, r)| *r).fold(f64::MAX, f64::min);
        let v: Vec<_> = langsam.iter().map(|(v, _)| *v).collect();
        self.dazu(
            Satz {
                art: Befundart::LangsamerSchritt,
                schwere: Schwere::Hinweis,
                modul: "modell",
                tatsache: format!(
                    "{} langsamer als {} Tokens/s, die langsamste mit {}",
                    anzahl(v.len(), "Antwort entstand", "Antworten entstanden"),
                    zahl(grenze),
                    zahl(kleinste)
                ),
                schwelle: Some("generierung_langsam"),
                ursachen: &[
                    "Grafikkarte ausgelastet oder gedrosselt",
                    "ein Teil des Modells liegt im Arbeitsspeicher",
                ],
            },
            &v,
        );
        let grenze = self.schwellen.wert("warteschlange") * 1000.0;
        let v: Vec<_> = self
            .mit_schritt("modell.aufruf")
            .filter(|v| v.menge("slot_us").is_some_and(|s| s as f64 >= grenze))
            .collect();
        let summe: u64 = v.iter().filter_map(|v| v.menge("slot_us")).sum();
        self.dazu(
            Satz {
                art: Befundart::LangeWartezeit,
                schwere: Schwere::Hinweis,
                modul: "modell",
                tatsache: format!(
                    "{} auf einen freien Platz, zusammen {}",
                    anzahl(v.len(), "Modellaufruf wartete", "Modellaufrufe warteten"),
                    dauer(summe)
                ),
                schwelle: Some("warteschlange"),
                ursachen: &["parallele Stränge teilen sich einen Modellserver"],
            },
            &v,
        );
    }

    /// Schritte, deren Zeit über der Schwelle `name` liegt; `einheit_us`: Mikrosekunden je Einheit.
    fn zu_lang(
        &mut self,
        schritt: &'a str,
        name: &'static str,
        einheit_us: f64,
        zeit: impl Fn(&Vorgang) -> Option<u64>,
        was: (&str, &str),
        ursachen: &'static [&'static str],
    ) {
        let grenze = self.schwellen.wert(name) * einheit_us;
        let treffer: Vec<(&Vorgang, u64)> = self
            .mit_schritt(schritt)
            .filter_map(|v| Some((v, zeit(v)?)))
            .filter(|(_, z)| *z as f64 > grenze)
            .collect();
        let Some((laengster, max)) = treffer.iter().max_by_key(|(_, z)| *z) else {
            return;
        };
        let satz = Satz {
            art: Befundart::LangsamerSchritt,
            schwere: Schwere::Hinweis,
            modul: &laengster.modul,
            tatsache: format!(
                "{} über {}, längste Dauer {}",
                anzahl(treffer.len(), was.0, was.1),
                dauer(grenze as u64),
                dauer(*max)
            ),
            schwelle: Some(name),
            ursachen,
        };
        let v: Vec<_> = treffer.iter().map(|(v, _)| *v).collect();
        self.dazu(satz, &v);
    }

    fn kontext(&mut self) {
        let fenster = self
            .mit_schritt("kontext.vorbereiten")
            .find_map(|v| v.menge("kontext_tokens"));
        if let Some(fenster) = fenster.filter(|f| *f > 0) {
            let anteil = |v: &Vorgang| {
                v.menge("eingabe_tokens")
                    .map(|t| t as f64 * 100.0 / fenster as f64)
            };
            let grenze = self.schwellen.wert("kontext_voll");
            let v: Vec<_> = self
                .mit_schritt("modell.aufruf")
                .filter(|v| anteil(v).is_some_and(|a| a > grenze))
                .collect();
            let max = v.iter().filter_map(|v| anteil(v)).fold(0.0, f64::max);
            self.dazu(
                Satz {
                    art: Befundart::UnvollstaendigerKontext,
                    schwere: Schwere::Hinweis,
                    modul: "kontext",
                    tatsache: format!(
                        "{} mehr als {} % des Kontextfensters, höchstens {} %",
                        anzahl(v.len(), "Modellaufruf füllte", "Modellaufrufe füllten"),
                        zahl(grenze),
                        zahl(max)
                    ),
                    schwelle: Some("kontext_voll"),
                    ursachen: &["viele oder große gelesene Dateien", "langes Gespräch"],
                },
                &v,
            );
        }
        let v: Vec<_> = self
            .mit_schritt("kontext.schichten")
            .filter(|v| v.zahl("gekuerzt").is_some_and(|g| g > 0))
            .collect();
        self.dazu(
            Satz {
                art: Befundart::UnvollstaendigerKontext,
                schwere: Schwere::Hinweis,
                modul: "kontext",
                tatsache: format!("{}-mal wurde eine Kontextschicht gekürzt", v.len()),
                schwelle: None,
                ursachen: &["Der Inhalt war größer als das Budget der Schicht"],
            },
            &v,
        );
        let v: Vec<_> = self
            .mit_schritt("kontext.anfrage")
            .filter(|v| v.ja("zugnachricht_enthalten") == Some(false))
            .collect();
        self.dazu(
            Satz {
                art: Befundart::UnvollstaendigerKontext,
                schwere: Schwere::Warnung,
                modul: "kontext",
                tatsache: format!(
                    "{} die Zugnachricht nicht wörtlich",
                    anzahl(
                        v.len(),
                        "Anfrage an das Modell enthielt",
                        "Anfragen an das Modell enthielten"
                    )
                ),
                schwelle: None,
                ursachen: &["Der Kontext wurde zusammengefasst"],
            },
            &v,
        );
    }

    /// Auftrag und Zugnachricht kommen unverändert an: Hash beim Absender und beim Empfänger.
    fn uebergaben(&mut self) {
        let mut falsch = Vec::new();
        for z in self.lauf.vorgaenge.iter().filter(|v| v.schritt == "zug") {
            let Some(gesendet) = z.ein.iter().find(|x| x.art == "zugnachricht") else {
                continue;
            };
            let angekommen = self
                .lauf
                .vorgaenge
                .iter()
                .filter(|v| v.schritt == "uebergabe.goose" && v.zweig == z.zweig)
                .flat_map(|v| v.ein.iter().chain(&v.aus))
                .filter(|x| x.art == "zugnachricht")
                .collect::<Vec<_>>();
            if !angekommen.is_empty() && angekommen.iter().all(|x| x.sha256 != gesendet.sha256) {
                falsch.push(z);
            }
        }
        self.dazu(
            Satz {
                art: Befundart::Uebergabefehler,
                schwere: Schwere::Fehler,
                modul: "zug",
                tatsache: format!(
                    "{} beim Empfänger einen anderen Hash als beim Absender",
                    anzahl(falsch.len(), "Zugnachricht hatte", "Zugnachrichten hatten")
                ),
                schwelle: None,
                ursachen: &["Die Nachricht wurde unterwegs verändert"],
            },
            &falsch,
        );
    }

    fn werkzeuge(&mut self) {
        // Nach Werkzeug getrennt; ein Prüflauf mit Compilerfehlern steht bei Build und Test
        let mut je: BTreeMap<(&str, Status), Vec<&Vorgang>> = BTreeMap::new();
        for v in &self.lauf.vorgaenge {
            let zaehlt = match v.schritt.as_str() {
                "werkzeug.aufruf" => v.status == Status::Fehler && !v.werkzeug_pruefung(),
                "richtlinie.entscheidung" => v.status == Status::Abgelehnt,
                _ => false,
            };
            if zaehlt {
                let name = v.text("werkzeug").unwrap_or("-");
                je.entry((name, v.status)).or_default().push(v);
            }
        }
        for ((name, status), v) in je {
            let abgelehnt = status == Status::Abgelehnt;
            self.dazu(
                Satz {
                    art: if abgelehnt {
                        Befundart::Ablehnung
                    } else {
                        Befundart::Werkzeugfehler
                    },
                    schwere: Schwere::Warnung,
                    modul: if abgelehnt { "proxy-policy" } else { "goose" },
                    tatsache: if abgelehnt {
                        format!(
                            "{} von „{name}“ abgelehnt",
                            anzahl(v.len(), "Aufruf", "Aufrufe")
                        )
                    } else {
                        format!(
                            "{} von „{name}“ mit Fehler beendet",
                            anzahl(v.len(), "Aufruf", "Aufrufe")
                        )
                    },
                    schwelle: None,
                    ursachen: if abgelehnt {
                        &["Pfad oder Werkzeug ist für diese Rolle oder Phase nicht freigegeben"]
                    } else {
                        &[
                            "falsche Parameter des Modells",
                            "Datei fehlt oder passt nicht",
                        ]
                    },
                },
                &v,
            );
        }
    }

    fn wiederholungen(&mut self) {
        // Gleicher Aufruf: Name und Parameter haben denselben Hash
        type Aufrufe<'a> = Vec<(&'a str, &'a Vorgang)>;
        let mut je_zweig: BTreeMap<&str, Aufrufe<'a>> = BTreeMap::new();
        for v in self.mit_schritt("modell.aufruf") {
            for a in v.aus.iter().filter(|a| a.art == "werkzeugaufruf") {
                let zweig = v.zweig.as_deref().unwrap_or("-");
                je_zweig.entry(zweig).or_default().push((&a.sha256, v));
            }
        }
        let grenze = self.schwellen.wert("wiederholung_direkt");
        let mut folgen: Vec<Vec<&Vorgang>> = Vec::new();
        for aufrufe in je_zweig.values() {
            for folge in aufrufe.chunk_by(|a, b| a.0 == b.0) {
                if folge.len() as f64 >= grenze {
                    folgen.push(folge.iter().map(|(_, v)| *v).collect());
                }
            }
        }
        for f in folgen {
            self.dazu(
                Satz {
                    art: Befundart::Wiederholung,
                    schwere: Schwere::Warnung,
                    modul: "modell",
                    tatsache: format!(
                        "Das Modell verlangte denselben Werkzeugaufruf {}-mal direkt hintereinander",
                        f.len()
                    ),
                    schwelle: Some("wiederholung_direkt"),
                    ursachen: &[
                        "Das Modell steckt fest",
                        "Die Antwort des Werkzeugs half ihm nicht weiter",
                    ],
                },
                &f,
            );
        }
        let grenze = self.schwellen.wert("wiederholung_gesamt");
        let mut gesamt: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
        for (sha, v) in je_zweig.values().flatten() {
            gesamt.entry(sha).or_default().push(v);
        }
        for v in gesamt.into_values().filter(|v| v.len() as f64 >= grenze) {
            self.dazu(
                Satz {
                    art: Befundart::Wiederholung,
                    schwere: Schwere::Warnung,
                    modul: "modell",
                    tatsache: format!(
                        "Derselbe Werkzeugaufruf kam im ganzen Lauf {}-mal vor",
                        v.len()
                    ),
                    schwelle: Some("wiederholung_gesamt"),
                    ursachen: &["Frühere Ergebnisse waren nicht mehr im Kontext"],
                },
                &v,
            );
        }
        let v: Vec<_> = self.mit_schritt("ereignis.goose.lagemeldung").collect();
        self.dazu(
            Satz {
                art: Befundart::Wiederholung,
                schwere: Schwere::Warnung,
                modul: "pruefung",
                tatsache: format!(
                    "{}-mal meldete der Proxy dem Modell, dass dieselben Fehler wiederkehren",
                    v.len()
                ),
                schwelle: None,
                ursachen: &["Die Änderungen des Modells trafen den Fehler nicht"],
            },
            &v,
        );
    }

    fn pruefungen(&mut self) {
        let mut je: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
        for v in self.mit_schritt("broker.auftrag") {
            if v.status == Status::Fehler {
                let rolle = v.text("rolle_auftrag").unwrap_or("-");
                je.entry(rolle).or_default().push(v);
            }
        }
        for (rolle, v) in je {
            let test = rolle == "test";
            self.dazu(
                Satz {
                    art: Befundart::BuildTestfehler,
                    schwere: Schwere::Warnung,
                    modul: "proxy-sandbox",
                    tatsache: if test {
                        format!(
                            "{} mit fehlgeschlagenen Tests",
                            anzahl(v.len(), "Testlauf endete", "Testläufe endeten")
                        )
                    } else {
                        format!(
                            "{} „{rolle}“ fehlgeschlagen",
                            anzahl(v.len(), "Bauschritt", "Bauschritte")
                        )
                    },
                    schwelle: None,
                    ursachen: if test {
                        &["Der geänderte Code erfüllt die Tests nicht"]
                    } else {
                        &["Der geänderte Code enthält Fehler, die der Compiler meldet"]
                    },
                },
                &v,
            );
        }
        let v: Vec<_> = self
            .mit_schritt("broker.auftrag")
            .filter(|v| v.text("grenze").is_some())
            .collect();
        self.dazu(
            Satz {
                art: Befundart::Ressourcenengpass,
                schwere: Schwere::Fehler,
                modul: "proxy-sandbox",
                tatsache: format!(
                    "{} eine Grenze der Sandbox",
                    anzahl(v.len(), "Auftrag erreichte", "Aufträge erreichten")
                ),
                schwelle: None,
                ursachen: &["Endlosschleife oder hoher Speicherbedarf im geprüften Programm"],
            },
            &v,
        );
        self.zu_lang(
            "build.kette",
            "prueflauf_lang",
            1_000_000.0,
            |v| v.dauer_us,
            ("Prüfkette", "Prüfketten"),
            &["viele Quelldateien", "Rechner ausgelastet"],
        );
        self.zu_lang(
            "broker.auftrag",
            "auftragsstart_langsam",
            1000.0,
            |v| v.menge("start_us"),
            ("Start eines Broker-Auftrags", "Starts von Broker-Aufträgen"),
            &["Rechner ausgelastet", "Virenscanner prüft neue Dateien"],
        );
    }

    /// Lücken zwischen zwei Modellaufrufen desselben Zuges, in denen kein Prüflauf lief.
    fn uebergaenge(&mut self) {
        let grenze = self.schwellen.wert("luecke_lang") * 1000.0;
        let pruefungen: Vec<Zeitraum> = vereinigen(
            self.lauf
                .vorgaenge
                .iter()
                .filter(|v| {
                    ["build.kette", "broker.auftrag", "pruefung.lauf"].contains(&v.schritt.as_str())
                })
                .filter_map(Vorgang::zeitraum)
                .collect(),
        );
        let mut je_zweig: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
        for v in self.mit_schritt("modell.aufruf") {
            if let (Some(z), Some(_)) = (v.zweig.as_deref(), v.ende_us) {
                je_zweig.entry(z).or_default().push(v);
            }
        }
        let mut lang = Vec::new();
        let mut max = 0;
        for aufrufe in je_zweig.values() {
            for (a, b) in aufrufe.iter().zip(aufrufe.iter().skip(1)) {
                let luecke = (a.ende_us.unwrap_or(b.beginn_us), b.beginn_us);
                let beruehrt = pruefungen.iter().any(|p| p.0 < luecke.1 && p.1 > luecke.0);
                let us = laenge(&vereinigen(vec![luecke]));
                if !beruehrt && us as f64 > grenze {
                    max = max.max(us);
                    lang.push(*b);
                }
            }
        }
        self.dazu(
            Satz {
                art: Befundart::LangeWartezeit,
                schwere: Schwere::Hinweis,
                modul: "goose",
                tatsache: format!(
                    "{} zwischen zwei Modellaufrufen über {}, längste Dauer {}",
                    anzahl(lang.len(), "Übergang", "Übergänge"),
                    dauer(grenze as u64),
                    dauer(max)
                ),
                schwelle: Some("luecke_lang"),
                ursachen: &["langsames Werkzeug", "Rechner ausgelastet"],
            },
            &lang,
        );
    }

    fn enden(&mut self) {
        for (status, art, text) in [
            (Status::Frist, Befundart::Frist, "Frist überschritten"),
            (Status::Abgebrochen, Befundart::Abbruch, "abgebrochen"),
            (
                Status::Unterbrochen,
                Befundart::Abbruch,
                "ohne festgehaltenes Ende",
            ),
        ] {
            // Nur der innerste betroffene Abschnitt, nicht alle darüber
            let mut je: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
            for (i, v) in self.lauf.vorgaenge.iter().enumerate() {
                let darunter = self
                    .baum
                    .kinder(i)
                    .iter()
                    .any(|&k| self.lauf.vorgaenge[k].status == status);
                if v.status == status && v.schritt != "freigabe" && !darunter {
                    je.entry(&v.modul).or_default().push(v);
                }
            }
            for (modul, v) in je {
                self.dazu(
                    Satz {
                        art,
                        schwere: if status == Status::Unterbrochen {
                            Schwere::Fehler
                        } else {
                            Schwere::Warnung
                        },
                        modul,
                        tatsache: format!(
                            "{} im Modul {modul}: {text}",
                            anzahl(v.len(), "Schritt", "Schritte")
                        ),
                        schwelle: None,
                        ursachen: if status == Status::Unterbrochen {
                            &["Das Programm wurde beendet oder stürzte ab"]
                        } else {
                            &[]
                        },
                    },
                    &v,
                );
            }
        }
    }

    /// Fehler in allen übrigen Modulen, zugeordnet dem innersten betroffenen Schritt.
    fn modulfehler(&mut self) {
        const EIGENE: [&str; 6] = [
            "modell.aufruf",
            "modell.wiederholung",
            "werkzeug.aufruf",
            "broker.auftrag",
            "build.kette",
            "goose.werkzeugantwort",
        ];
        let mut je: BTreeMap<(&str, &str), Vec<&Vorgang>> = BTreeMap::new();
        for (i, v) in self.lauf.vorgaenge.iter().enumerate() {
            if v.status != Status::Fehler || EIGENE.contains(&v.schritt.as_str()) {
                continue;
            }
            // Fehler der Werkzeuge stehen schon beim Aufruf darüber
            let im_aufruf = self
                .baum
                .vorfahren(i)
                .into_iter()
                .any(|e| self.lauf.vorgaenge[e].schritt == "werkzeug.aufruf");
            let darunter = self
                .baum
                .kinder(i)
                .iter()
                .any(|&k| self.lauf.vorgaenge[k].status == Status::Fehler);
            if !im_aufruf && !darunter {
                je.entry((&v.modul, &v.funktion)).or_default().push(v);
            }
        }
        for ((modul, funktion), v) in je {
            self.dazu(
                Satz {
                    art: Befundart::Modulfehler,
                    schwere: Schwere::Fehler,
                    modul,
                    tatsache: format!(
                        "{} in {modul}, Funktion {funktion}, fehlgeschlagen",
                        anzahl(v.len(), "Schritt", "Schritte")
                    ),
                    schwelle: None,
                    ursachen: &[],
                },
                &v,
            );
        }
    }

    fn stop_gate(&mut self) {
        let mut je: BTreeMap<&str, Vec<&Vorgang>> = BTreeMap::new();
        for v in self.mit_schritt("aufgabe.stop_gate") {
            if v.text("ergebnis") != Some("PASS") {
                let grund = v.text("grund").unwrap_or("pruefung_nicht_bestanden");
                je.entry(grund).or_default().push(v);
            }
        }
        for (grund, v) in je {
            self.dazu(
                Satz {
                    art: Befundart::NichtVerifiziert,
                    schwere: Schwere::Warnung,
                    modul: "stopgate",
                    tatsache: format!(
                        "{}-mal bestätigte das Stop-Gate das Ergebnis nicht: {}",
                        v.len(),
                        gate_text(grund)
                    ),
                    schwelle: None,
                    ursachen: &[],
                },
                &v,
            );
        }
    }

    fn aufzeichnung(&mut self, zeiten: &Zeiten) {
        for l in &self.lauf.luecken {
            self.aus.push(Befund {
                art: Befundart::Diagnoseluecke,
                schwere: Schwere::Warnung,
                modul: "proxy-diagnostics".into(),
                tatsache: l.text.clone(),
                schwelle: None,
                moegliche_ursachen: Vec::new(),
                anzahl: l.belege.len().max(1),
                belege: l.belege.iter().take(MAX_BELEGE).cloned().collect(),
            });
        }
        let ohne = zeiten
            .arten
            .get(&Zeitart::OhneZuordnung)
            .map_or(0, |a| a.wanduhr_us);
        let anteil = if zeiten.aktiv_us == 0 {
            0.0
        } else {
            ohne as f64 * 100.0 / zeiten.aktiv_us as f64
        };
        let grenze = self.schwellen.wert("ohne_zuordnung");
        if anteil > grenze {
            self.aus.push(Befund {
                art: Befundart::Diagnoseluecke,
                schwere: Schwere::Hinweis,
                modul: "proxy-diagnostics".into(),
                tatsache: format!(
                    "{} % der Laufzeit ({}) gehören zu keinem gemessenen Schritt",
                    zahl(anteil),
                    dauer(ohne)
                ),
                schwelle: Some("ohne_zuordnung"),
                moegliche_ursachen: Vec::new(),
                anzahl: 1,
                belege: Vec::new(),
            });
        }
    }
}

impl Vorgang {
    /// Der Aufruf startete einen Prüflauf.
    fn werkzeug_pruefung(&self) -> bool {
        self.text("werkzeug")
            .is_some_and(|w| w.starts_with("proxy_verify__"))
    }
}

/// Grund des Stop-Gate in Worten.
pub fn gate_text(grund: &str) -> &'static str {
    match grund {
        "kontext_erschoepft" => {
            "mehrere Verdichtungen hintereinander ohne neuen Dateistand oder Prüflauf"
        }
        "prueflaeufe_verbraucht" => "alle freigegebenen Prüfläufe sind verbraucht",
        "gleiche_fehler_wiederholt" => "dieselben Fehler kamen in mehreren Prüfläufen wieder",
        "ohne_neuen_prueflauf" => "mehrere Halte hintereinander ohne neuen Prüflauf",
        "seit_prueflauf_unveraendert" => {
            "die Dateien sind seit dem letzten, nicht bestandenen Prüflauf unverändert"
        }
        "kein_pruefplan" => "kein benutzbarer Prüfplan",
        "keine_datei_geaendert" => "das Modell änderte keine Datei",
        "anderer_ordner" => "der Prüfplan gehört zu einem anderen Ordner",
        "kein_bau_moeglich" => "der Broker nahm keinen Prüflauf an",
        "dateien_nicht_baubar" => "die Dateien des Prüfplans ließen sich nicht zusammenstellen",
        "prueflauf_unvollstaendig" => "der Prüflauf lief nicht zu Ende",
        "pruefung_nicht_bestanden" => "der Prüflauf bestand nicht",
        _ => "anderer Grund (Wortlaut im Event Store)",
    }
}

/// Alle Befunde eines Laufs, die schwersten zuerst.
pub fn befunde(lauf: &Lauf, zeiten: &Zeiten, schwellen: &Schwellen) -> Vec<Befund> {
    let mut s = Sammler {
        lauf,
        baum: Baum::neu(&lauf.vorgaenge),
        schwellen,
        aus: Vec::new(),
    };
    s.modulfehler();
    s.uebergaben();
    s.modell();
    s.werkzeuge();
    s.pruefungen();
    s.enden();
    s.wiederholungen();
    s.uebergaenge();
    s.kontext();
    s.stop_gate();
    s.aufzeichnung(zeiten);
    let mut aus = s.aus;
    aus.sort_by_key(|b| (b.schwere, b.art));
    aus
}
