//! Budget der Schichten (H-V3): ein fester Anteil am Kontext des Profils, je Schicht ein fester
//! Grundanteil davon. Gezählt wird in Zeichen (Unicode-Zeichen des Textes, den das Modell erhält);
//! ein Tokenizer wird nicht gebraucht. Die Werte sind Annahmen und Konstanten; abgestimmt werden
//! sie erst mit einer Messung (D-H1, D-H4).
//!
//! **Zuteilung (AP 4.K-e, E-V2, ADR-031):** Jede Schicht bekommt, was sie braucht, höchstens aber
//! ihren Grundanteil. Was dann frei ist, geht nach festem Rang ([`Art::RANG`]) an Schichten mit
//! mehr Bedarf. Die Obergrenze bleibt hart, und keine Schicht verliert durch eine andere ihren
//! Grundanteil.

use crate::schicht::Art;
use crate::{Fehler, RAHMEN};

/// Anteil aller Schichten am Kontext des Profils in Promille (Annahme).
pub const ANTEIL_PROMILLE: usize = 100;
/// Etwa drei Zeichen je Token (wie die Ausgabegrenze IK-1a der Bridge).
pub const ZEICHEN_JE_TOKEN: usize = 3;
/// Obergrenze aller Schichten zusammen in Zeichen, auch bei sehr großem Kontext (Annahme).
pub const GESAMT_MAX: usize = 48_000;
/// Anteil in Promille, der zu keiner Schicht gehört: Er geht wie jeder freie Platz nach Rang an
/// Schichten mit mehr Bedarf.
pub const FREI_PROMILLE: usize = 50;
/// Kleinster Grundanteil einer Schicht in Zeichen: Kopfzeile, Kürzungsvermerk und etwas Inhalt.
pub const MIN_SCHICHT: usize = 200;

/// Budget in Zeichen: gesamt und je Schicht der Grundanteil. Die Summe der Schichten und des
/// Rahmens ist nie größer als `gesamt`; jeder Grundanteil hat mindestens [`MIN_SCHICHT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    gesamt: usize,
    schichten: [usize; Art::ALLE.len()],
}

impl Budget {
    /// Budget für einen Kontext von `kontext_tokens` Token: [`ANTEIL_PROMILLE`] davon, bei
    /// [`ZEICHEN_JE_TOKEN`], höchstens [`GESAMT_MAX`] Zeichen. Ist das zu wenig für jede Schicht,
    /// gibt es einen Fehler statt eines Überlaufs.
    pub fn fuer_kontext(kontext_tokens: usize) -> Result<Budget, Fehler> {
        let gesamt = kontext_tokens
            .saturating_mul(ZEICHEN_JE_TOKEN)
            .saturating_mul(ANTEIL_PROMILLE)
            / 1000;
        Self::mit_zeichen(gesamt.min(GESAMT_MAX)).map_err(|_| Fehler::KontextZuKlein {
            kontext_tokens,
            mindestens: mindestens_tokens(),
        })
    }

    /// Budget aus `gesamt` Zeichen: der Rahmen der Nachricht geht ab, vom Rest hat jede Schicht den
    /// Grundanteil [`Art::anteil`] (abgerundet).
    pub fn mit_zeichen(gesamt: usize) -> Result<Budget, Fehler> {
        let zu_klein = || Fehler::BudgetZuKlein {
            zeichen: gesamt,
            mindestens: mindestens_zeichen(),
        };
        if gesamt < mindestens_zeichen() {
            return Err(zu_klein());
        }
        let schichten = Art::ALLE.map(|art| (gesamt - RAHMEN).saturating_mul(art.anteil()) / 1000);
        Ok(Budget { gesamt, schichten })
    }

    /// Zeichen für die ganze Nachricht.
    pub fn gesamt(&self) -> usize {
        self.gesamt
    }

    /// Grundanteil der Schicht `art` in Zeichen (Kopfzeile, Inhalt und Kürzungsvermerk).
    pub fn schicht(&self, art: Art) -> usize {
        self.schichten[art.index()]
    }

    /// Teilt den Platz nach dem Bedarf der Schichten zu (beides in Zeichen, in der Reihenfolge von
    /// [`Art::ALLE`]): zuerst jeder Schicht ihren Bedarf, höchstens den Grundanteil; dann den Rest
    /// nach [`Art::RANG`]. Die Summe ist nie größer als `gesamt` ohne Rahmen, und keine Schicht
    /// bekommt weniger als das Kleinere von Bedarf und Grundanteil.
    pub fn zuteilen(&self, bedarf: &[usize; Art::ALLE.len()]) -> [usize; Art::ALLE.len()] {
        let mut platz = Art::ALLE.map(|a| bedarf[a.index()].min(self.schicht(a)));
        let mut rest = (self.gesamt - RAHMEN).saturating_sub(platz.iter().sum());
        for art in Art::RANG {
            let i = art.index();
            let mehr = (bedarf[i] - platz[i]).min(rest);
            platz[i] += mehr;
            rest -= mehr;
        }
        platz
    }
}

/// Kleinstes `gesamt` für [`Budget::mit_zeichen`].
pub fn mindestens_zeichen() -> usize {
    let verfuegbar = Art::ALLE
        .iter()
        .map(|a| (MIN_SCHICHT * 1000).div_ceil(a.anteil()))
        .max()
        .unwrap_or(0);
    RAHMEN + verfuegbar
}

