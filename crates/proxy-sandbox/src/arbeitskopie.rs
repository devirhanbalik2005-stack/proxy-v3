//! Arbeitskopien des Profils `shell` (ADR-048): Kennung und Rechte.
//!
//! Jede Arbeitskopie gehoert genau einer Kennung, einer SID der Form `S-1-15-3-1024-<8 Werte>`. Der Broker leitet sie
//! aus der `kopie_id` ab und gibt sie dem Lauf als einzige Faehigkeit mit. Windows verbindet damit kein Recht; sie
//! oeffnet nur Ordner, deren DACL sie nennt. So erreicht ein Lauf keine andere Arbeitskopie. Der Broker aendert keine
//! Rechte, also muss die Arbeitskopie schon mit ihnen entstehen: [`anlegen`].
//!
//! Dateien muessen in der Arbeitskopie neu entstehen (anlegen oder kopieren). Eine hinein verschobene Datei behaelt
//! ihre alten Rechte.

use crate::protokoll::JobId;

/// Kennung einer Arbeitskopie: SHA-256 von `proxy-psb-kopie-v1:<kopie_id>` als acht 32-Bit-Zahlen, niedrigstes Byte
/// zuerst.
pub fn kennung(kopie_id: &JobId) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(format!("proxy-psb-kopie-v1:{}", kopie_id.as_str()));
    let mut s = String::from("S-1-15-3-1024");
    for w in h.chunks_exact(4) {
        s.push('-');
        s.push_str(&u32::from_le_bytes([w[0], w[1], w[2], w[3]]).to_string());
    }
    s
}

/// DACL einer Arbeitskopie: der eigene Benutzer, SYSTEM und Administratoren voll; die Kennung darf lesen, schreiben,
/// ausfuehren und loeschen, aber keine Rechte aendern. Nichts wird vom Elternordner geerbt.
#[cfg_attr(not(windows), allow(dead_code))]
fn sddl(benutzer: &str, kopie_id: &JobId) -> String {
    format!(
        "D:P(A;OICI;FA;;;{benutzer})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;{})",
        kennung(kopie_id)
    )
}

/// Legt `<kopie_basis>\kopie_<kopie_id>` neu und leer an. Ein vorhandener Eintrag ist ein Fehler.
#[cfg(windows)]
pub fn anlegen(
    kopie_basis: &std::path::Path,
    kopie_id: &JobId,
) -> std::io::Result<std::path::PathBuf> {
    let pfad = kopie_basis.join(format!("kopie_{}", kopie_id.as_str()));
    crate::win::ordner_anlegen(&pfad, &sddl(&crate::win::benutzer_sid_text()?, kopie_id))?;
    Ok(pfad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kennung_wie_im_broker() {
        // derselbe Wert in broker/tests/test_psb_win.c (TestKopieSid)
        let id = JobId::neu("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f").expect("id");
        let k = "S-1-15-3-1024-3612363488-34328072-3177569089-2227846388-492342751-2074156439-532435390-4167231145";
        assert_eq!(kennung(&id), k);
        let d = sddl("S-1-5-21-1-2-3-1001", &id);
        assert!(d.starts_with("D:P(") && d.ends_with(&format!("(A;OICI;0x1301bf;;;{k})")));
        assert!(!d.contains("S-1-15-2") && !d.contains(";AC)"));
    }

    #[cfg(windows)]
    #[test]
    fn anlegen_nur_neu() {
        let d = tempfile::tempdir().expect("tempdir");
        let id = JobId::zufaellig().expect("zufall");
        let p = anlegen(d.path(), &id).expect("anlegen");
        std::fs::write(p.join("a.txt"), "x").expect("schreiben");
        assert!(anlegen(d.path(), &id).is_err());
    }
}
