//! Führt Spur und Event Store einer Aufgabe zu einem Lauf zusammen.
//!
//! Was beide kennen (Züge, Modellaufrufe, Entscheidungen, Auftrag), steht einmal darin: mit den
//! genaueren Zeiten der Spur und dem Verweis auf das Ereignis. Was nur einer kennt, obwohl es beide
//! kennen müssten, ist eine [`Luecke`]. Ergänzt oder geschätzt wird nichts.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::befunde::anzahl;
use crate::bestand::{Aufgabe, Bestand};
use crate::eintrag::{trace_id, Art, Eintrag, Kennzeichen, Status};
use crate::lesen::Spurdatei;
use crate::vorgang::{Quelle, Vorgang};

/// So weit dürfen Spur und Event Store beim selben Vorgang auseinanderliegen (verstellte Uhr).
const TOLERANZ_US: u64 = 5_000_000;

/// Ab dieser Abweichung zwischen monotoner Uhr und UTC gilt die Uhr als verstellt.
pub const UHR_AUFFAELLIG_US: u64 = 50_000;

/// Ein Prozess mit Spur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Prozess {
    pub prozess: String,
    pub datei: String,
    pub pid: u32,
    pub programm: String,
    pub version: String,
    pub befehl: String,
    pub os: String,
    pub beginn_us: i64,
    /// Letzter Eintrag; bei geordnetem Ende der Schluss.
    pub ende_us: i64,
    /// `unterbrochen`, wenn der Schluss fehlt.
    pub status: Status,
    pub eintraege: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Zeit in den Funktionen der Aufnahme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eigen_us: Option<u64>,
    /// UTC minus monotone Uhr am Ende.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uhr_abweichung_us: Option<i64>,
}

/// Etwas fehlt in den Aufzeichnungen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Luecke {
    pub art: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub belege: Vec<String>,
}

/// Eine Aufgabe mit allem, was dazu festgehalten ist.
#[derive(Debug, Clone, PartialEq)]
pub struct Lauf {
    pub trace: String,
    /// Hauptaufgabe.
    pub task: String,
    pub aufgaben: Vec<Aufgabe>,
    pub prozesse: Vec<Prozess>,
    /// Chronologisch.
    pub vorgaenge: Vec<Vorgang>,
    pub luecken: Vec<Luecke>,
}

/// Eltern und Kinder der Vorgänge eines Laufs.
pub struct Baum<'a> {
    pub vorgaenge: &'a [Vorgang],
    stelle: HashMap<&'a str, usize>,
    kinder: Vec<Vec<usize>>,
}

impl<'a> Baum<'a> {
    pub fn neu(vorgaenge: &'a [Vorgang]) -> Self {
        let stelle: HashMap<&str, usize> = vorgaenge
            .iter()
            .enumerate()
            .map(|(i, v)| (v.id.as_str(), i))
            .collect();
        let mut kinder = vec![Vec::new(); vorgaenge.len()];
        for (i, v) in vorgaenge.iter().enumerate() {
            if let Some(&e) = v.eltern.as_deref().and_then(|e| stelle.get(e)) {
                if e != i {
                    kinder[e].push(i);
                }
            }
        }
        Baum {
            vorgaenge,
            stelle,
            kinder,
        }
    }

    pub fn stelle(&self, id: &str) -> Option<usize> {
        self.stelle.get(id).copied()
    }

    pub fn kinder(&self, i: usize) -> &[usize] {
        self.kinder.get(i).map_or(&[], Vec::as_slice)
    }

    pub fn eltern(&self, i: usize) -> Option<usize> {
        let e = self.vorgaenge.get(i)?.eltern.as_deref()?;
        self.stelle(e).filter(|e| *e != i)
    }

    /// Von `i` bis zur Wurzel, ohne `i`.
    pub fn vorfahren(&self, i: usize) -> Vec<usize> {
        let mut aus = Vec::new();
        let mut n = i;
        while let Some(e) = self.eltern(n) {
            if aus.contains(&e) {
                break;
            }
            aus.push(e);
            n = e;
        }
        aus
    }
}

fn utc(datei: &Spurdatei, t_us: u64) -> i64 {
    datei.kopf.utc_us.saturating_add_unsigned(t_us)
}

