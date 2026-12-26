//! AP 4, Schritt 6 (Plan „Teil A“, ADR-037): der Abschnitt „Einsicht“ am Ende eines Auftrags. Er sagt
//! in wenigen Zeilen, wo die Zeit blieb, was abgelehnt wurde und was am längsten dauerte.
//!
//! Alle Zahlen kommen aus **einer** Auswertung ([`proxy_diagnostics::auswertung::Auswertung`]), aus der
//! auch der ausführliche Bericht entsteht; hier wird nur gerundet und beschriftet. Der Abschnitt
//! enthält Zeiten, Anzahlen, Namen von Werkzeugen, Ordner ohne Dateinamen und feste Texte, nie etwas
//! aus Auftrag, Code oder Meldungen.
//!
//! Der Auftragsbericht scheitert nie an diesem Abschnitt: Fehlen Messdaten oder sind sie beschädigt,
//! steht der Grund da.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use proxy_diagnostics::auswertung::{auswerten, Ablehnung, Auswertung, Quellen};
use proxy_diagnostics::befunde::Schwellen;
use proxy_diagnostics::bestand::Bestand;
use proxy_diagnostics::lesen::{self, Spurdatei};
use proxy_diagnostics::zeiten::{Gruppe, Zeitart};
use proxy_diagnostics::Status;
use proxy_tasks::TaskManager;
use serde_json::Value;

use crate::bericht::saeubern;
use crate::projekt::zeige;

/// Ordner der Messdaten im Ordner des Auftrags.
pub const SPUR: &str = "spur";
/// Ordner der ausführlichen Berichte im Ordner des Auftrags, je Aufruf ein nummerierter.
pub const DIAGNOSE: &str = "diagnose";
/// Höchstens so viele Zeilen mit Ablehnungen; die übrigen zählt eine Zeile.
const MAX_ABLEHNUNGEN: usize = 10;

/// Ob der ausführliche Bericht entsteht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    /// Ein neuer Bericht in einem neuen Ordner.
    Schreiben,
    /// Nur lesen und den neuesten vorhandenen nennen.
    Lesen,
}

/// Der Abschnitt als Markdown. `ordner`: Ordner des Auftrags neben dem Event Store.
pub fn abschnitt(tm: &TaskManager, wf: &str, ordner: &Path, art: Art) -> String {
    let mut t = String::from("\n## Einsicht\n\n");
    let spur = Messdaten::lesen(&ordner.join(SPUR));
    match rechnen(tm, wf, ordner, art, &spur) {
        Ok((a, luecke, verweis)) => {
            t.push_str(&zeiten(&a, luecke.as_deref()));
            t.push_str(&ablehnungen(&a.ablehnungen));
            t.push_str(&format!(
                "\n{}\n",
                langsamster(&a, &Schritte::lesen(tm, wf))
            ));
            t.push_str(&format!("\nAusführlicher Bericht: {verweis}\n"));
        }
        Err(grund) => t.push_str(&format!(
            "Die Zeiten sind nicht getrennt messbar. Grund: {grund}\n"
        )),
    }
    t
}

/// Was im Ordner der Messdaten liegt.
struct Messdaten {
    dateien: Vec<Spurdatei>,
    unlesbar: usize,
}

impl Messdaten {
    fn lesen(ordner: &Path) -> Messdaten {
        let (dateien, unlesbar) = match lesen::ordner_teilweise(ordner) {
            Ok((d, u)) => (d, u.len()),
            Err(_) => (Vec::new(), usize::from(ordner.exists())),
        };
        Messdaten { dateien, unlesbar }
    }

    /// Warum Messdaten fehlen; `None`: Es sind alle da.
    fn mangel(&self) -> Option<String> {
        match (self.unlesbar, self.dateien.len()) {
            (0, 0) => Some(
                "Zu diesem Auftrag gibt es keine Messdaten. Sie fehlen, wenn in den Einstellungen \
                 diagnose = aus steht oder der Ordner spur gelöscht ist."
                    .to_owned(),
            ),
            (0, _) => None,
            (1, 0) => Some("Die Messdaten sind nicht lesbar.".to_owned()),
            (n, m) => Some(format!("{n} von {} Messdateien nicht lesbar.", n + m)),
        }
    }
}