/// Kleinster Kontext in Token für [`Budget::fuer_kontext`].
pub fn mindestens_tokens() -> usize {
    (mindestens_zeichen() * 1000).div_ceil(ZEICHEN_JE_TOKEN * ANTEIL_PROMILLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anteile_ergeben_tausend() {
        let summe: usize = Art::ALLE.iter().map(|a| a.anteil()).sum();
        assert_eq!(summe + FREI_PROMILLE, 1000);
        let mut rang = Art::RANG;
        rang.sort();
        assert_eq!(rang, Art::ALLE, "jede Schicht hat genau einen Rang");
    }

    /// AP 4.K-e, E-V2: Die Grundanteile sind die aus AP 4.H und AP 4.J-b (F-M5); nur Ausschnitte
    /// und Diagnosen haben mit Memory-Einträgen jetzt mehr (früher 1.935).
    #[test]
    fn grundanteile_beim_k1_kontext() {
        let b = Budget::fuer_kontext(32_768).expect("budget");
        // Plan, Wissen, Dateien, Ausschnitte, Verträge, Diagnosen
        assert_eq!(
            Art::ALLE.map(|a| b.schicht(a)),
            [967, 967, 967, 2_419, 1_451, 2_419]
        );
        for t in [mindestens_tokens(), 16_384, usize::MAX] {
            let b = Budget::fuer_kontext(t).expect("budget");
            assert!(
                Art::ALLE.iter().all(|&a| b.schicht(a) >= MIN_SCHICHT),
                "{t}: {b:?}"
            );
        }
    }

    /// Fester Zufall (splitmix64), damit jeder Lauf dieselben Eingaben prüft.
    struct Zufall(u64);

    impl Zufall {
        fn bis(&mut self, max: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % (max as u64 + 1)) as usize
        }
    }

    /// P1 (AP 4.K-e): Für beliebigen Bedarf bleibt die Summe in der Obergrenze, keine Schicht bekommt
    /// weniger als das Kleinere von Bedarf und Grundanteil und keine mehr als ihren Bedarf; Platz
    /// bleibt nur frei, wenn alles hineinpasst.
    #[test]
    fn p1_zuteilung_haelt_die_grenzen() {
        let mut z = Zufall(20_261_225);
        let mut eng = 0;
        for _ in 0..200_000 {
            let gesamt = mindestens_zeichen() + z.bis(GESAMT_MAX - mindestens_zeichen());
            let b = Budget::mit_zeichen(gesamt).expect("budget");
            let max = [500, 5_000, 60_000][z.bis(2)];
            let bedarf = Art::ALLE.map(|_| if z.bis(3) == 0 { 0 } else { z.bis(max) });
            let platz = b.zuteilen(&bedarf);
            let summe: usize = platz.iter().sum();
            assert!(summe + RAHMEN <= b.gesamt(), "{bedarf:?} {platz:?}");
            for a in Art::ALLE {
                let (n, p) = (bedarf[a.index()], platz[a.index()]);
                assert!(
                    p >= n.min(b.schicht(a)) && p <= n,
                    "{a:?}: {bedarf:?} {platz:?}"
                );
            }
            if platz != bedarf {
                eng += 1;
                assert_eq!(summe + RAHMEN, b.gesamt(), "{bedarf:?} {platz:?}");
            }
        }
        assert!((50_000..150_000).contains(&eng), "beide Fälle: {eng}");
    }

    /// P2 (AP 4.K-e): Freier Platz geht genau in der Reihenfolge der Ränge weiter.
    #[test]
    fn p2_rest_geht_nach_rang() {
        let b = Budget::fuer_kontext(32_768).expect("budget");
        let frei = b.gesamt() - RAHMEN;
        for (i, &erster) in Art::RANG.iter().enumerate() {
            for &zweiter in &Art::RANG[i + 1..] {
                let mut bedarf = [0; Art::ALLE.len()];
                // Der Höhere braucht 100 Zeichen weniger, als frei sind; der Rest geht an den anderen
                bedarf[zweiter.index()] = frei;
                bedarf[erster.index()] = frei - b.schicht(zweiter) - 100;
                let platz = b.zuteilen(&bedarf);
                assert_eq!(platz[erster.index()], bedarf[erster.index()]);
                assert_eq!(platz[zweiter.index()], b.schicht(zweiter) + 100);
            }
        }
    }

    #[test]
    fn budget_fuer_den_k1_kontext() {
        let b = Budget::fuer_kontext(32_768).expect("budget");
        assert_eq!(b.gesamt(), 9_830);
        let summe: usize = Art::ALLE.iter().map(|&a| b.schicht(a)).sum();
        assert!(summe + RAHMEN <= b.gesamt());
        assert!(Art::ALLE.iter().all(|&a| b.schicht(a) >= MIN_SCHICHT));
    }

    #[test]
    fn grenze_genau_an_der_mindestgroesse() {
        let m = mindestens_zeichen();
        assert!(Budget::mit_zeichen(m).is_ok());
        assert!(Budget::mit_zeichen(m - 1).is_err());
        let t = mindestens_tokens();
        // Steht so in ADR-023.
        assert_eq!((m, t), (2_151, 7_170));
        assert!(Budget::fuer_kontext(t).is_ok());
        assert!(Budget::fuer_kontext(t - 1).is_err());
    }

    #[test]
    fn grosser_kontext_bleibt_unter_der_obergrenze() {
        let b = Budget::fuer_kontext(usize::MAX).expect("budget");
        assert_eq!(b.gesamt(), GESAMT_MAX);
    }
}
