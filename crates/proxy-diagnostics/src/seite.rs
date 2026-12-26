//! Der Bericht als eine HTML-Datei: ohne Netzzugriff, mit Tabellen neben jedem Bild. Alle Texte aus
//! den Daten werden maskiert; Inhalte (Auftrag, Meldungen) stehen nur in der getrennten Datei.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use sha2::{Digest, Sha256};

use crate::auswertung::{zug_text, Ausgang, Auswertung};
use crate::befunde::{anzahl, dauer, zahl, Schwere};
use crate::bestand::Inhalt;
use crate::eintrag::{feld, Kennzeichen, Status, Verweis, Wert};
use crate::ressourcen::{prozessnamen, spanne, Messung, Spanne};
use crate::vorgang::{Quelle, Vorgang};
use crate::zeit::iso;
use crate::zeiten::{vereinigen, Zeitart, Zeitraum};

const STIL: &str = include_str!("seite.css");
const SKRIPT: &str = include_str!("seite.js");

/// Breite der Bilder in Einheiten der Zeichnung.
const BREITE: f64 = 1060.0;
/// Platz für Beschriftung links.
const LINKS: f64 = 150.0;

/// Längster gezeigter Inhalt in Zeichen.
const MAX_INHALT: usize = 20_000;

/// Maskiert Text für HTML und Attribute.
pub(crate) fn sicher(text: &str) -> String {
    let mut aus = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => aus.push_str("&amp;"),
            '<' => aus.push_str("&lt;"),
            '>' => aus.push_str("&gt;"),
            '"' => aus.push_str("&quot;"),
            '\'' => aus.push_str("&#39;"),
            c => aus.push(c),
        }
    }
    aus
}

/// Zahl mit Tausenderpunkten.
fn ganz(z: u64) -> String {
    let t = z.to_string();
    let mut aus = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i).is_multiple_of(3) {
            aus.push('.');
        }
        aus.push(c);
    }
    aus
}

fn uhr(us: i64) -> String {
    format!("<time data-us=\"{us}\">{}</time>", iso(us))
}

fn datum(us: i64) -> String {
    format!("<time data-us=\"{us}\" data-tag=\"1\">{}</time>", iso(us))
}

fn status(s: Status) -> String {
    let art = match s {
        Status::Ok => 1,
        Status::Abgelehnt | Status::Abgebrochen => 2,
        Status::Fehler | Status::Frist | Status::Unterbrochen => 3,
        Status::Begonnen | Status::Unbekannt => 0,
    };
    format!("<span class=\"z{art}\">{}</span>", s.als_str())
}

fn wert(w: &Wert) -> String {
    match w {
        Wert::Ja(true) => "ja".into(),
        Wert::Ja(false) => "nein".into(),
        Wert::Zahl(z) => z.to_string(),
        Wert::Kommazahl(z) => zahl(*z),
        Wert::Name(n) => n.clone(),
    }
}

/// `name = wert Einheit`, abgeleitete Werte mit `≈`.
fn werte(v: &Vorgang) -> String {
    let mut aus = Vec::new();
    for (name, w) in &v.werte {
        let f = feld(name);
        let zeichen = match f.map(|f| f.kennzeichen) {
            Some(Kennzeichen::Abgeleitet) => "≈",
            _ => "=",
        };
        let text = match (f.map(|f| f.einheit), w.zahl()) {
            (Some("µs"), Some(us)) => dauer(us.unsigned_abs()),
            _ => wert(w),
        };
        aus.push(format!("{name} {zeichen} {text}"));
    }
    aus.join(", ")
}

fn verweis(v: &Verweis) -> String {
    format!(
        "{} {}… ({} Zeichen)",
        v.art,
        v.sha256.get(..8).unwrap_or(&v.sha256),
        ganz(v.zeichen)
    )
}

