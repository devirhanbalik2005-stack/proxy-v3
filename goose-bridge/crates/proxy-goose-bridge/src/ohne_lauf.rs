//! MA-02 (Messung K2 und K2b): Aufrufe von `build`, für die kein neuer Prüflauf nötig oder möglich
//! ist.
//!
//! In K2b (Blöcke 1 und 2) liefen 72 von 155 Prüfläufen auf Dateien, die derselbe Prüfplan schon
//! geprüft hatte, 57 davon nach einem bestandenen Lauf. Sie verbrauchten das Kontingent und sagten
//! nichts Neues. Drei Regeln:
//!
//! 1. **Gleiche Dateien, gleiches Ergebnis.** Gibt es zum Dateistand eines Rezepts schon einen
//!    Lauf aus demselben Prüfplan, antwortet `build` mit dessen Ergebnis und zieht keinen. Ein
//!    bestandener Lauf muss den Task belegen (dieselbe Regel wie am Stop-Gate). Ein gescheiterter
//!    zählt nur, wenn GCC oder der Test dasselbe wieder melden würde: nach Zeitgrenze, Abbruch oder
//!    Absturz des Compilers wird neu gebaut.
//! 2. **Kein Lauf mehr möglich** (Kontingent verbraucht, Stillstand nach IK-2): Der Aufruf wird wie
//!    bisher abgelehnt, und die Ablehnung wird gezählt.
//! 3. **Ende statt Leerlauf.** Nach [`MAX_ABGELEHNT`] Ablehnungen oder [`MAX_WIEDERHOLT`]
//!    gleichen Fehlern ohne Änderung einer Datei beendet das Stop-Gate den Zug; der Task endet
//!    `NOT_VERIFIED`.
//! 4. **Leerlauf nach einem bestandenen Lauf** (ADR-043). In der Praxisprobe vom 28.12.2026 rief das
//!    Modell 182 von 365 Werkzeugen nur auf, um ein bekanntes Ergebnis noch einmal zu sehen, einmal
//!    57 `build` am Stück. Gezählt werden Antworten ohne neuen Lauf (`build` bestanden, gleicher
//!    `start`), bis eine Datei geändert, ein Lauf gezogen oder der Zug am Stop-Gate geprüft wird. Beim
//!    [`LEERLAUF_HINWEIS`]-ten Mal fragt die Antwort, was laut Auftrag noch fehlt; beim
//!    [`LEERLAUF_ENDE`]-ten prüft das Stop-Gate, als hätte das Modell den Zug beendet. Über Bestehen
//!    oder Scheitern entscheidet damit weiter nur das Stop-Gate.
//!
//! Alles steht als [`EREIGNIS_OHNE_LAUF`] im Event Store des Task der Sitzung. Es ist kein Nachweis:
//! Der Abschluss prüft weiter nur Prüf-Tasks und ihre Ziehungen (F-E4).

use proxy_sandbox::diagnose;
use proxy_sandbox::protokoll::Sha256Hex;
use proxy_sandbox::prueflauf::{self, Freigegeben, Kettenlauf};
use proxy_sandbox::pruefplan::{Abdeckung, Rezept};
use proxy_tasks::{Principal, TaskManager, TaskState};
use serde_json::{json, Value};

use crate::pruefung::{
    codestellen, lauf_text, Antwort, EREIGNIS_TOR, KEIN_NACHWEIS, MAX_DIAGNOSE_ZEILEN,
};

/// Ein Aufruf von `build` ohne neuen Lauf: `art` ([`ART_WIEDERHOLT`], [`ART_ABGELEHNT`]), `rezept`,
/// `dateistand`, `plan`, `zahl` (der wievielte dieser Art), `ende` (der Zug endet jetzt). Ein
/// Leerlauf trägt auch `leerlauf` (der wievielte in Folge) und `seit` (woran die Folge hängt). Gleiche
/// Starts ([`crate::start`]) stehen mit `ergebnis` `START` dabei.
pub const EREIGNIS_OHNE_LAUF: &str = "goose.build_ohne_lauf";
/// `art`: das gespeicherte Ergebnis zu denselben Dateien (`ergebnis`: `PASS` oder `FAIL`).
pub const ART_WIEDERHOLT: &str = "wiederholt";
/// `art`: es ist kein Lauf mehr möglich (`grund`).
pub const ART_ABGELEHNT: &str = "abgelehnt";
/// So oft darf `build` denselben Fehler zu unveränderten Dateien melden; beim letzten Mal endet der
/// Zug. Jede vom Modell geänderte Datei, auch eine außerhalb des Rezepts, beginnt neu.
pub const MAX_WIEDERHOLT: usize = 3;
/// Bei so vielen Ablehnungen ohne möglichen Lauf endet der Zug.
pub const MAX_ABGELEHNT: usize = 2;
/// Ab so vielen Aufrufen in Folge, die nichts Neues zeigen, fragt die Antwort nach dem, was fehlt.
/// Kleiner als [`LEERLAUF_ENDE`], damit der Hinweis vor dem Ende kommt.
pub const LEERLAUF_HINWEIS: usize = 2;
/// Bei so vielen prüft das Stop-Gate den Zug (ADR-044; bis dahin 6).
pub const LEERLAUF_ENDE: usize = 3;
const _: () = assert!(LEERLAUF_HINWEIS < LEERLAUF_ENDE);
/// Höchstens so viele geänderte Dateien nennt die Antwort.
const MAX_GENANNT: usize = 8;