fn aus_eintrag(d: &Spurdatei, e: &Eintrag) -> Vorgang {
    let id = |nr: u64| format!("{}-{nr}", d.kopf.prozess);
    let name = [e.modul.as_str(), e.funktion.as_str(), e.schritt.as_str()];
    let mut v = Vorgang::ereignis(id(e.nr), Quelle::Spur, name, utc(d, e.t_us));
    v.eltern = e.eltern.map(id);
    v.zweig = e.zweig.map(id);
    v.task.clone_from(&e.task);
    v.sitzung.clone_from(&e.sitzung);
    v.aufruf.clone_from(&e.aufruf);
    v.status = e.status;
    v.ein.clone_from(&e.ein);
    v.aus.clone_from(&e.aus);
    v.werte.clone_from(&e.werte);
    v.nv.clone_from(&e.nv);
    if let Some(dauer) = e.dauer_us {
        v.abschnitt = true;
        v.ende_us = Some(v.beginn_us);
        v.beginn_us = v.beginn_us.saturating_sub_unsigned(dauer);
        v.dauer_us = Some(dauer);
        v.dauer = Some(Kennzeichen::Gemessen);
    }
    v
}

/// Einträge einer Datei als Vorgänge: Beginn und Ende zu einem Abschnitt vereint.
fn aus_spur(d: &Spurdatei, luecken: &mut Vec<Luecke>) -> Vec<Vorgang> {
    let mut aus: Vec<Vorgang> = Vec::new();
    let mut offen: BTreeMap<u64, usize> = BTreeMap::new();
    let mut ohne_beginn = Vec::new();
    for e in &d.eintraege {
        match e.art {
            Art::Beginn => {
                let v = aus_eintrag(d, e).bis(None, Kennzeichen::Gemessen);
                offen.insert(e.nr, aus.len());
                aus.push(v);
            }
            Art::Punkt => aus.push(aus_eintrag(d, e)),
            Art::Ende => {
                let ende = aus_eintrag(d, e);
                match offen.remove(&e.nr).and_then(|i| aus.get_mut(i)) {
                    Some(v) => {
                        v.nv.retain(|n| n != "ende");
                        v.ende_us = ende.ende_us;
                        v.dauer_us = ende.dauer_us;
                        v.dauer = ende.dauer;
                        v.status = ende.status;
                        v.ein.extend(ende.ein);
                        v.aus.extend(ende.aus);
                        v.werte.extend(ende.werte);
                        v.nv.extend(ende.nv);
                        v.sitzung = v.sitzung.take().or(ende.sitzung);
                        v.aufruf = v.aufruf.take().or(ende.aufruf);
                    }
                    None => {
                        ohne_beginn.push(ende.id.clone());
                        aus.push(ende);
                    }
                }
            }
        }
    }
    if !ohne_beginn.is_empty() {
        luecken.push(Luecke {
            art: "beginn_fehlt",
            text: format!("{}: Ende ohne Beginn", d.name),
            belege: ohne_beginn,
        });
    }
    if !offen.is_empty() {
        luecken.push(Luecke {
            art: "ende_fehlt",
            text: format!(
                "{}: Abschnitte ohne Ende; der Prozess endete vorher",
                d.name
            ),
            belege: offen.values().map(|&i| aus[i].id.clone()).collect(),
        });
    }
    aus
}

fn prozess(d: &Spurdatei, luecken: &mut Vec<Luecke>) -> Prozess {
    let letzter = d.eintraege.iter().map(|e| e.t_us).max().unwrap_or(0);
    let s = d.schluss.as_ref();
    let mut luecke = |art, n: u64, text: String| {
        if n > 0 {
            luecken.push(Luecke {
                art,
                text: format!("{}: {text}", d.name),
                belege: Vec::new(),
            });
        }
    };
    luecke(
        "schluss_fehlt",
        u64::from(s.is_none()),
        "kein geordnetes Ende des Prozesses".into(),
    );
    luecke(
        "zeilen_fehlen",
        d.luecken,
        format!("{} Einträge fehlen", d.luecken),
    );
    luecke(
        "zeilen_unlesbar",
        d.unlesbar + u64::from(d.abgeschnitten),
        format!(
            "{} Zeilen unlesbar{}",
            d.unlesbar,
            if d.abgeschnitten {
                ", die letzte abgeschnitten"
            } else {
                ""
            }
        ),
    );
    if let Some(s) = s {
        luecke(
            "zeilen_verworfen",
            s.verworfen,
            format!("{} Einträge über der Obergrenze der Datei", s.verworfen),
        );
        luecke(
            "schreibfehler",
            s.schreibfehler,
            format!("{} Einträge nicht geschrieben", s.schreibfehler),
        );
    }
    let abweichung = s.map(|s| s.utc_us - utc(d, s.t_us));
    if let Some(a) = abweichung.filter(|a| a.unsigned_abs() > UHR_AUFFAELLIG_US) {
        luecke(
            "uhr_verstellt",
            1,
            format!("die Uhr des Rechners wich am Ende um {} ms ab", a / 1000),
        );
    }
    Prozess {
        prozess: d.kopf.prozess.clone(),
        datei: d.name.clone(),
        pid: d.kopf.pid,
        programm: d.kopf.programm.clone(),
        version: d.kopf.version.clone(),
        befehl: d.kopf.befehl.clone(),
        os: d.kopf.os.clone(),
        beginn_us: d.kopf.utc_us,
        ende_us: utc(d, s.map_or(letzter, |s| s.t_us)),
        status: s.map_or(Status::Unterbrochen, |s| s.status),
        eintraege: d.eintraege.len() as u64,
        bytes: s.map(|s| s.bytes),
        eigen_us: s.map(|s| s.eigen_us),
        uhr_abweichung_us: abweichung,
    }
}