/// Kennungen der Ereignisse, die etwas belegen.
fn belege(l: &[String]) -> String {
    l.iter()
        .map(|b| format!("<code class=\"b\">{}</code>", sicher(b)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Zeitachse ohne die Pausen zwischen den Befehlen.
struct Achse {
    teile: Vec<Zeitraum>,
    /// Beginn jedes Teils auf der Achse.
    ab: Vec<f64>,
    je_us: f64,
}

/// Abstand für eine herausgenommene Pause.
const SCHNITT: f64 = 14.0;

impl Achse {
    fn neu(teile: Vec<Zeitraum>, breite: f64) -> Achse {
        // Pausen unter 1 % der Laufzeit bleiben stehen
        let lang: i64 = teile.iter().map(|(a, b)| b - a).sum::<i64>().max(1);
        let mut zusammen: Vec<Zeitraum> = Vec::new();
        for (a, b) in teile {
            match zusammen.last_mut() {
                Some(l) if a - l.1 < lang / 100 => l.1 = b,
                _ => zusammen.push((a, b)),
            }
        }
        let lang: i64 = zusammen.iter().map(|(a, b)| b - a).sum::<i64>().max(1);
        let schnitte = zusammen.len().saturating_sub(1) as f64 * SCHNITT;
        let je_us = (breite - schnitte).max(breite * 0.2) / lang as f64;
        let mut x = LINKS;
        let mut ab = Vec::new();
        for (a, b) in &zusammen {
            ab.push(x);
            x += (b - a) as f64 * je_us + SCHNITT;
        }
        Achse {
            teile: zusammen,
            ab,
            je_us,
        }
    }

    fn x(&self, us: i64) -> f64 {
        let i = self
            .teile
            .partition_point(|(a, _)| *a <= us)
            .saturating_sub(1);
        match (self.teile.get(i), self.ab.get(i)) {
            (Some((a, b)), Some(ab)) => ab + (us.clamp(*a, *b) - a) as f64 * self.je_us,
            _ => LINKS,
        }
    }

    fn enthaelt(&self, us: i64) -> bool {
        self.teile.iter().any(|(a, b)| (*a..=*b).contains(&us))
    }

    /// Senkrechte Marken: Beginn jedes Teils, Dauer der Pause davor.
    fn marken(&self, aus: &mut String, hoehe: f64) {
        for (i, (a, b)) in self.teile.iter().enumerate() {
            let x = self.ab[i];
            if i > 0 {
                let pause = dauer(a.abs_diff(self.teile[i - 1].1));
                let m = x - SCHNITT / 2.0;
                let _ = write!(
                    aus,
                    "<g data-t=\"Pause von {pause} herausgenommen\"><rect x=\"{:.1}\" y=\"0\" \
                     width=\"{SCHNITT}\" height=\"{hoehe:.0}\" fill=\"transparent\"/><line \
                     class=\"schwelle\" x1=\"{m:.1}\" x2=\"{m:.1}\" y1=\"0\" y2=\"{hoehe:.0}\"/></g>",
                    m - SCHNITT / 2.0
                );
            }
            // Striche in runden Abständen, höchstens alle 90 Einheiten
            let schritt = zeitschritt(90.0 / self.je_us);
            let mut t = 0.0;
            while t <= (b - a) as f64 {
                let xt = x + t * self.je_us;
                let text = if t == 0.0 {
                    String::new()
                } else {
                    format!("+{}", dauer(t as u64))
                };
                let _ = write!(
                    aus,
                    "<line class=\"g\" x1=\"{xt:.1}\" x2=\"{xt:.1}\" y1=\"0\" y2=\"{hoehe:.0}\"/>\
                     <text x=\"{xt:.1}\" y=\"{:.0}\" text-anchor=\"middle\">{text}</text>",
                    hoehe + 16.0
                );
                t += schritt;
            }
        }
    }
}

/// 1, 2 oder 5 mal eine Zehnerpotenz, mindestens `min`.
fn runder_schritt(min: f64) -> f64 {
    let zehner = 10_f64.powf(min.max(1e-9).log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|f| f * zehner)
        .find(|s| *s >= min)
        .unwrap_or(10.0 * zehner)
}

/// Wie `runder_schritt`, ab 10 Sekunden in Schritten, die auch in Minuten rund sind.
fn zeitschritt(min_us: f64) -> f64 {
    const S: f64 = 1e6;
    if min_us <= 10.0 * S {
        return runder_schritt(min_us);
    }
    [15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0]
        .into_iter()
        .map(|s| s * S)
        .find(|s| *s >= min_us)
        .unwrap_or_else(|| (min_us / 3600.0 / S).ceil() * 3600.0 * S)
}

fn farbe(a: Zeitart) -> u8 {
    match a {
        Zeitart::Modell => 1,
        Zeitart::BuildTest => 2,
        Zeitart::Werkzeug => 3,
        Zeitart::Kontext => 4,
        Zeitart::Goose => 5,
        Zeitart::Proxy => 6,
        Zeitart::Warteschlange => 7,
        Zeitart::NichtGetrennt | Zeitart::OhneZuordnung => 0,
    }
}

/// Reihenfolge der Farben im Balken (geprüfte Nachbarschaft).
const IM_BALKEN: [Zeitart; 9] = [
    Zeitart::Modell,
    Zeitart::BuildTest,
    Zeitart::Werkzeug,
    Zeitart::Kontext,
    Zeitart::Goose,
    Zeitart::Proxy,
    Zeitart::Warteschlange,
    Zeitart::NichtGetrennt,
    Zeitart::OhneZuordnung,
];

fn anteil(teil: u64, ganzes: u64) -> f64 {
    if ganzes == 0 {
        0.0
    } else {
        teil as f64 * 100.0 / ganzes as f64
    }
}

/// Wert für die Richtlinie der Seite: Nur genau dieser Stil und dieses Skript gelten.
fn quelle(text: &str) -> String {
    const ZEICHEN: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut aus = String::from("'sha256-");
    for b in Sha256::digest(text.as_bytes()).chunks(3) {
        let n = b.iter().fold(0_u32, |n, x| n << 8 | u32::from(*x)) << (8 * (3 - b.len()));
        for i in 0..4 {
            let stelle = (n >> (18 - 6 * i) & 63) as usize;
            aus.push(if i <= b.len() {
                char::from(ZEICHEN[stelle])
            } else {
                '='
            });
        }
    }
    aus.push('\'');
    aus
}

fn kopf(titel: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"de\"><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         style-src {}; script-src {}\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{}</title><style>{STIL}</style></head><body><main>",
        quelle(STIL),
        quelle(SKRIPT),
        sicher(titel)
    )
}

const FUSS: &str = "</main><div id=\"hinweis\" role=\"status\"></div><script>";

fn schluss(aus: &mut String) {
    let _ = writeln!(aus, "{FUSS}{SKRIPT}</script></body></html>");
}

fn uebersicht(aus: &mut String, a: &Auswertung, mit_inhalten: bool) {
    let z = &a.zeiten;
    let _ = write!(
        aus,
        "<h1>{}</h1><p class=\"leise\">Beginn {} · Trace-ID <code>{}</code></p>\
         <nav><a href=\"#auftrag\">Auftrag</a><a href=\"#historie\">Historie</a>\
         <a href=\"#module\">Module</a><a href=\"#modell\">Modellaufrufe</a>\
         <a href=\"#werkzeuge\">Werkzeuge</a><a href=\"#ressourcen\">Ressourcen</a>\
         <a href=\"#befunde\">Fehler und Engpässe</a><a href=\"#zeit\">Zeit</a>\
         <a href=\"#ergebnis\">Ergebnis</a><a href=\"#fehlt\">Nicht verfügbar</a></nav>",
        sicher(&a.task),
        datum(z.beginn_us),
        a.trace
    );
    let art = match a.ergebnis.ausgang {
        Ausgang::Verifiziert => 1,
        Ausgang::MitWarnungen | Ausgang::Offen => 2,
        Ausgang::NichtVerifiziert | Ausgang::Gescheitert | Ausgang::Abgebrochen => 3,
    };
    let _ = write!(
        aus,
        "<section id=\"uebersicht\"><h2><span class=\"z{art}\">{}</span></h2>",
        a.ergebnis.ausgang.name()
    );
    for g in a.ergebnis.gruende.iter().take(3) {
        let _ = write!(aus, "<p>{}</p>", sicher(&g.text));
    }
    let je = |s: Schwere| a.befunde.iter().filter(|b| b.schwere == s).count();
    let kachel = |aus: &mut String, name: &str, w: String, mehr: String| {
        let _ = write!(
            aus,
            "<div class=\"kachel\"><span>{name}</span><b>{w}</b><span>{mehr}</span></div>"
        );
    };
    aus.push_str("<div class=\"kacheln\">");
    kachel(
        aus,
        "Laufzeit der Befehle",
        dauer(z.aktiv_us),
        format!("dazu {} Pausen dazwischen", dauer(z.pause_us)),
    );
    let m = &a.modellaufrufe;
    kachel(
        aus,
        "Modellaufrufe",
        ganz(m.gesamt),
        format!(
            "{} Tokens ein, {} aus",
            ganz(m.eingabe_tokens),
            ganz(m.ausgabe_tokens)
        ),
    );
    kachel(
        aus,
        "Prüfläufe",
        ganz(a.pruefungen.ketten),
        match a.pruefungen.testlaeufe {
            0 => format!("{} gebaut, keine Testläufe", a.pruefungen.ketten_ok),
            n => format!(
                "{} gebaut, {} von {n} Testläufen bestanden",
                a.pruefungen.ketten_ok, a.pruefungen.testlaeufe_ok
            ),
        },
    );
    kachel(
        aus,
        "Befunde",
        ganz(a.befunde.len() as u64),
        format!(
            "{} Fehler, {}, {}",
            je(Schwere::Fehler),
            anzahl(je(Schwere::Warnung), "Warnung", "Warnungen"),
            anzahl(je(Schwere::Hinweis), "Hinweis", "Hinweise")
        ),
    );
    aus.push_str("</div>");
    zeitbalken(aus, a);
    let _ = write!(
        aus,
        "<p class=\"leise\">Werte mit „=“ sind gemessen, Werte mit „≈“ aus Messwerten berechnet. Was \
         nicht gemessen werden konnte, steht unter „Nicht verfügbar“. {}</p></section>",
        if mit_inhalten {
            "Auftrag und Meldungen im Wortlaut: <a href=\"inhalte.html\">inhalte.html</a>."
        } else {
            "Dieser Bericht enthält keine Texte aus Auftrag, Code oder Meldungen."
        }
    );
}

fn zeitbalken(aus: &mut String, a: &Auswertung) {
    let z = &a.zeiten;
    let mit: Vec<(Zeitart, u64)> = IM_BALKEN
        .into_iter()
        .filter_map(|x| Some((x, z.arten.get(&x)?.wanduhr_us)))
        .filter(|(_, us)| *us > 0)
        .collect();
    let _ = write!(
        aus,
        "<h3>Womit die Laufzeit verging</h3><svg class=\"voll\" viewBox=\"0 0 {BREITE} 28\" \
         role=\"img\" aria-label=\"Anteile an der Laufzeit; die Werte stehen in der Legende\">"
    );
    let platz = BREITE - 2.0 * mit.len().saturating_sub(1) as f64;
    let mut x = 0.0;
    let mut legende = String::new();
    for (art, us) in &mit {
        let p = anteil(*us, z.aktiv_us);
        let b = (platz * p / 100.0).max(1.0);
        let _ = write!(
            aus,
            "<rect class=\"f{}\" x=\"{x:.1}\" y=\"0\" width=\"{b:.1}\" height=\"28\" rx=\"3\" \
             data-t=\"{} ({} %)\n{}\"/>",
            farbe(*art),
            dauer(*us),
            zahl(p),
            art.name()
        );
        x += b + 2.0;
        let _ = write!(
            legende,
            "<span><i class=\"f{}\"></i>{} {} %</span>",
            farbe(*art),
            art.name(),
            zahl(p)
        );
    }
    let _ = write!(aus, "</svg><div class=\"legende\">{legende}</div>");
}

fn auftrag(aus: &mut String, a: &Auswertung) {
    aus.push_str("<section id=\"auftrag\"><h2>Auftrag und Verarbeitung des Prompts</h2>");
    match &a.auftrag {
        Some(v) => {
            let _ = write!(
                aus,
                "<p>Der Auftrag hat {} Zeichen, SHA-256 <code>{}</code>.</p>",
                ganz(v.zeichen),
                sicher(&v.sha256)
            );
        }
        None => aus.push_str("<p>Der Auftrag ist nicht festgehalten.</p>"),
    }
    let anfragen: Vec<&Vorgang> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "kontext.anfrage")
        .collect();
    if !anfragen.is_empty() {
        aus.push_str(
            "<h3>Fassungen der Anfrage an das Modell</h3><div class=\"breit\"><table><tr>\
             <th>Beginn<th>Zug<th class=\"z\">Fassung<th class=\"z\">Nachrichten<th class=\"z\">Zeichen\
             <th class=\"z\">Änderung<th class=\"z\">Neu<th class=\"z\">Entfernt\
             <th class=\"z\">Gleicher Anfang<th>Systemprompt<th>Zugnachricht darin</tr>",
        );
        for v in &anfragen {
            let z = |f: &str| v.zahl(f).map_or("–".to_owned(), |z| z.to_string());
            let _ = write!(
                aus,
                "<tr><td>{}<td><code>{}</code><td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}\
                 <td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td>{}<td>{}</tr>",
                uhr(v.beginn_us),
                sicher(v.zweig.as_deref().unwrap_or("–")),
                z("version"),
                z("nachrichten"),
                z("zeichen"),
                v.zahl("zeichen_aenderung")
                    .map_or("–".to_owned(), |z| format!("{z:+}")),
                z("neu"),
                z("entfernt"),
                z("anfang_gleich"),
                match v.ja("systemprompt_geaendert") {
                    Some(true) => "geändert",
                    Some(false) => "gleich",
                    None => "erste Fassung",
                },
                match v.ja("zugnachricht_enthalten") {
                    Some(true) => "ja",
                    Some(false) => "<span class=\"z2\">nein</span>",
                    None => "–",
                }
            );
        }
        aus.push_str("</table></div>");
    }
    let schichten: Vec<&Vorgang> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "kontext.schichten" || v.schritt == "kontext.verdichtung")
        .collect();
    if !schichten.is_empty() {
        aus.push_str(
            "<h3>Hinzugefügter Kontext und Verdichtungen</h3><div class=\"breit\"><table><tr>\
             <th>Zeit<th>Schritt<th>Quellen<th>Ergebnis<th>Angaben</tr>",
        );
        for v in schichten {
            let l = |x: &[Verweis]| x.iter().map(verweis).collect::<Vec<_>>().join(", ");
            let _ = write!(
                aus,
                "<tr><td>{}<td class=\"k\">{}<td class=\"w\">{}<td>{}<td class=\"w\">{}</tr>",
                uhr(v.beginn_us),
                sicher(&v.schritt),
                sicher(&l(&v.ein)),
                sicher(&l(&v.aus)),
                sicher(&werte(v))
            );
        }
        aus.push_str("</table></div>");
    }
    aus.push_str("</section>");
}