/// Ein gescheiterter Lauf zu genau diesen Dateien, dessen Fehler ein neuer Lauf wiederholen würde.
pub(crate) struct AlterFehler {
    pub(crate) lauf: Kettenlauf,
    /// `unchanged since` (letzter Lauf des Rezepts) oder `the same as in` (ein früherer).
    pub(crate) wie: &'static str,
    /// `which failed` oder `whose tests failed`.
    pub(crate) was: &'static str,
    pub(crate) bericht: String,
}

/// Der letzte Lauf `name` ([`Rezept::laufname`]) aus dem Plan `sha` zum Dateistand `stand`, wenn er mit
/// Compiler-Fehlern scheiterte oder mit einem Test, der von selbst mit Exit ≠ 0 endete (AP 4.E-b).
pub(crate) fn alter_fehler(
    tm: &TaskManager,
    laeufe: &[Kettenlauf],
    sha: &Sha256Hex,
    rezept: &Rezept,
    name: &str,
    dateien: &[(String, Vec<u8>)],
    stand: &Sha256Hex,
) -> Option<AlterFehler> {
    let mut des_rezepts = laeufe
        .iter()
        .rev()
        .filter(|l| l.plan_sha256 == sha.as_str() && l.rezept == name);
    let letzter = des_rezepts.clone().next()?;
    let l = des_rezepts.find(|l| l.dateistand == stand.as_str())?;
    if l.task.state != TaskState::Failed {
        return None;
    }
    let (was, bericht) = match prueflauf::letzter_testlauf(tm, &l.task.id) {
        Some(t) if t.ende == "normal" && t.exit_code != 0 => {
            let ausgabe = rezept.echte_pfade(&t.ausgabe, dateien);
            (
                "whose tests failed",
                format!(
                    "\n{}.{}\n{}{}",
                    diagnose::test_kopf("The tests", t.exit_code, &t.ende, &ausgabe),
                    diagnose::absturz_hinweis(t.exit_code, &t.ende),
                    diagnose::fehlschlag_bericht(&ausgabe, MAX_DIAGNOSE_ZEILEN),
                    codestellen(rezept, dateien, &ausgabe, true)
                ),
            )
        }
        Some(_) => return None,
        None => {
            let ausgabe = prueflauf::letzte_ausgabe(tm, &l.task.id);
            diagnose::fingerabdruck(&diagnose::zerlegen(&ausgabe))?;
            let ausgabe = rezept.echte_pfade(&ausgabe, dateien);
            (
                "which failed",
                format!(
                    "\n{}{}",
                    diagnose::bericht(&ausgabe, MAX_DIAGNOSE_ZEILEN),
                    codestellen(rezept, dateien, &ausgabe, false)
                ),
            )
        }
    };
    Some(AlterFehler {
        lauf: l.clone(),
        wie: if l.task.id == letzter.task.id {
            "unchanged since"
        } else {
            "the same as in"
        },
        was,
        bericht,
    })
}

fn alle(tm: &TaskManager, task: &str) -> Result<Vec<Value>, String> {
    Ok(tm
        .store()
        .task_events(task)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|e| e.kind == EREIGNIS_OHNE_LAUF)
        .filter_map(|e| e.payload_value().ok())
        .collect())
}

/// Vom Modell geänderte Dateien, die dieses Rezept nicht liest oder (MA-03) nur liest und nicht
/// übersetzt, als Sätze (oder leer).
pub(crate) fn nicht_geprueft(
    tm: &TaskManager,
    task: &str,
    rezept: &Rezept,
) -> Result<String, String> {
    let geaendert = crate::aenderungen::geaenderte(tm, task)?;
    let mut aus = String::new();
    for (stufe, satz) in [
        (
            Abdeckung::Nicht,
            "You changed files that this recipe does not read, so no build of it can check them",
        ),
        (
            Abdeckung::NurGelesen,
            "This recipe reads these changed files but does not compile them",
        ),
    ] {
        let namen: Vec<&str> = geaendert
            .iter()
            .filter(|d| rezept.abdeckung(d, cfg!(windows)) == stufe)
            .map(String::as_str)
            .collect();
        if namen.is_empty() {
            continue;
        }
        let mehr = namen.len().saturating_sub(MAX_GENANNT);
        let liste = namen[..namen.len() - mehr].join(", ");
        aus.push_str(&format!(" {satz}: {liste}"));
        if mehr > 0 {
            aus.push_str(&format!(" and {mehr} more"));
        }
        aus.push('.');
    }
    Ok(aus)
}

