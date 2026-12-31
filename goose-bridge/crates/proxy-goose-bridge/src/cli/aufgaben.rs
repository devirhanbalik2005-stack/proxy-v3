//! AP 4.I, I-V5: Befehle `aufgabe` und `arbeitsplan` für den Menschen (Logik in
//! [`crate::arbeitsplan`]). Dateien (Auftrag, Plan) liest `proxy_sandbox::ablage::geschuetzt_lesen`
//! (kein Link oder Reparse Point, nur für den eigenen Benutzer beschreibbar, Größe begrenzt,
//! UTF-8); ein Plan kommt nur aus einer Datei, nie aus einem Argument (Anführungszeichen unter
//! Windows). Entscheidungen brauchen `--von` und den Hash des zuletzt vorgelegten Plans.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use proxy_sandbox::protokoll::Sha256Hex;
use serde_json::{json, Map, Value};

use super::{ausgeben, lesend, mensch, noetig, optionen, profile_lesen, vorhandene_db, wert};
use crate::arbeitsplan::{self, Ablehnung, Art, MAX_AUFTRAG, MAX_GRUND, MAX_PLAN_DATEI};

pub(super) fn datei_lesen(pfad: &str, max: usize, option: &str) -> Result<String, String> {
    proxy_sandbox::ablage::geschuetzt_lesen(Path::new(pfad), u64::try_from(max).unwrap_or(u64::MAX))
        .map_err(|e| format!("--{option} {pfad:?}: {e}"))
}

pub(super) fn ablage_oeffnen(db: &Path) -> Result<proxy_sandbox::ablage::Ablage, String> {
    proxy_sandbox::ablage::oeffnen(db).map_err(|e| e.to_string())
}

/// `--von` ist für Entscheidungen über einen Arbeitsplan Pflicht (KI-5.4).
pub(super) fn von_pflicht(o: &[(&str, &str)]) -> Result<String, String> {
    mensch(Some(noetig(o, "von")?))
}

fn sha_pflicht<'a>(o: &[(&str, &'a str)]) -> Result<&'a str, String> {
    let sha = noetig(o, "sha256")?;
    Sha256Hex::neu(sha).map_err(|_| format!("--sha256 {sha:?}: 64 lowercase hex digits"))?;
    Ok(sha)
}

/// `aufgabe anlegen --db --task --titel --auftrag-datei [--projektordner [--arbeitsbereich]] [--von]`.
/// Mit `--projektordner` (Schritt 5) hält die Aufgabe ihr Projekt und dessen Dateien von jetzt fest,
/// mit `--arbeitsbereich` (Schritt 6) auch den Arbeitsordner, in dem es liegen muss, mit `--zugriff
/// laufwerk` (Schritt 6b) auch den Zugriff auf die Laufwerke.
pub(super) fn aufgabe_anlegen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(
        args,
        &[
            "db",
            "task",
            "titel",
            "auftrag-datei",
            "projektordner",
            "arbeitsbereich",
            "zugriff",
            "von",
        ],
    )?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let titel = noetig(&o, "titel")?;
    let von = mensch(wert(&o, "von"))?;
    let roh = datei_lesen(noetig(&o, "auftrag-datei")?, MAX_AUFTRAG, "auftrag-datei")?;
    let text = arbeitsplan::text_lesen(&roh, MAX_AUFTRAG, "--auftrag-datei")?;
    let mut projekt = wert(&o, "projektordner")
        .map(|p| crate::projekt::Projekt::oeffnen(Path::new(p)))
        .transpose()?;
    if let Some(a) = wert(&o, "arbeitsbereich") {
        let p = projekt.ok_or("--arbeitsbereich braucht --projektordner.")?;
        projekt = Some(p.im_arbeitsordner(Path::new(a))?);
    }
    match (wert(&o, "zugriff"), &mut projekt) {
        (None, _) => {}
        (Some(crate::projekt::ZUGRIFF_LAUFWERK), Some(p)) if p.arbeitsbereich.is_some() => {
            p.laufwerk = true;
        }
        (Some(crate::projekt::ZUGRIFF_LAUFWERK), _) => {
            return Err("--zugriff laufwerk braucht --arbeitsbereich.".into())
        }
        (Some(z), _) => return Err(format!("--zugriff {z}: möglich ist nur laufwerk.")),
    }
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let task = arbeitsplan::anlegen_im_projekt(tm, task_id, titel, &text, &von, projekt.as_ref())?;
    let a = arbeitsplan::auftrag(tm, task_id)?.ok_or("assignment not recorded")?;
    ausgeben(
        out,
        &json!({
            "task_id": task.id,
            "titel": task.title,
            "zustand": task.state.as_str(),
            "von": von,
            "auftrag": { "sha256": a.sha256, "zeichen": a.text.chars().count() },
            "naechster_schritt": "link a Goose session with `proxy-goose starten`, then run \
                                  `proxy-goose planen` without --auftrag (PLAN turn), or present \
                                  your own plan with `proxy-goose arbeitsplan vorlegen`; a task \
                                  no check plan can build: `proxy-goose aufgabe freigeben \
                                  --ohne-pruefplan`",
        }),
    )?;
    Ok(0)
}

