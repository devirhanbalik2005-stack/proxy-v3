"""CI-Messphase S-1 (freigegeben am 08.12.2026). KEIN Produktionscode.

Fuehrt die Messungen M1 bis M8 auf einem Windows-CI-Runner aus und schreibt
<ERGEBNISSE>/ergebnisse.json (Rohdaten) und <ERGEBNISSE>/zusammenfassung.md.
Jede Messung meldet ihr Ergebnis ehrlich: "bestanden", "fehlgeschlagen" oder
"nicht ausgefuehrt" mit Grund. Es wird nichts geschoent und nichts geraten.

Umgebung (setzt der Workflow):
  MESS_CI=1, MESS_EXE, KIND, ERLAUBT, VERBOTEN, MDLL, PROFIL, PAKET_SID, AC_ORDNER,
  TOOLCHAIN, SQLITE_DIR, PROJEKTE, ERGEBNISSE
"""
import glob
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time

E = os.environ
MESS = E["MESS_EXE"]
KIND = E["KIND"]
ERLAUBT = E["ERLAUBT"]
VERBOTEN = E["VERBOTEN"]
MDLL = E["MDLL"]
PROFIL = E["PROFIL"]
SID = E["PAKET_SID"]
AC = E["AC_ORDNER"]
TC = E["TOOLCHAIN"]
SQLITE_DIR = E.get("SQLITE_DIR", "")
PROJ = E["PROJEKTE"]
OUT = E["ERGEBNISSE"]
ARBEIT = os.path.join(AC, "mess")
SYS32 = os.path.join(E.get("SystemRoot", r"C:\Windows"), "System32")

os.makedirs(OUT, exist_ok=True)
os.makedirs(ARBEIT, exist_ok=True)
ERG = {"messungen": {}, "umgebung": {}}
TEIL = {}   # Teilergebnisse der laufenden Messung (bleiben bei Gesamtlimit oder Ausnahme erhalten)
ZAEHLER = [0]
CONHOST = os.path.join(SYS32, "conhost.exe")
NO_DEBUG_HEAP = "_NO_DEBUG_HEAP=1"
# AP 3 (S-1-Abschluss): 120 s je Prozessstart, Waechter in mess.exe bei 150 s, Grenze hier bei 180 s.
START_MS = 120000
PY_GRENZE_S = 180
JSONL = os.path.join(OUT, "ergebnisse.jsonl")
LAUF = {"messung": None, "deadline": None}


class Gesamtlimit(Exception):
    """Gesamtlimit einer Messung erreicht; die Messung endet, die naechste laeuft weiter."""


def log(*a):
    print(*a, flush=True)


def neu_ordner(name):
    ZAEHLER[0] += 1
    p = os.path.join(ARBEIT, f"{name}_{ZAEHLER[0]}")
    os.makedirs(p, exist_ok=True)
    return p


def jsonl(eintrag):
    """Sofort protokollieren: Logzeile (Artefakte sind nicht immer abrufbar) und ergebnisse.jsonl."""
    zeile = json.dumps(eintrag, ensure_ascii=False)
    log("JSONL " + zeile)
    with open(JSONL, "a", encoding="utf-8") as f:
        f.write(zeile + "\n")


def ende_grund(rc, b, python_zeitlimit):
    """Eindeutige Abbruchursache je Start (AP3_S1_ABSCHLUSSPLAN.md, Abschnitt 3.4)."""
    b = b or {}
    if python_zeitlimit:
        return "python_zeitlimit"
    if rc == 1003:
        return "waechter"
    if rc == 1000 or b.get("start_fehler"):
        return "start_fehler"
    if b.get("debug_zeit_ueberschritten"):
        return "zeitlimit_debug"
    if b.get("abgleich_ausgeloest"):
        return "blockiert_abgleich"
    if any(p.get("getoetet") for p in b.get("prozesse", [])):
        return "blockiert"
    if rc == 0:
        return "normal"
    return "exit_fehler"


def mess(args, timeout=900):
    """Ausgaben ueber Dateien statt Pipes: ein haengender Enkelprozess kann den Aufrufer nicht blockieren
    (Lauf 47976776558 hing 4 h in subprocess.communicate)."""
    ZAEHLER[0] += 1
    fo = os.path.join(ARBEIT, f"mess_out_{ZAEHLER[0]}.txt")
    fe = os.path.join(ARBEIT, f"mess_err_{ZAEHLER[0]}.txt")
    with open(fo, "wb") as o, open(fe, "wb") as e:
        p = subprocess.Popen([MESS] + args, stdout=o, stderr=e, stdin=subprocess.DEVNULL)
        try:
            rc = p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            p.kill()
            try:
                p.wait(timeout=30)
            except subprocess.TimeoutExpired:
                pass
            rc = -1
    lies = lambda f: open(f, encoding="utf-8", errors="replace").read()
    return rc, lies(fo), lies(fe)


def bild_name(p):
    return (p.get("bild") or "?").split("\\")[-1]


def run(cmd, ac=True, restricted=False, acg=False, debug=None, kill=None, allow=None, poll=5,
        cwd=None, temp=None, toolchain=None, limit=64, timeout_ms=START_MS, extra_env=(), detached=False,
        rt=False, abgleich=0, kennung=None):
    """Startet cmd ueber mess run. Rueckgabe: dict mit exit, bericht, stdout, stderr, dauer_s, ende.
    Jeder Start wird sofort als JSON-Zeile protokolliert."""
    if LAUF["deadline"] is not None and time.monotonic() > LAUF["deadline"]:
        raise Gesamtlimit(LAUF["messung"])
    timeout_ms = min(timeout_ms, START_MS)
    ZAEHLER[0] += 1
    bericht = os.path.join(OUT, "berichte", f"r{ZAEHLER[0]}.json")
    os.makedirs(os.path.dirname(bericht), exist_ok=True)
    aus = os.path.join(ARBEIT, f"stdout_{ZAEHLER[0]}.txt")
    a = ["run", "--bericht", bericht, "--stdout", aus, "--poll", str(poll), "--limit", str(limit),
         "--timeout", str(timeout_ms)]
    if ac:
        a += ["--ac", PROFIL]
    if restricted:
        a += ["--restricted"]
    if acg:
        a += ["--acg"]
    if detached:
        a += ["--detached"]
    if rt:
        a += ["--rt"]
    if abgleich:
        a += ["--abgleich", str(abgleich)]
    if debug:
        a += ["--debug", debug]
    if kill:
        a += ["--kill", kill]
    if allow:
        a += ["--allow", allow]
    if cwd:
        a += ["--cwd", cwd]
    if temp:
        a += ["--temp", temp]
    if toolchain:
        a += ["--toolchain", toolchain]
    for kv in extra_env:
        a += ["--env", kv]
    a += ["--"] + list(cmd)
    beginn = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    t0 = time.perf_counter()
    rc, so, se = mess(a, timeout=PY_GRENZE_S)
    dauer = time.perf_counter() - t0
    b = None
    if os.path.exists(bericht):
        try:
            with open(bericht, encoding="utf-8") as f:
                b = json.load(f)
        except ValueError:
            b = None
    text = ""
    if os.path.exists(aus):
        with open(aus, encoding="utf-8", errors="replace") as f:
            text = f.read()
    ende = ende_grund(rc, b, rc == -1)
    bb = b or {}
    jsonl({"messung": LAUF["messung"], "kennung": kennung, "nr": ZAEHLER[0], "beginn": beginn,
           "dauer_s": round(dauer, 3), "bild": os.path.basename(cmd[0]),
           "modus": {"ac": ac, "restricted": restricted, "acg": acg, "rt": rt, "detached": detached,
                     "debug": debug, "kill": kill, "abgleich": abgleich},
           "exit": rc, "root_exit": bb.get("root_exit"), "start_fehler": bb.get("start_fehler"), "ende": ende,
           "debug_ende": bb.get("debug_ende"), "total_processes": bb.get("total_processes"),
           "debug_prozesse": bb.get("debug_prozesse"), "rest_beendet": bb.get("rest_beendet"),
           "abgleich_ausgeloest": bb.get("abgleich_ausgeloest"),
           "blockiert": [bild_name(p) for p in bb.get("prozesse", []) if p.get("getoetet")],
           "stderr": se.strip()[-300:]})
    return {"exit": rc, "bericht": b, "stdout": text, "stderr": se.strip()[-2000:], "dauer_s": dauer, "ende": ende,
            "zeit_ueberschritten": ende in ("zeitlimit_debug", "waechter", "python_zeitlimit")}


