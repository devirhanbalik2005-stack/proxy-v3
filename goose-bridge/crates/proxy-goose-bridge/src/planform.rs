//! ADR-041, Nr. 4: Formales am Arbeitsplan des Modells erledigt der Proxy.
//!
//! In der Praxisprobe vom 28.12.2026 lehnte der Proxy 19 Pläne ab, jeden davon wegen der Form:
//! Kennungen mit Unterstrich, wieder benutzte Kennungen, erledigte Schritte mit anderem Wortlaut. Der
//! Inhalt spielte nie eine Rolle. [`ordnen`] bringt deshalb eine Einreichung des Modells in die
//! Form, die `proxy_plan` verlangt, **bevor** geprüft wird:
//!
//! - Der Proxy setzt `format` und `task`, vergibt fehlende, ungültige und schon benutzte Kennungen
//!   (`s<n>`) und ergänzt fehlende Felder mit festen Vorgaben.
//! - Erledigte Schritte der vorigen Version stehen unverändert vorn. Nennt das Modell sie noch einmal,
//!   gilt die gespeicherte Fassung.
//! - Pfade im Projekt werden relativ; alle anderen fallen weg. `dateien` ist nur eine Erwartung und
//!   gibt keine Rechte.
//! - Das Modell plant nur, was offen ist: mindestens einen und höchstens [`MAX_OFFEN`] Schritte.
//!
//! **Was gilt, prüft weiter allein `proxy_plan`**, danach und unverändert: unbekannte Felder und
//! Rollen, Abhängigkeiten auf spätere Schritte, verbotene Zeichen. Ein Mensch sieht vor seiner
//! Zustimmung den fertigen Plan. Pläne, die ein Mensch als Datei vorlegt, ordnet niemand um.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use proxy_plan::{Belegung, Fehler, Fehlerliste, Plan, Schritt};
use serde_json::{json, Map, Value};

/// Höchstens so viele offene Schritte plant das Modell auf einmal.
pub const MAX_OFFEN: usize = 4;
/// Rolle eines Schritts, für den das Modell keine nennt.
const ROLLE: &str = "coder";
/// Ziel, wenn das Modell keines nennt und es keine vorige Version gibt.
const ZIEL: &str = "Den Auftrag umsetzen.";

/// Eine geordnete Einreichung.
#[derive(Debug, Clone, PartialEq)]
pub struct Geordnet {
    /// Der Plan für [`proxy_plan::pruefen`].
    pub plan: Value,
    /// Was der Proxy daran getan hat, nur Zahlen und Kennungen des Proxy (für das Protokoll).
    pub angaben: Value,
    /// Für jeden Schritt in `plan` seine Stelle in der Einreichung; `None`: vom Proxy eingesetzt.
    stellen: Vec<Option<usize>>,
}

/// Fehlerliste mit einem Fehler.
fn fehler(ort: &str, text: String) -> Fehlerliste {
    Fehlerliste {
        fehler: vec![Fehler {
            ort: ort.to_owned(),
            text,
        }],
        weitere: 0,
    }
}

/// Einzeiliger Text mit höchstens `max` Zeichen; Umbrüche und Tabs werden Leerzeichen.
fn einzeilig(t: &str, max: usize) -> String {
    let t = t
        .split(['\n', '\r', '\t'])
        .map(str::trim)
        .filter(|z| !z.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if t.chars().count() <= max {
        return t;
    }
    let mut kurz: String = t.chars().take(max.saturating_sub(1)).collect();
    kurz.push('…');
    kurz
}

/// `pfad` relativ zu `ordner`, falls er im Projekt liegt und als erwartete Datei gilt.
fn im_projekt(pfad: &str, ordner: &Path) -> Option<String> {
    let p = pfad.trim().replace('\\', "/");
    let wurzel = crate::projekt::zeige(ordner).replace('\\', "/");
    let rest = match p.get(..wurzel.len()) {
        // Windows unterscheidet keine Groß- und Kleinschreibung; ein falscher Treffer verkürzt nur
        // die Anzeige einer Erwartung
        Some(a) if a.eq_ignore_ascii_case(&wurzel) => p[wurzel.len()..].strip_prefix('/')?,
        _ => &p,
    };
    let rest = rest.strip_prefix("./").unwrap_or(rest);
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    proxy_plan::pfad_fehler(rest)
        .is_none()
        .then(|| rest.to_owned())
}

/// Erledigte Schritte der vorigen Version, in ihrer Reihenfolge.
fn erledigte<'a>(
    vorher: Option<&'a Plan>,
    belegung: &'a BTreeMap<String, Belegung>,
) -> impl Iterator<Item = &'a Schritt> {
    vorher
        .into_iter()
        .flat_map(|p| &p.schritte)
        .filter(move |s| s.erledigt.is_some() || belegung.get(&s.id) == Some(&Belegung::Erledigt))
}