/// Schalter ohne Wert (AP 4.K-a, F-K3): der Mensch verzichtet ausdrücklich auf den Prüfplan.
const OHNE_PRUEFPLAN: &str = "--ohne-pruefplan";

/// `aufgabe freigeben --db --task --sha256 --ohne-pruefplan --von` (AP 4.K-a, F-K3):
/// [`crate::ohne_pruefplan::freigeben`].
pub(super) fn aufgabe_freigeben(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let schalter = args.iter().filter(|a| *a == OHNE_PRUEFPLAN).count();
    let rest: Vec<String> = args
        .iter()
        .filter(|a| *a != OHNE_PRUEFPLAN)
        .cloned()
        .collect();
    let o = optionen(&rest, &["db", "task", "sha256", "von"])?;
    if schalter != 1 {
        return Err(
            "--ohne-pruefplan is required (once): this command starts a task without any check; \
             with a check plan use `plan vorlegen`, with steps `arbeitsplan vorlegen`"
                .into(),
        );
    }
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let sha = sha_pflicht(&o)?;
    let von = von_pflicht(&o)?;
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let id = crate::ohne_pruefplan::freigeben(tm, task_id, sha, &von)?;
    let task = tm.get(task_id).map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "auftrag_sha256": sha,
            "approval_id": id,
            "zustand": task.state.as_str(),
            "von": von,
            "ohne_pruefplan": true,
            "naechster_schritt": "link a Goose session with `proxy-goose starten`, then run \
                                  `proxy-goose zug` without --auftrag; end the task with \
                                  `proxy-goose aufgabe beenden` (it stays unverified)",
        }),
    )?;
    Ok(0)
}

/// `aufgabe beenden --db --task --von --grund` (AP 4.K-a, F-K3):
/// [`crate::ohne_pruefplan::beenden`].
pub(super) fn aufgabe_beenden(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "von", "grund"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let von = von_pflicht(&o)?;
    let grund = arbeitsplan::text_lesen(noetig(&o, "grund")?, MAX_GRUND, "--grund")?;
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    let start = crate::ohne_pruefplan::beenden(tm, task_id, &von, &grund)?;
    let task = tm.get(task_id).map_err(|e| e.to_string())?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "auftrag_sha256": start.assignment_sha256,
            "approval_id": start.approval_id,
            "zustand": task.state.as_str(),
            "von": von,
            "grund": grund,
        }),
    )?;
    Ok(0)
}

/// `aufgabe abbrechen --db --task --von --grund` (Schritt 5): [`arbeitsplan::abbrechen`].
pub(super) fn aufgabe_abbrechen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "von", "grund"])?;
    let db = vorhandene_db(&o)?;
    let von = von_pflicht(&o)?;
    let grund = arbeitsplan::text_lesen(noetig(&o, "grund")?, MAX_GRUND, "--grund")?;
    let mut ablage = ablage_oeffnen(&db)?;
    let task = arbeitsplan::abbrechen(ablage.tm(), noetig(&o, "task")?, &von, &grund)?;
    // ADR-049: Nichts aus der Arbeitskopie kommt mehr ins Projekt
    crate::shellkopie::aufraeumen(ablage.tm(), &task.id)?;
    ausgeben(
        out,
        &json!({
            "task_id": task.id,
            "zustand": task.state.as_str(),
            "von": von,
            "grund": grund,
        }),
    )?;
    Ok(0)
}

/// `kennzahlen --db --task` (nur lesen, AP 4.K-a)
pub(super) fn kennzahlen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    ausgeben(
        out,
        &crate::kennzahlen::kennzahlen(&tm, noetig(&o, "task")?)?,
    )?;
    Ok(0)
}

/// `aufgabe zeigen --db --task` (nur lesen)
pub(super) fn aufgabe_zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    ausgeben(out, &arbeitsplan::uebersicht(&tm, noetig(&o, "task")?)?)?;
    Ok(0)
}

/// `arbeitsplan zeigen --db --task` (nur lesen)
pub(super) fn arbeitsplan_zeigen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task"])?;
    let tm = lesend(&vorhandene_db(&o)?)?;
    ausgeben(out, &arbeitsplan::anzeige(&tm, noetig(&o, "task")?)?)?;
    Ok(0)
}

