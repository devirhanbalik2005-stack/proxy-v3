//! Zeitspannen als Text.

/// Sekunden als `h:mm:ss`.
pub fn als_text(sekunden: u32) -> String {
    let stunden = sekunden / 3600;
    let minuten = sekunden / 60;
    format!("{stunden}:{minuten:02}:{:02}", sekunden % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unter_einer_stunde() {
        assert_eq!(als_text(75), "0:01:15");
    }

    #[test]
    fn ueber_einer_stunde() {
        assert_eq!(als_text(3675), "1:01:15");
    }
}