/// Worum es bei einem Aufruf geht.
pub(crate) struct Lage<'a> {
    /// Task der Sitzung.
    pub(crate) task: &'a str,
    pub(crate) frei: &'a Freigegeben,
    pub(crate) rezept: &'a Rezept,
    /// MA-03: nur dieses Testprogramm (Name in der Kette).
    pub(crate) einzeln: Option<&'a str>,
    pub(crate) stand: &'a Sha256Hex,
    pub(crate) goose: &'a Value,
}

/// Woran eine Folge von Leerläufen hängt: Ändert sich etwas davon, beginnt sie neu.
fn seit(tm: &TaskManager, task: &str, frei: &Freigegeben) -> Result<Value, String> {
    let (laeufe, starts) = crate::start::gezogen(tm, frei)?;
    let tore = tm
        .store()
        .task_events(task)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|e| e.kind == EREIGNIS_TOR)
        .count();
    Ok(
        json!({ "aenderungen": crate::aenderungen::anzahl(tm, task)?, "laeufe": laeufe,
               "starts": starts, "tore": tore, "freigabe": frei.approval_id }),
    )
}

impl Lage<'_> {
    /// Hält einen Aufruf fest, der nichts Neues zeigt, und gibt den Satz dazu für das Modell zurück
    /// (leer, solange [`LEERLAUF_HINWEIS`] nicht erreicht ist).
    pub(crate) fn leerlauf(
        &self,
        tm: &mut TaskManager,
        ergebnis: &str,
        kind: &str,
    ) -> Result<String, String> {
        let bisher = alle(tm, self.task)?;
        let zahl = bisher
            .iter()
            .filter(|p| p["ergebnis"] == ergebnis && p["kind"] == kind)
            .count()
            + 1;
        let seit = seit(tm, self.task, self.frei)?;
        let folge = bisher.iter().filter(|p| p["seit"] == seit).count() + 1;
        let ende = folge >= LEERLAUF_ENDE;
        self.festhalten(
            tm,
            json!({ "art": ART_WIEDERHOLT, "ergebnis": ergebnis, "kind": kind, "zahl": zahl,
                    "leerlauf": folge, "seit": seit, "ende": ende }),
        )?;
        Ok(if folge < LEERLAUF_HINWEIS {
            String::new()
        } else {
            format!(
                "\nThis is call number {folge} in a row that shows nothing new.{}",
                if ende {
                    " The turn ends here, and the proxy makes the final check."
                } else {
                    " Do not call build or start again now. Read the task once more: if a file, a \
                     function or a case that it names is still missing, write it now. If nothing is \
                     missing, finish with a short answer."
                }
            )
        })
    }

    /// Name des Laufs ([`Rezept::laufname`]).
    pub(crate) fn name(&self) -> String {
        self.rezept.laufname(self.einzeln)
    }

    fn was(&self) -> String {
        let programm = self.einzeln.map(|p| self.rezept.echter_name(p));
        lauf_text(&self.rezept.name, programm.as_deref())
    }

    fn festhalten(&self, tm: &mut TaskManager, mut felder: Value) -> Result<(), String> {
        felder["rezept"] = json!(self.name());
        felder["dateistand"] = json!(self.stand.as_str());
        felder["plan"] = json!(self.frei.plan.sha256().as_str());
        felder["goose"] = self.goose.clone();
        tm.record_goose(self.task, EREIGNIS_OHNE_LAUF, felder, &Principal::System)
            .map(|_| ())
            .map_err(|e| format!("build call not recorded: {e}"))
    }

    /// Antwort zu einem bestandenen Lauf (`nachweis`: `<prüf-task>:<dateistand>`).
    pub(crate) fn bestanden(
        &self,
        tm: &mut TaskManager,
        nachweis: &str,
    ) -> Result<Antwort, String> {
        let kind = nachweis.split_once(':').map_or(nachweis, |(k, _)| k);
        let mut rest = nicht_geprueft(tm, self.task, self.rezept)?;
        rest.push_str(&crate::uebersetzt::hinweis(tm, kind));
        rest.push_str(&crate::testhinweis::hinweis(tm, kind));
        let leerlauf = self.leerlauf(tm, "PASS", kind)?;
        Ok(Antwort {
            text: format!(
                "PASS: {} has already passed with exactly these files. No new build was needed and \
                 no check run was used{}{leerlauf}",
                self.was(),
                if self.einzeln.is_some() {
                    format!(".\n{KEIN_NACHWEIS}")
                } else {
                    format!(
                        "; the recorded evidence still counts.{rest}\n\
                         If the task is done, finish now. Call build again only after changing a \
                         file that the recipe reads."
                    )
                }
            ),
            fehler: false,
        })
    }

    /// Antwort zu einem alten Fehler: beim [`MAX_WIEDERHOLT`]-ten Mal ohne Änderung endet der Zug.
    pub(crate) fn gescheitert(
        &self,
        tm: &mut TaskManager,
        alt: &AlterFehler,
    ) -> Result<Antwort, String> {
        let aenderungen = crate::aenderungen::anzahl(tm, self.task)?;
        let kind = alt.lauf.task.id.as_str();
        let zahl = alle(tm, self.task)?
            .iter()
            .filter(|p| {
                p["ergebnis"] == "FAIL" && p["kind"] == kind && p["aenderungen"] == aenderungen
            })
            .count()
            + 1;
        let ende = zahl >= MAX_WIEDERHOLT;
        let grund = format!(
            "build was called {zahl} times in a row for files that did not change since check run \
             {} of {}, {}",
            alt.lauf.k, alt.lauf.max_laeufe, alt.was
        );
        let rest = nicht_geprueft(tm, self.task, self.rezept)?;
        self.festhalten(
            tm,
            json!({ "art": ART_WIEDERHOLT, "ergebnis": "FAIL", "kind": kind, "zahl": zahl,
                    "aenderungen": aenderungen, "ende": ende, "grund": grund }),
        )?;
        let weiter = if ende {
            "The task ends now as NOT VERIFIED."
        } else if zahl + 1 == MAX_WIEDERHOLT {
            "Change a file that the recipe reads before you call build again. If you call it again \
             without a change, the task ends as NOT VERIFIED."
        } else {
            "Change a file that the recipe reads before you call build again."
        };
        Ok(Antwort {
            text: format!(
                "FAIL: the files of {} are {} check run {} of {}, {}. No new build was needed and no \
                 check run was used.{rest}{}\n{weiter}",
                self.was(), alt.wie, alt.lauf.k, alt.lauf.max_laeufe, alt.was, alt.bericht
            ),
            fehler: false,
        })
    }

    /// Kein Lauf mehr möglich (`grund`): beim [`MAX_ABGELEHNT`]-ten Mal endet der Zug. Gibt den Grund
    /// für die Antwort zurück.
    pub(crate) fn abgelehnt(&self, tm: &mut TaskManager, grund: &str) -> Result<String, String> {
        let plan = self.frei.plan.sha256();
        let zahl = alle(tm, self.task)?
            .iter()
            .filter(|p| p["art"] == ART_ABGELEHNT && p["plan"] == plan.as_str())
            .count()
            + 1;
        let ende = zahl >= MAX_ABGELEHNT;
        self.festhalten(
            tm,
            json!({ "art": ART_ABGELEHNT, "zahl": zahl, "ende": ende, "grund": grund }),
        )?;
        Ok(format!(
            "{grund}; {}",
            if ende {
                "the task ends now as NOT VERIFIED"
            } else {
                "say in a short answer what is done and what is still open, then finish. Another \
                 build call ends the task as NOT VERIFIED"
            }
        ))
    }
}