/// `arbeitsplan vorlegen --db --task --datei --profile [--von]`: ein Mensch legt einen eigenen
/// Plan vor (D-I8). Dieselben Prüfungen wie im PLAN-Zug: Task ohne Eltern-Task, in `CREATED`,
/// `ANALYZING` oder `PLANNING`, keine offene oder erteilte Freigabe; Rollen aus der Profildatei.
pub(super) fn arbeitsplan_vorlegen(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "datei", "profile", "von"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let von = mensch(wert(&o, "von"))?;
    let profile = profile_lesen(noetig(&o, "profile")?)?;
    let rollen: BTreeSet<String> = profile.routing().rollen.keys().cloned().collect();
    let roh = datei_lesen(noetig(&o, "datei")?, MAX_PLAN_DATEI, "datei")?;
    let roh = roh.strip_prefix('\u{FEFF}').unwrap_or(&roh);
    let plan: Value =
        serde_json::from_str(roh).map_err(|e| format!("--datei: not a JSON document: {e}"))?;
    let mut ablage = ablage_oeffnen(&db)?;
    let tm = ablage.tm();
    crate::zug::zustand_pruefen(tm, task_id, crate::zug::Zugart::Plan)?;
    let neu = match arbeitsplan::vorbereiten(tm, task_id, &plan, &rollen) {
        Ok(p) => p,
        Err(Ablehnung::Abgelehnt(g)) => return Err(g),
        Err(Ablehnung::Ungueltig(f)) => {
            let mut text = String::from("the work plan is invalid:");
            for z in arbeitsplan::zeilen(&f) {
                text.push_str("\n- ");
                text.push_str(&z);
            }
            if f.weitere > 0 {
                text.push_str(&format!("\n- ({} more errors)", f.weitere));
            }
            return Err(text);
        }
    };
    let mut angaben = Map::new();
    angaben.insert("quelle".into(), json!("mensch"));
    angaben.insert("von".into(), json!(von));
    arbeitsplan::vorlegen(tm, task_id, &neu, angaben, true)?;
    ausgeben(out, &arbeitsplan::anzeige(tm, task_id)?)?;
    Ok(0)
}

/// `arbeitsplan freigeben --db --task --sha256 --von`
pub(super) fn arbeitsplan_freigeben(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let sha = sha_pflicht(&o)?;
    let von = von_pflicht(&o)?;
    let mut ablage = ablage_oeffnen(&db)?;
    let (wp, a) = arbeitsplan::freigeben(ablage.tm(), task_id, sha, &von)?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": wp.sha256,
            "version": wp.version,
            "approval_id": a.id,
            "status": a.status.as_str(),
            "von": von,
            "schritte": wp.plan.gesamt(),
        }),
    )?;
    Ok(0)
}

/// `arbeitsplan ablehnen|zurueckziehen --db --task --sha256 --von [--grund]`
pub(super) fn arbeitsplan_zuruecknehmen(
    args: &[String],
    art: Art,
    out: &mut dyn Write,
) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "sha256", "von", "grund"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let sha = sha_pflicht(&o)?;
    let von = von_pflicht(&o)?;
    let grund = match wert(&o, "grund") {
        None => String::new(),
        Some(g) => arbeitsplan::text_lesen(g, MAX_GRUND, "--grund")?,
    };
    let mut ablage = ablage_oeffnen(&db)?;
    let z = arbeitsplan::zuruecknehmen(ablage.tm(), task_id, sha, &von, &grund, art)?;
    ausgeben(
        out,
        &json!({
            "task_id": task_id,
            "sha256": z.plan.sha256,
            "version": z.plan.version,
            "approval_id": z.freigabe.id,
            "status": z.freigabe.status.as_str(),
            "von": von,
            "grund": grund,
            "zustand": z.zustand.as_str(),
            "nachgeholt": z.nachgeholt,
        }),
    )?;
    Ok(0)
}

/// `arbeitsplan neu --db --task --von --grund` (AP 4.I, I-V7): ein Mensch verlangt eine neue
/// Version des Arbeitsplans ([`crate::planaenderung::aendern`]).
pub(super) fn arbeitsplan_neu(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let o = optionen(args, &["db", "task", "von", "grund"])?;
    let db = vorhandene_db(&o)?;
    let task_id = noetig(&o, "task")?;
    let von = von_pflicht(&o)?;
    let grund = arbeitsplan::text_lesen(noetig(&o, "grund")?, MAX_GRUND, "--grund")?;
    let mut ablage = ablage_oeffnen(&db)?;
    let a = crate::planaenderung::aendern(
        ablage.tm(),
        task_id,
        &crate::planaenderung::Quelle::Mensch { von: von.clone() },
        &grund,
    )?;
    let mut aus = crate::planaenderung::als_json(task_id, &a);
    aus["von"] = json!(von);
    aus["grund"] = json!(grund);
    ausgeben(out, &aus)?;
    Ok(0)
}
