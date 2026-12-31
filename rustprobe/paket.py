#!/usr/bin/env python3
"""T-1b Schritt 2 (ADR-047): baut das Rust-Paket eines Projekts, die fremden Pakete aus Cargo.lock.

Nur CI (und Entwicklung). Beim Pruefen laufen `cargo` und Bauskripte nie; hier laufen sie einmal vorab,
ausserhalb des Proxy. Ergebnis: <ziel>/<sha256>/ mit den Metadaten (.rmeta) und Makros der fremden
Pakete und der Liste rust-paket.json. Der Ordner heisst wie der SHA-256 der Liste; denselben Hash nennt
der Pruefplan, und der Proxy prueft vor jeder Kette jede Datei (crates/proxy-sandbox/src/rustpaket.rs).

  paket.py <projekt> <ziel> [--bau <ordner>]

Gibt den Hash aus. Eigene Pakete des Projekts kommen nie hinein.
"""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

MAKROS = (".dll", ".so", ".dylib")
# Makros sind DLLs, die `rustc` im Container laedt. Mit MSVC braeuchten sie sonst vcruntime140.dll, die ein
# Rechner ohne die Laufzeit von Visual C++ nicht hat. RUSTFLAGS erreicht sie wegen `--target` nicht.
HUELLE = """use std::{env, process};
fn main() {
    let mut a: Vec<_> = env::args_os().skip(1).collect();
    let makro = a.windows(2).any(|w| w[0] == "--crate-type" && w[1] == "proc-macro");
    if makro {
        a.push("-Ctarget-feature=+crt-static".into());
    }
    let s = process::Command::new(&a[0]).args(&a[1..]).status().expect("rustc");
    process::exit(s.code().unwrap_or(1));
}
"""


def ausgabe(zeile, ordner, **mehr):
    return subprocess.run(zeile, cwd=ordner, check=True, stdout=subprocess.PIPE, text=True, encoding="utf-8", **mehr).stdout


def compiler(projekt):
    felder = dict(z.split(": ", 1) for z in ausgabe(["rustc", "-vV"], projekt).splitlines() if ": " in z)
    return felder["release"], felder["commit-hash"], felder["host"]


def bauen(projekt, bau, ziel):
    """Alle Teile des Projekts pruefen lassen; je fremdem Paket seine Datei. `--target` trennt, was nur
    Bauskripte und Makros brauchen (syn, cc), von dem, was der Code des Projekts sieht."""
    heim = os.environ.get("CARGO_HOME") or str(Path.home() / ".cargo")
    umgebung = dict(os.environ, CARGO_TARGET_DIR=str(bau), CARGO_INCREMENTAL="0",
                    CARGO_ENCODED_RUSTFLAGS=f"--remap-path-prefix={heim}=cargo")
    if ziel.endswith("-windows-msvc"):
        bau.mkdir(parents=True, exist_ok=True)
        quelle, huelle = bau / "huelle.rs", bau / "huelle.exe"
        quelle.write_text(HUELLE, encoding="utf-8")
        subprocess.run(["rustc", "--edition=2021", "-o", str(huelle), str(quelle)], cwd=projekt, check=True)
        umgebung["RUSTC_WRAPPER"] = str(huelle)
    zeile = ["cargo", "check", "--workspace", "--all-targets", "--locked", "--target", ziel, "--message-format=json"]
    dateien = {}
    for z in ausgabe(zeile, projekt, env=umgebung).splitlines():
        m = json.loads(z)
        if m.get("reason") != "compiler-artifact" or not m["package_id"].startswith("registry+"):
            continue
        arten = m["target"]["kind"]
        if "custom-build" in arten:
            continue
        makro = "proc-macro" in arten
        passend = [Path(f) for f in m["filenames"] if Path(f).suffix in (MAKROS if makro else (".rmeta",))]
        if not makro:
            passend = [f for f in passend if ziel in f.parts]
        if passend:
            dateien[m["package_id"]] = (passend[0], m["target"]["name"].replace("-", "_"), m["features"])
    return dateien


def paket(projekt, ziel, bau):
    version, commit, host = compiler(projekt)
    dateien = bauen(projekt, bau, host)
    metadaten = json.loads(ausgabe(["cargo", "metadata", "--locked", "--format-version", "1"], projekt))
    angaben = {p["id"]: p for p in metadaten["packages"]}
    liste = {"version": 1, "rustc": version, "commit": commit, "ziel": host, "dateien": [], "pakete": []}
    for kennung, (datei, krate, features) in sorted(dateien.items(), key=lambda x: x[1][0].name):
        inhalt, p = datei.read_bytes(), angaben[kennung]
        liste["dateien"].append({"name": datei.name, "groesse": len(inhalt), "sha256": hashlib.sha256(inhalt).hexdigest()})
        liste["pakete"].append({
            "name": p["name"], "version": p["version"], "krate": krate, "features": sorted(features),
            "vorgabe": "default" in features or "default" not in p["features"],
            "lizenz": p["license"] or "unbekannt", "datei": datei.name,
        })
    text = json.dumps(liste, indent=1, sort_keys=True).encode()
    summe = hashlib.sha256(text).hexdigest()
    ordner = Path(ziel) / summe
    ordner.mkdir(parents=True)
    for datei, _, _ in dateien.values():
        shutil.copyfile(datei, ordner / datei.name)
    (ordner / "rust-paket.json").write_bytes(text)
    return summe, liste


def main():
    a = argparse.ArgumentParser()
    a.add_argument("projekt")
    a.add_argument("ziel")
    a.add_argument("--bau", help="Bauordner (sonst ein eigener, der danach verschwindet)")
    a = a.parse_args()
    with tempfile.TemporaryDirectory() as eigener:
        summe, liste = paket(a.projekt, a.ziel, Path(a.bau or eigener).resolve())
    groesse = sum(d["groesse"] for d in liste["dateien"])
    print(f"{len(liste['pakete'])} fremde Pakete, {groesse / 1e6:.1f} MB, rustc {liste['rustc']}", file=sys.stderr)
    print(summe)


if __name__ == "__main__":
    main()