/// Ob der eingereichte Schritt `x` den erledigten Schritt `s` meint.
fn meint(x: &Map<String, Value>, s: &Schritt) -> bool {
    let gleich = |feld: &str, wert: &str| {
        x.get(feld)
            .and_then(Value::as_str)
            .is_some_and(|t| t.trim() == wert.trim())
    };
    let (titel, text) = (
        gleich("titel", &s.titel),
        gleich("beschreibung", &s.beschreibung),
    );
    if gleich("id", &s.id) {
        titel || text
    } else {
        titel && text
    }
}

/// Bringt die Einreichung `eingabe` des Modells für den Workflow `wf` in Form (siehe Modul).
/// `belegung`: Stand der Schritte von `vorher` ([`crate::arbeitsplan::vorstand`]).
pub fn ordnen(
    eingabe: &Value,
    wf: &str,
    rollen: &BTreeSet<String>,
    vorher: Option<&Plan>,
    belegung: &BTreeMap<String, Belegung>,
    ordner: &Path,
) -> Result<Geordnet, Fehlerliste> {
    let unveraendert = |plan: Value| Geordnet {
        plan,
        angaben: Value::Null,
        stellen: Vec::new(),
    };
    let Some(o) = eingabe.as_object() else {
        return Ok(unveraendert(eingabe.clone()));
    };
    let mut plan = o.clone();
    plan.insert("task".into(), json!(wf));
    plan.entry("format").or_insert(json!(proxy_plan::FORMAT));
    let ziel = match o.get("ziel") {
        None => vorher.map_or(ZIEL, |p| &p.ziel).to_owned(),
        Some(z) => einzeilig(z.as_str().unwrap_or_default(), proxy_plan::MAX_ZIEL),
    };
    plan.insert("ziel".into(), json!(ziel));
    let Some(eingereicht) = o.get("schritte").and_then(Value::as_array) else {
        return Ok(unveraendert(Value::Object(plan)));
    };

    let fertig: Vec<&Schritt> = erledigte(vorher, belegung).collect();
    let mut schritte: Vec<Value> = fertig.iter().map(|s| s.inhalt()).collect();
    let mut stellen: Vec<Option<usize>> = vec![None; schritte.len()];
    // Kennungen, die kein neuer Schritt tragen darf
    let mut vergeben: BTreeSet<String> = belegung.keys().cloned().collect();
    vergeben.extend(fertig.iter().map(|s| s.id.clone()));
    // Kennungen, die das Modell in `abhaengig_von` nennen kann
    let mut namen: BTreeMap<String, String> = fertig
        .iter()
        .map(|s| (s.id.clone(), s.id.clone()))
        .collect();
    let gewuenscht: BTreeSet<&str> = eingereicht
        .iter()
        .filter_map(|x| x["id"].as_str())
        .collect();
    // Eine neue Kennung stand noch in keinem der beiden Pläne
    let frei = |vergeben: &BTreeSet<String>| {
        (1..)
            .map(|n| format!("s{n}"))
            .find(|id| {
                !vergeben.contains(id)
                    && !gewuenscht.contains(id.as_str())
                    && vorher.is_none_or(|p| p.schritt(id).is_none())
            })
            .unwrap_or_default()
    };
    let (mut umbenannt, mut weggelassen) = (0, 0);
    let mut voriger: Option<String> = None;
    for (stelle, x) in eingereicht.iter().enumerate() {
        let Some(x) = x.as_object() else {
            schritte.push(x.clone());
            stellen.push(Some(stelle));
            continue;
        };
        if let Some(s) = fertig.iter().find(|s| meint(x, s)) {
            if let Some(id) = x.get("id").and_then(Value::as_str) {
                namen.insert(id.to_owned(), s.id.clone());
            }
            continue;
        }
        let genannt = x.get("id").and_then(Value::as_str);
        let id = match genannt {
            Some(id) if proxy_plan::ist_id(id) && !vergeben.contains(id) => id.to_owned(),
            _ => {
                umbenannt += usize::from(genannt.is_some());
                frei(&vergeben)
            }
        };
        let mut s = x.clone();
        s.insert("id".into(), json!(id));
        if let Some(t) = x.get("titel").and_then(Value::as_str) {
            s.insert("titel".into(), json!(einzeilig(t, proxy_plan::MAX_TITEL)));
        }
        if !x.contains_key("beschreibung") {
            if let Some(t) = x.get("titel") {
                s.insert("beschreibung".into(), t.clone());
            }
        }
        if !x.contains_key("rolle") {
            let rolle = if rollen.contains(ROLLE) {
                Some(ROLLE)
            } else {
                rollen.iter().next().map(String::as_str)
            };
            s.insert("rolle".into(), json!(rolle.unwrap_or_default()));
        }
        match x.get("abhaengig_von").and_then(Value::as_array) {
            // Schritte laufen in der Reihenfolge, in der das Modell sie nennt
            None if !x.contains_key("abhaengig_von") => {
                s.insert(
                    "abhaengig_von".into(),
                    json!(voriger.iter().collect::<Vec<_>>()),
                );
            }
            None => {}
            Some(l) => {
                let mut von: Vec<Value> = Vec::new();
                for d in l {
                    let neu = match d.as_str() {
                        Some(d) => match namen.get(d) {
                            Some(n) => json!(n),
                            // ein abgebrochener Schritt der vorigen Version: nichts, worauf man wartet
                            None if belegung.contains_key(d) && !gewuenscht.contains(d) => continue,
                            None => json!(d),
                        },
                        None => d.clone(),
                    };
                    if !von.contains(&neu) {
                        von.push(neu);
                    }
                }
                s.insert("abhaengig_von".into(), Value::Array(von));
            }
        }
        if let Some(l) = x.get("dateien").and_then(Value::as_array) {
            let mut dateien: Vec<Value> = Vec::new();
            for d in l {
                let neu = match d.as_str() {
                    Some(d) => im_projekt(d, ordner).map(Value::String),
                    None => Some(d.clone()),
                };
                match neu {
                    Some(d) if dateien.contains(&d) => {}
                    Some(d) if dateien.len() < proxy_plan::MAX_DATEIEN => dateien.push(d),
                    _ => weggelassen += 1,
                }
            }
            s.insert("dateien".into(), Value::Array(dateien));
        }
        if let Some(l) = x.get("kriterien").and_then(Value::as_array) {
            let mut kriterien: Vec<Value> = Vec::new();
            for k in l {
                let k = k
                    .as_str()
                    .map(|k| json!(einzeilig(k, proxy_plan::MAX_KRITERIUM)))
                    .unwrap_or_else(|| k.clone());
                if k != "" && !kriterien.contains(&k) && kriterien.len() < proxy_plan::MAX_KRITERIEN
                {
                    kriterien.push(k);
                }
            }
            s.insert("kriterien".into(), Value::Array(kriterien));
        }
        if let Some(g) = genannt {
            namen.insert(g.to_owned(), id.clone());
        }
        vergeben.insert(id.clone());
        voriger = Some(id);
        schritte.push(Value::Object(s));
        stellen.push(Some(stelle));
    }

    let offen = schritte.len() - fertig.len();
    if offen == 0 && !(fertig.is_empty() && eingereicht.is_empty()) {
        return Err(fehler("schritte", OHNE_OFFENEN.to_owned()));
    }
    if offen > MAX_OFFEN {
        return Err(fehler(
            "schritte",
            format!(
                "{offen} open steps, at most {MAX_OFFEN} are allowed: join steps that belong \
                 together, and leave out steps that only read, analyse, test or check"
            ),
        ));
    }
    plan.insert("schritte".into(), Value::Array(schritte));
    Ok(Geordnet {
        plan: Value::Object(plan),
        angaben: json!({
            "uebernommen": fertig.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            "offen": offen,
            "umbenannt": umbenannt,
            "dateien_weggelassen": weggelassen,
        }),
        stellen,
    })
}

