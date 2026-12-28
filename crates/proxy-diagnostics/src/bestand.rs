//! Event Store als Quelle der Auswertung (nur lesend). Aus jedem Ereignis kommen nur benannte
//! technische Felder heraus; Texte darin (Auftrag, Begründungen, Compilermeldungen) nie, auch nicht
//! gekürzt. Wer sie braucht, verlangt sie ausdrücklich ([`Bestand::inhalte`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use proxy_store::{Event, Store};
use serde::Serialize;
use serde_json::Value;

use crate::eintrag::{kennung, Kennzeichen, Status, Verweis, Wert};
use crate::vorgang::{Quelle, Vorgang};

/// Hash des ersten Ereignisses (Grundlage der Trace-ID).
pub fn erster_hash(store: &Store) -> Result<String, String> {
    store
        .conn()
        .query_row("SELECT hash FROM events ORDER BY seq LIMIT 1", [], |r| {
            r.get(0)
        })
        .map_err(|e| format!("event store: {e}"))
}

/// Eine Aufgabe oder Unteraufgabe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Aufgabe {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eltern: Option<String>,
    pub angelegt_us: i64,
    /// Letzter festgehaltener Zustand.
    pub zustand: String,
    pub zustand_seit_us: i64,
}

/// Ein Modellaufruf, wie ihn der Event Store kennt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aufruf {
    pub seq: i64,
    pub task: String,
    pub ende_us: i64,
    pub eingabe_tokens: Option<u64>,
    pub ausgabe_tokens: Option<u64>,
}

/// Texte aus dem Event Store; nur auf ausdrücklichen Wunsch und nie in der technischen Ausgabe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inhalt {
    pub id: String,
    pub zeit_us: i64,
    pub task: Option<String>,
    pub art: &'static str,
    pub text: String,
}

/// Alle Ereignisse eines Event Store.
pub struct Bestand {
    erster_hash: String,
    ereignisse: Vec<(Event, Value)>,
    aufgaben: BTreeMap<String, Aufgabe>,
}

fn us(e: &Event) -> i64 {
    e.ts_ms.saturating_mul(1000)
}

fn id(e: &Event) -> String {
    format!("es-{}", e.seq)
}

fn verweis(art: &str, sha: &Value, zeichen: &Value) -> Option<Verweis> {
    Some(Verweis {
        art: art.to_owned(),
        id: None,
        sha256: kennung(sha.as_str()?),
        zeichen: zeichen.as_u64()?,
        abgelegt: None,
    })
}

/// Warum das Stop-Gate nicht bestand, als feste Bezeichnung; der Wortlaut kann Dateinamen und
/// Compilermeldungen enthalten.
fn gate_grund(text: &str) -> &'static str {
    for (muster, name) in [
        ("kontext_erschoepft", "kontext_erschoepft"),
        ("no file was changed", "keine_datei_geaendert"),
        ("verbraucht", "prueflaeufe_verbraucht"),
        ("check runs are used", "prueflaeufe_verbraucht"),
        ("check runs of this step are used", "prueflaeufe_verbraucht"),
        ("the same errors came back", "gleiche_fehler_wiederholt"),
        ("in a row without a new build", "ohne_neuen_prueflauf"),
        ("are unchanged since", "seit_prueflauf_unveraendert"),
        ("no usable check plan", "kein_pruefplan"),
        ("belongs to another working directory", "anderer_ordner"),
        ("no build is possible", "kein_bau_moeglich"),
        ("cannot be built", "dateien_nicht_baubar"),
        ("did not complete", "prueflauf_unvollstaendig"),
    ] {
        if text.contains(muster) {
            return name;
        }
    }
    "anderer_grund"
}

/// Art eines Modellfehlers nach dem festen Anfang seiner Meldung (Namen wie in der Spur,
/// `ProviderError::telemetry_type`); der Rest kann Text des Servers sein.
fn fehlerart(text: &str) -> &'static str {
    for (anfang, name) in [
        ("Network error", "network"),
        ("Server error", "server"),
        ("Context length exceeded", "context_length"),
        ("Request failed", "request"),
        ("Rate limit exceeded", "rate_limit"),
        ("Authentication error", "auth"),
        ("Endpoint not found", "endpoint_not_found"),
        ("Execution error", "execution"),
        ("Usage data error", "usage"),
        ("Invalid value", "invalid_value"),
    ] {
        if text.starts_with(anfang) {
            return name;
        }
    }
    "anderer_fehler"
}