/// Zeile je Zeitart, bei Gleichzeitigem mehrere.
fn zeitachse(aus: &mut String, a: &Auswertung, achse: &Achse) {
    let mut bahnen: Vec<(&str, u8, Vec<Vec<&Vorgang>>)> = [
        ("Modell", 1, &["modell.aufruf"][..]),
        ("Bauen und Testen", 2, &["broker.auftrag"][..]),
        ("Werkzeuge", 3, &["werkzeug.aufruf"][..]),
        ("Kontext", 4, &["kontext."][..]),
        ("Züge", 0, &["zug"][..]),
    ]
    .into_iter()
    .map(|(name, f, schritte)| {
        let mut zeilen: Vec<Vec<&Vorgang>> = Vec::new();
        for v in a.vorgaenge.iter().filter(|v| {
            v.abschnitt
                && schritte
                    .iter()
                    .any(|s| v.schritt == *s || (s.ends_with('.') && v.schritt.starts_with(s)))
        }) {
            let frei = zeilen.iter().position(|z| {
                z.last()
                    .is_none_or(|l| l.ende_us.unwrap_or(i64::MAX) <= v.beginn_us + 1000)
            });
            match frei {
                Some(i) => zeilen[i].push(v),
                None if zeilen.len() < 6 => zeilen.push(vec![v]),
                None => {}
            }
        }
        (name, f, zeilen)
    })
    .collect();
    bahnen.retain(|(_, _, z)| !z.is_empty());
    let n: usize = bahnen.iter().map(|(_, _, z)| z.len()).sum();
    if n == 0 {
        aus.push_str("<p>Es gibt keine Abschnitte mit Dauer.</p>");
        return;
    }
    let hoehe = n as f64 * 24.0 + 8.0;
    let _ = write!(
        aus,
        "<div class=\"breit\"><svg viewBox=\"0 0 {BREITE} {:.0}\" role=\"img\" \
         aria-label=\"Zeitachse; dieselben Angaben stehen in der Tabelle darunter\">",
        hoehe + 24.0
    );
    achse.marken(aus, hoehe);
    let mut y = 8.0;
    for (name, f, zeilen) in &bahnen {
        for (i, zeile) in zeilen.iter().enumerate() {
            let text = if i == 0 {
                (*name).to_owned()
            } else {
                format!("gleichzeitig ({})", i + 1)
            };
            let _ = write!(
                aus,
                "<text class=\"n\" x=\"0\" y=\"{:.0}\">{text}</text>",
                y + 12.0
            );
            for v in zeile {
                let (x, x2) = (
                    achse.x(v.beginn_us),
                    achse.x(v.ende_us.unwrap_or(v.beginn_us)),
                );
                let schlecht = matches!(
                    v.status,
                    Status::Fehler | Status::Frist | Status::Unterbrochen
                );
                let _ = write!(
                    aus,
                    "<rect class=\"f{f}{}\" x=\"{x:.1}\" y=\"{y:.0}\" width=\"{:.1}\" height=\"16\" \
                     rx=\"2\" data-t=\"{}\"/>",
                    if schlecht { " fehlrand" } else { "" },
                    (x2 - x - 0.5).max(1.0),
                    sicher(&kurz(v))
                );
            }
            y += 24.0;
        }
    }
    aus.push_str("</svg></div>");
}

/// Kurzbeschreibung für den Hinweis beim Zeigen.
fn kurz(v: &Vorgang) -> String {
    let d = match (v.dauer_us, v.ende_us) {
        (Some(d), _) => dauer(d),
        (None, None) if v.abschnitt => "Ende nicht festgehalten".into(),
        _ => "Dauer nicht verfügbar".into(),
    };
    let mut t = format!("{d}\n{} ({})", v.schritt, v.id);
    for f in [
        "werkzeug",
        "rolle_auftrag",
        "programm",
        "zweck",
        "eingabe_tokens",
        "ausgabe_tokens",
        "ausgang",
        "fehlerart",
        "exit_code",
    ] {
        if let Some(w) = v.werte.get(f) {
            let _ = write!(t, "\n{f}: {}", wert(w));
        }
    }
    if v.status != Status::Ok {
        let _ = write!(t, "\nStatus: {}", v.status.als_str());
    }
    t
}

fn historie(aus: &mut String, a: &Auswertung, achse: &Achse) {
    aus.push_str(
        "<section id=\"historie\"><h2>Zeitliche Historie</h2><p class=\"leise\">Jeder Balken ist ein \
         festgehaltener Schritt. Pausen zwischen den Befehlen sind herausgenommen.</p>",
    );
    zeitachse(aus, a, achse);
    let _ = write!(
        aus,
        "<details><summary>Alle {} Ereignisse in ihrer Reihenfolge</summary><div class=\"breit\">\
         <table><tr><th>Zeit<th>Ereignis<th>Darüber<th>Modul<th>Schritt<th>Aufgabe<th class=\"z\">Dauer\
         <th>Status<th>Angaben</tr>",
        ganz(a.vorgaenge.len() as u64)
    );
    for v in &a.vorgaenge {
        let d = match (v.dauer_us, v.dauer) {
            (Some(d), Some(Kennzeichen::Abgeleitet)) => format!("≈ {}", dauer(d)),
            (Some(d), _) => dauer(d),
            (None, _) if v.abschnitt => "n. v.".into(),
            _ => String::new(),
        };
        let _ = write!(
            aus,
            "<tr><td>{}<td><code>{}</code><td><code>{}</code><td class=\"k\">{}<td class=\"k\">{}\
             <td class=\"k\">{}<td class=\"z\">{d}<td>{}<td class=\"w\">{}</tr>",
            uhr(v.beginn_us),
            sicher(&v.id),
            sicher(v.eltern.as_deref().unwrap_or("")),
            sicher(&v.modul),
            sicher(&v.schritt),
            sicher(v.task.as_deref().unwrap_or("")),
            status(v.status),
            sicher(&werte(v))
        );
    }
    aus.push_str("</table></div></details></section>");
}

/// Spalte jedes Moduls: eine rechts von allen, die es rufen. Rufen sich zwei gegenseitig, zählt die
/// häufigere Richtung.
fn ebenen<'a>(namen: &BTreeSet<&'a str>, a: &'a Auswertung) -> BTreeMap<&'a str, usize> {
    let mut kanten: Vec<(&str, &str)> = Vec::new();
    let erreicht = |kanten: &[(&'a str, &'a str)], von: &str, nach: &str| {
        let mut offen = vec![von];
        let mut gesehen = BTreeSet::new();
        while let Some(x) = offen.pop() {
            if x == nach {
                return true;
            }
            if gesehen.insert(x) {
                offen.extend(kanten.iter().filter(|(v, _)| *v == x).map(|(_, n)| *n));
            }
        }
        false
    };
    // Die Übergaben sind nach Häufigkeit geordnet; eine, die einen Kreis schließt, zählt nicht
    for u in &a.uebergaben {
        if !erreicht(&kanten, &u.nach, &u.von) {
            kanten.push((&u.von, &u.nach));
        }
    }
    let mut ebene: BTreeMap<&str, usize> = namen.iter().map(|n| (*n, 0)).collect();
    for _ in 0..namen.len() {
        for (v, n) in &kanten {
            let e = ebene.get(v).copied().unwrap_or(0) + 1;
            if let Some(alt) = ebene.get_mut(n) {
                *alt = e.max(*alt);
            }
        }
    }
    ebene
}