/// Ende des Zuges, das der letzte Aufruf ohne Lauf verlangt.
pub(crate) enum Zugende {
    /// Es geht nicht weiter: Grund und, bei einem alten Fehler, der Prüf-Task mit Dateistand.
    Ausweglos(String, Option<String>),
    /// Nur noch bekannte Ergebnisse: Das Stop-Gate entscheidet.
    Leerlauf,
}

pub(crate) fn ende(
    tm: &TaskManager,
    task: &str,
    frei: &Freigegeben,
) -> Result<Option<Zugende>, String> {
    let Some(p) = alle(tm, task)?
        .pop()
        .filter(|p| p["ende"] == true && p["plan"] == frei.plan.sha256().as_str())
    else {
        return Ok(None);
    };
    // In derselben Nachricht wie `build` kann eine Änderung stehen: dann beginnt es neu
    if !p["seit"].is_null() {
        return Ok((p["seit"] == seit(tm, task, frei)?).then_some(Zugende::Leerlauf));
    }
    if p["ergebnis"] == "FAIL" && p["aenderungen"] != crate::aenderungen::anzahl(tm, task)? {
        return Ok(None);
    }
    let beleg = p["kind"]
        .as_str()
        .zip(p["dateistand"].as_str())
        .map(|(k, s)| format!("{k}:{s}"));
    let grund = p["grund"].as_str().unwrap_or_default().to_owned();
    Ok(Some(Zugende::Ausweglos(grund, beleg)))
}
