//! Zeilenweiser Unterschied zweier Texte (ADR-049): Bevor eine Baudatei ins Projekt kommt, sieht der
//! Mensch genau, was sich ändert. Kein Programm von außen, keine Kürzung.

/// Gleiche Zeilen vor und nach einer Änderung.
const RAND: usize = 3;
/// Bis zu so viele Zellen rechnet der genaue Vergleich; darüber steht der ganze mittlere Teil da.
const MAX_ZELLEN: usize = 16_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Art {
    Gleich,
    Weg,
    Neu,
}

/// Zeilen mit `-` (weg), `+` (neu) oder Leerzeichen (gleich) davor; ein Sprung steht als `@@ Zeile n`.
pub(crate) fn unterschied(alt: &str, neu: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (zeilen(alt), zeilen(neu));
    let vorn = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let hinten = a[vorn..]
        .iter()
        .rev()
        .zip(b[vorn..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut alle: Vec<(Art, &str)> = a[..vorn].iter().map(|z| (Art::Gleich, *z)).collect();
    mitte(
        &a[vorn..a.len() - hinten],
        &b[vorn..b.len() - hinten],
        &mut alle,
    );
    alle.extend(a[a.len() - hinten..].iter().map(|z| (Art::Gleich, *z)));

    let mut zeigen = vec![false; alle.len()];
    for (i, _) in alle
        .iter()
        .enumerate()
        .filter(|(_, (art, _))| *art != Art::Gleich)
    {
        let bis = (i + RAND + 1).min(alle.len());
        zeigen[i.saturating_sub(RAND)..bis].fill(true);
    }
    let (mut aus, mut nr, mut zuletzt) = (Vec::new(), 1usize, true);
    for ((art, z), ja) in alle.into_iter().zip(zeigen) {
        if ja {
            if !zuletzt {
                aus.push(format!("@@ Zeile {nr}"));
            }
            let vor = match art {
                Art::Gleich => ' ',
                Art::Weg => '-',
                Art::Neu => '+',
            };
            aus.push(format!("{vor}{z}"));
        }
        zuletzt = ja;
        nr += usize::from(art != Art::Weg);
    }
    aus
}

/// Zeilen ohne ihr Ende; ein `\r` bleibt stehen, damit auch ein Wechsel der Zeilenenden auffällt.
fn zeilen(t: &str) -> Vec<&str> {
    if t.is_empty() {
        return Vec::new();
    }
    t.strip_suffix('\n').unwrap_or(t).split('\n').collect()
}

fn mitte<'t>(a: &[&'t str], b: &[&'t str], aus: &mut Vec<(Art, &'t str)>) {
    let breite = b.len() + 1;
    if a.is_empty() || b.is_empty() || (a.len() + 1).saturating_mul(breite) > MAX_ZELLEN {
        aus.extend(a.iter().map(|z| (Art::Weg, *z)));
        aus.extend(b.iter().map(|z| (Art::Neu, *z)));
        return;
    }
    // Länge der längsten gemeinsamen Folge ab (i, j)
    let mut l = vec![0u32; (a.len() + 1) * breite];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            l[i * breite + j] = if a[i] == b[j] {
                l[(i + 1) * breite + j + 1] + 1
            } else {
                l[(i + 1) * breite + j].max(l[i * breite + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            aus.push((Art::Gleich, a[i]));
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && l[(i + 1) * breite + j] >= l[i * breite + j + 1])
        {
            aus.push((Art::Weg, a[i]));
            i += 1;
        } else {
            aus.push((Art::Neu, b[j]));
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_die_umgebung_einer_aenderung() {
        let alt: String = (1..=20).map(|n| format!("z{n}\n")).collect();
        let neu = alt.replace("z10\n", "neu\nz10b\n");
        assert_eq!(
            unterschied(&alt, &neu),
            [
                "@@ Zeile 7",
                " z7",
                " z8",
                " z9",
                "-z10",
                "+neu",
                "+z10b",
                " z11",
                " z12",
                " z13"
            ]
        );
        assert!(unterschied(&alt, &alt).is_empty());
    }

    #[test]
    fn neu_leer_und_zeilenenden() {
        assert_eq!(unterschied("", "a\nb\n"), ["+a", "+b"]);
        assert_eq!(unterschied("a\n", ""), ["-a"]);
        assert_eq!(unterschied("a\n", "a\r\n"), ["-a", "+a\r"]);
        assert_eq!(
            unterschied("a\nb\nc\n", "b\nc\nd\n"),
            ["-a", " b", " c", "+d"]
        );
    }
}