/// Module als Schichten: Aufrufer links, Aufgerufene rechts.
fn moduldiagramm(aus: &mut String, a: &Auswertung) {
    let namen: BTreeSet<&str> = a
        .uebergaben
        .iter()
        .flat_map(|u| [u.von.as_str(), u.nach.as_str()])
        .collect();
    if namen.is_empty() {
        return;
    }
    let ebene = ebenen(&namen, a);
    let mut spalten: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for n in &namen {
        let e = ebene.get(n).copied().unwrap_or(0);
        spalten.entry(e).or_default().push(n);
    }
    let zeilen = spalten.values().map(Vec::len).max().unwrap_or(1);
    let hoehe = zeilen as f64 * 46.0 + 10.0;
    let abstand = BREITE / spalten.len().max(1) as f64;
    let (b, h) = ((abstand - 60.0).clamp(90.0, 170.0), 30.0);
    let mut ort: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (i, spalte) in spalten.values().enumerate() {
        let luft = (hoehe - spalte.len() as f64 * 46.0) / 2.0;
        for (k, n) in spalte.iter().enumerate() {
            ort.insert(n, (i as f64 * abstand + 4.0, luft + k as f64 * 46.0 + 8.0));
        }
    }
    let _ = write!(
        aus,
        "<div class=\"breit\"><svg viewBox=\"0 0 {BREITE} {hoehe:.0}\" role=\"img\" \
         aria-label=\"Module und ihre Aufrufe; dieselben Angaben stehen in der Tabelle darunter\">"
    );
    let max = a.uebergaben.iter().map(|u| u.anzahl).max().unwrap_or(1) as f64;
    for u in &a.uebergaben {
        let (Some(v), Some(n)) = (ort.get(u.von.as_str()), ort.get(u.nach.as_str())) else {
            continue;
        };
        let (x1, y1, y2) = (v.0 + b, v.1 + h / 2.0, n.1 + h / 2.0);
        let (x1, x2) = if n.0 > v.0 {
            (x1, n.0)
        } else {
            (v.0 + b / 2.0, n.0 + b / 2.0)
        };
        let m = (x2 - x1).abs().max(40.0) / 2.0;
        let _ = write!(
            aus,
            "<path class=\"kante\" stroke-width=\"{:.1}\" data-t=\"{} Übergaben\n{} an {}\n\
             zusammen {}\" d=\"M{x1:.1} {y1:.1}C{:.1} {y1:.1} {:.1} {y2:.1} {x2:.1} {y2:.1}\"/>",
            1.0 + 4.0 * (u.anzahl as f64 / max).sqrt(),
            ganz(u.anzahl),
            sicher(&u.von),
            sicher(&u.nach),
            dauer(u.dauer_us),
            x1 + m,
            x2 - m
        );
    }
    for (n, (x, y)) in &ort {
        let _ = write!(
            aus,
            "<rect class=\"knoten\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{b:.1}\" height=\"{h}\" rx=\"6\"/>\
             <text class=\"n\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
            x + b / 2.0,
            y + 20.0,
            sicher(n)
        );
    }
    aus.push_str("</svg></div>");
}

fn module(aus: &mut String, a: &Auswertung) {
    aus.push_str(
        "<section id=\"module\"><h2>Module und Abhängigkeiten</h2><p class=\"leise\">Links ruft, \
         rechts wird gerufen. Je dicker die Linie, desto mehr Übergaben.</p>",
    );
    moduldiagramm(aus, a);
    aus.push_str(
        "<h3>Moduldiagnose</h3><div class=\"breit\"><table><tr><th>Modul<th>Funktion<th>Erster Beginn\
         <th>Letztes Ende<th class=\"z\">Schritte<th class=\"z\">Ereignisse<th class=\"z\">Dauer\
         <th class=\"z\">Davon selbst<th class=\"z\">Gewartet<th class=\"z\">Fehler\
         <th class=\"z\">Abgelehnt<th class=\"z\">Abgebrochen<th>Daten ein<th>Daten aus<th>Ruft auf</tr>",
    );
    for m in &a.module {
        let daten = |n: u64, z: u64| match n {
            0 => "–".to_owned(),
            n => format!("{} ({} Zeichen)", ganz(n), ganz(z)),
        };
        let zeit = |us: u64| {
            if m.anzahl == 0 {
                "–".into()
            } else {
                dauer(us)
            }
        };
        let _ = write!(
            aus,
            "<tr><td class=\"k\">{}<td class=\"k\">{}<td>{}<td>{}<td class=\"z\">{}<td class=\"z\">{}\
             <td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}\
             <td class=\"z\">{}<td class=\"k\">{}<td class=\"k\">{}<td class=\"w\">{}</tr>",
            sicher(&m.modul),
            sicher(&m.funktion),
            uhr(m.beginn_us),
            uhr(m.ende_us),
            ganz(m.anzahl),
            ganz(m.ereignisse),
            zeit(m.dauer_us),
            zeit(m.eigen_us),
            if m.warten_us == 0 {
                "–".into()
            } else {
                dauer(m.warten_us)
            },
            ganz(m.fehler),
            ganz(m.abgelehnt),
            ganz(m.abgebrochen),
            daten(m.ein, m.ein_zeichen),
            daten(m.aus, m.aus_zeichen),
            sicher(&m.ruft.iter().cloned().collect::<Vec<_>>().join(", "))
        );
    }
    aus.push_str(
        "</table></div><details><summary>Alle Übergaben</summary><div class=\"breit\"><table><tr>\
         <th>Von<th>An<th class=\"z\">Anzahl<th class=\"z\">Dauer der Aufrufe<th class=\"z\">Fehler</tr>",
    );
    for u in &a.uebergaben {
        let _ = write!(
            aus,
            "<tr><td>{}<td>{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}</tr>",
            sicher(&u.von),
            sicher(&u.nach),
            ganz(u.anzahl),
            dauer(u.dauer_us),
            ganz(u.fehler)
        );
    }
    aus.push_str("</table></div></details></section>");
}

/// Säulen je Modellaufruf mit einer Schwelle.
fn saeulen(
    aus: &mut String,
    aufrufe: &[&Vorgang],
    titel: &str,
    hoch: impl Fn(&Vorgang) -> Option<f64>,
    schreiben: impl Fn(f64) -> String,
    schwelle: Option<f64>,
) {
    const H: f64 = 130.0;
    let gemessen = aufrufe.iter().filter_map(|v| hoch(v)).fold(0.0, f64::max);
    if gemessen <= 0.0 {
        return;
    }
    let schwelle = schwelle.filter(|s| *s <= gemessen * 1.6);
    let max = gemessen.max(schwelle.unwrap_or(0.0));
    let schritt = runder_schritt(max / 4.0);
    let oben = (max / schritt).ceil() * schritt;
    let links = 60.0;
    let platz = (BREITE - links) / aufrufe.len().max(1) as f64;
    let b = (platz - 2.0).clamp(1.0, 24.0);
    let _ = write!(
        aus,
        "<h3>{titel}</h3><div class=\"breit\"><svg viewBox=\"0 0 {BREITE} {:.0}\" role=\"img\" \
         aria-label=\"{titel}; dieselben Angaben stehen in der Tabelle darunter\">",
        H + 26.0
    );
    let y = |w: f64| 8.0 + H * (1.0 - w / oben);
    let mut w = 0.0;
    while w <= oben + schritt / 2.0 {
        let _ = write!(
            aus,
            "<line class=\"{}\" x1=\"{links}\" x2=\"{BREITE}\" y1=\"{1:.1}\" y2=\"{1:.1}\"/>\
             <text x=\"{2}\" y=\"{3:.1}\" text-anchor=\"end\">{4}</text>",
            if w == 0.0 { "a" } else { "g" },
            y(w),
            links - 8.0,
            y(w) + 4.0,
            schreiben(w)
        );
        w += schritt;
    }
    for (i, v) in aufrufe.iter().enumerate() {
        let x = links + i as f64 * platz;
        if let Some(w) = hoch(v) {
            let h = (H * w / oben).max(1.0);
            let r = 4_f64.min(b / 2.0).min(h);
            let _ = write!(
                aus,
                "<path class=\"f1{}\" d=\"M{x:.1} {:.1}v-{:.1}q0-{r} {r}-{r}h{:.1}q{r} 0 {r} {r}v{:.1}z\" \
                 data-t=\"{}\"/>",
                if v.status == Status::Fehler {
                    " fehlrand"
                } else {
                    ""
                },
                8.0 + H,
                h - r,
                b - 2.0 * r,
                h - r,
                sicher(&kurz(v))
            );
        }
    }
    if let Some(s) = schwelle {
        let _ = write!(
            aus,
            "<line class=\"schwelle\" x1=\"{links}\" x2=\"{BREITE}\" y1=\"{0:.1}\" y2=\"{0:.1}\"/>\
             <text x=\"{BREITE}\" y=\"{1:.1}\" text-anchor=\"end\">Schwelle {2}</text>",
            y(s),
            y(s) - 5.0,
            schreiben(s)
        );
    }
    let _ = write!(
        aus,
        "<text x=\"{links}\" y=\"{0:.0}\">1</text><text x=\"{BREITE}\" y=\"{0:.0}\" \
         text-anchor=\"end\">{1}</text></svg></div>",
        H + 24.0,
        aufrufe.len()
    );
}

