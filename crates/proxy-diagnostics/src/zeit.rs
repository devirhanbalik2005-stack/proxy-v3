//! Zeitangaben: UTC in Mikrosekunden seit 1970 und ihre Schreibweise. Dauern misst der Schreiber mit
//! der monotonen Uhr; UTC dient nur als Anker je Datei.

use std::time::{SystemTime, UNIX_EPOCH};

/// UTC jetzt in Mikrosekunden seit 1970 (0, wenn die Uhr davor steht).
pub fn utc_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_micros()).ok())
        .unwrap_or(0)
}

/// `2026-12-25T11:15:03.123456Z`; rechnet nach dem gregorianischen Kalender ohne Schaltsekunden.
pub fn iso(utc_us: i64) -> String {
    let s = utc_us.div_euclid(1_000_000);
    let us = utc_us.rem_euclid(1_000_000);
    let (tag, rest) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // Tage seit 1970 in Jahr, Monat, Tag (Kalender in Zyklen von 400 Jahren, Jahresbeginn im März)
    let z = tag + 719_468;
    let zyklus = z.div_euclid(146_097);
    let t = z.rem_euclid(146_097);
    let jahr_im_zyklus = (t - t / 1_460 + t / 36_524 - t / 146_096) / 365;
    let tag_im_jahr = t - (365 * jahr_im_zyklus + jahr_im_zyklus / 4 - jahr_im_zyklus / 100);
    let m = (5 * tag_im_jahr + 2) / 153;
    let d = tag_im_jahr - (153 * m + 2) / 5 + 1;
    let monat = if m < 10 { m + 3 } else { m - 9 };
    let jahr = jahr_im_zyklus + zyklus * 400 + i64::from(monat <= 2);
    format!(
        "{jahr:04}-{monat:02}-{d:02}T{:02}:{:02}:{:02}.{us:06}Z",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_bekannte_werte() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000000Z");
        assert_eq!(iso(951_782_400_000_000), "2000-02-29T00:00:00.000000Z");
        assert_eq!(iso(1_798_197_303_123_456), "2026-12-25T11:15:03.123456Z");
        assert_eq!(iso(4_107_542_399_999_999), "2100-02-28T23:59:59.999999Z");
        assert_eq!(iso(4_107_542_400_000_000), "2100-03-01T00:00:00.000000Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59.999999Z");
    }

    #[test]
    fn jetzt_ist_nach_2026() {
        assert!(utc_us() > 1_767_225_600_000_000);
    }
}
