//! Auswertung einer Aufgabe: alles, was der Bericht zeigt, als Daten (`trace.json`).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::abgleich::{zusammenfuehren, Baum, Lauf, Luecke, Prozess};
use crate::befunde::{anzahl, befunde, gate_text, Befund, Schwellen};
use crate::bestand::{Aufgabe, Bestand};
use crate::eintrag::{Feld, Status, Verweis, FELDER};
use crate::lesen::Spurdatei;
use crate::ressourcen::{Auslastung, Messung, Reihe};
use crate::serverlog::{versatz, zuordnen, Anfrage, Versatz};
use crate::vorgang::{Quelle, Vorgang};
use crate::zeiten::{module, uebergaben, zeiten, Modulzeile, Uebergabe, Zeitart, Zeiten};

/// Version von `trace.json`.
pub const VERSION: u32 = 1;

/// Schritte, denen der Bericht die Auslastung des Rechners beigibt.
const MIT_AUSLASTUNG: [&str; 5] = [
    "modell.aufruf",
    "build.kette",
    "pruefung.lauf",
    "zug",
    "werkzeug.aufruf",
];

/// Ein Serverlog, den Modellaufrufen eines Event Store zugeordnet.
pub struct Serverdaten {
    anfragen: Vec<Anfrage>,
    /// Folgenummer im Event Store zur Stelle in `anfragen`.
    zuordnung: BTreeMap<i64, usize>,
}

impl Serverdaten {
    pub fn neu(bestand: &Bestand, log: &str) -> Result<Serverdaten, String> {
        let anfragen = crate::serverlog::lesen(log);
        let zuordnung = zuordnen(&bestand.modellaufrufe(), &anfragen)?;
        Ok(Serverdaten {
            anfragen,
            zuordnung,
        })
    }

    pub fn anfragen(&self) -> usize {
        self.anfragen.len()
    }

    pub fn zugeordnet(&self) -> usize {
        self.zuordnung.len()
    }

    fn zu(&self, v: &Vorgang) -> Option<&Anfrage> {
        let id = match v.quelle {
            Quelle::EventStore => v.id.as_str(),
            Quelle::Spur => v.beleg.as_deref()?,
        };
        let seq = id.strip_prefix("es-")?.parse().ok()?;
        self.anfragen.get(*self.zuordnung.get(&seq)?)
    }
}

/// Alle Quellen einer Auswertung.
pub struct Quellen<'a> {
    pub bestand: &'a Bestand,
    pub spur: &'a [Spurdatei],
    pub server: Option<&'a Serverdaten>,
    pub ressourcen: &'a [Reihe],
    pub schwellen: &'a Schwellen,
}

/// Ausgang der Aufgabe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ausgang {
    Verifiziert,
    MitWarnungen,
    NichtVerifiziert,
    Gescheitert,
    Abgebrochen,
    /// Kein Endzustand: läuft, wartet oder ist angehalten.
    Offen,
}

impl Ausgang {
    pub fn name(self) -> &'static str {
        match self {
            Ausgang::Verifiziert => "Erfolgreich und verifiziert",
            Ausgang::MitWarnungen => "Abgeschlossen mit Warnungen",
            Ausgang::NichtVerifiziert => "Nicht verifiziert",
            Ausgang::Gescheitert => "Gescheitert",
            Ausgang::Abgebrochen => "Abgebrochen",
            Ausgang::Offen => "Nicht abgeschlossen",
        }
    }
}

/// Ein Glied der Begründung, mit Belegen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Grund {
    pub text: String,
    pub belege: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ergebnis {
    pub ausgang: Ausgang,
    /// Zustand der Hauptaufgabe im Task Manager.
    pub zustand: String,
    /// Warum die Aufgabe so endete, das Entscheidende zuerst.
    pub gruende: Vec<Grund>,
}