fn modellaufrufe(aus: &mut String, a: &Auswertung) {
    let aufrufe: Vec<&Vorgang> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "modell.aufruf")
        .collect();
    let m = &a.modellaufrufe;
    let _ = write!(
        aus,
        "<section id=\"modell\"><h2>Modellaufrufe</h2><p>{} Aufrufe, zusammen {} Antwortzeit und {} \
         Warteschlange. {}</p>",
        ganz(m.gesamt),
        dauer(m.modellzeit_us),
        dauer(m.warteschlange_us),
        match (m.prefill_us, m.generierung_us) {
            (Some(p), Some(g)) => format!(
                "Laut Server entfielen {} auf die Eingabe und {} auf die Antwort (bei {} zugeordneten \
                 Aufrufen).",
                dauer(p),
                dauer(g),
                m.mit_serverzeiten
            ),
            _ => "Die Aufteilung in Eingabe und Antwort ist nicht verfügbar.".to_owned(),
        }
    );
    saeulen(
        aus,
        &aufrufe,
        "Dauer je Aufruf in Sekunden",
        |v| v.dauer_us.map(|d| d as f64 / 1e6),
        zahl,
        a.schwellen.wert_von("modellaufruf_lang"),
    );
    saeulen(
        aus,
        &aufrufe,
        "Eingabe je Aufruf in Tokens",
        |v| v.menge("eingabe_tokens").map(|t| t as f64),
        |w| ganz(w as u64),
        None,
    );
    let _ = write!(
        aus,
        "<details{}><summary>Tabelle der Modellaufrufe</summary><div class=\"breit\"><table><tr>\
         <th>Zeit<th>Ereignis<th>Aufgabe<th>Zweck<th>Server<th class=\"z\">Dauer\
         <th class=\"z\">Gewartet<th class=\"z\">Erstes Zeichen<th class=\"z\">Eingabe\
         <th class=\"z\">Aus Zwischenspeicher<th class=\"z\">Ausgabe<th class=\"z\">Prefill\
         <th class=\"z\">Generierung<th class=\"z\">Tokens/s<th class=\"z\">GPU-Last<th>Status</tr>",
        if aufrufe.len() <= 12 { " open" } else { "" }
    );
    for v in &aufrufe {
        let t = |f: &str| v.menge(f).map_or("n. v.".to_owned(), ganz);
        let d = |f: &str| v.menge(f).map_or("n. v.".to_owned(), dauer);
        let gpu = a.auslastung.get(&v.id).map_or("n. v.".to_owned(), |x| {
            let l: Vec<String> = x
                .gpu
                .iter()
                .map(|g| {
                    g.last
                        .map_or("n. v.".to_owned(), |s| format!("{} %", zahl(s.mittel)))
                })
                .collect();
            let zeichen = match x.kennzeichen {
                Kennzeichen::Gemessen => "",
                Kennzeichen::Abgeleitet => "≈ ",
            };
            format!("{zeichen}{}", l.join(" / "))
        });
        let _ = write!(
            aus,
            "<tr><td>{}<td><code>{}</code><td class=\"k\">{}<td>{}<td>{}<td class=\"z\">{}<td class=\"z\">{}\
             <td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}\
             <td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{gpu}<td>{}</tr>",
            uhr(v.beginn_us),
            sicher(&v.id),
            sicher(v.task.as_deref().unwrap_or("–")),
            sicher(v.text("zweck").unwrap_or("n. v.")),
            sicher(v.text("server").unwrap_or("–")),
            v.dauer_us.map_or("n. v.".to_owned(), dauer),
            d("slot_us"),
            d("erstes_zeichen_us"),
            t("eingabe_tokens"),
            t("cache_tokens"),
            t("ausgabe_tokens"),
            d("prefill_us"),
            d("generierung_us"),
            v.werte.get("tokens_je_s").map_or("n. v.".to_owned(), wert),
            status(v.status)
        );
    }
    aus.push_str("</table></div></details></section>");
}

/// Werkzeuge: Aufrufe, Ablehnungen, Fehler und Dauer.
#[derive(Default)]
struct Werkzeug {
    /// Mindestens ein Aufruf kam vom Modell; sonst prüfte Proxy sich selbst.
    vom_modell: bool,
    aufrufe: u64,
    abgelehnt: u64,
    fehler: u64,
    dauer: Option<u64>,
    laengste: u64,
}

fn werkzeuge(aus: &mut String, a: &Auswertung) {
    let mut je: BTreeMap<&str, Werkzeug> = BTreeMap::new();
    for v in &a.vorgaenge {
        let name = v.text("werkzeug").unwrap_or("-");
        match v.schritt.as_str() {
            "richtlinie.entscheidung" => {
                let w = je.entry(name).or_default();
                w.aufrufe += 1;
                w.vom_modell |= v.aufruf.is_some();
                w.abgelehnt += u64::from(v.status == Status::Abgelehnt);
            }
            "werkzeug.aufruf" => {
                let w = je.entry(name).or_default();
                w.fehler += u64::from(v.status == Status::Fehler);
                if let Some(d) = v.dauer_us {
                    w.dauer = Some(w.dauer.unwrap_or(0) + d);
                    w.laengste = w.laengste.max(d);
                }
            }
            _ => {}
        }
    }
    aus.push_str("<section id=\"werkzeuge\"><h2>Werkzeuge und Prozesse</h2>");
    if je.is_empty() {
        aus.push_str("<p>Es wurde kein Werkzeug verlangt.</p>");
    } else {
        aus.push_str(
            "<div class=\"breit\"><table><tr><th>Werkzeug<th>Verlangt von<th class=\"z\">Anzahl\
             <th class=\"z\">Abgelehnt<th class=\"z\">Mit Fehler<th class=\"z\">Dauer zusammen\
             <th class=\"z\">Längster Aufruf</tr>",
        );
        for (name, w) in &je {
            let d = |us: Option<u64>| us.map_or("n. v.".to_owned(), dauer);
            let _ = write!(
                aus,
                "<tr><td>{}<td>{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}\
                 <td class=\"z\">{}</tr>",
                sicher(name),
                if w.vom_modell { "Modell" } else { "Proxy" },
                w.aufrufe,
                w.abgelehnt,
                if w.dauer.is_some() {
                    w.fehler.to_string()
                } else {
                    "n. v.".into()
                },
                d(w.dauer),
                d(w.dauer.map(|_| w.laengste))
            );
        }
        aus.push_str("</table></div>");
    }
    if !a.ablehnungen.is_empty() {
        aus.push_str(
            "<h3>Ablehnungen</h3><div class=\"breit\"><table><tr><th>Werkzeug<th>Ordner im Projekt\
             <th>Regel<th class=\"z\">Anzahl<th>Belege</tr>",
        );
        for x in &a.ablehnungen {
            let _ = write!(
                aus,
                "<tr><td>{}<td>{}<td>{}<td class=\"z\">{}<td>{}</tr>",
                sicher(&x.werkzeug),
                sicher(x.ordner.as_deref().unwrap_or("-")),
                sicher(&x.regel),
                ganz(x.belege.len() as u64),
                belege(&x.belege)
            );
        }
        aus.push_str("</table></div>");
    }
    let auftraege: Vec<&Vorgang> = a
        .vorgaenge
        .iter()
        .filter(|v| v.schritt == "broker.auftrag")
        .collect();
    if !auftraege.is_empty() {
        let _ = write!(
            aus,
            "<h3>Prozesse im Broker</h3><p>{} Aufträge in {} Prüfläufen.</p><details><summary>Alle \
             Aufträge</summary><div class=\"breit\"><table><tr><th>Zeit<th>Ereignis<th>Aufgabe\
             <th>Programm<th>Rolle<th class=\"z\">Start<th class=\"z\">Laufzeit\
             <th class=\"z\">CPU-Zeit<th class=\"z\">Exit-Code<th>Status</tr>",
            ganz(a.pruefungen.auftraege),
            ganz(a.pruefungen.ketten)
        );
        for v in auftraege {
            let d = |f: &str| v.menge(f).map_or("n. v.".to_owned(), dauer);
            let cpu = v
                .menge("cpu_nutzer_us")
                .zip(v.menge("cpu_kern_us"))
                .map_or("n. v.".to_owned(), |(n, k)| dauer(n + k));
            let _ = write!(
                aus,
                "<tr><td>{}<td><code>{}</code><td class=\"k\">{}<td>{}<td>{}<td class=\"z\">≈ {}<td class=\"z\">{}\
                 <td class=\"z\">{cpu}<td class=\"z\">{}<td>{}</tr>",
                uhr(v.beginn_us),
                sicher(&v.id),
                sicher(v.task.as_deref().unwrap_or("–")),
                sicher(v.text("programm").unwrap_or("–")),
                sicher(v.text("rolle_auftrag").unwrap_or("–")),
                d("start_us"),
                d("laufzeit_us"),
                v.zahl("exit_code")
                    .map_or("n. v.".to_owned(), |c| c.to_string()),
                status(v.status)
            );
        }
        aus.push_str("</table></div></details>");
    }
    aus.push_str("</section>");
}

/// Eine Linie: Name und Wert je Messung.
type Linie<'a> = (String, Box<dyn Fn(&Messung) -> Option<f64> + 'a>);

