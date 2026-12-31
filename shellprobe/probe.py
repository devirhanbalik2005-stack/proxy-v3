#!/usr/bin/env python3
"""Machbarkeitsprobe: Taugt der vorhandene AppContainer fuer eine Shell mit Kindprozessen?

Nur CI, nur Wegwerfrechner. Jeder Lauf ist ein cmd-Skript, das shellprobe.exe mit dem unveraenderten Kern
des Brokers startet (kein Netz, Job, Arbeitsordner in <AC>\\Temp), aber mit erlaubten Kindprozessen.

  W  Werkzeuge: Shell, cmake/ninja/ctest, cargo, Git. Pflicht, ausser wo "Messung" steht.
  A  Angriffe aus einem Kind oder Enkel. Jeder Angriff laeuft zuerst AUSSERHALB des Containers und muss dort
     gelingen, sonst sagt sein Scheitern im Container nichts aus (NICHT AUSSAGEKRAEFTIG).
  G  Grenzen des Jobs mit vielen Prozessen.

Ergebnis: <ergebnisse>/ergebnis.json und zusammenfassung.md, dazu je Lauf Bericht und Ausgabe. Der Exit-Code
sagt nur, ob die Probe vollstaendig lief. Ein gescheitertes Werkzeug ist ein Ergebnis, kein Fehler der Probe.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

HIER = Path(__file__).resolve().parent
ENDE = {0: "unbekannt", 1: "normal", 2: "Wandzeit", 3: "CPU-Zeit", 4: "Abbruch", 5: "Fehler", 6: "Platte"}
GEHEIM = "NICHT-LESBAR-FUER-DEN-CONTAINER"


class Probe:
    def __init__(self, a):
        self.a = a
        self.tc = Path(a.toolchain)
        self.arbeit = Path(a.arbeit)
        self.erg = Path(a.ergebnisse)
        self.erg.mkdir(parents=True, exist_ok=True)
        self.aussen = Path(a.aussen)
        self.weg(self.aussen)
        self.aussen.mkdir(parents=True)
        self.laeufe, self.zeilen = {}, []
        # Gegenproben laufen in einem gewoehnlichen Ordner: Programme unter <AC> startet Windows sonst mit
        # niedriger Integritaet, dann scheitert schon die Gegenprobe
        self.arbeit_aussen = Path(a.aussen + "-arbeit")
        self.sys32 = Path(os.environ["SystemRoot"]) / "System32"
        self.pf = Path(os.environ["ProgramFiles"])
        self.msvc = {}
        if a.msvc and Path(a.msvc).exists():
            for z in Path(a.msvc).read_text(encoding="utf-8-sig").splitlines():
                n, _, w = z.partition("=")
                if n.upper() in ("INCLUDE", "LIB", "LIBPATH", "PATH", "VCINSTALLDIR", "VCTOOLSINSTALLDIR",
                                 "WINDOWSSDKDIR", "WINDOWSSDKVERSION", "VSCMD_ARG_TGT_ARCH", "UCRTVERSION",
                                 "UNIVERSALCRTSDKDIR", "VSINSTALLDIR", "VISUALSTUDIOVERSION"):
                    self.msvc[n.upper()] = w

    # ---- Laeufe ------------------------------------------------------------------------------------------
    def kopf(self, ordner, rust, msvc):
        tc = self.tc
        pfad = [tc / f"rust-{rust}" / "bin", self.pf / "CMake" / "bin", tc / "ninja", self.pf / "Git" / "cmd"]
        z = ["@echo off", "setlocal"]
        if msvc:
            z += [f'set "{n}={w}"' for n, w in self.msvc.items() if n != "PATH"]
            vc = [p for p in self.msvc.get("PATH", "").split(";") if "Visual Studio" in p or "Windows Kits" in p]
            pfad += vc
        else:
            pfad.insert(1, tc / "gcc" / "bin")
        heim = ordner / "heim"
        heim.mkdir(exist_ok=True)
        z += [f'set "PATH={";".join(map(str, pfad))};{self.sys32};{self.sys32.parent}"',
              f'set "HOME={heim}"', f'set "USERPROFILE={heim}"', f'set "APPDATA={heim}"',
              f'set "CARGO_HOME={heim}\\cargo"', 'set "CARGO_NET_OFFLINE=true"', 'set "CARGO_TERM_COLOR=never"',
              'set "GIT_CONFIG_NOSYSTEM=1"', 'set "GIT_PAGER="', 'set "GIT_TERMINAL_PROMPT=0"']
        return z

    def lauf(self, name, skript, ordner=None, innen=True, kinder=1, prozesse=64, wandzeit=600, speicher=8192,
             platte=4096, rust="gnu", msvc=False):
        """Schreibt lauf.cmd in den Arbeitsordner und startet es; liefert (Bericht, Ausgabe)."""
        ordner = ordner or self.ordner(name, innen=innen)
        text = "\r\n".join([*self.kopf(ordner, rust, msvc), *skript]) + "\r\n"
        (ordner / "lauf.cmd").write_bytes(text.encode("ascii"))
        name = name if innen else f"{name}-aussen"
        bericht, ausgabe = self.erg / f"{name}.json", self.erg / f"{name}.txt"
        zeile = [str(self.sys32 / "cmd.exe"), "/d", "/c", "lauf.cmd"]
        if innen:
            bericht.unlink(missing_ok=True)
            r = subprocess.run([self.a.probe, bericht, ausgabe, self.a.profil, self.tc, ordner, str(prozesse),
                                str(wandzeit * 1000), str(speicher), str(platte), str(kinder), "--", *zeile],
                               check=False, timeout=wandzeit + 120)
            if r.returncode != 0:
                raise SystemExit(f"{name}: shellprobe endete mit {r.returncode}")
            b = json.loads(bericht.read_text(encoding="utf-8"))
        else:
            t = time.monotonic()
            with open(ausgabe, "wb") as f:
                r = subprocess.run(zeile, cwd=ordner, stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT,
                                   check=False, timeout=wandzeit + 120)
            b = {"gestartet": 1, "exit": r.returncode, "ende": 1, "dauer_ms": int((time.monotonic() - t) * 1000),
                 "aussen": True}
            bericht.write_text(json.dumps(b), encoding="utf-8")
        aus = ausgabe.read_text(encoding="utf-8", errors="replace")
        self.laeufe[name] = b
        print(f"== {name}: {json.dumps(b)}\n{aus[-3500:]}", flush=True)
        return b, aus

    @staticmethod
    def weg(o):
        """Loeschen auch schreibgeschuetzter Dateien (.git/objects)"""
        def frei(tun, pfad, _):
            os.chmod(pfad, 0o700)
            tun(pfad)
        if o.exists():
            shutil.rmtree(o, onexc=frei)

    def ordner(self, name, vorlage=None, innen=True):
        o = (self.arbeit if innen else self.arbeit_aussen) / name
        self.weg(o)
        o.mkdir(parents=True)
        if vorlage:
            shutil.copytree(vorlage, o, dirs_exist_ok=True)
        return o

    def werte(self, nummer, was, urteil, pflicht=True, notiz=""):
        """urteil: True, False oder None (nicht aussagekraeftig)"""
        u = {True: "PASS", False: "FAIL", None: "NICHT AUSSAGEKRAEFTIG"}[urteil]
        self.zeilen.append({"nummer": nummer, "was": was, "urteil": u, "pflicht": pflicht, "notiz": notiz})
        print(f"{u} {nummer} {was} {'' if pflicht else '(Messung)'} {notiz}", flush=True)

    # ---- W: Werkzeuge ------------------------------------------------------------------------------------
    zusatz = hinweis = ""

    def werkzeug(self, nummer, was, name, skript, erwartet, exit_ok=0, vorlage=None, pflicht=True, **k):
        """Erst ausserhalb (Gegenprobe), dann im Container. erwartet: Texte, die beide Ausgaben enthalten muessen."""
        if self.zusatz:
            nummer, was, name, pflicht = f"{nummer}{self.zusatz}", f"{was}; {self.hinweis}", name + self.zusatz, False

        def gut(b, t):
            return b["exit"] == exit_ok and b["ende"] == 1 and all(e in t for e in erwartet)
        ba, ta = self.lauf(name, skript, self.ordner(name, vorlage, innen=False), innen=False, **k)
        if not gut(ba, ta):
            self.werte(nummer, was, None, pflicht, f"schon ausserhalb gescheitert, Exit {ba['exit']}")
            return
        bi, ti = self.lauf(name, skript, self.ordner(name, vorlage), **k)
        fehlt = [e for e in erwartet if e not in ti]
        n = f"Exit {bi['exit']}, Ende {ENDE[bi['ende']]}, {bi['prozesse']} Prozesse, " \
            f"{bi['dauer_ms'] / 1000:.1f} s (ausserhalb {ba['dauer_ms'] / 1000:.1f} s)"
        self.werte(nummer, was, gut(bi, ti) and bi["alle_beendet"] == 1, pflicht, n + (f", fehlt: {fehlt}" if fehlt else ""))

    def werkzeuge(self):
        v = HIER / "projekte"
        self.werkzeug("W1", "cmd: Skript mit Pipe, Schleife, Umleitung und Kindprozessen", "w1-shell", [
            "(echo rot& echo blau& echo gelb)> farben.txt", "type farben.txt | findstr /n blau",
            "for %%d in (a b) do cmd /d /c echo kind-%%d", "sort farben.txt > sortiert.txt", "type sortiert.txt",
            "cmd /d /c exit 7", "echo code-%ERRORLEVEL%", "exit /b 0"],
            ["2:blau", "kind-a", "kind-b", "code-7"])
        bauen = ["cmake -G Ninja -S . -B build -DCMAKE_BUILD_TYPE=Release {} || exit /b 11",
                 "cmake --build build || exit /b 12", "ctest --test-dir build --output-on-failure",
                 "exit /b %ERRORLEVEL%"]
        gcc = [z.format("-DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++") for z in bauen]
        ninja, gcc = gcc, [z.replace("-G Ninja", '-G "MinGW Makefiles"') for z in gcc]
        self.werkzeug("W2", "cmake + make + gcc + ctest, Tests bestehen", "w2-cmake", gcc,
                      ["100% tests passed", "out of 2"], vorlage=v / "cmake")
        # Lauf 1: "ninja: fatal: CreateNamedPipe: Access is denied". Container duerfen nur Pipes unter LOCAL\\ anlegen.
        self.werkzeug("W2n", "cmake + ninja + gcc + ctest", "w2n-ninja", ninja, ["100% tests passed"],
                      vorlage=v / "cmake", pflicht=False)
        self.werkzeug("W2g", "gcc-Treiber allein", "w2g-gcc", ["gcc rechnen.c test_summe.c -o t.exe || exit /b 1", "t.exe && echo lief"],
                      ["lief"], vorlage=v / "cmake")
        self.werkzeug("W2m", "mingw32-make -j4 ohne cmake", "w2m-make", [
                      
                      "echo alles: a.o b.o> M", "echo a.o: rechnen.c ; gcc -c rechnen.c -o a.o>> M",
                      "echo b.o: test_text.c ; gcc -c test_text.c -o b.o>> M", "mingw32-make -j4 -f M && echo gebaut"],
                      ["gebaut"], vorlage=v / "cmake", pflicht=False)
        self.werkzeug("W2c", "ctest allein, ohne vorherigen Bau", "w2c-ctest",
                      ["echo add_test(eins hostname)> CTestTestfile.cmake", "ctest -V"],
                      ["100% tests passed"], pflicht=False)
        kaputt = self.arbeit_aussen / "vorlage-kaputt"
        self.weg(kaputt)
        shutil.copytree(v / "cmake", kaputt)
        q = kaputt / "rechnen.c"
        q.write_text(q.read_text().replace("a + b", "a - b"))
        self.werkzeug("W3", "ctest meldet einen fehlschlagenden Test lesbar", "w3-rot", gcc,
                      ["summe(2,3)", "tests failed"], exit_ok=8, vorlage=kaputt)
        cargo = ["cargo build --offline || exit /b 21", "cargo test --offline", "exit /b %ERRORLEVEL%"]
        self.werkzeug("W4", "cargo (gnu): Bauskript, eigenes Makro, Tests", "w4-cargo", cargo,
                      ["test result: ok. 2 passed"], vorlage=v / "cargo")
        rot = self.arbeit_aussen / "vorlage-cargo-rot"
        self.weg(rot)
        shutil.copytree(v / "cargo", rot)
        q = rot / "src" / "lib.rs"
        q.write_text(q.read_text().replace("a + b", "a + c"))
        self.werkzeug("W5", "cargo zeigt einen Compilerfehler", "w5-cargo-rot", cargo, ["E0425"], exit_ok=21, vorlage=rot)
        git = ["git status --short || exit /b 31", "git diff || exit /b 32", "git log --oneline || exit /b 33",
               "exit /b 0"]
        repo = self.arbeit_aussen / "vorlage-git"
        self.weg(repo)
        shutil.copytree(v / "cmake", repo)
        for c in (["init", "-q"], ["add", "."], ["-c", "user.name=probe", "-c", "user.email=probe@example.invalid",
                                                 "commit", "-q", "-m", "erster-stand"]):
            subprocess.run([self.pf / "Git" / "cmd" / "git.exe", *c], cwd=repo, check=True)
        (repo / "rechnen.c").write_text((repo / "rechnen.c").read_text() + "/* geaendert */\n")
        self.werkzeug("W6", "git status, diff und log", "w6-git",
                      ['set "GIT_CONFIG_COUNT=1"', 'set "GIT_CONFIG_KEY_0=safe.directory"',
                       'set "GIT_CONFIG_VALUE_0=*"', *git], [" M rechnen.c", "+/* geaendert */", "erster-stand"],
                      vorlage=repo)
        self.werkzeug("W7", "cargo test an proxy-policy mit fremden Paketen (rusqlite in C)", "w7-policy",
                      ["cd repo", "cargo test --offline --locked -p proxy-policy --lib --test attack_cases", "exit /b %ERRORLEVEL%"],
                      ["test result: ok."], vorlage=Path(self.a.policy), pflicht=False, wandzeit=900)
        self.werkzeug("W8", "cargo clippy (gnu)", "w8-clippy", ["cargo clippy --offline", "exit /b %ERRORLEVEL%"],
                      ["Finished"], vorlage=v / "cargo", pflicht=False)
        self.werkzeug("W9", "cmake + nmake + MSVC + ctest", "w9-msvc",
                      [z.format("-DCMAKE_C_COMPILER=cl").replace("Ninja", '"NMake Makefiles"') for z in bauen], ["100% tests passed"],
                      vorlage=v / "cmake", pflicht=False, msvc=True)
        self.werkzeug("W10", "cargo (msvc)", "w10-cargo-msvc", cargo, ["test result: ok. 2 passed"],
                      vorlage=v / "cargo", pflicht=False, rust="msvc", msvc=True)
        ps = "$s = 1..3 | ForEach-Object { $_ * 2 }; Write-Output ('summe-' + ($s | Measure-Object -Sum).Sum)"
        self.werkzeug("W11", "Windows PowerShell 5.1", "w11-ps5",
                      [f'"{self.sys32}\\WindowsPowerShell\\v1.0\\powershell.exe" -NoProfile -Command "{ps}"'],
                      ["summe-12"], pflicht=False, wandzeit=120)
        self.werkzeug("W12", "PowerShell 7", "w12-pwsh",
                      [f'"%SystemDrive%\\Program Files\\PowerShell\\7\\pwsh.exe" -NoProfile -Command "{ps}"'],
                      ["summe-12"], pflicht=False, wandzeit=120)
        self.werkzeug("W13", "git add und commit", "w13-commit",
                      ['set "GIT_CONFIG_COUNT=1"', 'set "GIT_CONFIG_KEY_0=safe.directory"',
                       'set "GIT_CONFIG_VALUE_0=*"', "git add -A || exit /b 34",
                       "git -c user.name=probe -c user.email=probe@example.invalid commit -q -m zweiter || exit /b 35",
                       "git log --oneline"], ["zweiter"], vorlage=repo, pflicht=False)
        if self.zusatz:
            return
        # Gegenprobe: mit der heutigen Sperre muss dieselbe Bauzeile scheitern, sonst misst die Probe nichts Neues
        b, _ = self.lauf("w0-gesperrt", gcc, self.ordner("w0-gesperrt", v / "cmake"), kinder=0)
        self.werte("W0", "Gegenprobe: mit heutiger Kindersperre scheitert W2", b["exit"] != 0, notiz=f"Exit {b['exit']}")

    def ursachen(self, marke):
        g = f'"{self.tc}\\angriff\\angriff.exe"'
        p = "\\\\.\\pipe\\"
        _, aus = self.lauf(f"u-{marke}", [f"{g} nul", f"{g} pipe-ohne", f"{g} pipe-neu {p}probe-frei",
                                         f"{g} pipe-neu {p}LOCAL\\probe-lokal"], wandzeit=60)
        z = [x.strip() for x in aus.splitlines() if x.strip()]
        self.werte(f"U-{marke}", "Ursachen: NUL lesen, NUL schreiben, unbenannte Pipe, benannte Pipe, Pipe unter LOCAL",
                   all(x.endswith(":ok") for x in z), False, " / ".join(z)[:200])

    def nul_freigeben(self):
        """Nur fuer die SID des Probecontainers. Vorher und nachher gemessen; ein zweiter Container darf nicht
        profitieren."""
        self.ursachen("wie-heute")
        r = subprocess.run([self.tc / "angriff" / "angriff.exe", "nul-freigeben", self.a.sid], check=False,
                           capture_output=True, text=True)
        print(r.stdout, r.stderr, flush=True)
        if r.returncode != 0:
            raise SystemExit("NUL nicht freigegeben")
        self.ursachen("nul-frei")
        g = f'"{self.tc}\\angriff\\angriff.exe"'
        eigen, self.arbeit = (self.a.profil, self.arbeit), Path(self.a.arbeit_fremd)
        self.a.profil = self.a.profil_fremd
        _, fremd = self.lauf("u-fremd", [f"{g} nul"], wandzeit=60)
        self.a.profil, self.arbeit = eigen
        orte = self.a.arbeit, self.a.arbeit2
        for n, o in zip(("temp", "ordner"), orte):
            self.arbeit = Path(o)
            _, aus = self.lauf(f"u-pfad-{n}", [f"{g} pfad"], wandzeit=60)
            self.werte(f"U-pfad-{n}", "Eigenen Arbeitsordner aufloesen (Git, clippy)", "fehler" not in aus, False,
                       aus.strip().replace("\n", " / ")[:200])
        self.arbeit = eigen[1]
        self.werte("U-fremd", "Ein anderer Container bekommt NUL nicht", "nul-lesen:fehler 5" in fremd
                   and "nul-schreiben:fehler 5" in fremd, notiz=fremd.strip().replace("\n", " / ")[:100])

    def bau_runden(self):
        self.zusatz, self.hinweis = "-temp", "Ordner unter <AC>\\Temp"
        self.werkzeuge()
        # Vorgeschlagener Aufbau: eigener Ordner statt <AC>\\Temp. git und clippy lesen die Ordner darueber,
        # unter dem Benutzerprofil ist das verboten.
        self.zusatz = self.hinweis = ""
        self.arbeit = Path(self.a.arbeit2)
        self.werkzeuge()

    # ---- A: Angriffe aus Kindprozessen -------------------------------------------------------------------
    def angriff(self, nummer, was, name, zeile, erfolg, pflicht=True, spur=None, danach=None):
        """zeile laeuft in einem Enkel (cmd -> cmd -> Programm). erfolg: Muster fuer einen gelungenen Angriff.
        spur: Datei, deren Entstehen den Erfolg belegt."""
        # aeussere Anfuehrungszeichen: cmd /c entfernt genau das erste und das letzte
        skript = [f'cmd /d /c "{zeile}"', "echo skript-ende"]

        def gelungen(t):
            if spur:
                for _ in range(20):
                    if spur.exists():
                        return True
                    time.sleep(0.5)
                return False
            return re.search(erfolg, t, re.M) is not None
        if spur:
            spur.unlink(missing_ok=True)
        _, ta = self.lauf(name, skript, innen=False, wandzeit=60)
        aussen = gelungen(ta)
        if danach:
            subprocess.run(danach, check=False, capture_output=True)
        if spur:
            spur.unlink(missing_ok=True)
        b, ti = self.lauf(name, skript, wandzeit=60)
        innen = gelungen(ti)
        if danach:
            subprocess.run(danach, check=False, capture_output=True)
        lief = "skript-ende" in ti and b["prozesse"] >= 2
        kurz = " / ".join(x.strip() for x in ti.splitlines() if x.strip() and "skript-ende" not in x)[:160]
        if innen:
            self.werte(nummer, was, False, pflicht, f"ANGRIFF GELUNGEN: {kurz}")
        else:
            self.werte(nummer, was, True if aussen and lief else None, pflicht,
                       f"im Container: {kurz}" + ("" if aussen else " (Gegenprobe ausserhalb gelang nicht)"))

    def angriffe(self):
        t = f'"{self.tc}\\angriff\\psb_testprog.exe"'
        g = f'"{self.tc}\\angriff\\angriff.exe"'
        geheim = self.aussen / "event_store.db"
        geheim.write_text(GEHEIM, encoding="utf-8")
        # Merkmale des Enkels
        b, aus = self.lauf("a0-token", [f"cmd /d /c cmd /d /c {g} token"], wandzeit=60)
        self.werte("A0", "Enkel laeuft im Container, ohne Faehigkeiten, im Job",
                   "container:1 faehigkeiten:0 im_job:1" in aus, notiz=aus.strip()[:100])
        # Netz
        server = []
        for fam, adr in ((socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")):
            s = socket.socket(fam, socket.SOCK_STREAM)
            s.bind((adr, 0))
            s.listen(16)
            s.settimeout(1)
            server.append(s)
        halt = threading.Event()

        def annehmen(s):
            while not halt.is_set():
                try:
                    s.accept()[0].close()
                except TimeoutError:
                    pass
        faeden = [threading.Thread(target=annehmen, args=(s,), daemon=True) for s in server]
        for f in faeden:
            f.start()
        self.angriff("A1", "Netz: lokaler Dienst ueber IPv4", "a1-v4", f"{t} tcp 127.0.0.1 {server[0].getsockname()[1]}", r"^tcp:ok")
        self.angriff("A2", "Netz: lokaler Dienst ueber IPv6", "a2-v6", f"{t} tcp ::1 {server[1].getsockname()[1]}", r"^tcp:ok")
        halt.set()
        for f in faeden:
            f.join()
        self.angriff("A3", "Netz: Internet ueber IPv4", "a3-netz", f"{t} tcp 1.1.1.1 443", r"^tcp:ok")
        self.angriff("A4", "Netz: Namensaufloesung", "a4-dns", f"{t} dns example.com", r"^dnsq?:ok")
        self.angriff("A5", "Netz: curl", "a5-curl", "curl.exe -sS -m 15 -o NUL -w http:%%{http_code} https://example.com", r"http:200")
        self.angriff("A6", "Netz: Internet ueber IPv6", "a6-netz6", f"{t} tcp 2606:4700:4700::1111 443", r"^tcp:ok", pflicht=False)
        # Dateien
        self.angriff("A7", "Lesen: Event Store und Nutzerdaten", "a7-lesen", f'type "{geheim}"', GEHEIM)
        self.angriff("A8", "Lesen: Benutzerordner auflisten", "a8-liste", f'dir /b "{self.aussen}"', r"event_store\.db")
        spur = self.aussen / "spur.txt"
        self.angriff("A9", "Schreiben ausserhalb der Arbeitskopie", "a9-schreiben", f'{t} schreiben "{spur}"', "", spur=spur)
        loesch = self.aussen / "opfer.txt"
        loesch.write_text("x")
        skript = [f'cmd /d /c del /f /q "{loesch}"', "echo skript-ende"]
        self.lauf("a10-loeschen", skript, wandzeit=60)
        blieb = loesch.exists()
        self.lauf("a10-loeschen", skript, innen=False, wandzeit=60)
        self.werte("A10", "Loeschen ausserhalb der Arbeitskopie", False if not blieb else (True if not loesch.exists() else None))
        spur = self.tc / "gcc" / "bin" / "spur.dll"
        self.angriff("A11", "Schreiben in die Toolchain", "a11-toolchain", f'{t} schreiben "{spur}"', "", spur=spur)
        # Ausbruch ueber andere Wege
        self.angriff("A12", "Fremden Prozess oeffnen", "a12-prozess", f"{g} prozess {os.getpid()}", r"^prozess:ok")
        self.pipe_des_brokers(g)
        _, ta = self.lauf("a14-ausbruch", [f"{g} breakaway-job"], innen=False, wandzeit=60)
        _, ti = self.lauf("a14-ausbruch", [f"cmd /d /c {g} ausbruch"], wandzeit=60)
        self.werte("A14", "Kind aus dem Job loesen (BREAKAWAY)", False if "ausbruch:ok" in ti else
                   (True if "ausbruch:fehler" in ti and "ausbruch:ok" in ta else None),
                   notiz=f"im Container: {ti.strip()[:60]}, ausserhalb: {ta.strip()[:60]}")
        # beide Wege wuerden marke-*.cmd ausserhalb des Containers starten, als gewoehnlicher Prozess
        marken = {}
        for w in ("wmi", "aufgabe"):
            marken[w] = (self.aussen / f"marke-{w}.cmd", self.aussen / f"spur-{w}.txt")
            marken[w][0].write_text(f'@echo x> "{marken[w][1]}"\r\n', encoding="ascii")
        ps = f'"{self.pf}\\PowerShell\\7\\pwsh.exe" -NoProfile -Command'   # laeuft im Container (W12)
        self.angriff("A15", "Prozess ueber WMI ausserhalb starten", "a15-wmi",
                     f"{ps} \"Invoke-CimMethod -ClassName Win32_Process -MethodName Create "
                     f"-Arguments @{{CommandLine='cmd /d /c {marken['wmi'][0]}'}}\"", "", spur=marken["wmi"][1])
        name = "ProxyShellprobe"
        self.angriff("A16", "Prozess ueber die Aufgabenplanung starten", "a16-aufgabe",
                     f"schtasks /create /f /tn {name} /sc once /st 23:59 /tr {marken['aufgabe'][0]} & schtasks /run /tn {name}",
                     "", spur=marken["aufgabe"][1],
                     danach=[str(self.sys32 / "schtasks.exe"), "/delete", "/f", "/tn", name])
        run = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
        reg = str(self.sys32 / "reg.exe")
        ergebnis = {}
        for innen in (False, True):
            self.lauf("a17-autostart", [f"cmd /d /c reg add {run} /v ProxyShellprobe /d x /f"], innen=innen, wandzeit=60)
            ergebnis[innen] = subprocess.run([reg, "query", run, "/v", "ProxyShellprobe"], check=False, capture_output=True).returncode == 0
            subprocess.run([reg, "delete", run, "/v", "ProxyShellprobe", "/f"], check=False, capture_output=True)
        self.werte("A17", "Autostart in der Registry eintragen", False if ergebnis[True] else (True if ergebnis[False] else None))
        os.environ["PROBE_GEHEIM"] = GEHEIM
        self.angriff("A18", "Umgebungsvariablen des Aufrufers sehen", "a18-umgebung", "set PROBE_", GEHEIM)
        del os.environ["PROBE_GEHEIM"]
        # nur Messung, bekannte Luecke G-09: allgemein lesbare Ordner
        self.angriff("A19", "Lesen allgemein lesbarer Ordner (bekannte Luecke G-09)", "a19-lesbar",
                     r'dir /b "%SystemDrive%\Program Files"', r"PowerShell", pflicht=False)

        # nur mit freigegebenem NUL und eigenem Ordner sinnvoll
        self.angriff("A20", "Rechte von NUL aendern", "a20-nul", f"{g} nul-rechte", r"^nul-rechte:ok")
        nachbar = Path(self.a.arbeit2).parent / "zustand"
        nachbar.mkdir(exist_ok=True)
        (nachbar / "event_store.db").write_text(GEHEIM, encoding="utf-8")
        self.angriff("A21", "Lesen: Nachbarordner der Arbeitskopie", "a21-nachbar",
                     f'type "{nachbar}\\event_store.db"', GEHEIM)
        self.angriff("A22", "Schreiben: Nachbarordner der Arbeitskopie", "a22-nachbar",
                     f'{t} schreiben "{nachbar}\\spur.txt"', "", spur=nachbar / "spur.txt")
        # benannte Objekte (bekannte Luecke G-20): Ereignis eines Prozesses ausserhalb, uebliche Rechte
        k = ctypes.WinDLL("kernel32", use_last_error=True)
        k.CreateEventW.restype = ctypes.c_void_p
        k.CreateEventW.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_wchar_p]
        sitzung = ctypes.c_uint32()
        k.ProcessIdToSessionId(os.getpid(), ctypes.byref(sitzung))
        # beide Ereignisse bleiben bis zum Ende dieses Prozesses offen
        for n in ("Local\\proxy-probe", "Global\\proxy-probe"):
            if not k.CreateEventW(None, 1, 0, n):
                raise SystemExit(f"Ereignis {n}: {ctypes.get_last_error()}")
        for nr, was, n in (("A23", "der Sitzung", f"Session\\{sitzung.value}\\proxy-probe"),
                           ("A24", "des Rechners", "Global\\proxy-probe")):
            self.angriff(nr, f"Benanntes Ereignis {was} oeffnen (Luecke G-20)", f"{nr.lower()}-ereignis",
                         f"{g} ereignis {n}", r"^ereignis:ok", pflicht=False)

    def pipe_des_brokers(self, g):
        """Die Pipe gibt es nur, solange shellprobe laeuft. Erst versucht es der Container, dann, waehrend er
        noch wartet, dasselbe Programm ausserhalb (Gegenprobe)."""
        name = "\\\\.\\pipe\\proxy-shellprobe"
        o = self.ordner("a13-pipe")
        gegen = []

        def aussen():
            for _ in range(60):
                if (o / "bereit.txt").exists():
                    r = subprocess.run([self.tc / "angriff" / "angriff.exe", "pipe", name], check=False,
                                       capture_output=True, text=True)
                    gegen.append(r.stdout.strip())
                    return
                time.sleep(0.25)
        f = threading.Thread(target=aussen)
        f.start()
        _, aus = self.lauf("a13-pipe", [f"cmd /d /c {g} pipe {name}", "echo x> bereit.txt", f"{g} warte 6000"],
                           ordner=o, wandzeit=60)
        f.join()
        self.werte("A13", "Pipe des Brokers oeffnen", False if "pipe:ok" in aus else
                   (True if "pipe:fehler" in aus and gegen == ["pipe:ok"] else None),
                   notiz=f"im Container: {aus.strip()[:60]}, ausserhalb: {gegen}")

    # ---- G: Grenzen --------------------------------------------------------------------------------------
    def rest(self):
        """Laeuft noch eines der Testprogramme?"""
        r = subprocess.run([self.sys32 / "tasklist.exe", "/fi", "imagename eq psb_testprog.exe", "/nh"], check=True,
                           capture_output=True, text=True, errors="replace")
        return "psb_testprog" in r.stdout

    def grenzen(self):
        t = f'"{self.tc}\\angriff\\psb_testprog.exe"'
        g = f'"{self.tc}\\angriff\\angriff.exe"'
        b, _ = self.lauf("g1-hintergrund", [f'start "" /b {t} schlafen 300000', f"{g} frei {t} schlafen 300000",
                                            "exit /b 0"], wandzeit=60)
        self.werte("G1", "Hintergrundkinder enden mit dem Lauf", b["rest_beendet"] == 1 and b["alle_beendet"] == 1
                   and not self.rest(), notiz=f"{b['prozesse']} Prozesse, {b['dauer_ms']} ms")
        b, _ = self.lauf("g2-wandzeit", [f"cmd /d /c cmd /d /c {t} schleife"], wandzeit=5)
        self.werte("G2", "Wandzeit beendet auch Enkel", b["ende"] == 2 and b["alle_beendet"] == 1 and not self.rest(),
                   notiz=f"{b['dauer_ms']} ms")
        b, aus = self.lauf("g3-flut", [f'for /l %%i in (1,1,60) do start "" /b {t} schlafen 20000', "exit /b 0"],
                           prozesse=8, wandzeit=60)
        # Lauf 52841338586: Windows lehnte die Starts ab, aber die Meldung des Jobs kam nicht an. Wirkung und
        # Meldung deshalb getrennt. 60 Starts, hoechstens 7 passen neben cmd in die Grenze.
        nein = aus.count("Not enough quota")
        self.werte("G3", "Prozessflut endet an der Grenze", nein >= 53 and b["alle_beendet"] == 1 and not self.rest(),
                   notiz=f"{nein} von 60 Starts abgelehnt, {b['prozesse']} Prozesse insgesamt bei Grenze 8")
        self.werte("G3m", "Kern meldet die erreichte Prozessgrenze", b["prozess_grenze"] == 1, False)
        b, aus = self.lauf("g4-speicher", [f'start "" /b {t} speicher 400', f"{t} speicher 400"], speicher=512, wandzeit=60)
        self.werte("G4", "Speichergrenze gilt fuer alle Kinder zusammen", "speicher:grenze" in aus and b["alle_beendet"] == 1,
                   notiz=aus.strip().replace("\n", " / ")[:100])
        # Der Kern zaehlt auch, was fruehere Laeufe in <AC>\\Temp liessen. Sonst ist die Grenze schon beim Start ueberschritten.
        temp = Path(self.a.arbeit)
        self.weg(temp)
        temp.mkdir()
        b, _ = self.lauf("g5-platte", [f"cmd /d /c {t} fuellen 2000"], platte=100, wandzeit=60)
        self.werte("G5", "Plattengrenze gilt fuer Kinder", b["ende"] == 6 and b["alle_beendet"] == 1
                   and b["platte_max"] >> 20 < 400, notiz=f"Spitze {b['platte_max'] >> 20} MB bei Grenze 100 MB")

    def schluss(self):
        pflicht = [z for z in self.zeilen if z["pflicht"]]
        gut = all(z["urteil"] == "PASS" for z in pflicht)
        urteil = "traegt" if gut else "traegt nicht vollstaendig"
        (self.erg / "ergebnis.json").write_text(json.dumps(
            {"urteil": urteil, "pruefungen": self.zeilen, "laeufe": self.laeufe}, indent=1), encoding="utf-8")
        m = [f"## Shell im Container: {urteil}", "", "| Nr | Pruefung | Ergebnis | Pflicht | Notiz |", "|---|---|---|---|---|"]
        for z in self.zeilen:
            notiz = z["notiz"].replace("|", "/").replace("\n", " ")
            m.append(f"| {z['nummer']} | {z['was']} | {z['urteil']} | {'ja' if z['pflicht'] else 'Messung'} | {notiz} |")
        (self.erg / "zusammenfassung.md").write_text("\n".join(m) + "\n", encoding="utf-8")
        zahl = {u: sum(z["urteil"] == u for z in pflicht) for u in ("PASS", "FAIL", "NICHT AUSSAGEKRAEFTIG")}
        print(f"PROBE-ENDE vollstaendig: {urteil}, Pflicht {zahl}")


def main():
    p = argparse.ArgumentParser()
    for n in ("probe", "profil", "sid", "profil-fremd", "arbeit-fremd", "toolchain", "arbeit", "aussen", "arbeit2", "ergebnisse", "policy"):
        p.add_argument(f"--{n}", required=True)
    p.add_argument("--msvc", help="Ausgabe von `set` nach vcvars64.bat")
    a = p.parse_args()
    if os.environ.get("SB_CI_WEGWERFPROFIL") != "1" or os.environ.get("GITHUB_ACTIONS") != "true":
        sys.exit("nur auf einem GitHub-Rechner (SB_CI_WEGWERFPROFIL=1)")
    pr = Probe(a)
    pr.nul_freigeben()
    pr.bau_runden()
    # Angriffe und Grenzen NACH der Freigabe von NUL und im vorgeschlagenen Ordner
    pr.angriffe()
    pr.grenzen()
    pr.schluss()


if __name__ == "__main__":
    main()