/// Summen über Modellaufrufe (Zählweise wie `proxy-goose kennzahlen`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Modellsumme {
    pub gesamt: u64,
    pub fehler: u64,
    pub abgebrochen: u64,
    pub ohne_slot: u64,
    pub eingabe_tokens: u64,
    pub ausgabe_tokens: u64,
    pub ohne_tokens: u64,
    pub cache_tokens: Option<u64>,
    /// Ohne Warteschlange.
    pub modellzeit_us: u64,
    pub warteschlange_us: u64,
    pub prefill_us: Option<u64>,
    pub generierung_us: Option<u64>,
    /// Aufrufe mit zugeordneten Serverzeiten.
    pub mit_serverzeiten: u64,
    /// Aufrufe je Zweck (nur mit Spur).
    pub je_zweck: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Pruefsumme {
    /// Prüfläufe (Ketten) und davon erfolgreiche.
    pub ketten: u64,
    pub ketten_ok: u64,
    pub testlaeufe: u64,
    pub testlaeufe_ok: u64,
    pub auftraege: u64,
}

/// Gleichartige abgelehnte Werkzeugaufrufe des Modells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ablehnung {
    pub werkzeug: String,
    /// Ordner der Datei, relativ zum Projekt; `None`: Der Aufruf nannte keine, oder die Aufgabe hat kein
    /// eigenes Projekt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ordner: Option<String>,
    /// Regel oder feste Sperre ([`crate::bestand::ablehnungsgrund`]).
    pub regel: String,
    /// Die Aufrufe.
    pub belege: Vec<String>,
}

/// Der längste einzelne Arbeitsschritt: ein Modellaufruf (ohne Warteschlange), ein Prüflauf oder ein
/// anderer Werkzeugaufruf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Langsamster {
    pub beleg: String,
    pub art: Zeitart,
    /// Der wievielte Modellaufruf oder Prüflauf der Aufgabe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nummer: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub werkzeug: Option<String>,
    /// Aufgabe des Zuges, in dem er lief.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub dauer_us: u64,
}

/// Ein Wert, den dieser Lauf nicht enthält.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fehlwert {
    pub wert: String,
    /// So oft hätte er stehen können; `None`: im ganzen Lauf nicht erhoben.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anzahl: Option<u64>,
    pub grund: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reihenauszug {
    #[serde(flatten)]
    pub reihe: Reihe,
    /// Messungen während des Laufs.
    pub verlauf: Vec<Messung>,
}

/// Inhalt von `trace.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Auswertung {
    pub v: u32,
    pub trace: String,
    pub task: String,
    /// Der ursprüngliche Auftrag, nur Hash und Länge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auftrag: Option<Verweis>,
    pub ergebnis: Ergebnis,
    pub zeiten: Zeiten,
    pub modellaufrufe: Modellsumme,
    pub pruefungen: Pruefsumme,
    /// Abgelehnte Aufrufe des Modells, die häufigsten zuerst.
    pub ablehnungen: Vec<Ablehnung>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub langsamster: Option<Langsamster>,
    pub befunde: Vec<Befund>,
    pub module: Vec<Modulzeile>,
    pub uebergaben: Vec<Uebergabe>,
    pub nicht_verfuegbar: Vec<Fehlwert>,
    pub luecken: Vec<Luecke>,
    pub prozesse: Vec<Prozess>,
    pub aufgaben: Vec<Aufgabe>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serveruhr: Option<Versatz>,
    pub schwellen: Schwellen,
    /// Bedeutung, Einheit und Kennzeichen aller Werte.
    pub felder: Vec<Feld>,
    pub ressourcen: Vec<Reihenauszug>,
    /// Auslastung des Rechners während einzelner Vorgänge.
    pub auslastung: BTreeMap<String, Auslastung>,
    pub vorgaenge: Vec<Vorgang>,
}