/// Umfasst `v` (mit Toleranz für die Millisekunden des Event Store) den Zeitpunkt? Ohne Ende bis
/// `grenze`.
fn umfasst(v: &Vorgang, zeit: i64, grenze: i64) -> bool {
    let ende = v.ende_us.unwrap_or(grenze);
    v.beginn_us - 1_000 <= zeit && zeit <= ende.saturating_add(1_000)
}

struct Abgleich {
    spur: Vec<Vorgang>,
    /// Stellen in `spur`, die schon ein Gegenstück haben.
    vergeben: BTreeSet<usize>,
    /// Ende des Prozesses je Name (für Abschnitte ohne Ende).
    grenzen: HashMap<String, i64>,
}

impl Abgleich {
    fn grenze(&self, v: &Vorgang) -> i64 {
        let p = v.id.rsplit_once('-').map_or("", |(p, _)| p);
        self.grenzen.get(p).copied().unwrap_or(v.beginn_us)
    }

    /// Gegenstück eines Ereignisses in der Spur.
    fn partner(&self, e: &Vorgang) -> Option<usize> {
        let gleich = |v: &Vorgang| v.schritt == e.schritt && v.task == e.task;
        let frei = || {
            self.spur
                .iter()
                .enumerate()
                .filter(|(i, v)| !self.vergeben.contains(i) && gleich(v))
        };
        match e.schritt.as_str() {
            "zug" => frei()
                .find(|(_, v)| v.sitzung == e.sitzung && umfasst(v, e.beginn_us, self.grenze(v)))
                .map(|(i, _)| i),
            "modell.aufruf" => {
                let ende = e.ende_us?;
                frei()
                    .filter(|(_, v)| {
                        ["eingabe_tokens", "ausgabe_tokens"]
                            .iter()
                            .all(|f| v.zahl(f) == e.zahl(f))
                    })
                    .filter_map(|(i, v)| Some((v.ende_us?.abs_diff(ende), i)))
                    .filter(|(d, _)| *d <= TOLERANZ_US)
                    .min()
                    .map(|(_, i)| i)
            }
            "richtlinie.entscheidung" => frei()
                .find(|(_, v)| v.aufruf.is_some() && v.aufruf == e.aufruf)
                .map(|(i, _)| i),
            "eingang.auftrag" => {
                let sha = &e.ein.first()?.sha256;
                self.spur
                    .iter()
                    .position(|v| v.schritt == e.schritt && v.ein.iter().any(|x| x.sha256 == *sha))
            }
            "analyse.stufe" => frei()
                .find(|(_, v)| umfasst(v, e.beginn_us, self.grenze(v)))
                .map(|(i, _)| i),
            _ => None,
        }
    }

    /// Kleinster Abschnitt der Spur für `task`, der den Zeitpunkt umfasst.
    fn darueber(&self, task: Option<&str>, zeit: i64) -> Option<&Vorgang> {
        self.spur
            .iter()
            .filter(|v| {
                v.abschnitt
                    && (v.schritt == "zug" || v.schritt == "befehl")
                    && umfasst(v, zeit, self.grenze(v))
            })
            .filter(|v| v.schritt == "befehl" || v.task.as_deref() == task)
            .max_by_key(|v| (v.schritt == "zug", v.beginn_us))
    }