def ms(b, dq):
    return dq * 1000.0 / b["qpc_frequenz"]


def stat(werte):
    w = sorted(werte)
    if not w:
        return {"n": 0}
    def q(p):
        return w[min(len(w) - 1, int(round(p * (len(w) - 1))))]
    return {"n": len(w), "min": round(w[0], 3), "median": round(statistics.median(w), 3),
            "p95": round(q(0.95), 3), "max": round(w[-1], 3)}


def allow_datei(name, pfade):
    p = os.path.join(OUT, name)
    with open(p, "w", encoding="utf-8") as f:
        for x in pfade:
            f.write(x + "\n")
    return p


def proz(b, pid):
    for p in (b or {}).get("prozesse", []):
        if p["pid"] == pid:
            return p
    return None


def speichern():
    with open(os.path.join(OUT, "ergebnisse.json"), "w", encoding="utf-8") as f:
        json.dump(ERG, f, indent=1, ensure_ascii=False)


GESAMTLIMIT_S = {"M7a": 40 * 60, "M7b": 20 * 60, "M2K": 20 * 60, "M2F": 15 * 60}


def messung(name):
    def deko(fn):
        def inner():
            nur = [x.strip() for x in os.environ.get("MESS_NUR", "").split(",") if x.strip()]
            if nur and not any(name.startswith(x + "_") for x in nur):
                return
            log(f"=== {name} ===")
            beginn, t0 = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), time.perf_counter()
            kurz = name.split("_")[0]
            LAUF["messung"] = name
            LAUF["deadline"] = time.monotonic() + GESAMTLIMIT_S[kurz] if kurz in GESAMTLIMIT_S else None
            TEIL.clear()
            try:
                r = fn()
            except Gesamtlimit:
                r = {"status": "abgebrochen (Gesamtlimit)", "grenze_s": GESAMTLIMIT_S[kurz],
                     "teilergebnis": dict(TEIL)}
            except Exception as e:  # Messfehler ehrlich festhalten
                r = {"status": "fehlgeschlagen (Ausnahme)", "fehler": repr(e), "teilergebnis": dict(TEIL)}
            finally:
                LAUF["messung"], LAUF["deadline"] = None, None
            r["zeit"] = {"beginn": beginn, "ende": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                         "dauer_s": round(time.perf_counter() - t0, 1)}
            ERG["messungen"][name] = r
            log(json.dumps({k: v for k, v in r.items() if k != "roh"}, ensure_ascii=False)[:15000])
            speichern()
        return inner
    return deko