/// Trägt die Zeiten des Modellservers bei seinen Aufrufen ein.
fn serverzeiten(lauf: &mut Lauf, server: &Serverdaten) -> Option<Versatz> {
    let mut paare = Vec::new();
    for v in &mut lauf.vorgaenge {
        if v.schritt != "modell.aufruf" {
            continue;
        }
        let Some(a) = server.zu(v) else {
            v.nv.push("prefill_us".into());
            v.nv.push("generierung_us".into());
            continue;
        };
        if let (Some(b), Some(e), Some(ende)) = (a.beginn_us, a.ende_us, v.ende_us) {
            paare.push(((v.beginn_us, ende), (b, e)));
        }
        let ausgabe = a.ausgabe.unwrap_or(0) as f64;
        let mut s = std::mem::replace(
            v,
            Vorgang::ereignis(String::new(), Quelle::EventStore, [""; 3], 0),
        )
        .wert_oder_nv("prefill_us", a.prefill_us)
        .wert_oder_nv("generierung_us", a.generierung_us)
        .wert_oder_nv("verarbeitet_tokens", a.verarbeitet);
        if let Some(g) = a.generierung_us.filter(|g| *g > 0) {
            s = s.wert("tokens_je_s", (ausgabe * 1e7 / g as f64).round() / 10.0);
        }
        // Was weder Warteschlange noch Server war: Übertragung und Verarbeitung im Proxy
        if let (Some(d), Some(p), Some(g)) = (s.dauer_us, a.prefill_us, a.generierung_us) {
            let bekannt = p + g + s.menge("slot_us").unwrap_or(0);
            s = s.wert_oder_nv("rest_us", d.checked_sub(bekannt));
        }
        *v = s;
    }
    versatz(&paare)
}

fn modellsumme(lauf: &Lauf) -> Modellsumme {
    let mut s = Modellsumme::default();
    let dazu = |ziel: &mut Option<u64>, w: Option<u64>| {
        if let Some(w) = w {
            *ziel = Some(ziel.unwrap_or(0).saturating_add(w));
        }
    };
    for v in lauf
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "modell.aufruf")
    {
        let slot = v.menge("slot_us").unwrap_or(0);
        s.warteschlange_us += slot;
        if v.text("fehlerart") == Some("kein_slot") {
            s.ohne_slot += 1;
            continue;
        }
        s.gesamt += 1;
        match v.status {
            Status::Fehler | Status::Frist => s.fehler += 1,
            Status::Abgebrochen | Status::Unterbrochen => s.abgebrochen += 1,
            _ => {}
        }
        let (ein, aus) = (v.menge("eingabe_tokens"), v.menge("ausgabe_tokens"));
        s.eingabe_tokens += ein.unwrap_or(0);
        s.ausgabe_tokens += aus.unwrap_or(0);
        s.ohne_tokens += u64::from(ein.is_none() || aus.is_none());
        dazu(&mut s.cache_tokens, v.menge("cache_tokens"));
        s.modellzeit_us += v.dauer_us.unwrap_or(0).saturating_sub(slot);
        dazu(&mut s.prefill_us, v.menge("prefill_us"));
        dazu(&mut s.generierung_us, v.menge("generierung_us"));
        s.mit_serverzeiten += u64::from(v.menge("prefill_us").is_some());
        if let Some(z) = v.text("zweck") {
            *s.je_zweck.entry(z.to_owned()).or_default() += 1;
        }
    }
    s
}

fn pruefsumme(lauf: &Lauf) -> Pruefsumme {
    let mut s = Pruefsumme::default();
    for v in &lauf.vorgaenge {
        let ok = u64::from(v.status == Status::Ok);
        match v.schritt.as_str() {
            "build.kette" => {
                s.ketten += 1;
                s.ketten_ok += ok;
            }
            "broker.auftrag" => {
                s.auftraege += 1;
                if v.text("rolle_auftrag") == Some("test") {
                    s.testlaeufe += 1;
                    s.testlaeufe_ok += ok;
                }
            }
            _ => {}
        }
    }
    s
}

/// Je Werkzeug, Ordner und Regel eine Zeile. Was Proxy ohne Aufruf des Modells prüft, zählt nicht.
fn ablehnungen(lauf: &Lauf) -> Vec<Ablehnung> {
    let mut je: BTreeMap<(&str, Option<&str>, &str), Vec<String>> = BTreeMap::new();
    for v in lauf.vorgaenge.iter().filter(|v| {
        ["richtlinie.entscheidung", "werkzeug.nicht_angeboten"].contains(&v.schritt.as_str())
            && v.status == Status::Abgelehnt
            && v.aufruf.is_some()
    }) {
        je.entry((
            v.text("werkzeug").unwrap_or("-"),
            v.text("ordner"),
            v.text("regel").unwrap_or("-"),
        ))
        .or_default()
        .push(v.id.clone());
    }
    let mut aus: Vec<Ablehnung> = je
        .into_iter()
        .map(|((werkzeug, ordner, regel), belege)| Ablehnung {
            werkzeug: werkzeug.to_owned(),
            ordner: ordner.map(str::to_owned),
            regel: regel.to_owned(),
            belege,
        })
        .collect();
    aus.sort_by_key(|a| std::cmp::Reverse(a.belege.len()));
    aus
}