/// Ein Plan, in dem alles schon erledigt ist, führt in keinen Schritt.
pub(crate) const OHNE_OFFENEN: &str =
    "the plan has no open step, every step in it is already done: \
describe what is still missing as a new step";

impl Geordnet {
    /// Fehler von `proxy_plan` mit den Stellen der Einreichung statt denen des geordneten Plans; das
    /// Modell kennt nur seine eigene Liste.
    pub fn uebersetzen(&self, mut f: Fehlerliste) -> Fehlerliste {
        for x in &mut f.fehler {
            let Some((nr, rest)) = x
                .ort
                .strip_prefix("schritte[")
                .and_then(|r| r.split_once(']'))
            else {
                continue;
            };
            let stelle = nr
                .parse::<usize>()
                .ok()
                .and_then(|n| self.stellen.get(n).copied().flatten());
            if let Some(s) = stelle {
                x.ort = format!("schritte[{s}]{rest}");
            }
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rollen() -> BTreeSet<String> {
        ["coder", "planer"].into_iter().map(str::to_owned).collect()
    }

    fn mit(
        eingabe: Value,
        vorher: Option<&Plan>,
        stand: &[(&str, Belegung)],
    ) -> Result<Plan, Fehlerliste> {
        let belegung: BTreeMap<String, Belegung> =
            stand.iter().map(|(id, b)| ((*id).to_owned(), *b)).collect();
        let g = ordnen(
            &eingabe,
            "wf",
            &rollen(),
            vorher,
            &belegung,
            Path::new("/p/rechner"),
        )?;
        let neu = proxy_plan::pruefen(&g.plan, "wf", &rollen()).map_err(|f| g.uebersetzen(f))?;
        match vorher {
            None => Ok(neu),
            Some(alt) => proxy_plan::fortschreiben(neu, alt, &belegung),
        }
    }

    fn ids(p: &Plan) -> Vec<&str> {
        p.schritte.iter().map(|s| s.id.as_str()).collect()
    }

    fn version1() -> Plan {
        mit(
            json!({ "ziel": "Mittelwert", "schritte": [
                { "id": "s1", "titel": "Rechnen", "beschreibung": "Die Summe als double." },
                { "id": "s2", "titel": "Testen", "beschreibung": "Ein Testprogramm." }
            ]}),
            None,
            &[],
        )
        .expect("Version 1")
    }

    /// Das Modell nennt nur Titel und Beschreibung; den Rest ergänzt der Proxy.
    #[test]
    fn nur_das_noetigste() {
        let p = mit(
            json!({ "schritte": [
                { "titel": "Rechnen\nund runden", "beschreibung": "a", "dateien": ["src/a.c"] },
                { "titel": "Ausgeben" }
            ]}),
            None,
            &[],
        )
        .expect("Plan");
        assert_eq!(ids(&p), ["s1", "s2"]);
        assert_eq!(p.ziel, ZIEL);
        assert_eq!(p.schritte[0].titel, "Rechnen und runden");
        assert_eq!(p.schritte[1].beschreibung, "Ausgeben");
        assert_eq!(p.schritte[1].abhaengig_von, ["s1"]);
        assert!(p.schritte.iter().all(|s| s.rolle == "coder"));
    }

    /// Die 13 abgelehnten Folgepläne der Praxisprobe hatten diese drei Formfehler.
    #[test]
    fn formfehler_der_praxisprobe() {
        let v1 = version1();
        let stand = [("s1", Belegung::Erledigt), ("s2", Belegung::Verbraucht)];
        // Unterstrich, wieder benutzte Kennung, erledigter Schritt mit anderem Wortlaut
        let p = mit(
            json!({ "format": 1, "task": "falsch", "ziel": "Mittelwert", "schritte": [
                { "id": "s1", "titel": "Rechnen", "beschreibung": "Die Summe ist jetzt double.",
                  "abhaengig_von": [], "dateien": [], "kriterien": [], "rolle": "coder" },
                { "id": "s2", "titel": "Neu testen", "beschreibung": "b",
                  "abhaengig_von": ["s1"], "dateien": [], "kriterien": [], "rolle": "coder" },
                { "id": "s2_neu", "titel": "Aufräumen", "beschreibung": "c",
                  "abhaengig_von": ["s2"], "dateien": [], "kriterien": [], "rolle": "coder" }
            ]}),
            Some(&v1),
            &stand,
        )
        .expect("Version 2");
        assert_eq!(ids(&p), ["s1", "s3", "s4"]);
        assert_eq!(p.schritte[0].inhalt(), v1.schritte[0].inhalt());
        assert!(p.schritte[0].erledigt.is_some());
        assert_eq!(p.schritte[1].abhaengig_von, ["s1"]);
        assert_eq!(p.schritte[2].abhaengig_von, ["s3"]);
        // Nur das Offene genügt auch
        let p = mit(
            json!({ "schritte": [{ "titel": "Neu testen" }] }),
            Some(&v1),
            &stand,
        )
        .expect("Version 2");
        assert_eq!(ids(&p), ["s1", "s3"]);
        assert_eq!(p.ziel, "Mittelwert");
    }

    /// Eine erledigte Kennung mit ganz anderem Inhalt ist neue Arbeit, kein erledigter Schritt.
    #[test]
    fn neue_arbeit_unter_alter_kennung() {
        let v1 = version1();
        let p = mit(
            json!({ "schritte": [{ "id": "s1", "titel": "Leere Eingabe", "beschreibung": "NaN" }] }),
            Some(&v1),
            &[("s1", Belegung::Erledigt), ("s2", Belegung::Verbraucht)],
        )
        .expect("Version 2");
        assert_eq!(ids(&p), ["s1", "s3"]);
        assert_eq!(p.schritte[1].titel, "Leere Eingabe");
        assert!(p.schritte[1].erledigt.is_none());
    }

    #[test]
    fn dateien_nur_aus_dem_projekt() {
        let p = mit(
            json!({ "schritte": [{ "titel": "a", "dateien": [
                "C:/Users/x/faktoren.txt", "E:\\Ablage\\a.txt", "/etc/passwd", "../b.c", "./src/a.c",
                "/p/rechner/src/b.c", "src\\c.c", "src/a.c"
            ]}]}),
            None,
            &[],
        )
        .expect("Plan");
        assert_eq!(p.schritte[0].dateien, ["src/a.c", "src/b.c", "src/c.c"]);
    }

    #[test]
    fn mindestens_ein_offener_hoechstens_vier() {
        let v1 = version1();
        let alles = [("s1", Belegung::Erledigt), ("s2", Belegung::Erledigt)];
        for schritte in [json!([]), json!([v1.schritte[1].inhalt()])] {
            let f = mit(json!({ "schritte": schritte }), Some(&v1), &alles).expect_err("fertig");
            assert_eq!(f.fehler[0].text, OHNE_OFFENEN);
        }
        let n = |n: usize| {
            let l: Vec<Value> = (0..n)
                .map(|i| json!({ "titel": format!("t{i}") }))
                .collect();
            mit(json!({ "schritte": l }), None, &[])
        };
        assert_eq!(n(MAX_OFFEN).expect("vier").schritte.len(), MAX_OFFEN);
        let f = n(MAX_OFFEN + 1).expect_err("fünf");
        assert!(f.fehler[0].text.contains("5 open steps, at most 4"), "{f}");
    }

    /// Was kein Formfehler ist, lehnt `proxy_plan` weiter ab, mit der Stelle aus der Einreichung.
    #[test]
    fn inhaltliche_fehler_bleiben() {
        let v1 = version1();
        let stand = [("s1", Belegung::Erledigt), ("s2", Belegung::Verbraucht)];
        for (schritt, ort) in [
            (
                json!({ "titel": "a", "rolle": "admin" }),
                "schritte[1].rolle",
            ),
            (
                json!({ "titel": "a", "befehl": "rm" }),
                "schritte[1].befehl",
            ),
            (
                json!({ "titel": "a", "abhaengig_von": ["spaeter"] }),
                "schritte[1].abhaengig_von[0]",
            ),
            (json!({ "titel": "a\u{202E}b" }), "schritte[1].titel"),
            (json!("Text"), "schritte[1]"),
        ] {
            let f = mit(
                json!({ "schritte": [v1.schritte[0].inhalt(), schritt] }),
                Some(&v1),
                &stand,
            )
            .expect_err(ort);
            assert!(f.fehler.iter().any(|x| x.ort == ort), "{ort}: {f}");
        }
        for leer in [json!({}), json!([]), json!("x"), json!({ "schritte": [] })] {
            assert!(mit(leer.clone(), None, &[]).is_err(), "{leer}");
        }
    }
}