/// Auswertung, was an Messdaten fehlt, und der Verweis auf den ausführlichen Bericht.
fn rechnen(
    tm: &TaskManager,
    wf: &str,
    ordner: &Path,
    art: Art,
    spur: &Messdaten,
) -> Result<(Auswertung, Option<String>, String), String> {
    let protokoll = |_| "Das Protokoll ließ sich nicht auswerten.".to_owned();
    let bestand = Bestand::lesen(tm.store()).map_err(protokoll)?;
    let schwellen = Schwellen::vorgabe()?;
    let quellen = |spur| Quellen {
        bestand: &bestand,
        spur,
        server: None,
        ressourcen: &[],
        schwellen: &schwellen,
    };
    let (a, mangel) = match auswerten(&quellen(&spur.dateien), wf) {
        Ok(a) => (a, spur.mangel()),
        // Messdaten, die nicht zum Protokoll passen, dürfen das Protokoll nicht verdecken
        Err(_) => (
            auswerten(&quellen(&[]), wf).map_err(protokoll)?,
            Some("Die Messdaten passen nicht zum Protokoll.".to_owned()),
        ),
    };
    let diagnose = ordner.join(DIAGNOSE);
    let verweis = match art {
        Art::Lesen => vorhandener(&diagnose, &a),
        Art::Schreiben => neuer_ordner(&diagnose)
            .and_then(|ziel| proxy_diagnostics::bericht::ablegen(&a, &ziel))
            .map_or_else(
                |g| format!("nicht geschrieben. {}", saeubern(&g)),
                |o| zeige(&o.join("bericht.html")),
            ),
    };
    Ok((a, mangel, verweis))
}

/// Die nummerierten Ordner in `diagnose`.
fn nummern(diagnose: &Path) -> Vec<u64> {
    std::fs::read_dir(diagnose)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

/// Der nächste freie Ordner in `diagnose`; er entsteht erst mit dem Bericht. Vorhandene bleiben
/// unberührt.
fn neuer_ordner(diagnose: &Path) -> Result<PathBuf, String> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(diagnose)
        .map_err(|e| format!("{}: {e}", zeige(diagnose)))?;
    let letzte = nummern(diagnose).into_iter().max().unwrap_or(0);
    let n = letzte.checked_add(1).ok_or("Keine freie Nummer.")?;
    Ok(diagnose.join(n.to_string()))
}