/// Bei gleicher Dauer der frühere. Ein Werkzeug, das bauen und testen lässt, zählt als Prüflauf.
fn langsamster(lauf: &Lauf) -> Option<Langsamster> {
    let baum = Baum::neu(&lauf.vorgaenge);
    let pruefung = |i: usize| {
        matches!(
            lauf.vorgaenge[i].schritt.as_str(),
            "pruefung.lauf" | "build.kette"
        )
    };
    let mit_pruefung: BTreeSet<usize> = (0..lauf.vorgaenge.len())
        .filter(|i| pruefung(*i))
        .flat_map(|i| baum.vorfahren(i))
        .collect();
    let (mut aufrufe, mut pruefungen) = (0, 0);
    let mut aus: Option<Langsamster> = None;
    for (i, v) in lauf.vorgaenge.iter().enumerate() {
        let vorfahren = baum.vorfahren(i);
        let (art, nummer) = match v.schritt.as_str() {
            "modell.aufruf" => {
                aufrufe += 1;
                (Zeitart::Modell, Some(aufrufe))
            }
            _ if pruefung(i) && !vorfahren.iter().any(|n| pruefung(*n)) => {
                pruefungen += 1;
                (Zeitart::BuildTest, Some(pruefungen))
            }
            "werkzeug.aufruf" if !mit_pruefung.contains(&i) => (Zeitart::Werkzeug, None),
            _ => continue,
        };
        let Some(dauer) = v.dauer_us else { continue };
        let dauer_us = dauer.saturating_sub(v.menge("slot_us").unwrap_or(0));
        if aus.as_ref().is_some_and(|a| a.dauer_us >= dauer_us) {
            continue;
        }
        let zug = vorfahren
            .iter()
            .map(|n| &lauf.vorgaenge[*n])
            .find(|v| v.schritt == "zug");
        aus = Some(Langsamster {
            beleg: v.id.clone(),
            art,
            nummer,
            werkzeug: v.text("werkzeug").map(str::to_owned),
            task: zug.unwrap_or(v).task.clone(),
            dauer_us,
        });
    }
    aus
}

/// Ausgang eines Zuges in Worten.
pub fn zug_text(ausgang: &str) -> &'static str {
    match ausgang {
        "gate_pass" => "das Stop-Gate bestätigte das Ergebnis",
        "gate_fail" => "das Stop-Gate bestätigte das Ergebnis nicht",
        "ohne_gate" => "der Zug endete ohne Entscheidung des Stop-Gate",
        "grenze" => "der Zug erreichte die Höchstzahl seiner Schritte",
        "fehler" => "der Zug brach mit einem Fehler ab",
        "planaenderung" => "der Zug endete, weil eine Planänderung zu entscheiden ist",
        "abgebrochen" => "der Zug wurde abgebrochen",
        _ => "der Ausgang ist nicht festgehalten",
    }
}

