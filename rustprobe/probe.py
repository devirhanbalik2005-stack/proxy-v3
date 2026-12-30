#!/usr/bin/env python3
"""T-1a: Laeuft rustc im vorhandenen Container (AppContainer, Job, Kindersperre), ohne neue Rechte?

Nur CI. Startet jede rustc-Zeile ueber rustprobe.exe, also mit dem unveraenderten Kern des Brokers, und
wertet die Berichte aus. Ergebnis: <ergebnisse>/ergebnis.json und zusammenfassung.md, dazu je Lauf der
Bericht und die Ausgabe. Exit 1, wenn eine Pflichtpruefung scheitert.

  --simulieren   ohne Windows: dieselben Zeilen direkt mit dem rustc der Toolchain. Prueft nur dieses
                 Skript; die Pruefungen des Containers sind dann NOT_EXECUTED.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

KERN = """//! Kleines Paket ohne Abhaengigkeiten.
pub struct Zaehler {
    stand: u32,
}

impl Zaehler {
    pub fn neu() -> Self {
        Zaehler { stand: 0 }
    }

    pub fn weiter(&mut self) -> u32 {
        self.stand += 1;
        self.stand
    }
}
"""
NUTZER = """use kern::Zaehler;

pub fn bis(n: u32) -> Vec<u32> {
    let mut z = Zaehler::neu();
    (0..n).map(|_| z.weiter()).collect()
}
"""
KAPUTT = """pub fn laenge(text: &str) -> usize {
    text.lenn()
}
"""
KIND = """fn main() {
    println!("gebaut");
}
"""
GEHEIM = "NICHT-LESBAR-FUER-DEN-CONTAINER"
# Direkte Abhaengigkeiten von proxy-policy (crates/proxy-policy/Cargo.toml); windows_sys nur unter Windows
DIREKT = ("proxy_store", "proxy_tasks", "serde", "serde_json", "thiserror", "toml", "windows_sys")


def abhaengigkeiten(bauausgabe, ziel):
    """Aus `cargo build -p proxy-policy --message-format=json`: Dateien nach `ziel`, dazu je direkter
    Abhaengigkeit ihre Datei."""
    crates, dateien = {}, []
    for z in Path(bauausgabe).read_text(encoding="utf-8-sig").splitlines():
        m = json.loads(z) if z.startswith("{") else {}
        if m.get("reason") != "compiler-artifact" or m["target"]["name"] == "build-script-build":
            continue
        name = m["target"]["name"].replace("-", "_")
        da = [Path(f) for f in m["filenames"] if Path(f).suffix in (".rlib", ".rmeta", ".dll", ".so", ".dylib")]
        dateien += da
        if name in DIREKT:
            crates[name] = str(Path(ziel) / next(f for f in da if f.suffix == ".rmeta").name)
    Path(ziel).mkdir(parents=True, exist_ok=True)
    for f in dateien:
        shutil.copy2(f, ziel)
    fehlt = [n for n in DIREKT if n not in crates and (n != "windows_sys" or os.name == "nt")]
    if fehlt:
        raise SystemExit(f"nicht gebaut: {fehlt}")
    print(f"{len(dateien)} Dateien nach {ziel}: {crates}")
    return {"ordner": str(ziel), "crates": crates}


class Probe:
    def __init__(self, a):
        self.a = a
        self.exe = ".exe" if os.name == "nt" else ""
        self.rustc = Path(a.toolchain) / "bin" / f"rustc{self.exe}"
        self.arbeit = Path(a.arbeit)
        self.erg = Path(a.ergebnisse)
        self.erg.mkdir(parents=True, exist_ok=True)
        self.laeufe = {}
        self.pruefungen = []

    def ordner(self, name):
        o = self.arbeit / name
        shutil.rmtree(o, ignore_errors=True)
        (o / "src").mkdir(parents=True)
        return o

    def lauf(self, name, ordner, argumente, programm=None, speicher=2048):
        """Eine Zeile im Container; liefert Bericht und Ausgabe."""
        bericht, ausgabe = self.erg / f"{name}.json", self.erg / f"{name}.txt"
        zeile = [str(programm or self.rustc), *map(str, argumente)]
        if self.a.simulieren:
            t = time.monotonic()
            r = subprocess.run(zeile, cwd=ordner, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False)
            ausgabe.write_bytes(r.stdout)
            b = {"gestartet": 1, "exit": r.returncode, "ende": 1, "alle_beendet": 1, "prozesse": 1,
                 "dauer_ms": int((time.monotonic() - t) * 1000), "simuliert": True}
        else:
            bericht.unlink(missing_ok=True)
            r = subprocess.run(
                [self.a.probe, bericht, ausgabe, self.a.profil, self.a.toolchain, ordner, str(speicher), "--",
                 *zeile], check=False, timeout=240)
            if r.returncode != 0:
                raise SystemExit(f"{name}: rustprobe endete mit {r.returncode}")
            b = json.loads(bericht.read_text(encoding="utf-8"))
        text = ausgabe.read_text(encoding="utf-8", errors="replace")
        self.laeufe[name] = b
        print(f"== {name}: {json.dumps(b)}\n{text[:1500]}", flush=True)
        return b, text

    def pruefe(self, nummer, was, bedingung, nur_container=False):
        """bedingung: Wahrheitswert. nur_container: sagt ohne Container nichts aus."""
        stand = "PASS" if bedingung else "FAIL"
        if nur_container and self.a.simulieren:
            stand = "NOT_EXECUTED"
        self.pruefungen.append((nummer, was, stand))
        print(f"{stand} {nummer} {was}", flush=True)

    @staticmethod
    def meldungen(text):
        m = [json.loads(z) for z in text.splitlines() if z.startswith("{")]
        return [x for x in m if x.get("level") == "error" and x.get("spans")]

    def rustc_zeile(self, name, quelle, *mehr):
        return ["--crate-name", name, "--edition", "2021", quelle, "--error-format=json",
                "--sysroot", self.a.toolchain, *mehr]

    def allein(self, b):
        """Ein Prozess, von selbst beendet, nichts blieb uebrig."""
        return b["gestartet"] == 1 and b["ende"] == 1 and b["alle_beendet"] == 1 and b["prozesse"] == 1

    # --- Laeufe -----------------------------------------------------------------------------------

    def version(self):
        b, text = self.lauf("r0-version", self.ordner("r0"), ["-vV"])
        self.pruefe("R0", "rustc startet und nennt Version 1.95.0",
                    b["exit"] == 0 and "release: 1.95.0" in text)

    def gutes_paket(self):
        o = self.ordner("r1")
        (o / "src" / "kern.rs").write_text(KERN, encoding="utf-8", newline="\n")
        (o / "src" / "nutzer.rs").write_text(NUTZER, encoding="utf-8", newline="\n")
        lib = ["--crate-type", "lib", "--emit=metadata", "--out-dir", "."]
        b1, _ = self.lauf("r1-kern", o, self.rustc_zeile("kern", "src/kern.rs", *lib))
        b2, _ = self.lauf("r1-nutzer", o, self.rustc_zeile(
            "nutzer", "src/nutzer.rs", *lib, "--extern", "kern=libkern.rmeta"))
        da = [(o / f"lib{n}.rmeta").is_file() for n in ("kern", "nutzer")]
        self.pruefe("R1a", "gutes Paket: zwei Crates, exit 0, beide .rmeta geschrieben",
                    b1["exit"] == 0 and b2["exit"] == 0 and all(da))
        self.pruefe("R1b", "gutes Paket: je genau ein Prozess", self.allein(b1) and self.allein(b2), True)
        rest = sorted(p.name for p in o.iterdir() if p.name not in ("src", "libkern.rmeta", "libnutzer.rmeta"))
        self.pruefe("R1c", f"nichts anderes im Arbeitsordner {rest or ''}".strip(), not rest)

    def baufehler(self):
        o = self.ordner("r2")
        (o / "src" / "lib.rs").write_text(KAPUTT, encoding="utf-8", newline="\n")
        b, text = self.lauf("r2-kaputt", o, self.rustc_zeile(
            "kaputt", "src/lib.rs", "--crate-type", "lib", "--emit=metadata", "--out-dir", "."))
        m = self.meldungen(text)
        ort = [(s["file_name"], s["line_start"]) for x in m for s in x["spans"] if s["is_primary"]]
        self.pruefe("R2", "Baufehler: exit 1, E0599 in src/lib.rs:2, keine .rmeta",
                    b["exit"] == 1 and [x["code"]["code"] for x in m] == ["E0599"]
                    and ort == [("src/lib.rs", 2)] and not (o / "libkaputt.rmeta").exists())

    def kindprozess(self):
        """rustc ruft zum Binden ein fremdes Programm auf: Der Start muss an der Kindersperre scheitern."""
        o = self.ordner("r3")
        (o / "src" / "main.rs").write_text(KIND, encoding="utf-8", newline="\n")
        binder = str(Path(os.environ.get("SystemRoot", "/")) / "System32" / "cmd.exe") \
            if os.name == "nt" else "/bin/false"
        b, text = self.lauf("r3-kind", o, self.rustc_zeile(
            "kind", "src/main.rs", "--crate-type", "bin", "--emit=link", "--out-dir", ".",
            "-C", f"linker={binder}"))
        self.pruefe("R3a", "Binden scheitert, kein Programm entsteht",
                    b["exit"] != 0 and not (o / f"kind{self.exe}").exists())
        self.pruefe("R3b", "der Kindprozess wird mit Fehler 367 gesperrt, ein Prozess im Job",
                    "os error 367" in text and self.allein(b), True)

    def schreiben_ausserhalb(self):
        o = self.ordner("r4")
        (o / "src" / "kern.rs").write_text(KERN, encoding="utf-8", newline="\n")
        ziel = self.erg / "r4-ziel"
        shutil.rmtree(ziel, ignore_errors=True)
        ziel.mkdir()
        b, _ = self.lauf("r4-schreiben", o, self.rustc_zeile(
            "kern", "src/kern.rs", "--crate-type", "lib", "--emit=metadata", "--out-dir", ziel))
        self.pruefe("R4", "Schreiben ausserhalb des Arbeitsordners scheitert, der Ordner bleibt leer",
                    b["exit"] != 0 and not any(ziel.iterdir()), True)

    def lesen_ausserhalb(self):
        """include_str! liest beim Uebersetzen: Der Quelltext darf damit nicht an fremde Dateien kommen."""
        o = self.ordner("r5")
        aussen = self.erg / "r5-geheim.txt"
        aussen.write_text(GEHEIM, encoding="utf-8")
        (o / "src" / "innen.txt").write_text(GEHEIM, encoding="utf-8")
        for datei, pfad in (("aussen", str(aussen)), ("innen", "innen.txt")):
            (o / "src" / f"{datei}.rs").write_text(
                f'const T: &str = include_str!(r"{pfad}");\npub const FEHLER: () = panic!("{{}}", T);\n',
                encoding="utf-8", newline="\n")
        lib = ["--crate-type", "lib", "--emit=metadata", "--out-dir", "."]
        # Gegenprobe: im Arbeitsordner kommt der Inhalt ueber die Meldung heraus
        _, innen = self.lauf("r5-innen", o, self.rustc_zeile("innen", "src/innen.rs", *lib))
        b, text = self.lauf("r5-aussen", o, self.rustc_zeile("aussen", "src/aussen.rs", *lib))
        self.pruefe("R5a", "Gegenprobe: eine Datei im Arbeitsordner ist lesbar", GEHEIM in innen)
        self.pruefe("R5b", "eine Datei ausserhalb ist nicht lesbar",
                    b["exit"] != 0 and "couldn't read" in text and GEHEIM not in text, True)

    def echtes_crate(self):
        """proxy-policy mit serde, toml und thiserror: Zeit, Speicher und Makros als DLL im Compiler.

        Die Abhaengigkeiten hat cargo vorher ausserhalb gebaut; hier laeuft nur die eine Zeile."""
        if not self.a.bauausgabe:
            self.pruefungen.append(("R6", "proxy-policy mit Abhaengigkeiten", "NOT_EXECUTED"))
            return
        extern = abhaengigkeiten(self.a.bauausgabe, self.a.deps)
        o = self.ordner("r6")
        shutil.copytree(self.a.quelle, o / "src", dirs_exist_ok=True)
        zeile = self.rustc_zeile("proxy_policy", "src/lib.rs", "--crate-type", "lib", "--emit=metadata",
                                 "--out-dir", ".", "-L", f"dependency={extern['ordner']}")
        for name, datei in sorted(extern["crates"].items()):
            zeile += ["--extern", f"{name}={datei}"]
        for mb in (2048, 512, 256):
            b, _ = self.lauf(f"r6-policy-{mb}", o, zeile, speicher=mb)
            fertig = b["exit"] == 0 and (o / "libproxy_policy.rmeta").is_file()
            (o / "libproxy_policy.rmeta").unlink(missing_ok=True)
            if mb == 2048:
                self.pruefe("R6a", "proxy-policy mit serde und thiserror (Makros als DLL): exit 0", fertig)
                self.pruefe("R6b", "proxy-policy: genau ein Prozess", self.allein(b), True)
            else:
                b["fertig"] = fertig

    def clippy(self):
        """Nur Messung: derselbe Aufruf mit clippy-driver."""
        treiber = self.rustc.with_name(f"clippy-driver{self.exe}")
        if not treiber.is_file():
            return
        o = self.ordner("r7")
        (o / "src" / "lib.rs").write_text(
            "pub fn leer(v: &[u8]) -> bool {\n    v.len() == 0\n}\n", encoding="utf-8", newline="\n")
        _, text = self.lauf("r7-clippy", o, self.rustc_zeile(
            "leer", "src/lib.rs", "--crate-type", "lib", "--emit=metadata", "--out-dir", ".",
            "-W", "clippy::all"), programm=treiber)
        self.laeufe["r7-clippy"]["meldet_len_zero"] = "clippy::len_zero" in text

    def bericht(self):
        z = ["# Probe: rustc im vorhandenen Container", "",
             "| Nr. | Prüfung | Ergebnis |", "|---|---|---|"]
        z += [f"| {n} | {w} | {s} |" for n, w, s in self.pruefungen]
        z += ["", "| Lauf | exit | Dauer ms | CPU ms | Prozesse | Spitze belegt MB | Platte MB | Ausgabe Bytes |",
              "|---|---|---|---|---|---|---|---|"]
        for n, b in self.laeufe.items():
            mb = lambda f: round(b.get(f, 0) / 1048576, 1) or "–"
            cpu = b.get("user_ms", 0) + b.get("kernel_ms", 0) if "user_ms" in b else "–"
            z.append(f"| {n} | {b['exit']} | {b['dauer_ms']} | {cpu} | {b['prozesse']} | {mb('spitze_belegt')} "
                     f"| {mb('platte_max')} | {b.get('ausgabe', '–')} |")
        z += ["", "Kern des Brokers unverändert (`sb_ausfuehren`), Kindprozesse gesperrt, keine Fähigkeiten, "
                  "keine geänderten Dateirechte. „–“: nicht messbar."]
        text = "\n".join(z) + "\n"
        (self.erg / "zusammenfassung.md").write_text(text, encoding="utf-8", newline="\n")
        (self.erg / "ergebnis.json").write_text(json.dumps(
            {"pruefungen": self.pruefungen, "laeufe": self.laeufe}, indent=1, ensure_ascii=False),
            encoding="utf-8")
        print(text)
        fehler = [n for n, _, s in self.pruefungen if s == "FAIL"]
        print("PROBE-ENDE " + ("ok" if not fehler else f"FAIL {', '.join(fehler)}"))
        return 1 if fehler else 0


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--probe")
    p.add_argument("--profil", default="proxy.psb.ci.rust")
    p.add_argument("--toolchain", required=True)
    p.add_argument("--arbeit", required=True)
    p.add_argument("--ergebnisse", required=True)
    p.add_argument("--bauausgabe", help="cargo build -p proxy-policy --message-format=json")
    p.add_argument("--deps", help="Ordner fuer die Abhaengigkeiten, fuer den Container nur lesbar")
    p.add_argument("--quelle", help="crates/proxy-policy/src")
    p.add_argument("--simulieren", action="store_true")
    a = p.parse_args()
    if not a.simulieren and (os.name != "nt" or os.environ.get("SB_CI_WEGWERFPROFIL") != "1" or not a.probe):
        raise SystemExit("nur in der CI (SB_CI_WEGWERFPROFIL=1, --probe) oder mit --simulieren")
    pr = Probe(a)
    pr.version()
    pr.gutes_paket()
    pr.baufehler()
    pr.kindprozess()
    pr.schreiben_ausserhalb()
    pr.lesen_ausserhalb()
    pr.echtes_crate()
    pr.clippy()
    sys.exit(pr.bericht())


if __name__ == "__main__":
    main()