    /// Prüflauf der Spur zu einem Task des Event Store (`<Prüfauftrag>` oder `<Prüfauftrag>.test`).
    fn prueflauf(&self, task: &str) -> Option<&Vorgang> {
        let werkzeug = self.spur.iter().find(|v| {
            v.text("pruefauftrag").is_some_and(|p| {
                task.strip_prefix(p)
                    .is_some_and(|r| r.is_empty() || r.starts_with('.'))
            })
        })?;
        self.spur
            .iter()
            .find(|v| {
                v.schritt == "pruefung.lauf" && v.eltern.as_deref() == Some(werkzeug.id.as_str())
            })
            .or(Some(werkzeug))
    }
}

/// Ereignisse, die auch in der Spur stehen müssen, wenn sie zu dieser Zeit lief.
const IN_BEIDEN: [&str; 3] = ["zug", "modell.aufruf", "richtlinie.entscheidung"];

/// Baut den Lauf der Hauptaufgabe `haupttask`. `spur`: alle Dateien eines Ordners; fremde
/// Trace-IDs bleiben außen vor.
pub fn zusammenfuehren(
    bestand: &Bestand,
    spur: &[Spurdatei],
    haupttask: &str,
) -> Result<Lauf, String> {
    let haupttask = bestand.haupttask(haupttask)?.to_owned();
    let trace = trace_id(bestand.erster_hash(), &haupttask);
    let mut luecken = Vec::new();
    let mut prozesse = Vec::new();
    let mut a = Abgleich {
        spur: Vec::new(),
        vergeben: BTreeSet::new(),
        grenzen: HashMap::new(),
    };
    for d in spur.iter().filter(|d| d.kopf.trace == trace) {
        let p = prozess(d, &mut luecken);
        if a.grenzen.insert(p.prozess.clone(), p.ende_us).is_some() {
            return Err(format!("process {} appears twice in the trace", p.prozess));
        }
        prozesse.push(p);
        a.spur.extend(aus_spur(d, &mut luecken));
    }
    let mit_spur = |zeit: i64| {
        prozesse
            .iter()
            .any(|p| p.beginn_us <= zeit && zeit <= p.ende_us)
    };

    let mut rest: Vec<Vorgang> = Vec::new();
    let mut nicht_in_spur: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for e in bestand.vorgaenge(&haupttask) {
        match a.partner(&e) {
            Some(i) => {
                a.vergeben.insert(i);
                let v = &mut a.spur[i];
                v.beleg = Some(e.id);
                // Die Spur kennt nur das Urteil vor dem Werkzeug. Lehnte die Richtlinie danach noch
                // seinen Pfad ab (Lesewerkzeuge), steht das nur im Event Store.
                if e.schritt == "richtlinie.entscheidung" && e.status == Status::Abgelehnt {
                    v.status = e.status;
                    v.werte.remove("wirkung");
                }
                for (k, w) in e.werte {
                    v.werte.entry(k).or_insert(w);
                }
                v.nv.retain(|n| !v.werte.contains_key(n));
            }
            None => {
                // Ohne Aufruf des Modells prüft Proxy sich selbst; das steht nur im Event Store
                let eigen = e.schritt == "richtlinie.entscheidung" && e.aufruf.is_none();
                if let Some(art) = IN_BEIDEN.into_iter().find(|s| *s == e.schritt && !eigen) {
                    if mit_spur(e.beginn_us) && mit_spur(e.ende_us.unwrap_or(e.beginn_us)) {
                        nicht_in_spur.entry(art).or_default().push(e.id.clone());
                    }
                }
                rest.push(e);
            }
        }
    }
    for (art, belege) in nicht_in_spur {
        luecken.push(Luecke {
            art: "nicht_in_der_spur",
            text: format!(
                "{} im Event Store, aber nicht in der Spur: {art}",
                anzahl(belege.len(), "Ereignis steht", "Ereignisse stehen")
            ),
            belege,
        });
    }
    let nicht_im_store: Vec<String> = a
        .spur
        .iter()
        .enumerate()
        .filter(|(i, v)| {
            v.schritt == "modell.aufruf" && v.ende_us.is_some() && !a.vergeben.contains(i)
        })
        .map(|(_, v)| v.id.clone())
        .collect();
    if !nicht_im_store.is_empty() {
        luecken.push(Luecke {
            art: "nicht_im_event_store",
            text: format!(
                "{} in der Spur, aber nicht im Event Store",
                anzahl(
                    nicht_im_store.len(),
                    "Modellaufruf steht",
                    "Modellaufrufe stehen"
                )
            ),
            belege: nicht_im_store,
        });
    }

    // Eltern der übrigen Ereignisse
    let mut zuege: Vec<Vorgang> = rest
        .iter()
        .filter(|v| v.schritt == "zug")
        .cloned()
        .collect();
    // Ein Zug ohne Ende reicht höchstens bis zum nächsten Zug derselben Aufgabe
    for i in 0..zuege.len() {
        if zuege[i].ende_us.is_none() {
            let naechster = zuege[i + 1..].iter().find(|z| z.task == zuege[i].task);
            zuege[i].ende_us = naechster.map(|z| z.beginn_us - 1_001);
        }
    }
    let offen_bis = rest
        .iter()
        .map(|v| v.ende_us.unwrap_or(v.beginn_us))
        .max()
        .unwrap_or(0);
    for v in &mut rest {
        if v.eltern.is_some() || v.schritt == "zug" || v.wartet_auf_menschen() {
            continue;
        }
        let zeit = v.ende_us.unwrap_or(v.beginn_us);
        let task = v.task.clone().unwrap_or_default();
        let in_spur = a
            .prueflauf(&task)
            .or_else(|| a.darueber(Some(&task), zeit))
            .map(|e| e.id.clone());
        v.eltern = in_spur.or_else(|| {
            // Nach einem Neustart hat dieselbe Aufgabe einen neuen Zug: der letzte zählt
            let eigene = zuege
                .iter()
                .rfind(|z| z.task == v.task && umfasst(z, zeit, offen_bis));
            // Prüfläufe haben einen eigenen Task: nur zuordnen, wenn genau ein Zug lief
            let mut passend = zuege.iter().filter(|z| umfasst(z, zeit, offen_bis));
            let einziger = match (passend.next(), passend.next()) {
                (Some(z), None) => Some(z),
                _ => None,
            };
            eigene.or(einziger).map(|z| z.id.clone())
        });
    }

    let mut vorgaenge = a.spur;
    vorgaenge.extend(rest);
    vorgaenge.sort_by(|x, y| {
        // Bei gleichem Beginn der äußere Abschnitt zuerst
        (x.beginn_us, std::cmp::Reverse(x.dauer_us.unwrap_or(0)))
            .cmp(&(y.beginn_us, std::cmp::Reverse(y.dauer_us.unwrap_or(0))))
    });
    zweige(&mut vorgaenge);
    offene_im_store(&vorgaenge, &mut luecken);
    Ok(Lauf {
        trace,
        aufgaben: bestand.aufgaben(&haupttask),
        task: haupttask,
        prozesse,
        vorgaenge,
        luecken,
    })
}