fn ergebnis(lauf: &Lauf) -> Ergebnis {
    let zustand = lauf
        .aufgaben
        .iter()
        .find(|a| a.id == lauf.task)
        .map_or_else(|| "-".to_owned(), |a| a.zustand.clone());
    let ausgang = match zustand.as_str() {
        "COMPLETED" => Ausgang::Verifiziert,
        "COMPLETED_WITH_WARNINGS" => Ausgang::MitWarnungen,
        "NOT_VERIFIED" => Ausgang::NichtVerifiziert,
        "FAILED" => Ausgang::Gescheitert,
        "CANCELLED" => Ausgang::Abgebrochen,
        _ => Ausgang::Offen,
    };
    let mut gruende = Vec::new();
    let mut dazu = |text: String, v: &Vorgang| {
        gruende.push(Grund {
            text,
            belege: vec![v.id.clone()],
        });
    };
    let letzter = |schritt: &str| lauf.vorgaenge.iter().rfind(|v| v.schritt == schritt);
    if let Some(g) = letzter("aufgabe.stop_gate") {
        dazu(
            match (g.text("ergebnis"), g.text("grund")) {
                (Some("PASS"), _) => format!(
                    "Das Stop-Gate bestätigte das Ergebnis mit {}.",
                    anzahl(
                        g.menge("nachweise").unwrap_or(0) as usize,
                        "Nachweis",
                        "Nachweisen"
                    )
                ),
                (_, grund) => format!(
                    "Das Stop-Gate bestätigte das Ergebnis zuletzt nicht: {}.",
                    gate_text(grund.unwrap_or("pruefung_nicht_bestanden"))
                ),
            },
            g,
        );
    }
    if let Some(z) = letzter("zug") {
        dazu(
            if z.ende_us.is_none() {
                "Der letzte Zug hat kein festgehaltenes Ende; das Programm endete vorher.".into()
            } else {
                format!(
                    "Letzter Zug: {}.",
                    if z.status == Status::Frist {
                        "die gesetzte Frist lief ab"
                    } else {
                        zug_text(z.text("ausgang").unwrap_or("-"))
                    }
                )
            },
            z,
        );
    }
    let auftraege = |test: bool| {
        lauf.vorgaenge
            .iter()
            .rfind(|v| {
                v.schritt == "broker.auftrag" && (v.text("rolle_auftrag") == Some("test")) == test
            })
            .filter(|v| v.status != Status::Ok)
    };
    if let Some(k) = letzter("build.kette") {
        let text = match (k.status, auftraege(true)) {
            (Status::Ok, Some(_)) => "Der letzte Prüflauf baute, aber die Tests schlugen fehl.",
            (Status::Ok, None) => "Der letzte Prüflauf baute das Programm.",
            _ => "Der letzte Prüflauf scheiterte beim Bauen.",
        };
        dazu(text.into(), k);
    } else if letzter("zug").is_some() {
        gruende.push(Grund {
            text: "Es gab keinen Prüflauf.".into(),
            belege: Vec::new(),
        });
    }
    let mut dazu = |text: String, v: &Vorgang| {
        gruende.push(Grund {
            text,
            belege: vec![v.id.clone()],
        });
    };
    if let Some(m) = letzter("modell.aufruf").filter(|m| m.status != Status::Ok) {
        dazu(
            format!(
                "Der letzte Modellaufruf endete nicht mit einer Antwort ({}).",
                m.text("fehlerart").unwrap_or(m.status.als_str())
            ),
            m,
        );
    }
    let offen: BTreeSet<&str> = lauf
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "freigabe" && v.ende_us.is_none())
        .map(|v| v.id.as_str())
        .collect();
    if ausgang == Ausgang::Offen && !offen.is_empty() {
        gruende.push(Grund {
            text: format!("{} Freigaben warten auf eine Entscheidung.", offen.len()),
            belege: offen.into_iter().map(str::to_owned).collect(),
        });
    }
    Ergebnis {
        ausgang,
        zustand,
        gruende,
    }
}

/// Warum ein einzelner Wert fehlen kann.
fn fehlgrund(wert: &str) -> &'static str {
    match wert {
        "pid" | "speicherspitze" => {
            "Der Broker kennt sie, gibt sie aber nicht weiter; dafür müsste sein Protokoll geändert \
             werden"
        }
        "ende" => "Das Programm endete vorher, oder der Schritt ist noch offen",
        "dauer_us" => "Das Ereignis nennt keine Dauer, oder die Uhr wurde inzwischen zurückgestellt",
        "cache_tokens" => "Der Modellserver meldete keine Tokens aus dem Zwischenspeicher",
        "eingabe_tokens" | "ausgabe_tokens" => "Der Modellserver meldete keine Tokenzahl",
        "prefill_us" | "generierung_us" | "verarbeitet_tokens" => {
            "Im Serverlog gibt es keine Anfrage mit passender Reihenfolge und Tokenzahl"
        }
        "rest_us" => "Die Zeiten des Servers sind länger als der ganze Aufruf",
        "antwort_id" | "grund_ende" => "Der Modellserver meldete es nicht",
        "erstes_zeichen_us" | "strom_offen_us" | "slot_us" => "Der Aufruf kam nicht so weit",
        _ => "In der Quelle nicht enthalten",
    }
}

