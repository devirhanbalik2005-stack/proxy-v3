include!(concat!(env!("OUT_DIR"), "/erzeugt.rs"));
makro::antwort!();

pub fn summe(a: u32, b: u32) -> u32 {
    a + b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makro_und_bauskript() {
        assert_eq!(antwort(), 42);
        assert_eq!(ERZEUGT, 7);
    }

    #[test]
    fn rechnet() {
        assert_eq!(summe(2, 3), 5);
    }
}
