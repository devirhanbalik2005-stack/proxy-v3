use std::{env, fs, path::Path};

fn main() {
    let ziel = Path::new(&env::var("OUT_DIR").unwrap()).join("erzeugt.rs");
    fs::write(ziel, "pub const ERZEUGT: u32 = 7;\n").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