fn nicht_verfuegbar(lauf: &Lauf, q: &Quellen<'_>) -> Vec<Fehlwert> {
    let mut aus = Vec::new();
    let mut ganz = |wert: &str, grund: &str| {
        aus.push(Fehlwert {
            wert: wert.to_owned(),
            anzahl: None,
            grund: grund.to_owned(),
        });
    };
    if lauf.prozesse.is_empty() {
        ganz(
            "Dauer der Werkzeuge, Veränderung des Prompts, Zeit bis zum ersten Zeichen, Schritte in \
             Goose",
            "Der Lauf hat keine Spur (Option --spur)",
        );
    }
    if q.server.is_none() {
        ganz(
            "Prefill und Generierung je Modellaufruf",
            "Kein Serverlog angegeben (Option --serverlog)",
        );
    }
    if q.ressourcen.is_empty() {
        ganz(
            "CPU, Arbeitsspeicher, Grafikkarten",
            "Keine Messreihe angegeben (Option --ressourcen)",
        );
    }
    for r in q.ressourcen {
        for f in &r.kopf.nv {
            ganz(&format!("{} ({})", f.wert, r.kopf.os), &f.grund);
        }
    }
    ganz(
        "Tokens nur des Auftrags",
        "Der Modellserver zählt nur die ganze Eingabe",
    );
    ganz(
        "Operationen von Goose, die nicht zutrafen",
        "Goose meldet nur Operationen, die gewirkt haben",
    );
    let mut je: BTreeMap<&str, u64> = BTreeMap::new();
    for n in lauf.vorgaenge.iter().flat_map(|v| &v.nv) {
        *je.entry(n).or_default() += 1;
    }
    aus.extend(je.into_iter().map(|(wert, n)| Fehlwert {
        wert: wert.to_owned(),
        anzahl: Some(n),
        grund: fehlgrund(wert).to_owned(),
    }));
    aus
}

/// Wertet die Aufgabe `task` (oder ihre Hauptaufgabe) aus.
pub fn auswerten(q: &Quellen<'_>, task: &str) -> Result<Auswertung, String> {
    let mut lauf = zusammenfuehren(q.bestand, q.spur, task)?;
    let serveruhr = q.server.and_then(|s| serverzeiten(&mut lauf, s));
    let zeiten = zeiten(&lauf);
    let mut auslastung = BTreeMap::new();
    let mut ressourcen = Vec::new();
    for r in q.ressourcen {
        let verlauf: Vec<Messung> = r
            .messungen
            .iter()
            .filter(|m| (zeiten.beginn_us..=zeiten.ende_us).contains(&r.zeit_us(m)))
            .cloned()
            .collect();
        ressourcen.push(Reihenauszug {
            reihe: r.clone(),
            verlauf,
        });
    }
    // Die erste Messreihe gilt für den Rechner, auf dem der Proxy lief
    if let Some(r) = q.ressourcen.first() {
        for v in &lauf.vorgaenge {
            if let Some((von, bis)) = v
                .zeitraum()
                .filter(|_| MIT_AUSLASTUNG.contains(&v.schritt.as_str()))
            {
                if let Some(a) = r.waehrend(von, bis) {
                    auslastung.insert(v.id.clone(), a);
                }
            }
        }
    }
    let nicht_verfuegbar = nicht_verfuegbar(&lauf, q);
    let auftrag = lauf
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "eingang.auftrag")
        .flat_map(|v| v.ein.iter().chain(&v.aus))
        .find(|x| x.art == "auftrag")
        .cloned();
    Ok(Auswertung {
        v: VERSION,
        auftrag,
        ergebnis: ergebnis(&lauf),
        modellaufrufe: modellsumme(&lauf),
        pruefungen: pruefsumme(&lauf),
        ablehnungen: ablehnungen(&lauf),
        langsamster: langsamster(&lauf),
        befunde: befunde(&lauf, &zeiten, q.schwellen),
        module: module(&lauf),
        uebergaben: uebergaben(&lauf),
        zeiten,
        nicht_verfuegbar,
        serveruhr,
        schwellen: q.schwellen.clone(),
        felder: FELDER.to_vec(),
        ressourcen,
        auslastung,
        trace: lauf.trace,
        task: lauf.task,
        luecken: lauf.luecken,
        prozesse: lauf.prozesse,
        aufgaben: lauf.aufgaben,
        vorgaenge: lauf.vorgaenge,
    })
}