impl Bestand {
    pub fn lesen(store: &Store) -> Result<Bestand, String> {
        let erster_hash = erster_hash(store)?;
        let mut ereignisse = Vec::new();
        let mut aufgaben: BTreeMap<String, Aufgabe> = BTreeMap::new();
        for e in store.events().map_err(|e| format!("event store: {e}"))? {
            let p = e
                .payload_value()
                .map_err(|x| format!("event store: event {}: {x}", e.seq))?;
            if let Some(t) = &e.task_id {
                match e.kind.as_str() {
                    "task.created" => {
                        aufgaben.insert(
                            t.clone(),
                            Aufgabe {
                                id: t.clone(),
                                eltern: p["parent_id"].as_str().map(str::to_owned),
                                angelegt_us: us(&e),
                                zustand: "CREATED".into(),
                                zustand_seit_us: us(&e),
                            },
                        );
                    }
                    "task.transition" => {
                        if let (Some(a), Some(z)) = (aufgaben.get_mut(t), p["to"].as_str()) {
                            a.zustand = kennung(z);
                            a.zustand_seit_us = us(&e);
                        }
                    }
                    _ => {}
                }
            }
            ereignisse.push((e, p));
        }
        Ok(Bestand {
            erster_hash,
            ereignisse,
            aufgaben,
        })
    }

    pub fn erster_hash(&self) -> &str {
        &self.erster_hash
    }

    /// Hauptaufgabe zu `task` (Wurzel über `parent_id`).
    pub fn haupttask(&self, task: &str) -> Result<&str, String> {
        let mut a = self
            .aufgaben
            .get(task)
            .ok_or_else(|| format!("task {task:?} not found"))?;
        let mut gesehen = BTreeSet::new();
        while let Some(e) = &a.eltern {
            if !gesehen.insert(&a.id) {
                return Err(format!("task {task:?}: parents form a circle"));
            }
            a = self
                .aufgaben
                .get(e)
                .ok_or_else(|| format!("task {e:?} not found"))?;
        }
        Ok(&a.id)
    }

    /// Hauptaufgaben, an denen ein Modell gearbeitet hat, in der Reihenfolge ihres ersten Zuges.
    pub fn haupttasks_mit_zuegen(&self) -> Vec<String> {
        let mut aus: Vec<String> = Vec::new();
        for (e, _) in &self.ereignisse {
            if e.kind != "goose.zug" {
                continue;
            }
            if let Some(h) = e.task_id.as_deref().and_then(|t| self.haupttask(t).ok()) {
                if !aus.iter().any(|x| x == h) {
                    aus.push(h.to_owned());
                }
            }
        }
        aus
    }

    /// Die Aufgabe mit allen Unteraufgaben.
    pub fn aufgaben(&self, haupttask: &str) -> Vec<Aufgabe> {
        let mut aus: Vec<Aufgabe> = self
            .aufgaben
            .values()
            .filter(|a| self.haupttask(&a.id).is_ok_and(|h| h == haupttask))
            .cloned()
            .collect();
        aus.sort_by(|a, b| (a.angelegt_us, &a.id).cmp(&(b.angelegt_us, &b.id)));
        aus
    }

    /// Alle Modellaufrufe mit Antwort, nach ihrem Ende geordnet (für das Serverlog).
    pub fn modellaufrufe(&self) -> Vec<Aufruf> {
        self.ereignisse
            .iter()
            .filter(|(e, p)| e.kind == "goose.modell_aufruf" && p["ergebnis"] == "ok")
            .map(|(e, p)| Aufruf {
                seq: e.seq,
                task: e.task_id.clone().unwrap_or_default(),
                ende_us: us(e),
                eingabe_tokens: p["eingabe_tokens"].as_u64(),
                ausgabe_tokens: p["ausgabe_tokens"].as_u64(),
            })
            .collect()
    }