fn verlauf(
    aus: &mut String,
    achse: &Achse,
    titel: &str,
    punkte: &[(i64, &Messung)],
    linien: &[Linie<'_>],
    oben: Option<f64>,
) {
    const H: f64 = 90.0;
    let max = punkte
        .iter()
        .flat_map(|(_, m)| linien.iter().filter_map(|(_, f)| f(m)))
        .fold(0.0, f64::max);
    let mit: Vec<&Linie<'_>> = linien
        .iter()
        .filter(|(_, f)| punkte.iter().any(|(_, m)| f(m).is_some()))
        .collect();
    let _ = write!(aus, "<h3>{}</h3>", sicher(titel));
    if mit.is_empty() {
        aus.push_str("<p class=\"leise\">Nicht verfügbar.</p>");
        return;
    }
    if linien.len() > 1 {
        aus.push_str("<div class=\"legende\">");
        for (i, l) in linien.iter().enumerate() {
            let leer = !mit.iter().any(|m| std::ptr::eq(*m, l));
            let _ = write!(
                aus,
                "<span><i class=\"f{}\"></i>{}{}</span>",
                i + 1,
                sicher(&l.0),
                if leer { " (nicht verfügbar)" } else { "" }
            );
        }
        aus.push_str("</div>");
    }
    let schritt = runder_schritt(oben.unwrap_or(max).max(1.0) / 2.0);
    let oben = oben.unwrap_or((max / schritt).ceil().max(1.0) * schritt);
    let y = |w: f64| 8.0 + H * (1.0 - (w / oben).clamp(0.0, 1.0));
    let mut reihe = Vec::new();
    for (t, m) in punkte {
        let mut text = Vec::new();
        for (name, f) in linien {
            text.push(format!("{} {name}", f(m).map_or("n. v.".to_owned(), zahl)));
        }
        let x = (achse.x(*t) * 10.0).round() / 10.0;
        reihe.push(serde_json::json!([x, t, text.join("\n")]));
    }
    let _ = write!(
        aus,
        "<div class=\"breit\"><svg viewBox=\"0 0 {BREITE} {:.0}\" role=\"img\" aria-label=\"{}\" \
         data-reihe=\"{}\"><rect width=\"{BREITE}\" height=\"{:.0}\" fill=\"transparent\"/>",
        H + 28.0,
        sicher(titel),
        sicher(&serde_json::Value::Array(reihe).to_string()),
        H + 28.0
    );
    let mut w = 0.0;
    while w <= oben * 1.001 {
        let _ = write!(
            aus,
            "<line class=\"{}\" x1=\"{LINKS}\" x2=\"{BREITE}\" y1=\"{1:.1}\" y2=\"{1:.1}\"/>\
             <text x=\"{2}\" y=\"{3:.1}\" text-anchor=\"end\">{4}</text>",
            if w == 0.0 { "a" } else { "g" },
            y(w),
            LINKS - 8.0,
            y(w) + 4.0,
            ganz(w as u64)
        );
        w += schritt;
    }
    for (i, (_, f)) in linien.iter().enumerate() {
        // Neue Linie nach jeder Pause und nach jedem fehlenden Wert
        let mut pfad = String::new();
        let mut vorher: Option<i64> = None;
        for (t, m) in punkte {
            let Some(w) = f(m) else {
                vorher = None;
                continue;
            };
            let neu = vorher.is_none_or(|v| {
                achse
                    .teile
                    .iter()
                    .any(|(a, _)| (v + 1..=*t).contains(a) && v < *a)
            });
            let _ = write!(
                pfad,
                "{}{:.1} {:.1}",
                if neu { 'M' } else { 'L' },
                achse.x(*t),
                y(w)
            );
            vorher = Some(*t);
        }
        let _ = write!(aus, "<path class=\"linie s{}\" d=\"{pfad}\"/>", i + 1);
    }
    let _ = write!(
        aus,
        "<line class=\"a kreuz\" y1=\"8\" y2=\"{:.0}\" display=\"none\"/></svg></div>",
        8.0 + H
    );
}

const MB: f64 = 1024.0 * 1024.0;
const GB: f64 = 1024.0 * MB;

/// Mittel und Höchstwert je Kern und je gemessenem Prozess.
fn kerne_und_prozesse(aus: &mut String, verlauf: &[Messung], kerne: usize) {
    let zellen = |s: Option<Spanne>, teiler: f64| {
        let z = |w: fn(&Spanne) -> f64| {
            s.as_ref()
                .map_or("n. v.".to_owned(), |s| zahl(w(s) / teiler))
        };
        format!(
            "<td class=\"z\">{}<td class=\"z\">{}",
            z(|s| s.mittel),
            z(|s| s.hoechst)
        )
    };
    aus.push_str(
        "<details><summary>CPU je Kern</summary><div class=\"breit\"><table><tr><th>Kern\
         <th class=\"z\">Mittel in Prozent<th class=\"z\">Höchstens in Prozent</tr>",
    );
    for i in 0..kerne {
        let s = spanne(verlauf.iter().map(|m| m.kerne.get(i).copied().flatten()));
        let _ = write!(aus, "<tr><td>{i}{}</tr>", zellen(s, 1.0));
    }
    aus.push_str("</table></div></details><h3>Gemessene Prozesse</h3>");
    let namen = prozessnamen(verlauf);
    if namen.is_empty() {
        aus.push_str("<p class=\"leise\">Keiner der verlangten Prozesse lief.</p>");
        return;
    }
    aus.push_str(
        "<p class=\"leise\">Mehrere Prozesse eines Namens sind zusammengezählt. 100 Prozent sind ein \
         ganzer Kern.</p><div class=\"breit\"><table><tr><th>Name\
         <th class=\"z\">RAM im Mittel in MiB<th class=\"z\">RAM höchstens in MiB\
         <th class=\"z\">CPU im Mittel in Prozent<th class=\"z\">CPU höchstens in Prozent</tr>",
    );
    for n in namen {
        let ram = spanne(verlauf.iter().map(|m| m.prozess(n).0.map(|b| b as f64)));
        let cpu = spanne(verlauf.iter().map(|m| m.prozess(n).1));
        let _ = write!(
            aus,
            "<tr><td class=\"k\">{}{}{}</tr>",
            sicher(n),
            zellen(ram, MB),
            zellen(cpu, 1.0)
        );
    }
    aus.push_str("</table></div>");
}

fn ressourcen(aus: &mut String, a: &Auswertung, achse: &Achse) {
    aus.push_str("<section id=\"ressourcen\"><h2>Ressourcenverlauf</h2>");
    if a.ressourcen.is_empty() {
        aus.push_str(
            "<p>Nicht verfügbar: Zu diesem Lauf wurde keine Messreihe des Programms \
             <code>proxy-ressourcen</code> angegeben.</p></section>",
        );
        return;
    }
    // Zahl und Einheit bleiben in einer Zeile
    let fest = |us: u64| dauer(us).replace(' ', "\u{a0}");
    for r in &a.ressourcen {
        let k = &r.reihe.kopf;
        let _ = write!(
            aus,
            "<p>Rechner mit {}, {} Kerne, eine Messung alle {} ms, {} Messungen während des Laufs. \
             Datei <code>{}</code>{}.</p>",
            match k.os.as_str() {
                "windows" => "Windows".into(),
                "linux" => "Linux".into(),
                "macos" => "macOS".into(),
                s => sicher(s),
            },
            k.kerne,
            k.intervall_ms,
            ganz(r.verlauf.len() as u64),
            sicher(&r.reihe.datei),
            match &r.reihe.schluss {
                Some(s) => format!(
                    " mit {} Messungen, {} davon verspätet. Das Messprogramm selbst brauchte {} \
                     Rechenzeit in {} und höchstens {} MiB Arbeitsspeicher",
                    ganz(s.messungen),
                    ganz(s.verspaetet),
                    s.eigen_cpu_us.map_or("n. v.".into(), fest),
                    fest(s.t_us),
                    s.eigen_ram_bytes.map_or("n. v.".into(), |b| zahl(b as f64 / MB))
                ),
                None => ". Das Messprogramm endete ungeordnet".into(),
            }
        );
        let punkte: Vec<(i64, &Messung)> = r
            .verlauf
            .iter()
            .map(|m| (r.reihe.zeit_us(m), m))
            .filter(|(t, _)| achse.enthaelt(*t))
            .collect();
        if punkte.is_empty() {
            aus.push_str("<p>Keine Messung fiel in die Laufzeit der Befehle.</p>");
            continue;
        }
        verlauf(
            aus,
            achse,
            "CPU gesamt in Prozent",
            &punkte,
            &[("CPU".into(), Box::new(|m| m.cpu))],
            Some(100.0),
        );
        verlauf(
            aus,
            achse,
            &match k.ram_bytes {
                Some(b) => format!(
                    "Belegter Arbeitsspeicher in GiB, von {}",
                    zahl(b as f64 / GB)
                ),
                None => "Belegter Arbeitsspeicher in GiB".into(),
            },
            &punkte,
            &[(
                "belegt".into(),
                Box::new(|m| m.ram_belegt_bytes.map(|b| b as f64 / GB)),
            )],
            k.ram_bytes.map(|b| b as f64 / GB),
        );
        kerne_und_prozesse(aus, &r.verlauf, k.kerne as usize);
        if k.gpus.is_empty() {
            aus.push_str("<h3>Grafikkarten</h3><p class=\"leise\">Nicht verfügbar.</p>");
            continue;
        }
        type Wahl = fn(&crate::ressourcen::Gpuwert) -> Option<f64>;
        let bilder: [(&str, Wahl, Option<f64>); 4] = [
            (
                "Auslastung der Grafikkarten in Prozent",
                |g| g.last,
                Some(100.0),
            ),
            (
                "Belegter Grafikspeicher in GiB",
                |g| g.vram_bytes.map(|b| b as f64 / GB),
                None,
            ),
            (
                "Temperatur der Grafikkarten in °C",
                |g| g.temperatur_c,
                None,
            ),
            ("Leistung der Grafikkarten in Watt", |g| g.leistung_w, None),
        ];
        for (titel, f, oben) in bilder {
            let linien: Vec<Linie<'_>> = k
                .gpus
                .iter()
                .take(3)
                .map(|g| {
                    let nr = g.nr;
                    (
                        format!("GPU {}: {}", g.nr + 1, g.name),
                        Box::new(move |m: &Messung| m.gpu.iter().find(|x| x.nr == nr).and_then(f))
                            as Box<dyn Fn(&Messung) -> Option<f64>>,
                    )
                })
                .collect();
            verlauf(aus, achse, titel, &punkte, &linien, oben);
        }
    }
    aus.push_str("<p class=\"leise\">Alle Messwerte stehen in ressourcen.csv.</p></section>");
}

fn befunde(aus: &mut String, a: &Auswertung) {
    aus.push_str("<section id=\"befunde\"><h2>Fehler, Warnungen und Engpässe</h2>");
    if a.befunde.is_empty() {
        aus.push_str("<p>Keine Auffälligkeiten.</p></section>");
        return;
    }
    aus.push_str(
        "<p class=\"leise\">Die Spalte „Gemessen“ nennt Tatsachen. Mögliche Ursachen sind Vermutungen \
         und nicht geprüft.</p><div class=\"breit\"><table><tr><th>Art<th>Modul<th>Gemessen\
         <th>Mögliche Ursachen<th>Schwelle<th>Belege</tr>",
    );
    for b in &a.befunde {
        let art = match b.schwere {
            Schwere::Fehler => 3,
            Schwere::Warnung => 2,
            Schwere::Hinweis => 0,
        };
        let schwelle = b
            .schwelle
            .and_then(|n| a.schwellen.schwelle(n))
            .map_or_else(String::new, |s| {
                format!("{} {} ({})", zahl(s.wert), s.einheit, s.grundlage)
            });
        let mehr = b.anzahl.saturating_sub(b.belege.len());
        let _ = write!(
            aus,
            "<tr><td><span class=\"z{art}\">{}</span><td class=\"k\">{}<td>{}<td>{}<td>{}<td>{}{}</tr>",
            b.art.name(),
            sicher(&b.modul),
            sicher(&b.tatsache),
            sicher(&b.moegliche_ursachen.join("; ")),
            sicher(&schwelle),
            belege(&b.belege),
            if mehr > 0 {
                format!(" und {mehr} weitere")
            } else {
                String::new()
            }
        );
    }
    aus.push_str("</table></div></section>");
}

fn zeit(aus: &mut String, a: &Auswertung) {
    let z = &a.zeiten;
    let _ = write!(
        aus,
        "<section id=\"zeit\"><h2>Zeitaufwand</h2><div class=\"breit\"><table><tr><th>Zeit\
         <th class=\"z\">Dauer<th>Bedeutung</tr>\
         <tr><td>Gesamt<td class=\"z\">≈ {}<td>vom ersten bis zum letzten Ereignis\
         <tr><td>Laufzeit der Befehle<td class=\"z\">≈ {}<td>ein Befehl oder Zug lief\
         <tr><td>Pausen<td class=\"z\">≈ {}<td>zwischen den Befehlen\
         <tr><td>Warten auf Freigaben<td class=\"z\">≈ {}<td>in den Pausen war eine Freigabe offen\
         <tr><td>Warten auf eine Antwort<td class=\"z\">≈ {}<td>in den Pausen war eine Freigabe oder \
         eine Rückfrage des geführten Ablaufs offen</table></div>",
        dauer(z.gesamt_us),
        dauer(z.aktiv_us),
        dauer(z.pause_us),
        dauer(z.freigabe_us),
        dauer(z.antwort_us)
    );
    aus.push_str(
        "<h3>Aufteilung der Laufzeit</h3><p class=\"leise\">Die Wanduhr zählt jeden Augenblick \
         einmal. Die Summe zählt gleichzeitige Schritte einzeln und kann größer sein.</p>\
         <div class=\"breit\"><table><tr><th>Art<th class=\"z\">Wanduhr<th class=\"z\">Anteil\
         <th class=\"z\">Summe<th>In der Kurzfassung</tr>",
    );
    for x in IM_BALKEN {
        let Some(t) = z.arten.get(&x) else { continue };
        if t.summe_us == 0 {
            continue;
        }
        let _ = write!(
            aus,
            "<tr><td>{}<td class=\"z\">{}<td class=\"z\">{} %<td class=\"z\">{}<td>{}</tr>",
            x.name(),
            dauer(t.wanduhr_us),
            zahl(anteil(t.wanduhr_us, z.aktiv_us)),
            dauer(t.summe_us),
            x.gruppe().name()
        );
    }
    aus.push_str("</table></div>");
    if let Some(l) = &a.langsamster {
        let _ = write!(
            aus,
            "<p>Langsamster einzelner Schritt: {}{}, {} <code class=\"b\">{}</code></p>",
            l.art.name(),
            l.nummer.map(|n| format!(" {n}")).unwrap_or_default(),
            dauer(l.dauer_us),
            sicher(&l.beleg)
        );
    }
    // Eigenzeit je Modul, die zehn größten
    let mut je: BTreeMap<&str, u64> = BTreeMap::new();
    for m in &a.module {
        *je.entry(&m.modul).or_default() += m.eigen_us;
    }
    let mut je: Vec<(&str, u64)> = je.into_iter().filter(|(_, us)| *us > 0).collect();
    je.sort_by_key(|(n, us)| (std::cmp::Reverse(*us), *n));
    je.truncate(10);
    if let Some(&(_, max)) = je.first() {
        let hoehe = je.len() as f64 * 26.0;
        let _ = write!(
            aus,
            "<h3>Eigenzeit je Modul</h3><div class=\"breit\"><svg viewBox=\"0 0 {BREITE} {hoehe:.0}\" \
             role=\"img\" aria-label=\"Eigenzeit je Modul; dieselben Angaben stehen bei den Modulen\">"
        );
        for (i, (n, us)) in je.iter().enumerate() {
            let y = i as f64 * 26.0;
            let b = ((BREITE - LINKS - 90.0) * *us as f64 / max as f64).max(2.0);
            let r = 4_f64.min(b / 2.0);
            let _ = write!(
                aus,
                "<text class=\"n\" x=\"{:.0}\" y=\"{:.0}\" text-anchor=\"end\">{}</text>\
                 <path class=\"f1\" d=\"M{LINKS} {:.0}h{:.1}q{r} 0 {r} {r}v{:.1}q0 {r}-{r} {r}h-{:.1}z\" \
                 data-t=\"{}\n{}\"/><text class=\"n\" x=\"{:.1}\" y=\"{:.0}\">{}</text>",
                LINKS - 10.0,
                y + 16.0,
                sicher(n),
                y + 3.0,
                b - r,
                18.0 - 2.0 * r,
                b - r,
                dauer(*us),
                sicher(n),
                LINKS + b + 8.0,
                y + 16.0,
                dauer(*us)
            );
        }
        aus.push_str("</svg></div>");
    }
    aus.push_str("</section>");
}

fn ergebnis(aus: &mut String, a: &Auswertung) {
    let _ = write!(
        aus,
        "<section id=\"ergebnis\"><h2>Ergebnis und Verifikation</h2><p>{}. Zustand im Task Manager: \
         <code>{}</code>.</p>",
        a.ergebnis.ausgang.name(),
        sicher(&a.ergebnis.zustand)
    );
    if !a.ergebnis.gruende.is_empty() {
        aus.push_str("<h3>Warum</h3><ul>");
        for g in &a.ergebnis.gruende {
            let _ = write!(aus, "<li>{} {}</li>", sicher(&g.text), belege(&g.belege));
        }
        aus.push_str("</ul>");
    }
    let zuege: Vec<&Vorgang> = a.vorgaenge.iter().filter(|v| v.schritt == "zug").collect();
    if !zuege.is_empty() {
        aus.push_str(
            "<h3>Züge</h3><div class=\"breit\"><table><tr><th>Beginn<th>Ereignis<th>Aufgabe\
             <th class=\"z\">Dauer<th>Ausgang</tr>",
        );
        for v in zuege {
            let _ = write!(
                aus,
                "<tr><td>{}<td><code>{}</code><td>{}<td class=\"z\">{}<td>{}</tr>",
                uhr(v.beginn_us),
                sicher(&v.id),
                sicher(v.task.as_deref().unwrap_or("–")),
                v.dauer_us.map_or("n. v.".to_owned(), dauer),
                match v.text("ausgang") {
                    Some(x) => zug_text(x),
                    None => "kein Ende festgehalten",
                }
            );
        }
        aus.push_str("</table></div>");
    }
    aus.push_str(
        "<h3>Aufgabe und Unteraufgaben</h3><div class=\"breit\"><table><tr><th>Aufgabe<th>Darüber\
         <th>Angelegt<th>Zustand<th>Seit</tr>",
    );
    for t in &a.aufgaben {
        let _ = write!(
            aus,
            "<tr><td>{}<td>{}<td>{}<td><code>{}</code><td>{}</tr>",
            sicher(&t.id),
            sicher(t.eltern.as_deref().unwrap_or("–")),
            uhr(t.angelegt_us),
            sicher(&t.zustand),
            uhr(t.zustand_seit_us)
        );
    }
    aus.push_str("</table></div></section>");
}

fn fehlt(aus: &mut String, a: &Auswertung) {
    aus.push_str(
        "<section id=\"fehlt\"><h2>Nicht verfügbar</h2><div class=\"breit\"><table><tr><th>Wert\
         <th class=\"z\">Fehlt<th>Grund</tr>",
    );
    for f in &a.nicht_verfuegbar {
        let _ = write!(
            aus,
            "<tr><td>{}<td class=\"z\">{}<td>{}</tr>",
            sicher(&f.wert),
            f.anzahl
                .map_or("im ganzen Lauf".to_owned(), |n| format!("{}-mal", ganz(n))),
            sicher(&f.grund)
        );
    }
    aus.push_str("</table></div><h3>Aufzeichnung</h3>");
    if a.prozesse.is_empty() {
        aus.push_str(
            "<p>Grundlage ist nur der Event Store; eine Spur gibt es zu diesem Lauf nicht.</p>",
        );
    } else {
        aus.push_str(
            "<div class=\"breit\"><table><tr><th>Datei<th>Befehl<th>Beginn<th class=\"z\">Laufzeit\
             <th class=\"z\">Einträge<th class=\"z\">Größe<th class=\"z\">Eigene Zeit<th>Ende</tr>",
        );
        for p in &a.prozesse {
            let _ = write!(
                aus,
                "<tr><td>{}<td>{} {}<td>{}<td class=\"z\">{}<td class=\"z\">{}<td class=\"z\">{}\
                 <td class=\"z\">{}<td>{}</tr>",
                sicher(&p.datei),
                sicher(&p.programm),
                sicher(&p.befehl),
                uhr(p.beginn_us),
                dauer(p.ende_us.abs_diff(p.beginn_us)),
                ganz(p.eintraege),
                p.bytes
                    .map_or("n. v.".to_owned(), |b| format!("{} Bytes", ganz(b))),
                p.eigen_us.map_or("n. v.".to_owned(), dauer),
                status(p.status)
            );
        }
        aus.push_str("</table></div>");
    }
    if let Some(u) = a.serveruhr {
        let _ = write!(
            aus,
            "<p>Die Uhr des Modellservers ist auf ± {} genau zugeordnet.</p>",
            dauer(u.unsicherheit_us.unsigned_abs())
        );
    }
    let ohne = a
        .vorgaenge
        .iter()
        .filter(|v| v.quelle == Quelle::Spur && v.beleg.is_some())
        .count();
    if ohne > 0 {
        let _ = write!(
            aus,
            "<p>{} Schritte stehen übereinstimmend in Spur und Event Store.</p>",
            ganz(ohne as u64)
        );
    }
    aus.push_str("</section>");
}

/// Der ganze Bericht.
pub(crate) fn bericht(a: &Auswertung, mit_inhalten: bool) -> String {
    let mut aus = kopf(&format!("Diagnose {}", a.task));
    let aktiv = vereinigen(
        a.vorgaenge
            .iter()
            .filter(|v| !v.wartet_auf_menschen())
            .filter_map(Vorgang::zeitraum)
            .chain(a.prozesse.iter().map(|p| (p.beginn_us, p.ende_us)))
            .collect(),
    );
    let achse = Achse::neu(aktiv, BREITE - LINKS - 20.0);
    uebersicht(&mut aus, a, mit_inhalten);
    auftrag(&mut aus, a);
    historie(&mut aus, a, &achse);
    module(&mut aus, a);
    modellaufrufe(&mut aus, a);
    werkzeuge(&mut aus, a);
    ressourcen(&mut aus, a, &achse);
    befunde(&mut aus, a);
    zeit(&mut aus, a);
    ergebnis(&mut aus, a);
    fehlt(&mut aus, a);
    schluss(&mut aus);
    aus
}

/// Texte zu einer Aufgabe, getrennt vom Bericht.
pub(crate) fn inhalte(
    a: &Auswertung,
    texte: &[Inhalt],
    lesen: impl Fn(&str) -> Option<String>,
) -> String {
    let mut aus = kopf(&format!("Inhalte {}", a.task));
    let _ = write!(
        aus,
        "<h1>Inhalte zu {}</h1><p class=\"z2\">Diese Datei enthält Auftrag, Quelltext und Meldungen im \
         Wortlaut. Vor dem Weitergeben prüfen.</p><p><a href=\"bericht.html\">Zum Bericht</a></p>",
        sicher(&a.task)
    );
    let gekuerzt = |t: &str| {
        let kurz: String = t.chars().take(MAX_INHALT).collect();
        let rest = t.chars().count().saturating_sub(MAX_INHALT);
        if rest > 0 {
            format!("{}\n[{rest} weitere Zeichen]", sicher(&kurz))
        } else {
            sicher(&kurz)
        }
    };
    aus.push_str("<section><h2>Aus dem Event Store</h2>");
    for t in texte {
        let _ = write!(
            aus,
            "<h3>{} <code>{}</code> {}</h3><pre>{}</pre>",
            sicher(t.art),
            sicher(&t.id),
            uhr(t.zeit_us),
            gekuerzt(&t.text)
        );
    }
    aus.push_str("</section><section><h2>Aus der Spur</h2>");
    let mut gezeigt = BTreeSet::new();
    for v in &a.vorgaenge {
        for (richtung, x) in v
            .ein
            .iter()
            .map(|x| ("ein", x))
            .chain(v.aus.iter().map(|x| ("aus", x)))
        {
            if x.art.starts_with("entfernt:") || !gezeigt.insert(x.sha256.as_str()) {
                continue;
            }
            if let Some(text) = lesen(&x.sha256) {
                let _ = write!(
                    aus,
                    "<details><summary>{} {} · {richtung}: {} ({} Zeichen)</summary><pre>{}</pre></details>",
                    sicher(&v.schritt),
                    sicher(&v.id),
                    sicher(&x.art),
                    ganz(x.zeichen),
                    gekuerzt(&text)
                );
            }
        }
    }
    if gezeigt.is_empty() {
        aus.push_str("<p>Keine abgelegten Inhalte.</p>");
    }
    aus.push_str("</section>");
    schluss(&mut aus);
    aus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maskiert_text() {
        assert_eq!(
            sicher("<script>\"a\"&'b'"),
            "&lt;script&gt;&quot;a&quot;&amp;&#39;b&#39;"
        );
    }

    #[test]
    fn quelle_ist_sha256_in_base64() {
        // printf abc | sha256sum | xxd -r -p | base64
        assert_eq!(
            quelle("abc"),
            "'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='"
        );
    }

    #[test]
    fn achse_nimmt_pausen_heraus() {
        let s = 1_000_000;
        let a = Achse::neu(vec![(0, 10 * s), (1000 * s, 1010 * s)], 400.0);
        assert!(a.x(0) < a.x(5 * s) && a.x(5 * s) < a.x(10 * s));
        // Beide Teile gleich lang, dazwischen nur der Schnitt
        assert!((a.x(1000 * s) - a.x(10 * s) - SCHNITT).abs() < 0.01);
        assert!((a.x(500 * s) - a.x(10 * s)).abs() < 0.01, "in der Pause");
        assert!(a.enthaelt(5 * s) && !a.enthaelt(500 * s));
    }

    #[test]
    fn runde_schritte_und_zahlen() {
        assert_eq!(runder_schritt(0.03), 0.05);
        assert_eq!(runder_schritt(12.0), 20.0);
        assert_eq!(zeitschritt(3e6), 5e6);
        assert_eq!(zeitschritt(40e6), 60e6);
        assert_eq!(zeitschritt(5000e6), 7200e6);
        assert_eq!(ganz(1_234_567), "1.234.567");
        assert_eq!(ganz(12), "12");
    }
}