/// Setzt den Ausführungszweig: der Zug, zu dem ein Vorgang gehört.
fn zweige(vorgaenge: &mut [Vorgang]) {
    let zweige: Vec<Option<String>> = {
        let baum = Baum::neu(vorgaenge);
        vorgaenge
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if v.schritt == "zug" {
                    return Some(v.id.clone());
                }
                v.zweig.clone().or_else(|| {
                    baum.vorfahren(i)
                        .into_iter()
                        .map(|e| &vorgaenge[e])
                        .find(|e| e.schritt == "zug")
                        .map(|z| z.id.clone())
                })
            })
            .collect()
    };
    for (v, z) in vorgaenge.iter_mut().zip(zweige) {
        v.zweig = z;
    }
}

/// Abschnitte, deren Ende im Event Store fehlt (Freigaben ausgenommen: die sind einfach offen).
fn offene_im_store(vorgaenge: &[Vorgang], luecken: &mut Vec<Luecke>) {
    let belege: Vec<String> = vorgaenge
        .iter()
        .filter(|v| {
            v.quelle == Quelle::EventStore
                && v.status == Status::Unterbrochen
                && v.schritt != "freigabe"
        })
        .map(|v| v.id.clone())
        .collect();
    if !belege.is_empty() {
        luecken.push(Luecke {
            art: "ende_fehlt",
            text: "Event Store: Abschnitte ohne Ende; das Programm endete vorher oder läuft noch"
                .into(),
            belege,
        });
    }
}