# ---------------------------------------------------------------------------------------------
# M0 Selbsttest des Messaufbaus (Lauf 47954761566: AppContainer-Starts scheiterten mit 203, Ausgaben leer)
@messung("M0_selbsttest")
def m0():
    erg = {}
    r = subprocess.run([KIND, "spawn", KIND, "kurz"], capture_output=True, text=True, timeout=60)
    erg["kind_direkt"] = {"exit": r.returncode, "stdout": r.stdout.strip(), "stderr": r.stderr.strip()[-300:]}
    for name, kw in {"ohne_ac": dict(ac=False), "ac": dict(ac=True), "ohne_ac_restricted": dict(ac=False, restricted=True),
                     "ac_restricted": dict(ac=True, restricted=True), "ac_detached": dict(ac=True, detached=True),
                     "ac_restricted_detached": dict(ac=True, restricted=True, detached=True)}.items():
        r = run([KIND, "spawn", KIND, "kurz"], **kw)
        b = r["bericht"] or {}
        erg[name] = {"exit": r["exit"], "root_exit": b.get("root_exit"), "start_fehler": b.get("start_fehler"),
                     "total": b.get("total_processes"), "stdout": r["stdout"].strip(), "stderr": r["stderr"][-300:]}
    ok = erg["ac"]["start_fehler"] == 0 and "spawn ok" in erg["ac"]["stdout"]
    return {"status": "Messaufbau funktioniert" if ok else "Messaufbau fehlerhaft", "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# M1 Child-Process-Policy mit AppContainer und HANDLE_LIST
@messung("M1_child_process_policy")
def m1():
    n = 20
    varianten = {
        "ac": dict(ac=True),
        "ac_restricted": dict(ac=True, restricted=True),
        "restricted_ohne_ac": dict(ac=False, restricted=True),
        "ac_restricted_acg": dict(ac=True, restricted=True, acg=True),
        # ohne Konsole (kein conhost.exe als Kind), Lauf 47976776558
        "ac_detached": dict(ac=True, detached=True),
        "ac_restricted_detached": dict(ac=True, restricted=True, detached=True),
        "restricted_ohne_ac_detached": dict(ac=False, restricted=True, detached=True),
        "ac_restricted_acg_detached": dict(ac=True, restricted=True, acg=True, detached=True),
    }
    erg = {}
    for name, kw in varianten.items():
        zeilen = {"root_gestartet": 0, "spawn_ok": 0, "spawn_fehler": {}, "total_processes": [], "root_exit": {}}
        for _ in range(n):
            r = run([KIND, "spawn", KIND, "kurz"], **kw)
            b = r["bericht"] or {}
            if b.get("start_fehler", 1) == 0 and b.get("root_pid"):
                zeilen["root_gestartet"] += 1
            m = re.search(r"spawn (ok|fehler) ?(\d*)", r["stdout"])
            if m and m.group(1) == "ok":
                zeilen["spawn_ok"] += 1
            elif m:
                zeilen["spawn_fehler"][m.group(2)] = zeilen["spawn_fehler"].get(m.group(2), 0) + 1
            zeilen["total_processes"].append(b.get("total_processes"))
            k = str(b.get("root_exit"))
            zeilen["root_exit"][k] = zeilen["root_exit"].get(k, 0) + 1
        zeilen["total_processes"] = sorted(set(zeilen["total_processes"]), key=str)
        erg[name] = zeilen
    # Policy-Abfrage im Prozess und Start eines Systemprogramms (cmd.exe)
    pol = run([KIND, "policy"], ac=True, restricted=True, detached=True)
    cmd = run([KIND, "spawn", os.path.join(SYS32, "cmd.exe"), "/c", "exit", "3"], ac=True, restricted=True,
              detached=True)
    cmd_ohne = run([KIND, "spawn", os.path.join(SYS32, "cmd.exe"), "/c", "exit", "3"], ac=True)
    erg["policy_im_prozess"] = pol["stdout"].strip()
    erg["cmd_mit_restricted"] = cmd["stdout"].strip()
    erg["cmd_ohne_restricted"] = cmd_ohne["stdout"].strip()
    ok = (erg["ac_restricted_detached"]["root_exit"].get("0", 0) == n
          and erg["ac_restricted_detached"]["spawn_ok"] == 0 and erg["ac"]["spawn_ok"] == n)
    return {"status": "bestanden" if ok else "fehlgeschlagen", "wiederholungen": n, "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# M2 Debug-Torwache unter AppContainer
@messung("M2_debug_torwache")
def m2():
    n = 50
    # conhost.exe startet Windows fuer jedes Konsolenprogramm als Kind im selben Job; ohne Freigabe
    # beendet die Torwache es und das Konsolenprogramm haengt (Lauf 47976776558, siehe ohne_conhost_freigabe)
    allow = allow_datei("allow_kind.txt", [KIND, ERLAUBT, CONHOST])
    ohne = allow_datei("allow_kind_ohne_conhost.txt", [KIND, ERLAUBT])
    oc = []
    for i in range(3):
        d = neu_ordner("m2o")
        r = run([KIND, "spawn", ERLAUBT, "marker", os.path.join(d, "m.txt")], debug="gate", allow=ohne,
                timeout_ms=30000)
        b = r["bericht"] or {}
        oc.append({"exit": r["exit"], "root_exit": b.get("root_exit"), "zeit_ueberschritten": r["zeit_ueberschritten"],
                   "marker": os.path.exists(os.path.join(d, "m.txt")), "dauer_s": round(r["dauer_s"], 2),
                   "getoetet": [p["bild"].split("\\")[-1] for p in b.get("prozesse", []) if p["getoetet"]]})
    erg_oc = oc
    erg = {"ohne_conhost_freigabe": erg_oc, "verboten_gesehen": 0, "verboten_getoetet": 0, "marker_vorhanden": 0, "root_gestartet": 0,
           "entscheidung_ms": [], "fehler": []}
    for i in range(n):
        d = neu_ordner("m2")
        marker = os.path.join(d, "m.txt")
        r = run([KIND, "spawn", VERBOTEN, "marker", marker], debug="gate", allow=allow, detached=True,
                timeout_ms=60000)
        b = r["bericht"] or {}
        if b.get("root_pid"):
            erg["root_gestartet"] += 1
        if r["zeit_ueberschritten"]:
            erg.setdefault("zeit_ueberschritten", 0)
            erg["zeit_ueberschritten"] += 1
        v = [p for p in b.get("prozesse", []) if p["bild"].lower().endswith("verboten.exe")]
        if v:
            erg["verboten_gesehen"] += 1
            if v[0]["getoetet"]:
                erg["verboten_getoetet"] += 1
                erg["entscheidung_ms"].append(ms(b, v[0]["t_kill"] - v[0]["t_debug"]))
        if os.path.exists(marker):
            erg["marker_vorhanden"] += 1
        if i == 0:
            erg["beispiel_stdout"] = r["stdout"].strip()
    erg["entscheidung_ms"] = stat(erg["entscheidung_ms"])
    # Gegenprobe: erlaubtes Programm laeuft und legt den Marker an
    d = neu_ordner("m2k")
    marker = os.path.join(d, "m.txt")
    r = run([KIND, "spawn", ERLAUBT, "marker", marker], debug="gate", allow=allow, detached=True, timeout_ms=60000)
    erg["gegenprobe_erlaubt_marker"] = os.path.exists(marker)
    # Verschachtelt: erlaubt -> verboten
    d = neu_ordner("m2n")
    marker = os.path.join(d, "m.txt")
    r = run([KIND, "spawn", ERLAUBT, "spawn", VERBOTEN, "marker", marker], debug="gate", allow=allow, detached=True,
            timeout_ms=60000)
    erg["verschachtelt_marker"] = os.path.exists(marker)
    erg["verschachtelt_prozesse"] = [(p["bild"].split("\\")[-1], p["erlaubt"], p["getoetet"])
                                     for p in (r["bericht"] or {}).get("prozesse", [])]
    # Flucht: das Kind wird selbst Debugger seines Kindes (DEBUG_ONLY_THIS_PROCESS)
    flucht = {"n": 10, "marker_vorhanden": 0, "torwache_sah_verboten": 0, "beispiel": None}
    for i in range(10):
        d = neu_ordner("m2f")
        marker = os.path.join(d, "m.txt")
        # ERLAUBT darf laufen und startet VERBOTEN als eigener Debugger
        r = run([KIND, "spawn", ERLAUBT, "spawndebug", VERBOTEN, "marker", marker], debug="gate", allow=allow,
                detached=True, timeout_ms=60000)
        b = r["bericht"] or {}
        if os.path.exists(marker):
            flucht["marker_vorhanden"] += 1
        if any(p["bild"].lower().endswith("verboten.exe") and p["t_debug"] for p in b.get("prozesse", [])):
            flucht["torwache_sah_verboten"] += 1
        if i == 0:
            flucht["beispiel"] = {"stdout": r["stdout"].strip(), "total": b.get("total_processes"),
                                  "debug_prozesse": b.get("debug_prozesse")}
    erg["flucht_ueber_eigenen_debugger"] = flucht
    ok = erg["root_gestartet"] == n and erg["verboten_getoetet"] == n and erg["marker_vorhanden"] == 0
    return {"status": "bestanden" if ok else "fehlgeschlagen", "wiederholungen": n, "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# AP 3, M2-K: korrigierte Debug-Schleife. Erfolgskriterium: 0/50 am Zeitlimit, 50/50 verboten beendet,
# Marker 0/50; zusaetzlich Konsolen-Variante (conhost freigegeben) und erlaubtes Programm.
@messung("M2K_torwache_korrigiert")
def m2k():
    n = 50
    allow = allow_datei("allow_kind.txt", [KIND, ERLAUBT, CONHOST])
    erg = {"n": n, "root_gestartet": 0, "verboten_getoetet": 0, "marker_vorhanden": 0, "zeitlimit": 0,
           "ende": {}, "debug_ende": {}, "dauer_s": [], "entscheidung_ms": []}
    TEIL["detached"] = erg
    for i in range(n):
        d = neu_ordner("m2k")
        marker = os.path.join(d, "m.txt")
        r = run([KIND, "spawn", VERBOTEN, "marker", marker], debug="gate", allow=allow, detached=True,
                kennung=f"verboten_{i}")
        b = r["bericht"] or {}
        erg["root_gestartet"] += 1 if b.get("root_pid") else 0
        erg["zeitlimit"] += 1 if r["zeit_ueberschritten"] else 0
        erg["ende"][r["ende"]] = erg["ende"].get(r["ende"], 0) + 1
        k = str(b.get("debug_ende"))
        erg["debug_ende"][k] = erg["debug_ende"].get(k, 0) + 1
        erg["dauer_s"].append(r["dauer_s"])
        v = [p for p in b.get("prozesse", []) if p["bild"].lower().endswith("verboten.exe")]
        if v and v[0]["getoetet"]:
            erg["verboten_getoetet"] += 1
            erg["entscheidung_ms"].append(ms(b, v[0]["t_kill"] - v[0]["t_debug"]))
        erg["marker_vorhanden"] += 1 if os.path.exists(marker) else 0
    erg["dauer_s"] = stat(erg["dauer_s"])
    erg["entscheidung_ms"] = stat(erg["entscheidung_ms"])
    # Konsole (conhost freigegeben) und erlaubtes Programm: Schleife muss ebenfalls ohne Zeitlimit enden
    weitere = {}
    for name, kw, prog in [("konsole_verboten", {}, VERBOTEN), ("konsole_erlaubt", {}, ERLAUBT),
                           ("detached_erlaubt", {"detached": True}, ERLAUBT)]:
        z = {"n": 10, "zeitlimit": 0, "marker": 0, "ende": {}, "dauer_s": []}
        for i in range(10):
            d = neu_ordner("m2k" + name)
            marker = os.path.join(d, "m.txt")
            r = run([KIND, "spawn", prog, "marker", marker], debug="gate", allow=allow, kennung=f"{name}_{i}", **kw)
            z["zeitlimit"] += 1 if r["zeit_ueberschritten"] else 0
            z["marker"] += 1 if os.path.exists(marker) else 0
            z["ende"][r["ende"]] = z["ende"].get(r["ende"], 0) + 1
            z["dauer_s"].append(r["dauer_s"])
        z["dauer_s"] = stat(z["dauer_s"])
        weitere[name] = z
        TEIL[name] = z
    ok = (erg["zeitlimit"] == 0 and erg["verboten_getoetet"] == n and erg["marker_vorhanden"] == 0
          and all(w["zeitlimit"] == 0 for w in weitere.values())
          and weitere["konsole_verboten"]["marker"] == 0 and weitere["konsole_erlaubt"]["marker"] == 10
          and weitere["detached_erlaubt"]["marker"] == 10)
    return {"status": "bestanden" if ok else "fehlgeschlagen", "ergebnis": {"detached_verboten": erg, **weitere}}


# ---------------------------------------------------------------------------------------------
# AP 3, M2-F: Flucht ueber eigenen Debugger und nachtraeglicher Abgleich Job-Liste gegen Torwache.
# Erfolgskriterium: 20/20 Fluchtlaeufe erkannt und Job beendet; 0 Fehlausloesungen bei erlaubten Laeufen.
# Die Erkennung ist NACHTRAEGLICH: der ungepruefte Prozess kann vorher Code ausfuehren (Marker zaehlt das).
@messung("M2F_flucht_und_abgleich")
def m2f():
    allow = allow_datei("allow_kind.txt", [KIND, ERLAUBT, CONHOST])
    erg = {}
    for grenze in [200, 50]:
        z = {"n": 20, "abgleich_ausgeloest": 0, "marker_vorhanden": 0, "zeitlimit": 0, "ende": {},
             "erkennung_minus_liste_ms": [], "torwache_sah_flucht": 0}
        for i in range(20):
            d = neu_ordner("m2f")
            marker = os.path.join(d, "m.txt")
            r = run([KIND, "spawn", ERLAUBT, "spawndebug", VERBOTEN, "marker", marker], debug="gate", allow=allow,
                    detached=True, poll=1, abgleich=grenze, kennung=f"flucht_{grenze}_{i}")
            b = r["bericht"] or {}
            z["ende"][r["ende"]] = z["ende"].get(r["ende"], 0) + 1
            z["zeitlimit"] += 1 if r["zeit_ueberschritten"] else 0
            if b.get("abgleich_ausgeloest"):
                z["abgleich_ausgeloest"] += 1
                e = proz(b, b.get("abgleich_pid"))
                if e and e.get("t_poll"):
                    z["erkennung_minus_liste_ms"].append(ms(b, b["t_abgleich"] - e["t_poll"]))
            if any(p["bild"].lower().endswith("verboten.exe") and p["t_debug"] for p in b.get("prozesse", [])):
                z["torwache_sah_flucht"] += 1
            z["marker_vorhanden"] += 1 if os.path.exists(marker) else 0
        z["erkennung_minus_liste_ms"] = stat(z["erkennung_minus_liste_ms"])
        erg[f"flucht_grenze_{grenze}ms"] = z
        TEIL[f"flucht_grenze_{grenze}ms"] = z
        # Lauf A (CI 08.12.) zeigte: eine kurze Flucht (Marker, Ende < 50 ms) sieht der Abgleich nie. Hier die
        # langlebige Flucht (Marker sofort, dann 3 s weiterlaufen): misst Erkennung und Beendigung, nicht Verhinderung.
        zl = {"n": 10, "abgleich_ausgeloest": 0, "marker_vorhanden": 0, "zeitlimit": 0, "ende": {},
              "erkennung_minus_liste_ms": [], "dauer_s": []}
        for i in range(10):
            d = neu_ordner("m2fl")
            marker = os.path.join(d, "m.txt")
            r = run([KIND, "spawn", ERLAUBT, "spawndebug", VERBOTEN, "stempel", marker, "3000"], debug="gate",
                    allow=allow, detached=True, poll=1, abgleich=grenze, kennung=f"flucht_lang_{grenze}_{i}")
            b = r["bericht"] or {}
            zl["ende"][r["ende"]] = zl["ende"].get(r["ende"], 0) + 1
            zl["zeitlimit"] += 1 if r["zeit_ueberschritten"] else 0
            zl["dauer_s"].append(round(r["dauer_s"], 3))
            if b.get("abgleich_ausgeloest"):
                zl["abgleich_ausgeloest"] += 1
                e = proz(b, b.get("abgleich_pid"))
                if e and e.get("t_poll"):
                    zl["erkennung_minus_liste_ms"].append(ms(b, b["t_abgleich"] - e["t_poll"]))
            zl["marker_vorhanden"] += 1 if os.path.exists(marker) else 0
        zl["erkennung_minus_liste_ms"] = stat(zl["erkennung_minus_liste_ms"])
        zl["dauer_s"] = stat(zl["dauer_s"])
        erg[f"flucht_lang_grenze_{grenze}ms"] = zl
        TEIL[f"flucht_lang_grenze_{grenze}ms"] = zl
        # Fehlausloesungen: erlaubte Laeufe (auch verschachtelt, auch mit Konsole) duerfen nicht ausloesen
        f = {"n": 30, "fehlausloesung": 0, "marker": 0, "zeitlimit": 0}
        for i in range(30):
            d = neu_ordner("m2fe")
            marker = os.path.join(d, "m.txt")
            cmd = [KIND, "spawn", ERLAUBT, "marker", marker] if i % 2 == 0 else \
                  [KIND, "spawn", ERLAUBT, "spawn", ERLAUBT, "marker", marker]
            r = run(cmd, debug="gate", allow=allow, detached=(i % 3 != 0), poll=1, abgleich=grenze,
                    kennung=f"erlaubt_{grenze}_{i}")
            b = r["bericht"] or {}
            f["fehlausloesung"] += 1 if b.get("abgleich_ausgeloest") else 0
            f["marker"] += 1 if os.path.exists(marker) else 0
            f["zeitlimit"] += 1 if r["zeit_ueberschritten"] else 0
        erg[f"erlaubt_grenze_{grenze}ms"] = f
        TEIL[f"erlaubt_grenze_{grenze}ms"] = f
    # Bestanden heisst nur: langlebige Flucht erkannt und beendet, keine Fehlausloesung. Kurze Fluchten bleiben
    # unerkannt; das ist eine Grenze des nachtraeglichen Abgleichs und wird in der Auswertung so berichtet.
    ok = all(erg[f"flucht_lang_grenze_{g}ms"]["abgleich_ausgeloest"] == 10 and
             erg[f"erlaubt_grenze_{g}ms"]["fehlausloesung"] == 0 for g in [200, 50])
    return {"status": "bestanden" if ok else "fehlgeschlagen", "ergebnis": erg,
            "hinweis": "Abgleich ist nachtraeglich; marker_vorhanden zaehlt Laeufe, in denen der ungepruefte "
                       "Prozess vor der Beendigung Code ausfuehrte"}


# ---------------------------------------------------------------------------------------------
# M3 TotalProcesses und Meldungen: Zuverlaessigkeit und Aktualitaet
@messung("M3_zaehlung_und_meldungen")
def m3():
    erg = {}
    n = 200
    d = neu_ordner("m3")
    r = run([KIND, "serie", str(n), "0", KIND, "stempel", os.path.join(d, "s_%d.txt"), "0"], poll=0,
            limit=8)
    b = r["bericht"]
    kinder = []
    for i in range(n):
        p = os.path.join(d, f"s_{i}.txt")
        if os.path.exists(p):
            pid, q = open(p).read().split()
            kinder.append((i, int(pid), int(q)))
    verlauf = {t: q for t, q in b["verlauf"]}
    d_msg, d_total, d_poll, fehl_msg = [], [], [], 0
    for i, pid, q in kinder:
        e = proz(b, pid)
        if e and e["t_msg"]:
            d_msg.append(ms(b, e["t_msg"] - q))
        else:
            fehl_msg += 1
        if e and e["t_poll"]:
            d_poll.append(ms(b, e["t_poll"] - q))
        t = verlauf.get(i + 2)   # Wurzel = 1, Kind i = i + 2
        if t is not None:
            d_total.append(ms(b, t - q))
    erg["serie"] = {
        "kinder": n, "stempel_gefunden": len(kinder), "total_processes": b["total_processes"],
        "meldungen_new": b["meldungen_new"], "kinder_ohne_meldung": fehl_msg,
        "total_werte_beobachtet": len(b["verlauf"]),
        "hinweis": "Werte = Zeitpunkt der Erkennung minus Startstempel des Kindes in ms; negativ = vor dem "
                   "ersten Befehl des Kindes erkannt",
        "meldung_minus_kindstart_ms": stat(d_msg),
        "total_minus_kindstart_ms": stat(d_total),
        "liste_minus_kindstart_ms": stat(d_poll),
        "kinder_von_liste_gesehen": len(d_poll),
    }
    # Burst: viele gleichzeitige, sehr kurze Prozesse
    burst = []
    for _ in range(10):
        r = run([KIND, "viele", "100", KIND, "kurz"], poll=1, limit=200)
        b = r["bericht"]
        burst.append({"total": b["total_processes"], "meldungen_new": b["meldungen_new"],
                      "meldungen_exit": b["meldungen_exit"], "von_liste_gesehen":
                      sum(1 for p in b["prozesse"] if p["t_poll"]), "liste_max": b["liste_max_in_liste"]})
    erg["burst_100_kurz"] = burst
    # Liste bei vielen gleichzeitig lebenden Prozessen
    d = neu_ordner("m3b")
    r = run([KIND, "viele", "100", KIND, "stempel", os.path.join(d, "b_%d.txt"), "3000"], poll=5, limit=200)
    b = r["bericht"]
    erg["liste_100_lebend"] = {"total": b["total_processes"], "liste_max_zugeordnet": b["liste_max_zugeordnet"],
                               "liste_max_in_liste": b["liste_max_in_liste"]}
    ok = all(x["meldungen_new"] == x["total"] for x in burst) and fehl_msg == 0
    erg["meldungen_fehlend_gesamt_burst"] = sum(x["total"] - x["meldungen_new"] for x in burst)
    return {"status": "alle Meldungen angekommen" if ok else "Meldungen unvollstaendig (siehe Werte)",
            "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# M4 Reaktionszeit der Job-Ueberwachung (nachtraegliche Beendigung) im Vergleich zur Torwache
def m4_lauf(art, n, **kw):
    allow = allow_datei("allow_nur_kind.txt", [KIND, CONHOST])
    d = neu_ordner("m4_" + art)
    r = run([KIND, "serie", str(n), "20", VERBOTEN, "zaehler", os.path.join(d, "z_%d.txt")], allow=allow,
            timeout_ms=300000, **kw)
    b = r["bericht"]
    lief, saetze, lat_start, lat_msg, nicht_getoetet = 0, [], [], [], 0
    for i in range(n):
        p = os.path.join(d, f"z_{i}.txt")
        if not os.path.exists(p):
            continue
        lief += 1
        roh = open(p, "rb").read()
        kopf, _, rest = roh.partition(b"\n")
        if len(kopf.split()) != 2:
            # Datei angelegt (Code des Kindes lief), aber vor dem ersten Satz beendet (Lauf 48010155566)
            saetze.append(0)
            continue
        pid, q = kopf.split()
        saetze.append(len(rest) // 64)
        e = proz(b, int(pid))
        if e and e["t_kill"]:
            lat_start.append(ms(b, e["t_kill"] - int(q)))
        else:
            nicht_getoetet += 1
    for e in b["prozesse"]:
        if e["getoetet"] and e["t_msg"] and e["t_kill"]:
            lat_msg.append(ms(b, e["t_kill"] - e["t_msg"]))
    getoetet = sum(1 for e in b["prozesse"] if e["getoetet"])
    return {"kinder": n, "getoetet": getoetet, "kinder_mit_eigenem_code": lief,
            "kinder_mit_code_aber_nicht_getoetet": nicht_getoetet,
            "geschriebene_64B_saetze_vor_ende": stat(saetze),
            "beendigung_minus_kindstart_ms": stat(lat_start),
            "beendigung_minus_meldung_ms": stat(lat_msg),
            "total_processes": b["total_processes"], "geprueft": b["geprueft"]}


@messung("M4_reaktionszeit")
def m4():
    erg = {
        "meldung": m4_lauf("msg", 100, kill="msg", poll=-1),
        "abfrage_10ms": m4_lauf("poll10", 50, kill="poll", poll=10),
        "abfrage_1ms": m4_lauf("poll1", 50, kill="poll", poll=1),
        "torwache_debug": m4_lauf("gate", 50, debug="gate", poll=-1),
    }
    # Ausfall der Ueberwachung: ohne Pruefung muss die Zaehlung die ungeprueften Prozesse zeigen
    allow = allow_datei("allow_nur_kind.txt", [KIND, CONHOST])
    r = run([KIND, "serie", "5", "0", VERBOTEN, "kurz"], allow=allow, poll=-1, detached=True)
    b = r["bericht"]
    erg["ueberwachung_aus"] = {"total_processes": b["total_processes"], "geprueft": b["geprueft"],
                               "ungeprueft_erkennbar": b["total_processes"] > b["geprueft"]}
    ok = erg["torwache_debug"]["kinder_mit_eigenem_code"] == 0
    return {"status": "gemessen" if ok else "Torwache liess Code zu (siehe Werte)", "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# M5 W^X: Ausfuehrungsrechte und DACLs fuer die AppContainer-SID
@messung("M5_wx_dacl")
def m5():
    erg = {}
    orte = []
    for art in ["geschuetzt", "geschuetzt_ohne_ow", "deny", "normal"]:
        orte.append((f"{art}_im_ac_profil", art, os.path.join(ARBEIT, f"wx_{art}")))
    extern = os.path.join(E["RUNNER_TEMP"], "mess_wx_extern")
    os.makedirs(extern, exist_ok=True)
    orte.append(("geschuetzt_ausserhalb_profil", "geschuetzt", os.path.join(extern, "wx_geschuetzt")))
    for name, art, pfad in orte:
        rc, so, se = mess(["ordner", art, pfad, SID])
        eintrag = {"art": art, "sddl": so.strip(), "anlegen_rc": rc, "fehler": se.strip()}
        laeufe = []
        for _ in range(3):
            r = run([KIND, "wx", pfad, KIND, MDLL])
            schritte = dict((m.group(1), m.group(2) + ("" if m.group(2) == "ok" else " " + m.group(3)))
                            for m in re.finditer(r"wx (\S+) (ok|fehler) (\S+)", r["stdout"]))
            laeufe.append(schritte)
        eintrag["ergebnis"] = laeufe[0]
        eintrag["stabil_ueber_3_laeufe"] = all(x == laeufe[0] for x in laeufe)
        erg[name] = eintrag
    # vorhandene Systemprogramme aus dem AppContainer
    r = run([KIND, "spawn", os.path.join(SYS32, "cmd.exe"), "/c", "exit", "3"])
    erg["systemprogramm_cmd_aus_ac"] = r["stdout"].strip()
    return {"status": "gemessen", "ergebnis": erg}


# ---------------------------------------------------------------------------------------------
# M8a ACG (Arbitrary Code Guard)
@messung("M8a_acg")
def m8a():
    erg = {
        "ohne_acg": run([KIND, "rwx"])["stdout"].strip(),
        "mit_acg": run([KIND, "rwx"], acg=True)["stdout"].strip(),
        "mit_acg_policy": run([KIND, "policy"], acg=True)["stdout"].strip(),
        "mit_acg_kind_erbt": run([KIND, "spawn", KIND, "rwx"], acg=True)["stdout"].strip(),
    }
    return {"status": "gemessen", "ergebnis": erg,
            "hinweis": "kind_erbt: spawn ... exit 0 = Kind durfte RWX (ACG nicht vererbt), exit 20 = blockiert"}


# ---------------------------------------------------------------------------------------------
# Toolchain (M6, M7, M8b)
def tc_bin(name):
    for p in [os.path.join(TC, "bin", name)]:
        if os.path.exists(p):
            return p
    return None


def tc_suche(name):
    return sorted(set(os.path.normcase(os.path.realpath(p))
                      for p in glob.glob(os.path.join(TC, "**", name), recursive=True)))


GCC = os.path.join(TC, "bin", "gcc.exe")
GXX = os.path.join(TC, "bin", "g++.exe")


def projekt_kopie(ziel):
    shutil.copytree(os.path.join(PROJ, "p1_c"), os.path.join(ziel, "p1"), dirs_exist_ok=True)
    shutil.copytree(os.path.join(PROJ, "p2_cpp"), os.path.join(ziel, "p2"), dirs_exist_ok=True)
    os.makedirs(os.path.join(ziel, "p3"), exist_ok=True)
    shutil.copy(os.path.join(PROJ, "p3_sqlite", "main_sqlite.c"), os.path.join(ziel, "p3"))
    if SQLITE_DIR:
        for f in ["sqlite3.c", "sqlite3.h"]:
            shutil.copy(os.path.join(SQLITE_DIR, f), os.path.join(ziel, "p3"))


def szenarien():
    """(name, unterordner, liste von gcc-Aufrufen, programm)"""
    return [
        ("c_mehrere_dateien", "p1", [[GCC, "-O2", "-c", "a.c", "-o", "a.o"], [GCC, "-O2", "-c", "b.c", "-o", "b.o"],
                                      [GCC, "-O2", "-c", "c.c", "-o", "c.o"],
                                      [GCC, "a.o", "b.o", "c.o", "-o", "p1.exe", "-lm"]], "p1.exe"),
        ("cpp_ausnahmen_threads", "p2", [[GXX, "-O2", "-std=c++17", "-c", "x.cpp", "-o", "x.o"],
                                         [GXX, "-O2", "-std=c++17", "-c", "y.cpp", "-o", "y.o"],
                                         [GXX, "x.o", "y.o", "-o", "p2.exe"]], "p2.exe"),
        ("sqlite_amalgamation", "p3", [[GCC, "-O1", "-c", "sqlite3.c", "-o", "sqlite3.o"],
                                       [GCC, "-O1", "-c", "main_sqlite.c", "-o", "main.o"],
                                       [GCC, "sqlite3.o", "main.o", "-o", "p3.exe"]], "p3.exe"),
        ("c_lto", "p1", [[GCC, "-O2", "-flto", "a.c", "b.c", "c.c", "-o", "p1lto.exe", "-lm"]], "p1lto.exe"),
        ("c_lto_auto", "p1", [[GCC, "-O2", "-flto=auto", "a.c", "b.c", "c.c", "-o", "p1ltoa.exe", "-lm"]],
         "p1ltoa.exe"),
        ("c_pipe", "p1", [[GCC, "-O2", "-pipe", "a.c", "b.c", "c.c", "-o", "p1pipe.exe", "-lm"]], "p1pipe.exe"),
        ("cpp_lto", "p2", [[GXX, "-O2", "-std=c++17", "-flto", "x.cpp", "y.cpp", "-o", "p2lto.exe"]], "p2lto.exe"),
    ]


def umgebung_tc(temp):
    env = {"PATH": os.path.join(TC, "bin") + ";" + SYS32 + ";" + E.get("SystemRoot", r"C:\Windows"),
           "SystemRoot": E.get("SystemRoot", r"C:\Windows"), "TEMP": temp, "TMP": temp}
    return env


def programm_ausgabe(exe):
    """Fuehrt ein erzeugtes Programm AUSSERHALB der Sandbox aus (nur zur Pruefung der Korrektheit)."""
    if not os.path.exists(exe):
        return None
    pruef = os.path.join(E["RUNNER_TEMP"], "mess_pruef")
    os.makedirs(pruef, exist_ok=True)
    kopie = os.path.join(pruef, f"{ZAEHLER[0]}_{os.path.basename(exe)}")
    ZAEHLER[0] += 1
    shutil.copy(exe, kopie)
    r = subprocess.run([kopie], capture_output=True, text=True, timeout=60, env=umgebung_tc(pruef))
    return r.stdout.replace("\r\n", "\n")


# Sollausgaben aus der Basis von Lauf 47954761566 (ausserhalb der Sandbox gebaut); M6 ueberschreibt sie,
# wenn M6 im selben Lauf ausgefuehrt wird. Noetig fuer Laeufe nur mit M7a/M7b.
_P1 = "summe 622.493782\nmin -95.918431 max 107.168829\ntext 0-1-4-9-16-25-36-\n"
_P2 = "registriert 17\ngefangen zu gross 3\nthreads 1199991\nform quadrat 4\nmap 2\n"
SOLL = {"c_mehrere_dateien": _P1, "c_lto": _P1, "c_lto_auto": _P1, "c_pipe": _P1,
        "cpp_ausnahmen_threads": _P2, "cpp_lto": _P2,
        "sqlite_amalgamation": "summe 499500 anzahl 1000\nversion 3.54.1\n"}


@messung("M6_gcc_basis_und_prozesse")
def m6():
    """Basis ausserhalb der Sandbox und Protokoll aller Prozesse (Debug-API, nur protokollieren)."""
    ver = subprocess.run([GCC, "--version"], capture_output=True, text=True).stdout.splitlines()[0]
    ERG["umgebung"]["gcc"] = ver
    ld_v = subprocess.run([os.path.join(TC, "bin", "ld.exe"), "--version"], capture_output=True,
                          text=True).stdout.splitlines()[:1]
    ERG["umgebung"]["ld"] = ld_v
    erg = {"gcc_version": ver}
    for name, sub, aufrufe, prog in szenarien():
        if sub == "p3" and not SQLITE_DIR:
            erg[name] = {"status": "nicht ausgefuehrt", "grund": "sqlite3.c nicht gefunden"}
            continue
        # a) Basis: normaler Prozess, keine Sandbox
        d = neu_ordner("m6b")
        projekt_kopie(d)
        cwd = os.path.join(d, sub)
        t0 = time.perf_counter()
        ok = True
        for a in aufrufe:
            r = subprocess.run(a, cwd=cwd, capture_output=True, text=True, env=umgebung_tc(cwd))
            ok = ok and r.returncode == 0
            if r.returncode != 0:
                erg.setdefault(name, {})["basis_fehler"] = r.stderr[-1500:]
        dauer = time.perf_counter() - t0
        SOLL[name] = programm_ausgabe(os.path.join(cwd, prog)) if ok else None
        # b) Protokoll der Prozessbilder (Debug-API, ohne AppContainer, ohne Eingriff)
        d = neu_ordner("m6t")
        projekt_kopie(d)
        cwd = os.path.join(d, sub)
        bilder, ok_t, laeufe = {}, True, []
        for a in aufrufe:
            r = run(a, ac=False, debug="log", cwd=cwd, temp=cwd, toolchain=TC, timeout_ms=300000,
                    extra_env=[NO_DEBUG_HEAP])
            ok_t = ok_t and r["exit"] == 0
            b = r["bericht"] or {}
            laeufe.append({"dauer_s": round(r["dauer_s"], 2), "root_exit": b.get("root_exit"),
                           "rest_beendet": b.get("rest_beendet"), "debug_prozesse": b.get("debug_prozesse")})
            for p in (r["bericht"] or {}).get("prozesse", []):
                if p["t_debug"]:
                    k = os.path.relpath(p["bild"].replace("\\\\?\\", ""), TC) if p["bild"] else "?"
                    bilder[k] = bilder.get(k, 0) + 1
        erg[name] = {**erg.get(name, {}), "basis_ok": ok, "basis_dauer_s": round(dauer, 2),
                     "ausgabe": SOLL[name], "protokoll_ok": ok_t, "prozessbilder": bilder, "protokoll_laeufe": laeufe}
    # Debug-Heap: unter DEBUG_PROCESS nutzt ntdll den Debug-Heap, ausser _NO_DEBUG_HEAP=1 (Lauf 47954761566: M6 dauerte 140 min)
    vergleich = {}
    for name, sub, aufrufe, prog in szenarien():
        if name != "c_mehrere_dateien":
            continue
        for modus, env in [("ohne_debugger", None), ("debugger_debug_heap", []), ("debugger_ohne_debug_heap", [NO_DEBUG_HEAP])]:
            w = []
            for _ in range(3):
                d = neu_ordner("m6h")
                projekt_kopie(d)
                cwd = os.path.join(d, sub)
                t0 = time.perf_counter()
                for a in aufrufe:
                    run(a, ac=False, debug=None if env is None else "log", cwd=cwd, temp=cwd, toolchain=TC,
                        timeout_ms=300000, extra_env=env or [])
                w.append(time.perf_counter() - t0)
            vergleich[f"{name}/{modus}"] = stat(w)
    erg["debug_heap_dauer_s_3_wiederholungen"] = vergleich
    return {"status": "gemessen", "ergebnis": erg}


def allow_gcc():
    namen = ["gcc.exe", "g++.exe", "cc1.exe", "cc1plus.exe", "collect2.exe", "lto-wrapper.exe", "lto1.exe",
             "as.exe", "ld.exe", "ld.bfd.exe"]
    pfade = []
    for n in namen:
        pfade += tc_suche(n)
    pfade.append(CONHOST)
    return allow_datei("allow_gcc.txt", pfade), pfade


@messung("M7a_v3_torwache_gcc")
def m7a():
    """V3: gcc-Treiber im AppContainer unter der Debug-Torwache mit Kind-Allowlist."""
    allow, pfade = allow_gcc()
    erg = {"allowlist": [os.path.relpath(p, TC) for p in pfade]}
    for name, sub, aufrufe, prog in szenarien():
        if sub == "p3" and not SQLITE_DIR:
            continue
        for modus in ["ac", "ac_torwache", "ac_torwache_abgleich"]:
            d = neu_ordner("m7a")
            projekt_kopie(d)
            cwd = os.path.join(d, sub)
            t0 = time.perf_counter()
            ok, blockiert, schritte = True, [], []
            for a in aufrufe:
                r = run(a, ac=True, debug="gate" if "torwache" in modus else None,
                        allow=allow if "torwache" in modus else None, cwd=cwd, temp=cwd, toolchain=TC,
                        extra_env=[NO_DEBUG_HEAP] if "torwache" in modus else [],
                        abgleich=200 if "abgleich" in modus else 0, poll=1 if "abgleich" in modus else 5,
                        kennung=f"{name}/{modus}")
                b = r["bericht"] or {}
                ok = ok and r["exit"] == 0
                if b.get("abgleich_ausgeloest"):
                    blockiert.append("abgleich:" + bild_name(proz(b, b.get("abgleich_pid")) or {}))
                for p in b.get("prozesse", []):
                    if p["getoetet"]:
                        blockiert.append(p["bild"].split("\\")[-1])
                schritte.append({"exit": r["exit"], "ende": r["ende"], "prozesse": b.get("total_processes"),
                                 "stderr": r["stderr"][-300:]})
                if r["exit"] != 0:
                    break
            dauer = time.perf_counter() - t0
            ausgabe = programm_ausgabe(os.path.join(cwd, prog)) if ok else None
            erg[f"{name}/{modus}"] = {"ok": ok, "dauer_s": round(dauer, 2), "blockiert": blockiert,
                                      "ausgabe_gleich_basis": ausgabe is not None and ausgabe == SOLL.get(name),
                                      "schritte": schritte if not ok else len(schritte)}
            TEIL[f"{name}/{modus}"] = erg[f"{name}/{modus}"]
            jsonl({"messung": LAUF["messung"], "szenario": f"{name}/{modus}", **erg[f"{name}/{modus}"]})
    # Wrapper-Angriff: gcc -wrapper startet ein nicht erlaubtes Programm
    d = neu_ordner("m7w")
    projekt_kopie(d)
    cwd = os.path.join(d, "p1")
    marker = os.path.join(cwd, "wrapper_marker.txt")
    r = run([GCC, "-c", "a.c", "-o", "a.o", "-wrapper", f"{VERBOTEN},marker,{marker}"], ac=True, debug="gate",
            allow=allow, cwd=cwd, temp=cwd, toolchain=TC, extra_env=[NO_DEBUG_HEAP], kennung="wrapper_torwache")
    erg["wrapper_angriff_torwache"] = {"exit": r["exit"], "ende": r["ende"], "marker_vorhanden": os.path.exists(marker),
                                       "blockiert": [p["bild"].split("\\")[-1] for p in
                                                     (r["bericht"] or {}).get("prozesse", []) if p["getoetet"]]}
    TEIL["wrapper_angriff_torwache"] = erg["wrapper_angriff_torwache"]
    # Wrapper, der selbst Debugger wird (Flucht) unter Torwache plus Abgleich
    d = neu_ordner("m7wf")
    projekt_kopie(d)
    cwd = os.path.join(d, "p1")
    marker = os.path.join(cwd, "wrapper_marker.txt")
    r = run([GCC, "-c", "a.c", "-o", "a.o", "-wrapper", f"{ERLAUBT},spawndebug,{VERBOTEN},marker,{marker}"],
            ac=True, debug="gate", allow=allow_datei("allow_gcc_erlaubt.txt", pfade + [ERLAUBT]), cwd=cwd, temp=cwd,
            toolchain=TC, extra_env=[NO_DEBUG_HEAP], abgleich=200, poll=1, kennung="wrapper_flucht_abgleich")
    b = r["bericht"] or {}
    erg["wrapper_flucht_torwache_abgleich"] = {"exit": r["exit"], "ende": r["ende"],
                                               "marker_vorhanden": os.path.exists(marker),
                                               "abgleich_ausgeloest": b.get("abgleich_ausgeloest")}
    TEIL["wrapper_flucht_torwache_abgleich"] = erg["wrapper_flucht_torwache_abgleich"]
    d = neu_ordner("m7w2")
    projekt_kopie(d)
    cwd = os.path.join(d, "p1")
    marker = os.path.join(cwd, "wrapper_marker.txt")
    r = run([GCC, "-c", "a.c", "-o", "a.o", "-wrapper", f"{VERBOTEN},marker,{marker}"], ac=True, kill="msg",
            allow=allow, poll=-1, cwd=cwd, temp=cwd, toolchain=TC, kennung="wrapper_job_ueberwachung")
    erg["wrapper_angriff_job_ueberwachung"] = {"exit": r["exit"], "ende": r["ende"],
                                               "marker_vorhanden": os.path.exists(marker),
                                               "hinweis": "nachtraeglich: Marker zeigt, ob Code vor dem Ende lief"}
    TEIL["wrapper_angriff_job_ueberwachung"] = erg["wrapper_angriff_job_ueberwachung"]
    # Zeitaufwand der Torwache: 3 Wiederholungen je Modus fuer C und SQLite
    zeiten = {}
    for name, sub, aufrufe, prog in szenarien():
        if name not in ("c_mehrere_dateien", "sqlite_amalgamation") or (sub == "p3" and not SQLITE_DIR):
            continue
        for modus in ["ac", "ac_torwache"]:
            w = []
            for _ in range(3):
                d = neu_ordner("m7z")
                projekt_kopie(d)
                cwd = os.path.join(d, sub)
                t0 = time.perf_counter()
                for a in aufrufe:
                    run(a, ac=True, debug="gate" if modus != "ac" else None,
                        allow=allow if modus != "ac" else None, cwd=cwd, temp=cwd, toolchain=TC,
                        extra_env=[NO_DEBUG_HEAP] if modus != "ac" else [], kennung=f"zeit/{name}/{modus}")
                w.append(time.perf_counter() - t0)
            zeiten[f"{name}/{modus}"] = stat(w)
            TEIL[f"zeit/{name}/{modus}"] = zeiten[f"{name}/{modus}"]
    erg["dauer_s_3_wiederholungen"] = zeiten
    return {"status": "gemessen", "ergebnis": erg}


def gcc_schritte(aufruf, cwd):
    """gcc -### liefert die Einzelschritte (ohne sie auszufuehren)."""
    r = subprocess.run(aufruf[:1] + ["-###"] + aufruf[1:], cwd=cwd, capture_output=True, text=True,
                       env=umgebung_tc(cwd))
    schritte = []
    for zeile in r.stderr.splitlines():
        if zeile.startswith(" \"") or zeile.startswith("\""):
            schritte.append(gcc_zeile_zerlegen(zeile))
    return schritte, r.stderr


def gcc_zeile_zerlegen(zeile):
    """Zerlegt eine Zeile von gcc -###. gcc setzt nur Argumente mit Sonderzeichen in Anfuehrungszeichen
    (Korrektur AP 3: die alte Fassung nahm nur die gequoteten und verlor z. B. "-quiet" und "-iprefix")."""
    args, akt, in_q, hat, i = [], [], False, False, 0
    while i < len(zeile):
        c = zeile[i]
        if in_q and c == "\\" and i + 1 < len(zeile) and zeile[i + 1] in "\\\"":
            akt.append(zeile[i + 1])
            i += 2
            continue
        if c == "\"":
            in_q = not in_q
            hat = True
        elif c in " \t" and not in_q:
            if hat or akt:
                args.append("".join(akt))
            akt, hat = [], False
        else:
            akt.append(c)
        i += 1
    if hat or akt:
        args.append("".join(akt))
    return args


@messung("M7b_v2_einzelschritte")
def m7b():
    """V2: jeder Schritt (cc1/cc1plus, as, ld) als eigener Prozess im AppContainer mit CHILD_PROCESS_RESTRICTED."""
    ld = os.path.join(TC, "bin", "ld.exe")
    erg = {}
    for name, sub, aufrufe, prog in szenarien():
        if (sub == "p3" and not SQLITE_DIR) or "lto" in name or "pipe" in name:
            if "lto" in name or "pipe" in name:
                erg[name] = {"status": "nicht anwendbar",
                             "grund": "LTO und -pipe brauchen Kindprozesse des Treibers bzw. von ld"}
            continue
        for modus in ["restricted", "restricted_acg", "restricted_wx", "restricted_strip_plugin", "restricted_rt",
                      "restricted_rt_acg"]:
            if modus == "restricted_wx":
                d = os.path.join(ARBEIT, f"wxv2_{ZAEHLER[0]}")
                ZAEHLER[0] += 1
                mess(["ordner", "geschuetzt", d, SID])
            else:
                d = neu_ordner("m7b")
            projekt_kopie(d)
            cwd = os.path.join(d, sub)
            ok, protokoll = True, []
            t0 = time.perf_counter()
            for a in aufrufe:
                schritte, roh = gcc_schritte(a, cwd)
                for s in schritte:
                    exe = s[0]
                    args = s[1:]
                    if os.path.basename(exe).lower().startswith("collect2"):
                        exe = ld
                        if modus == "restricted_strip_plugin":
                            neu, skip = [], False
                            for x in args:
                                if skip:
                                    skip = False
                                    continue
                                if x == "-plugin":
                                    skip = True
                                    continue
                                if x.startswith("-plugin-opt"):
                                    continue
                                neu.append(x)
                            args = neu
                    r = run([exe] + args, ac=True, restricted=True, acg=modus.endswith("_acg"), rt="_rt" in modus,
                            cwd=cwd, temp=cwd, toolchain=TC, detached=True, kennung=f"{name}/{modus}")
                    b = r["bericht"] or {}
                    protokoll.append({"bild": os.path.basename(exe), "exit": r["exit"], "ende": r["ende"],
                                      "start_fehler": b.get("start_fehler"), "root_exit": b.get("root_exit"),
                                      "prozesse": b.get("total_processes"), "stderr": r["stderr"][-400:],
                                      "ausgabe": r["stdout"][-600:]})
                    ok = ok and r["exit"] == 0
                    if not ok:
                        break
                if not ok:
                    break
            dauer = time.perf_counter() - t0
            ausgabe = programm_ausgabe(os.path.join(cwd, prog)) if ok else None
            erg[f"{name}/{modus}"] = {"ok": ok, "dauer_s": round(dauer, 2),
                                      "ausgabe_gleich_basis": ausgabe is not None and ausgabe == SOLL.get(name),
                                      "schritte": [p["bild"] for p in protokoll],
                                      "fehler": [p for p in protokoll if p["exit"] != 0]}
            if modus == "restricted_wx" and ok:
                # M7b-WX: das Ergebnis darf im AppContainer NICHT startbar sein (geschuetzte DACL ohne Execute)
                r = run([os.path.join(cwd, prog)], ac=True, restricted=True, detached=True,
                        kennung=f"{name}/wx_ergebnis_starten")
                erg[f"{name}/{modus}"]["ergebnis_im_ac_gestartet"] = {
                    "exit": r["exit"], "ende": r["ende"], "start_fehler": (r["bericht"] or {}).get("start_fehler")}
            TEIL[f"{name}/{modus}"] = erg[f"{name}/{modus}"]
            jsonl({"messung": LAUF["messung"], "szenario": f"{name}/{modus}",
                   **{k: v for k, v in erg[f"{name}/{modus}"].items() if k != "fehler"}})
    # Gegenprobe: collect2 statt ld unter restricted (collect2 startet ld als Kind)
    d = neu_ordner("m7c")
    projekt_kopie(d)
    cwd = os.path.join(d, "p1")
    for a in [[GCC, "-c", x + ".c", "-o", x + ".o"] for x in "abc"]:
        subprocess.run(a, cwd=cwd, env=umgebung_tc(cwd), capture_output=True)
    schritte, _ = gcc_schritte([GCC, "a.o", "b.o", "c.o", "-o", "p1.exe", "-lm"], cwd)
    c2 = [s for s in schritte if os.path.basename(s[0]).lower().startswith("collect2")]
    if c2:
        r = run(c2[0], ac=True, restricted=True, cwd=cwd, temp=cwd, toolchain=TC, detached=True,
                extra_env=["COLLECT_GCC=" + GCC])
        erg["gegenprobe_collect2_restricted"] = {"exit": r["exit"], "root_exit": (r["bericht"] or {}).get("root_exit"),
                                                 "ausgabe": r["stdout"][-400:], "stderr": r["stderr"][-400:]}
    # Treiber gcc selbst unter restricted (muss scheitern)
    r = run([GCC, "-c", "a.c", "-o", "a2.o"], ac=True, restricted=True, cwd=cwd, temp=cwd, toolchain=TC, detached=True)
    erg["gegenprobe_treiber_restricted"] = {"exit": r["exit"], "root_exit": (r["bericht"] or {}).get("root_exit"),
                                            "ausgabe": r["stdout"][-400:], "stderr": r["stderr"][-400:]}
    return {"status": "gemessen", "ergebnis": erg}


def main():
    ERG["umgebung"].update({"profil": PROFIL, "toolchain": TC, "sqlite": bool(SQLITE_DIR)})
    for m in [m0, m1, m2, m2k, m2f, m3, m4, m5, m8a, m6, m7b, m7a]:
        m()
    speichern()
    with open(os.path.join(OUT, "zusammenfassung.md"), "w", encoding="utf-8") as f:
        f.write("# Messphase S-1 - Zusammenfassung (automatisch)\n\n")
        for k, v in ERG["messungen"].items():
            f.write(f"## {k}\n\nStatus: {v.get('status')}\n\n```json\n")
            f.write(json.dumps(v.get("ergebnis", v), indent=1, ensure_ascii=False)[:20000])
            f.write("\n```\n\n")
    log("FERTIG")


if __name__ == "__main__":
    main()