    fn von<'a>(
        &'a self,
        tasks: &'a BTreeSet<&'a str>,
    ) -> impl Iterator<Item = &'a (Event, Value)> + 'a {
        self.ereignisse
            .iter()
            .filter(move |(e, _)| e.task_id.as_deref().is_some_and(|t| tasks.contains(t)))
    }

    /// Texte zu einer Aufgabe: Auftrag, Begründungen, Meldungen und Ausgaben der Prüfläufe.
    pub fn inhalte(&self, haupttask: &str) -> Vec<Inhalt> {
        let aufgaben = self.aufgaben(haupttask);
        let tasks: BTreeSet<&str> = aufgaben.iter().map(|a| a.id.as_str()).collect();
        let mut aus = Vec::new();
        for (e, p) in self.von(&tasks) {
            let (art, text) = match e.kind.as_str() {
                "goose.auftrag" => ("Auftrag", p["text"].as_str().map(str::to_owned)),
                "task.transition" => (
                    "Begründung des Zustandswechsels",
                    p["input"]["reason"].as_str().map(str::to_owned),
                ),
                "goose.modell_aufruf" => (
                    "Fehlermeldung des Modellaufrufs",
                    p["fehler"].as_str().map(str::to_owned),
                ),
                "goose.stop_gate" => {
                    let mut t: Vec<&str> = p["grund"].as_str().into_iter().collect();
                    t.extend(
                        p["diagnosen"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str),
                    );
                    ("Stop-Gate", (!t.is_empty()).then(|| t.join("\n")))
                }
                "sandbox.kette_ausgabe" => (
                    "Ausgabe eines Bauschritts (Auszug)",
                    p["ausgabe_auszug"].as_str().map(str::to_owned),
                ),
                "sandbox.test_ausgabe" => (
                    "Ausgabe der Tests (Auszug)",
                    p["ausgabe_auszug"].as_str().map(str::to_owned),
                ),
                _ => continue,
            };
            if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                aus.push(Inhalt {
                    id: id(e),
                    zeit_us: us(e),
                    task: e.task_id.clone(),
                    art,
                    text,
                });
            }
        }
        aus
    }

    /// Alle Ereignisse der Aufgabe als Vorgänge, chronologisch; Zugehörigkeit nur, wo sie feststeht.
    pub fn vorgaenge(&self, haupttask: &str) -> Vec<Vorgang> {
        let aufgaben = self.aufgaben(haupttask);
        let tasks: BTreeSet<&str> = aufgaben.iter().map(|a| a.id.as_str()).collect();
        let mut u = Umwandlung::default();
        for (e, p) in self.von(&tasks) {
            u.dazu(e, p);
        }
        u.aus
    }
}

/// Offene Paare (Beginn und Ende stehen in getrennten Ereignissen).
#[derive(Default)]
struct Umwandlung {
    aus: Vec<Vorgang>,
    /// (Task, Sitzung) des offenen Zuges.
    zuege: HashMap<(String, String), usize>,
    ketten: HashMap<String, usize>,
    auftraege: HashMap<String, usize>,
    freigaben: HashMap<i64, usize>,
    /// Entscheidungen zu demselben Werkzeugaufruf.
    entscheidungen: HashMap<String, usize>,
    /// Ordner des eigenen Projekts (`goose.projekt`), in Teilen.
    projekt: Option<Vec<String>>,
}

