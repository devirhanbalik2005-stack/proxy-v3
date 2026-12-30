#!/usr/bin/env python3
"""T-1b Schritt 2 (ADR-047): stellt die Rust-Faelle aus den Messungen K2, K2b, K3 und K3b wieder her.

Nur CI und Entwicklung. Jeder Fall ist der Stand, den ein Modell am Ende eines Auftrags hinterliess:
die eingefrorene Basis des Aufgabenpakets, dazu sein Patch (rustprobe/faelle/<fall>.patch, nur .rs und
Cargo.toml). `ref-*` sind die Musterloesungen des Aufgabenpakets. Was jeder Fall ergeben muss, steht in
rustprobe/faelle/soll.json (ermittelt mit `cargo check --workspace --all-targets`, siehe `--soll`).

  faelle.py <repo> <ziel>            legt <ziel>/<fall>/... an
  faelle.py <repo> <ziel> --soll     dazu: fragt cargo und schreibt soll.json neu (nur Entwicklung)
"""
import argparse
import concurrent.futures
import io
import json
import os
import shutil
import subprocess
import tarfile
from pathlib import Path

BASIS = "e32301cfcdf1fc751b3c96c8bae1b20d571b6d17"
TEILE = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates"]
MUSTER = ["C01", "C02", "C03", "C04", "C05", "C06", "F02"]


def git(ordner, *zeile, **mehr):
    # Der Zielordner darf in einem anderen Repository liegen: git soll es dort nicht suchen
    umgebung = dict(os.environ, GIT_CEILING_DIRECTORIES=str(Path(ordner).parent))
    return subprocess.run(["git", *zeile], cwd=ordner, check=True, env=umgebung, **mehr)


def patches(repo):
    alle = {f"ref-{m}": repo / "bench/aufgabenpaket/pruefung" / m / "referenz.patch" for m in MUSTER}
    alle.update({p.stem: p for p in sorted((repo / "rustprobe/faelle").glob("*.patch"))})
    return alle


def anlegen(repo, ziel):
    archiv = git(repo, "-c", "core.autocrlf=false", "archive", BASIS, *TEILE, stdout=subprocess.PIPE).stdout
    for name, patch in patches(repo).items():
        ordner = ziel / name
        ordner.mkdir(parents=True)
        with tarfile.open(fileobj=io.BytesIO(archiv)) as t:
            t.extractall(ordner, filter="data")
        if patch.stat().st_size:
            git(ordner, "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn",
                "--include=Cargo.toml", "--include=crates/*", str(patch.resolve()))


def meldungen(ordner, bau):
    """Fehler laut cargo als `[Code] Datei:Zeile`, sortiert."""
    umgebung = dict(os.environ, CARGO_TARGET_DIR=str(bau), CARGO_INCREMENTAL="0", CARGO_NET_OFFLINE="true")
    aus = subprocess.run(["cargo", "check", "--workspace", "--all-targets", "--keep-going", "--message-format=json"],
                         cwd=ordner, env=umgebung, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    stellen = set()
    for z in aus.stdout.splitlines():
        m = json.loads(z)
        d = m.get("message") or {}
        if m.get("reason") != "compiler-message" or d.get("level") != "error" or not d.get("spans"):
            continue
        s = next(s for s in d["spans"] if s["is_primary"])
        # Fehler in einem Makro der Standardbibliothek: die Stelle im Projekt, die es aufruft
        while s["expansion"] and not s["file_name"].startswith("crates"):
            s = s["expansion"]["span"]
        stellen.add(f"[{(d.get('code') or {}).get('code', '')}] {s['file_name']}:{s['line_start']}")
    if bool(stellen) != bool(aus.returncode):
        raise SystemExit(f"{ordner}: cargo endet mit {aus.returncode} ohne passende Meldung\n{aus.stderr[-2000:]}")
    return sorted(stellen)


def soll(repo, ziel):
    """Jeder Fall bekommt einen eigenen Bauordner: cargo haelt gleichnamige Pakete zweier Faelle sonst fuer
    dieselben. Geteilt (als Verweis) sind nur die fremden Pakete."""
    namen, basis = sorted(patches(repo)), ziel.parent / "bau-basis"
    if meldungen(ziel / "ref-C01", basis):
        raise SystemExit("ref-C01 baut nicht")
    for d in basis.rglob("*proxy[-_]*"):
        shutil.rmtree(d) if d.is_dir() else d.unlink(missing_ok=True)

    def fall(name):
        bau = ziel.parent / f"bau-{name}"
        shutil.copytree(basis, bau, copy_function=os.link)
        try:
            return name, meldungen(ziel / name, bau)
        finally:
            shutil.rmtree(bau)

    with concurrent.futures.ThreadPoolExecutor(3) as ex:
        alle = dict(ex.map(fall, namen))
    shutil.rmtree(basis)
    text = json.dumps(alle, indent=1, ensure_ascii=False) + "\n"
    (repo / "rustprobe/faelle/soll.json").write_text(text, encoding="utf-8")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("repo", type=Path)
    a.add_argument("ziel", type=Path)
    a.add_argument("--soll", action="store_true")
    a = a.parse_args()
    ziel = a.ziel.resolve()
    anlegen(a.repo.resolve(), ziel)
    if a.soll:
        soll(a.repo.resolve(), ziel)
    shutil.copyfile(a.repo / "rustprobe/faelle/soll.json", ziel / "soll.json")
    werte = json.loads((ziel / "soll.json").read_text(encoding="utf-8"))
    print(f"{len(werte)} Faelle, davon {sum(bool(w) for w in werte.values())} mit Baufehlern")


if __name__ == "__main__":
    main()