/// Der neueste vorhandene Bericht, mit Hinweis, wenn er einen älteren Stand zeigt als `a`.
fn vorhandener(diagnose: &Path, a: &Auswertung) -> String {
    let mut n = nummern(diagnose);
    n.sort_unstable();
    let ordner = n
        .iter()
        .rev()
        .map(|n| {
            diagnose
                .join(n.to_string())
                .join(proxy_diagnostics::bericht::ordnername(&a.task))
        })
        .find(|o| o.join("bericht.html").is_file());
    let Some(ordner) = ordner else {
        return "noch keiner. Er entsteht am Ende von proxy-goose auftrag.".to_owned();
    };
    let zeiten: Option<Value> = std::fs::read(ordner.join("trace.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|mut v| v["zeiten"].take());
    let aktuell = zeiten.is_some() && zeiten == serde_json::to_value(&a.zeiten).ok();
    format!(
        "{}{}",
        zeige(&ordner.join("bericht.html")),
        if aktuell {
            ""
        } else {
            " (zeigt einen anderen Stand als dieser Abschnitt)"
        }
    )
}

/// Einheit der Zeiten eines Abschnitts: Zehntel bei Aufträgen unter einer Minute, sonst Sekunden.
#[derive(Clone, Copy)]
struct Einheit {
    us: u64,
}

impl Einheit {
    fn fuer(laufzeit_us: u64) -> Einheit {
        Einheit {
            us: if laufzeit_us < 60_000_000 {
                100_000
            } else {
                1_000_000
            },
        }
    }

    fn runden(self, us: u64) -> u64 {
        us.saturating_add(self.us / 2) / self.us
    }

    fn text(self, n: u64) -> String {
        if self.us < 1_000_000 {
            return if n.is_multiple_of(10) {
                format!("{} s", n / 10)
            } else {
                format!("{},{} s", n / 10, n % 10)
            };
        }
        let teile = [(n / 3600, "h"), (n / 60 % 60, "min"), (n % 60, "s")];
        let teile: Vec<String> = teile
            .iter()
            .filter(|(z, _)| *z > 0)
            .map(|(z, e)| format!("{z} {e}"))
            .collect();
        if teile.is_empty() {
            "0 s".to_owned()
        } else {
            teile.join(" ")
        }
    }

    fn dauer(self, us: u64) -> String {
        self.text(self.runden(us))
    }
}

/// Teilt `ganz` nach den `werten` auf: Jeder Teil ist ab- oder aufgerundet, die Summe stimmt genau.
/// Aufgerundet wird, wo am meisten abgeschnitten wurde.
fn aufteilen(ganz: u64, werte: &[u64]) -> Vec<u64> {
    let summe: u128 = werte.iter().map(|w| u128::from(*w)).sum();
    if summe == 0 {
        return vec![0; werte.len()];
    }
    let genau = |w: &u64| u128::from(*w) * u128::from(ganz);
    let mut aus: Vec<u64> = werte
        .iter()
        .map(|w| u64::try_from(genau(w) / summe).unwrap_or(u64::MAX))
        .collect();
    let mut rest: Vec<usize> = (0..werte.len()).collect();
    rest.sort_by_key(|i| std::cmp::Reverse(genau(&werte[*i]) % summe));
    let fehlt = ganz.saturating_sub(aus.iter().sum());
    for i in rest.into_iter().take(usize::try_from(fehlt).unwrap_or(0)) {
        aus[i] += 1;
    }
    aus
}

/// Laufzeit, ihre Aufteilung und die Pausen. `mangel`: warum Messdaten fehlen.
fn zeiten(a: &Auswertung, mangel: Option<&str>) -> String {
    let z = &a.zeiten;
    let e = Einheit::fuer(z.aktiv_us);
    let laufzeit = e.runden(z.aktiv_us);
    let mut t = format!("Laufzeit {}\n", e.text(laufzeit));
    let mut gruppen: BTreeMap<Gruppe, u64> = z.gruppen();
    let ungetrennt = gruppen.remove(&Gruppe::NichtGetrennt).unwrap_or(0);
    let ohne_spur = a.prozesse.is_empty();
    // Ohne jede Messung sind Werkzeuge und Proxy nicht null, sondern unbekannt
    if ohne_spur {
        gruppen.retain(|g, us| matches!(g, Gruppe::Modell | Gruppe::BuildTest) || *us > 0);
    }
    let mut zeilen: Vec<(&str, u64)> = gruppen.iter().map(|(g, us)| (g.name(), *us)).collect();
    if ungetrennt > 0 || ohne_spur {
        zeilen.push((
            if ohne_spur {
                "Werkzeuge und Proxy selbst, nicht getrennt messbar"
            } else {
                "Ohne Messdaten, nicht getrennt messbar"
            },
            ungetrennt,
        ));
    }
    if laufzeit > 0 {
        let werte: Vec<u64> = zeilen.iter().map(|(_, us)| *us).collect();
        t.push('\n');
        for (((name, _), dauer), prozent) in zeilen
            .iter()
            .zip(aufteilen(laufzeit, &werte))
            .zip(aufteilen(100, &werte))
        {
            t.push_str(&format!("- {name}: {} ({prozent} %)\n", e.text(dauer)));
        }
    }
    let mut hinweise: Vec<String> = Vec::new();
    match mangel {
        Some(g) => hinweise.push(g.to_owned()),
        None if ungetrennt > 0 => {
            hinweise.push("Für einen Teil des Auftrags fehlen Messdaten.".to_owned());
        }
        None => {}
    }
    if a.prozesse.iter().any(|p| p.status != Status::Ok) {
        hinweise.push(
            "Ein Aufruf wurde beendet, bevor seine Messung abgeschlossen war; seine Zeit zählt bis \
             zum letzten Eintrag."
                .to_owned(),
        );
    }
    if !hinweise.is_empty() {
        t.push_str(&format!("\nGrund der Lücken: {}\n", hinweise.join(" ")));
    }
    t.push_str(&format!(
        "\nDazu Warten auf Ihre Antwort: {}. Übrige Pausen: {}.\n",
        e.dauer(z.antwort_us),
        e.dauer(z.pause_us.saturating_sub(z.antwort_us))
    ));
    t
}

/// Name eines Werkzeugs, wie ihn das Modell nannte; alles, was kein Name ist, bleibt weg.
fn werkzeug(name: &str) -> &str {
    let passt = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    if passt {
        name
    } else {
        "unbekanntes Werkzeug"
    }
}

fn ablehnungen(l: &[Ablehnung]) -> String {
    let anzahl: usize = l.iter().map(|a| a.belege.len()).sum();
    let mut t = match anzahl {
        0 => return "\nAbgelehnt: kein Aufruf\n".to_owned(),
        1 => "\nAbgelehnt: 1 Aufruf\n\n".to_owned(),
        n => format!("\nAbgelehnt: {n} Aufrufe\n\n"),
    };
    for a in l.iter().take(MAX_ABLEHNUNGEN) {
        let wo = match a.ordner.as_deref() {
            None => String::new(),
            Some(".") => " im Projektordner".to_owned(),
            Some(o) if o.starts_with("außerhalb") => format!(" {}", saeubern(o)),
            Some(o) => format!(" in {}", saeubern(o)),
        };
        t.push_str(&format!(
            "- {}{wo}, {}-mal. Regel: {}\n",
            werkzeug(&a.werkzeug),
            a.belege.len(),
            saeubern(a.regel.strip_prefix("Regel ").unwrap_or(&a.regel))
        ));
    }
    let rest: usize = l.iter().skip(MAX_ABLEHNUNGEN).map(|a| a.belege.len()).sum();
    if rest > 0 {
        t.push_str(&format!(
            "- {rest} weitere stehen im ausführlichen Bericht.\n"
        ));
    }
    t
}

/// Die Schritte des Arbeitsplans, soweit der Abschnitt sie braucht.
#[derive(Default)]
struct Schritte {
    wf: String,
    /// Task eines Schritts und seine Nummer im geltenden Plan.
    nummer: BTreeMap<String, usize>,
    gesamt: usize,
    /// Tasks aller Schritte, auch verworfener Pläne.
    alle: Vec<String>,
}

impl Schritte {
    fn lesen(tm: &TaskManager, wf: &str) -> Schritte {
        let plan = tm.work_plan(wf).ok().flatten();
        let ids = plan.iter().flat_map(|w| &w.plan.schritte);
        let nummer: BTreeMap<String, usize> = ids
            .enumerate()
            .map(|(i, s)| (proxy_plan::schritt_task_id(wf, &s.id), i + 1))
            .collect();
        Schritte {
            wf: wf.to_owned(),
            gesamt: nummer.len(),
            nummer,
            alle: crate::arbeitsplan::schritt_tasks(tm, wf)
                .map(|t| t.into_values().map(|t| t.id).collect())
                .unwrap_or_default(),
        }
    }

    fn wo(&self, task: &str) -> String {
        if let Some(n) = self.nummer.get(task) {
            format!(" in Schritt {n} von {}", self.gesamt)
        } else if self.alle.iter().any(|t| t == task) {
            " in einem früheren Arbeitsplan".to_owned()
        } else if task == self.wf {
            " in der Planung".to_owned()
        } else {
            String::new()
        }
    }
}

fn langsamster(a: &Auswertung, schritte: &Schritte) -> String {
    let Some(l) = &a.langsamster else {
        return "Langsamster Schritt: keiner gemessen".to_owned();
    };
    let nummer = l.nummer.map(|n| format!(" {n}")).unwrap_or_default();
    let was = match l.art {
        Zeitart::Modell => format!("Modellaufruf{nummer}"),
        Zeitart::BuildTest => format!("Bauen und Testen, Lauf{nummer}"),
        _ => format!(
            "Werkzeug {}",
            werkzeug(l.werkzeug.as_deref().unwrap_or_default())
        ),
    };
    format!(
        "Langsamster Schritt: {was}{}, {}",
        l.task
            .as_deref()
            .map(|t| schritte.wo(t))
            .unwrap_or_default(),
        Einheit::fuer(l.dauer_us).dauer(l.dauer_us)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aufteilung_stimmt_genau() {
        let us = [580_400_000, 185_300_000, 39_600_000, 54_700_000];
        let ganz = us.iter().sum::<u64>();
        let e = Einheit::fuer(ganz);
        let teile = aufteilen(e.runden(ganz), &us);
        assert_eq!(teile.iter().sum::<u64>(), 860);
        for (t, w) in teile.iter().zip(us) {
            assert!((t * 1_000_000).abs_diff(w) < 1_000_000, "{t} {w}");
        }
        assert_eq!(aufteilen(100, &us).iter().sum::<u64>(), 100);
        assert_eq!(aufteilen(100, &[1, 1, 1]), [34, 33, 33]);
        assert_eq!(aufteilen(5, &[0, 0]), [0, 0]);
        assert_eq!(aufteilen(100, &[u64::MAX, u64::MAX]), [50, 50]);
    }

    #[test]
    fn dauer_ist_lesbar() {
        let e = Einheit::fuer(60_000_000);
        assert_eq!(e.dauer(860_400_000), "14 min 20 s");
        assert_eq!(e.dauer(360_000_000), "6 min");
        assert_eq!(e.dauer(3_605_000_000), "1 h 5 s");
        assert_eq!(e.dauer(0), "0 s");
        let e = Einheit::fuer(59_999_999);
        assert_eq!(e.dauer(12_340_000), "12,3 s");
        assert_eq!(e.dauer(3_000_000), "3 s");
        assert_eq!(e.dauer(u64::MAX), "18446744073709,5 s");
    }

    #[test]
    fn fremder_werkzeugname_faellt_weg() {
        assert_eq!(werkzeug("proxy_index__read"), "proxy_index__read");
        for boese in ["", "int main()", "a\nb", "ü", &"x".repeat(65)] {
            assert_eq!(werkzeug(boese), "unbekanntes Werkzeug");
        }
    }

    #[test]
    fn viele_ablehnungen_bleiben_kurz() {
        let l: Vec<Ablehnung> = (0..13)
            .map(|n| Ablehnung {
                werkzeug: "write".into(),
                ordner: Some(format!("src/{n}")),
                regel: "Datei mit Startwirkung".into(),
                belege: vec!["es-1".into(), "es-2".into()],
            })
            .collect();
        let t = ablehnungen(&l);
        assert!(t.contains("Abgelehnt: 26 Aufrufe\n"), "{t}");
        assert!(t.contains("- write in src/0, 2-mal. Regel: Datei mit Startwirkung"));
        assert!(t.ends_with("- 6 weitere stehen im ausführlichen Bericht.\n"));
        assert_eq!(ablehnungen(&[]), "\nAbgelehnt: kein Aufruf\n");
    }
}