/// Teile eines Pfades, gleich welcher Trenner.
fn teile(pfad: &str) -> Vec<String> {
    pfad.split(['/', '\\'])
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Ordner der Datei `pfad`, relativ zu `projekt`, mit `/`; `.` ist das Projekt selbst.
fn ordner_im_projekt(projekt: &[String], pfad: &str) -> String {
    let t = teile(pfad);
    // Windows unterscheidet Groß- und Kleinschreibung nicht; hier geht es nur um die Anzeige
    let darin = t.len() >= projekt.len()
        && t.iter()
            .zip(projekt)
            .all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    if !darin {
        return "außerhalb des Projekts".to_owned();
    }
    let rest = &t[projekt.len()..];
    match rest.split_last() {
        Some((_, ordner)) if !ordner.is_empty() => anzeigbar(&ordner.join("/")),
        _ => ".".to_owned(),
    }
}

/// Text für die Anzeige: ohne Steuerzeichen, höchstens 120 Zeichen.
fn anzeigbar(t: &str) -> String {
    let kurz: String = t.chars().filter(|c| !c.is_control()).take(120).collect();
    if kurz.len() < t.len() {
        format!("{kurz}…")
    } else {
        kurz
    }
}

/// Ein Text, der als Wert unverändert bleibt: feste Worte oder ein Ordner nach [`anzeigbar`].
fn name(t: &str) -> Wert {
    Wert::Name(t.to_owned())
}

/// Warum die Richtlinie abgelehnt hat, in festen Worten: der Name der Regel oder die Art der Sperre.
/// Der Wortlaut des Grundes kann Pfade enthalten und kommt deshalb nicht vor.
pub fn ablehnungsgrund(grund: &str) -> String {
    // Sperren eigener Projekte (`goose-bridge`, `startwirkung.rs` und `bereiche.rs`): Der Name sagt schon alles
    const EIGENE: [(&str, &str); 10] = [
        (
            "version control data is locked",
            "geschützte Versionsverwaltung",
        ),
        ("this file can start programs", "Datei mit Startwirkung"),
        ("an existing script", "vorhandenes Skript"),
        (
            "writing only inside the project",
            "Schreiben nur im Projekt",
        ),
        ("passwords, keys and browser", "Zugangsdaten"),
        ("this area is locked", "gesperrter Ordner"),
        ("files are changed only on the drive", "hier nur Lesen"),
        (
            "this place is not on a local drive",
            "kein lokales Laufwerk",
        ),
        ("this path cannot be shown", "Pfad nicht sicher anzeigbar"),
        ("the user declined writing", "von Ihnen abgelehnt"),
    ];
    const SPERREN: [(&str, &str); 11] = [
        ("path goes through a link", "Link im Pfad"),
        (" is spelled differently on disk", "andere Schreibweise"),
        (
            "file has more than one hard link",
            "zweiter Verweis auf die Datei",
        ),
        ("agents never get admin", "Verwaltung"),
        ("Goose-Werkzeug", "Werkzeug von Goose"),
        ("read_image", "Bild aus dem Netz"),
        ("phase PLAN has ended", "Planung ist beendet"),
        (
            "proxy_plan__submit_plan only in phase PLAN",
            "Planung ist beendet",
        ),
        ("phase PLAN", "Planung ist nur lesend"),
        ("proxy_plan__", "Planung ist nur lesend"),
        ("a strand works only inside", "außerhalb der Arbeitskopie"),
    ];
    for vorn in ["Deny by rule(s) ", "RequireApproval by rule(s) "] {
        if let Some(namen) = grund.strip_prefix(vorn) {
            let namen: Vec<String> = namen.split(", ").map(kennung).collect();
            return format!("Regel {}", namen.join(", "));
        }
    }
    if grund.starts_with("no rule allows") {
        return "keine Regel erlaubt es".to_owned();
    }
    if let Some(rest) = grund.strip_prefix("invariant: ") {
        if let Some((_, w)) = EIGENE.iter().find(|(m, _)| rest.starts_with(m)) {
            return (*w).to_owned();
        }
        let was = SPERREN.iter().find(|(muster, _)| rest.contains(muster));
        return format!("feste Sperre: {}", was.map_or("Richtlinie", |(_, w)| w));
    }
    if grund.starts_with("approval needed: ") {
        return "Ihre Zustimmung fehlte noch".to_owned();
    }
    if grund.starts_with("path") || grund.contains("not allowed") {
        return "unzulässiger Pfad".to_owned();
    }
    "anderer Grund".to_owned()
}

impl Umwandlung {
    fn neu(&mut self, e: &Event, name: [&str; 3]) -> usize {
        let mut v = Vorgang::ereignis(id(e), Quelle::EventStore, name, us(e));
        v.task = e.task_id.as_deref().map(kennung);
        self.aus.push(v);
        self.aus.len() - 1
    }

    fn setzen(&mut self, i: usize, f: impl FnOnce(Vorgang) -> Vorgang) {
        if let Some(v) = self.aus.get_mut(i) {
            let leer = Vorgang::ereignis(String::new(), Quelle::EventStore, [""; 3], 0);
            *v = f(std::mem::replace(v, leer));
        }
    }

    fn dazu(&mut self, e: &Event, p: &Value) {
        let text = |f: &str| p[f].as_str().unwrap_or("-").to_owned();
        let task = e.task_id.clone().unwrap_or_default();
        match e.kind.as_str() {
            "task.created" => {
                self.neu(e, ["proxy-tasks", "create", "aufgabe.angelegt"]);
            }
            "task.transition" => {
                let nach = text("to");
                let i = self.neu(e, ["proxy-tasks", "transition", "aufgabe.zustand"]);
                self.setzen(i, |v| {
                    v.wert("von", text("from").as_str())
                        .wert("zustand", nach.as_str())
                });
            }
            "goose.auftrag" => {
                let i = self.neu(e, ["ablauf", "auftrag", "eingang.auftrag"]);
                self.setzen(i, |mut v| {
                    v.ein
                        .extend(verweis("auftrag", &p["sha256"], &p["zeichen"]));
                    v
                });
            }
            // Goose lehnt es ab, bevor die Richtlinie gefragt wird
            "goose.werkzeug_nicht_angeboten" => {
                let i = self.neu(e, ["goose", "-", "werkzeug.nicht_angeboten"]);
                self.setzen(i, |mut v| {
                    v.sitzung = p["goose"]["session_id"].as_str().map(kennung);
                    v.aufruf = p["goose"]["tool_request_id"].as_str().map(kennung);
                    v.status = Status::Abgelehnt;
                    v.wert("werkzeug", kennung(&text("werkzeug")).as_str())
                        .wert("regel", name("feste Sperre: Werkzeug nicht angeboten"))
                });
            }
            "goose.projekt" => {
                self.projekt = p["ordner"].as_str().map(teile);
                self.neu(e, ["goose-bridge", "-", "ereignis.goose.projekt"]);
            }
            // Zeitpunkt der Antwort; gefragt wurde `dauer_ms` vorher
            "goose.rueckfrage" => {
                let i = self.neu(e, ["ablauf", "auftrag", "rueckfrage"]);
                let ms = p["dauer_ms"].as_u64();
                self.setzen(i, |mut v| {
                    let ende = v.beginn_us;
                    v.beginn_us =
                        ende.saturating_sub_unsigned(ms.unwrap_or(0).saturating_mul(1000));
                    v.bis(Some(ende), Kennzeichen::Gemessen)
                        .wert("frage", kennung(&text("frage")).as_str())
                        .wert("antwort", kennung(&text("antwort")).as_str())
                });
            }
            "approval.requested" => {
                let i = self.neu(e, ["proxy-tasks", "decide", "freigabe"]);
                // `arbeitsplan:<hash>`, `pruefplan:<hash>`; Freigaben des Brokers sind JSON
                let art = p["subject"].as_str().map(|s| match s.split_once(':') {
                    Some((a, _)) if !s.starts_with('{') => a.to_owned(),
                    _ => "broker".to_owned(),
                });
                self.setzen(i, |v| {
                    v.bis(None, Kennzeichen::Abgeleitet)
                        .wert_oder_nv("freigabe_art", art.as_deref())
                });
                if let Some(n) = p["approval_id"].as_i64() {
                    self.freigaben.insert(n, i);
                }
            }
            "approval.decided" => {
                let offen = p["approval_id"]
                    .as_i64()
                    .and_then(|n| self.freigaben.remove(&n));
                if let Some(i) = offen {
                    let erteilt = p["granted"] == true;
                    let mensch = p["by"]["type"] == "user";
                    self.setzen(i, |mut v| {
                        v.nv.retain(|n| n != "ende");
                        let mut v = v.bis(Some(us(e)), Kennzeichen::Abgeleitet);
                        v.status = if erteilt {
                            Status::Ok
                        } else {
                            Status::Abgelehnt
                        };
                        v.wert("mensch", mensch)
                    });
                }
            }
            "goose.routing" => {
                let i = self.neu(e, ["modell", "waehlen", "analyse.stufe"]);
                self.setzen(i, |v| {
                    ["stufe", "profil", "server", "herkunft"]
                        .into_iter()
                        .fold(v, |v, f| v.wert(f, text(f).as_str()))
                });
            }
            "goose.zug" => self.zug(e, p, task),
            "goose.modell_aufruf" => self.modellaufruf(e, p),
            "goose.kontext" => {
                let i = self.neu(e, ["kontext", "schichten", "kontext.schichten"]);
                let leer = Vec::new();
                let schichten = p["schichten"].as_array().unwrap_or(&leer);
                self.setzen(i, |mut v| {
                    v.sitzung = p["session_id"].as_str().map(kennung);
                    for s in schichten {
                        let art = format!("schicht:{}", s["art"].as_str().unwrap_or("-"));
                        v.ein
                            .extend(verweis(&kennung(&art), &s["sha256"], &s["zeichen"]));
                    }
                    v.aus
                        .extend(verweis("kontext", &p["sha256"], &p["zeichen"]));
                    let gekuerzt = schichten.iter().filter(|s| s["gekuerzt"] == true).count();
                    v.wert("anlass", text("anlass").as_str())
                        .wert("schichten", schichten.len())
                        .wert("gekuerzt", gekuerzt)
                        .wert_oder_nv("budget_tokens", p["budget"].as_u64())
                });
            }
            "goose.verdichtung" => {
                let i = self.neu(e, ["kontext", "verdichtung", "kontext.verdichtung"]);
                let z = &p["zusammenfassung"];
                self.setzen(i, |mut v| {
                    v.sitzung = p["session_id"].as_str().map(kennung);
                    v.aus
                        .extend(verweis("zusammenfassung", &z["sha256"], &z["zeichen"]));
                    v.wert_oder_nv("verdichtung_nr", p["nr"].as_u64())
                });
            }
            "goose.stop_gate" => {
                let ergebnis = text("ergebnis");
                let i = self.neu(e, ["stopgate", "pruefen", "aufgabe.stop_gate"]);
                self.setzen(i, |mut v| {
                    v.sitzung = p["goose"]["session_id"].as_str().map(kennung);
                    // Ein Nein ist ein Ergebnis des Stop-Gate, kein Fehler darin
                    v.status = match ergebnis.as_str() {
                        "PASS" => Status::Ok,
                        _ => Status::Abgelehnt,
                    };
                    let grund = p["grund"].as_str().map(gate_grund);
                    let nachweise = p["nachweise"].as_array().map_or(0, Vec::len);
                    let v = v
                        .wert("ergebnis", ergebnis.as_str())
                        .wert("nachweise", nachweise);
                    match grund {
                        Some(g) => v.wert("grund", g),
                        None => v,
                    }
                });
            }
            "policy.decision" => self.entscheidung(e, p),
            "sandbox.kette_begonnen" => {
                let i = self.neu(e, ["proxy-sandbox", "kette", "build.kette"]);
                self.setzen(i, |v| {
                    v.bis(None, Kennzeichen::Abgeleitet)
                        .wert("quellen", p["quellen"].as_array().map_or(0, Vec::len))
                });
                self.ketten.insert(text("kette_id"), i);
            }
            "sandbox.kette_beendet" | "sandbox.kette_abgebrochen" => {
                if let Some(i) = self.ketten.remove(&text("kette_id")) {
                    let abgebrochen = e.kind == "sandbox.kette_abgebrochen";
                    self.setzen(i, |mut v| {
                        v.nv.retain(|n| n != "ende");
                        let mut v = v.bis(Some(us(e)), Kennzeichen::Abgeleitet);
                        v.status = match (abgebrochen, p["erfolg"] == true) {
                            (true, _) => Status::Abgebrochen,
                            (false, true) => Status::Ok,
                            (false, false) => Status::Fehler,
                        };
                        v
                    });
                }
            }
            "sandbox.angefordert" => {
                let i = self.neu(e, ["proxy-sandbox", "broker", "broker.auftrag"]);
                let kette = p["kette_id"]
                    .as_str()
                    .and_then(|k| self.ketten.get(k))
                    .and_then(|&k| self.aus.get(k))
                    .map(|k| k.id.clone());
                self.setzen(i, |mut v| {
                    v.eltern = kette;
                    let v = v
                        .bis(None, Kennzeichen::Abgeleitet)
                        .wert("programm", text("programm").as_str());
                    // Testlauf: kein Schritt einer Kette
                    v.wert("rolle_auftrag", p["rolle"].as_str().unwrap_or("test"))
                });
                self.auftraege.insert(text("job_id"), i);
            }
            "sandbox.gestartet" => {
                if let Some(&i) = self.auftraege.get(&text("job_id")) {
                    self.setzen(i, |v| {
                        let start = u64::try_from(us(e) - v.beginn_us).ok();
                        v.wert_oder_nv("start_us", start)
                    });
                }
            }
            "sandbox.nicht_gestartet" => {
                if let Some(i) = self.auftraege.remove(&text("job_id")) {
                    self.setzen(i, |mut v| {
                        v.nv.retain(|n| n != "ende");
                        let mut v = v.bis(Some(us(e)), Kennzeichen::Abgeleitet);
                        v.status = Status::Fehler;
                        v
                    });
                }
            }
            "sandbox.beendet" => {
                if let Some(i) = self.auftraege.remove(&text("job_id")) {
                    self.setzen(i, |v| auftrag_beendet(v, e, p));
                }
            }
            // Nur die Form: Name des Ereignisses und Zeitpunkt
            art => {
                let modul = match art.split('.').next().unwrap_or("-") {
                    "sandbox" => "proxy-sandbox",
                    "approval" | "task" | "arbeitsplan" | "pruefplan" => "proxy-tasks",
                    "policy" => "proxy-policy",
                    _ => "goose-bridge",
                };
                // Prüfsummen der Journalkette stehen nach jedem Auftrag, sie sind kein Schritt
                if art != "sandbox.anker" {
                    let name = format!("ereignis.{}", kennung(art));
                    self.neu(e, [modul, "-", &name]);
                }
            }
        }
    }

    fn zug(&mut self, e: &Event, p: &Value, task: String) {
        let sitzung = p["session_id"].as_str().unwrap_or("-").to_owned();
        let schluessel = (task, sitzung.clone());
        if p["phase"] == "beginn" {
            let i = self.neu(e, ["zug", "goose_zug", "zug"]);
            self.setzen(i, |mut v| {
                v.sitzung = Some(kennung(&sitzung));
                v.ein.extend(verweis(
                    "zugnachricht",
                    &p["nachricht"]["sha256"],
                    &p["nachricht"]["zeichen"],
                ));
                v.bis(None, Kennzeichen::Abgeleitet)
                    .wert("zugart", p["zugart"].as_str().unwrap_or("-"))
                    .wert("stufe", p["stufe"].as_str().unwrap_or("-"))
            });
            self.zuege.insert(schluessel, i);
        } else if let Some(i) = self.zuege.remove(&schluessel) {
            let ausgang = p["ausgang"].as_str().unwrap_or("-");
            self.setzen(i, |mut v| {
                v.nv.retain(|n| n != "ende");
                let mut v = v.bis(Some(us(e)), Kennzeichen::Abgeleitet);
                v.status = zugstatus(p);
                v.wert("ausgang", ausgang)
            });
        }
    }

    fn modellaufruf(&mut self, e: &Event, p: &Value) {
        let i = self.neu(e, ["modell", "ProfilProvider::stream", "modell.aufruf"]);
        let dauer = p["dauer_ms"].as_u64();
        let warten = p["wartezeit_ms"].as_u64();
        self.setzen(i, |mut v| {
            let ende = v.beginn_us;
            let ganz = dauer.map(|d| d.saturating_add(warten.unwrap_or(0)).saturating_mul(1000));
            v.abschnitt = true;
            v.ende_us = Some(ende);
            match ganz {
                Some(d) => {
                    v.beginn_us = ende.saturating_sub_unsigned(d);
                    v.dauer_us = Some(d);
                    v.dauer = Some(Kennzeichen::Gemessen);
                }
                None => v.nv.push("dauer_us".into()),
            }
            v.status = match p["ergebnis"].as_str() {
                Some("ok") => Status::Ok,
                Some("abgebrochen") => Status::Abgebrochen,
                _ => Status::Fehler,
            };
            let t = |f: &str| p[f].as_str().unwrap_or("-").to_owned();
            let v = match p["fehler"].as_str() {
                Some(_) if p["ergebnis"] == "kein_slot" => v.wert("fehlerart", "kein_slot"),
                Some(f) => v.wert("fehlerart", fehlerart(f)),
                None => v,
            };
            v.wert_oder_nv("slot_us", warten.map(|w| w.saturating_mul(1000)))
                .wert_oder_nv("eingabe_tokens", p["eingabe_tokens"].as_u64())
                .wert_oder_nv("ausgabe_tokens", p["ausgabe_tokens"].as_u64())
                .wert("ergebnis", t("ergebnis").as_str())
                .wert("stufe", t("stufe").as_str())
                .wert("profil", t("profil").as_str())
                .wert("server", t("server").as_str())
        });
    }

    /// Je Werkzeugaufruf ein Vorgang, auch wenn die Richtlinie mehrere Regeln einzeln entschied.
    fn entscheidung(&mut self, e: &Event, p: &Value) {
        let goose = &p["goose"];
        let (wirkung, status) = match p["decision"]["effect"].as_str() {
            Some("allow") => ("erlaubt", Status::Ok),
            Some("require_approval") => ("freigabe_noetig", Status::Abgelehnt),
            _ => ("abgelehnt", Status::Abgelehnt),
        };
        let aufruf = goose["tool_request_id"].as_str().map(kennung);
        let ordner = p["action"]["path"]
            .as_str()
            .zip(self.projekt.as_ref())
            .map(|(pfad, projekt)| ordner_im_projekt(projekt, pfad));
        // Regel und Ordner nur bei einer Ablehnung: Sie erklären, warum
        let erklaeren = |v: Vorgang| {
            let grund = ablehnungsgrund(p["decision"]["reason"].as_str().unwrap_or_default());
            let v = v.wert("regel", name(&grund));
            match &ordner {
                Some(o) => v.wert("ordner", name(o)),
                None => v,
            }
        };
        if let Some(&i) = aufruf.as_ref().and_then(|a| self.entscheidungen.get(a)) {
            self.setzen(i, |mut v| {
                let n = v.zahl("entscheidungen").unwrap_or(1) + 1;
                if status != Status::Ok && v.status == Status::Ok {
                    v.status = status;
                    v = erklaeren(v.wert("wirkung", wirkung));
                }
                v.wert("entscheidungen", n)
            });
            return;
        }
        let i = self.neu(e, ["proxy-policy", "evaluate", "richtlinie.entscheidung"]);
        self.setzen(i, |mut v| {
            v.sitzung = goose["session_id"].as_str().map(kennung);
            v.aufruf = aufruf.clone();
            v.status = status;
            let name = goose["werkzeug"]
                .as_str()
                .or_else(|| p["action"]["tool"].as_str())
                .unwrap_or("-");
            let v = v
                .wert("werkzeug", name)
                .wert("wirkung", wirkung)
                .wert("entscheidungen", 1_i64);
            if status == Status::Ok {
                v
            } else {
                erklaeren(v)
            }
        });
        if let Some(a) = aufruf {
            self.entscheidungen.insert(a, i);
        }
    }
}

/// Technischer Status eines Zuges (wie in der Spur). Ob das Ergebnis die Prüfung bestand, ist eine
/// andere Frage und steht beim Stop-Gate.
fn zugstatus(p: &Value) -> Status {
    match p["ausgang"].as_str() {
        _ if p["frist"] == true => Status::Frist,
        Some("abgebrochen") => Status::Abgebrochen,
        Some("fehler") => Status::Fehler,
        _ => Status::Ok,
    }
}

fn auftrag_beendet(mut v: Vorgang, e: &Event, p: &Value) -> Vorgang {
    v.nv.retain(|n| n != "ende");
    let mut v = v.bis(Some(us(e)), Kennzeichen::Abgeleitet);
    let grenze = ["cpu_grenze", "prozess_grenze", "speicher_grenze"]
        .into_iter()
        .find(|g| p[*g] == true);
    let ende = p["ende"].as_str().unwrap_or("-");
    let abbruch = p["abbruch"].as_str().unwrap_or("-");
    v.status = match (abbruch, ende, p["exit_code"].as_i64()) {
        ("keiner", "normal", Some(0)) if grenze.is_none() => Status::Ok,
        ("keiner", "wandzeit" | "cpuzeit", _) => Status::Frist,
        ("keiner", "abbruch", _) => Status::Abgebrochen,
        ("keiner", ..) => Status::Fehler,
        _ => Status::Abgebrochen,
    };
    let ms = |f: &str| p[f].as_u64().map(|m| m.saturating_mul(1000));
    let mut v = v
        .wert_oder_nv("laufzeit_us", ms("wall_ms"))
        .wert_oder_nv("cpu_nutzer_us", ms("user_ms"))
        .wert_oder_nv("cpu_kern_us", ms("kernel_ms"))
        .wert_oder_nv("exit_code", p["exit_code"].as_i64())
        .wert_oder_nv("prozesse", p["prozesse_gesamt"].as_u64())
        .wert("ende_art", ende)
        .wert("abbruch", abbruch);
    if let Some(g) = grenze {
        v = v.wert("grenze", g);
    }
    // Der Broker kennt sie, gibt sie aber nicht weiter
    v.nv.push("pid".into());
    v.nv.push("speicherspitze".into());
    v.aus.extend(verweis(
        "ausgabe",
        &p["ausgabe_sha256"],
        &p["ausgabe_erzeugt"],
    ));
    v
}
