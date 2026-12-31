#!/usr/bin/env python3
"""Erzeugt die gemeinsamen Testvektoren von psb/3 (Broker-Tests und Rust-Tests lesen dieselben Dateien).

Aufruf:  python3 -I erzeugen.py   (schreibt neben diese Datei; vorhandene Vektoren werden ueberschrieben)

anfragen/gueltig/<name>.json            Broker muss annehmen; Rust erzeugt dieselben Bytes
anfragen/gueltig_rust/<name>.json       dasselbe fuer die Rust-Kette (ab Broker 0.6.0, PROTOCOL.md 8b)
anfragen/ungueltig/<CODE>__<name>.json  Broker muss mit CODE ablehnen
antworten/gueltig/<op>__<name>.json     Broker erzeugt dieselben Bytes; Rust muss annehmen
antworten/ungueltig/<op>__<name>.json   Rust muss ablehnen
"""
import json
import os
import shutil

HIER = os.path.dirname(os.path.abspath(__file__))
JOB = "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f"
KETTE = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
TOKEN = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
SHA_LEER = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
SHA_HALLO = "753692ec36adb4c794c973945eb2a99c1649703ea6f76bf259abb4fb838e013e"  # "Hallo"
NULL64 = "0" * 64
BROKER_ID = "0123456789abcdef0123456789abcdef"
NONCE = "fedcba9876543210fedcba9876543210"
ORT = "vol:0000002a:id:000000000000000000000000000000ff"
BINDUNG = {"approval_id": "9", "nonce": NONCE, "befund_sha256": SHA_HALLO}


KOPIE = "cccccccc-dddd-4eee-8fff-000000000000"
SKRIPT = "QGVjaG8gb2ZmDQplY2hvIGhhbGxvDQo="  # "@echo off\r\necho hallo\r\n"
SHELL = {"job_id": JOB, "approval_id": "17", "profil": "shell", "kopie_id": KOPIE, "skript_b64": SKRIPT,
         "warten": "hauptprozess"}


def kompakt(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def schreiben(ordner, name, daten):
    pfad = os.path.join(HIER, ordner, name + ".json")
    with open(pfad, "wb") as f:
        f.write(daten if isinstance(daten, bytes) else kompakt(daten))


def anfrage(op, args, id_=2):
    return {"v": 3, "id": id_, "op": op, "args": args}


ERGEBNIS = {
    "ende": "normal", "abbruch": "keiner", "exit_code": 0, "wall_ms": 412, "user_ms": 15, "kernel_ms": 31,
    "prozesse_gesamt": 1, "cpu_grenze": False, "prozess_grenze": False, "speicher_grenze": False,
    "abnormale_enden": 0, "restprozesse_beendet": False, "alle_beendet": True, "wartefehler": 0,
    "ausgabe_erzeugt": 5, "ausgabe_gespeichert": 5, "ausgabe_gekuerzt": False, "ausgabe_sha256": SHA_HALLO,
}


def main():
    for d in ("anfragen/gueltig", "anfragen/gueltig_rust", "anfragen/ungueltig", "antworten/gueltig", "antworten/ungueltig"):
        p = os.path.join(HIER, d)
        if os.path.isdir(p):
            shutil.rmtree(p)
        os.makedirs(p)

    # ---------------- gueltige Anfragen ----------------
    g = "anfragen/gueltig"
    schreiben(g, "hello", anfrage("hello", {"proto_min": 3, "proto_max": 3, "client": "proxy-sandbox/0.2.0",
                                             "token": TOKEN}, 1))
    schreiben(g, "hello_anker", anfrage("hello", {"proto_min": 3, "proto_max": 3, "client": "proxy-sandbox/0.2.0",
                                                   "token": TOKEN, "anker": {"broker_id": BROKER_ID, "n": 7,
                                                                             "sha256": SHA_HALLO}}, 1))
    schreiben(g, "journal_lesen", anfrage("journal_lesen", {"ab": 1}))
    schreiben(g, "abgleich_ende", anfrage("abgleich_ende", {"n": 7, "sha256": SHA_HALLO}))
    schreiben(g, "integritaet_melden", anfrage("integritaet_melden", {"befund_sha256": SHA_HALLO}))
    schreiben(g, "journal_anlegen", anfrage("journal_anlegen", BINDUNG))
    schreiben(g, "integritaet_aufheben", anfrage("integritaet_aufheben", BINDUNG))
    schreiben(g, "start_minimal", anfrage("start", {"job_id": JOB, "approval_id": "17", "profil": "nachweis", "programm": "hallo",
                                                    "argv": [], "warten": "hauptprozess"}))
    schreiben(g, "start_voll", anfrage("start", {
        "job_id": JOB, "approval_id": "task-7:approval.17", "profil": "nachweis", "programm": "gcc_15-2",
        "argv": ["-c", "datei mit leerzeichen.c", "say \"hi\"", "C:\\pfad\\ende\\", "", "\u00e4\u20ac", "a\tb\nc"],
        "grenzen": {"wandzeit_ms": 30000, "cpu_ms": 20000, "prozesse": 4, "speicher_prozess_mb": 256,
                    "speicher_job_mb": 512},
        "warten": "job"}))
    schreiben(g, "start_grenze_einzeln", anfrage("start", {"job_id": JOB, "approval_id": "17", "profil": "nachweis", "programm": "hallo",
                                                           "argv": ["x"], "grenzen": {"prozesse": 1},
                                                           "warten": "hauptprozess"}))
    # ADR-048: Profil shell
    schreiben(g, "start_shell", anfrage("start", SHELL))
    schreiben(g, "start_shell_grenzen", anfrage("start", {
        "job_id": JOB, "approval_id": "task-7:approval.17", "profil": "shell", "kopie_id": KOPIE, "skript_b64": SKRIPT,
        "grenzen": {"wandzeit_ms": 600000, "cpu_ms": 1200000, "prozesse": 256, "speicher_prozess_mb": 2048,
                    "speicher_job_mb": 4096},
        "warten": "job"}))
    schreiben(g, "output_spaet", anfrage("output", {"job_id": JOB, "offset": 1048576, "laenge": 1}))
    schreiben(g, "status", anfrage("status", {"job_id": JOB}))
    schreiben(g, "wait", anfrage("wait", {"job_id": JOB, "timeout_ms": 30000}))
    schreiben(g, "cancel", anfrage("cancel", {"job_id": JOB}))
    schreiben(g, "output", anfrage("output", {"job_id": JOB, "offset": 0, "laenge": 32768}))
    schreiben(g, "release", anfrage("release", {"job_id": JOB}))
    schreiben(g, "recover", anfrage("recover", dict({"job_id": JOB, "grund": "nach Absturz gepr\u00fcft"}, **BINDUNG)))
    # AP 4: Kette
    schreiben(g, "start_kette", anfrage("start", {"job_id": JOB, "approval_id": "17", "profil": "nachweis", "programm": "cc1",
                                                  "argv": ["-quiet", "a.c", "-o", "a.s"], "warten": "hauptprozess",
                                                  "kette_id": KETTE}))
    schreiben(g, "kette_oeffnen", anfrage("kette_oeffnen", {"kette_id": KETTE}))
    schreiben(g, "datei_schreiben", anfrage("datei_schreiben", {"kette_id": KETTE, "name": "src/a.c", "offset": 0,
                                                                "daten_b64": "SGFsbG8="}))
    schreiben(g, "datei_lesen", anfrage("datei_lesen", {"kette_id": KETTE, "name": "a.o", "offset": 0,
                                                        "laenge": 32768}))
    schreiben(g, "kette_schliessen", anfrage("kette_schliessen", {"kette_id": KETTE}))

    # ---------------- gueltige Anfragen der Rust-Kette (T-1b, ADR-046) ----------------
    r = "anfragen/gueltig_rust"
    umgebung_ok = {"CARGO_MANIFEST_DIR": "crates/proxy-index", "CARGO_PKG_VERSION": "0.1.0"}
    rustc = {"job_id": JOB, "approval_id": "17", "profil": "nachweis", "programm": "rustc",
             "argv": ["--crate-name", "proxy_index", "--edition=2021", "crates/proxy-index/src/lib.rs"],
             "warten": "hauptprozess", "kette_id": KETTE}
    schreiben(r, "kette_oeffnen", anfrage("kette_oeffnen", {"kette_id": KETTE, "art": "rust"}))
    schreiben(r, "datei_schreiben", anfrage("datei_schreiben", {"kette_id": KETTE,
                                                                "name": "crates/proxy-index/src/lib.rs", "offset": 0,
                                                                "daten_b64": "SGFsbG8="}))
    schreiben(r, "start", anfrage("start", rustc))
    schreiben(r, "start_umgebung", anfrage("start", dict(rustc, umgebung=umgebung_ok)))
    schreiben(r, "start_umgebung_grenze", anfrage("start", dict(rustc, umgebung={
        "CARGO_MANIFEST_DIR": "a" * 128, "CARGO_PKG_VERSION": "1.2.3-rc.1+Build_7"})))

    # ---------------- ungueltige Anfragen ----------------
    u = "anfragen/ungueltig"
    hello_ok = kompakt(anfrage("hello", {"proto_min": 3, "proto_max": 3, "client": "c", "token": TOKEN}, 1))
    hello = lambda **kw: kompakt(anfrage("hello", dict({"proto_min": 3, "proto_max": 3, "client": "c",  # noqa: E731
                                                         "token": TOKEN}, **kw), 1))
    bindung = lambda op, **kw: kompakt(anfrage(op, dict(BINDUNG, **kw)))  # noqa: E731
    status = lambda args: kompakt(anfrage("status", args))  # noqa: E731
    start = lambda **kw: kompakt(anfrage("start", dict({"job_id": JOB, "approval_id": "17",  # noqa: E731
                                                         "profil": "nachweis", "programm": "hallo", "argv": [],
                                                         "warten": "hauptprozess"}, **kw)))
    shell = lambda **kw: kompakt(anfrage("start", dict(SHELL, **kw)))  # noqa: E731

    def ohne(roh, feld):
        o = json.loads(roh)
        del o["args"][feld]
        return kompakt(o)

    schreib = lambda **kw: kompakt(anfrage("datei_schreiben", dict({"kette_id": KETTE, "name": "a.c",  # noqa: E731
                                                                     "offset": 0, "daten_b64": "SGFsbG8="}, **kw)))
    umgebung = lambda **kw: start(programm="rustc", kette_id=KETTE, umgebung=dict(umgebung_ok, **kw))  # noqa: E731
    faelle = {
        "E_SCHEMA__doppelter_schluessel_huelle": b'{"v":3,"id":2,"id":3,"op":"status","args":{"job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__doppelter_schluessel_args": b'{"v":3,"id":2,"op":"status","args":{"job_id":"' + JOB.encode() + b'","job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__doppelter_schluessel_grenzen": start(grenzen={"prozesse": 1}).replace(b'{"prozesse":1}', b'{"prozesse":1,"prozesse":2}'),
        "E_SCHEMA__unbekannter_schluessel_huelle": kompakt(dict(anfrage("status", {"job_id": JOB}), extra=1)),
        "E_SCHEMA__unbekannter_schluessel_args": status({"job_id": JOB, "x": 1}),
        "E_SCHEMA__unbekannter_schluessel_grenzen": start(grenzen={"netz": 1}),
        "E_SCHEMA__fehlender_schluessel_args": kompakt({"v": 3, "id": 2, "op": "status"}),
        "E_SCHEMA__fehlender_schluessel_start": kompakt(anfrage("start", {"job_id": JOB, "approval_id": "17", "profil": "nachweis",
                                                                          "programm": "hallo", "argv": []})),
        "E_SCHEMA__null_wert": start(approval_id=None),
        "E_SCHEMA__null_grenzen": start(grenzen=None),
        "E_SCHEMA__id_bruchteil": b'{"v":3,"id":2.0,"op":"status","args":{"job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__timeout_exponent": b'{"v":3,"id":2,"op":"wait","args":{"job_id":"' + JOB.encode() + b'","timeout_ms":1e3}}',
        "E_SCHEMA__id_null": kompakt(anfrage("status", {"job_id": JOB}, 0)),
        "E_SCHEMA__id_negativ": kompakt(anfrage("status", {"job_id": JOB}, -1)),
        "E_SCHEMA__id_minus_null": b'{"v":3,"id":-0,"op":"status","args":{"job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__id_zu_gross": kompakt(anfrage("status", {"job_id": JOB}, 9007199254740992)),
        "E_SCHEMA__id_riesig": b'{"v":3,"id":99999999999999999999,"op":"status","args":{"job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__id_text": kompakt(anfrage("status", {"job_id": JOB}, "2")),
        "E_SCHEMA__v_text": b'{"v":"3","id":2,"op":"status","args":{"job_id":"' + JOB.encode() + b'"}}',
        "E_SCHEMA__op_unbekannt": kompakt(anfrage("exec", {"job_id": JOB})),
        "E_SCHEMA__op_grossbuchstaben": kompakt(anfrage("STATUS", {"job_id": JOB})),
        "E_SCHEMA__args_kein_objekt": kompakt({"v": 3, "id": 2, "op": "status", "args": [JOB]}),
        "E_SCHEMA__oberste_ebene_array": b'[1,2]',
        "E_SCHEMA__oberste_ebene_text": b'"x"',
        "E_SCHEMA__text_nach_json": hello_ok + b' {}',
        "E_SCHEMA__nullbyte_am_ende": hello_ok + b'\x00',
        "E_SCHEMA__bom": b'\xef\xbb\xbf' + hello_ok,
        "E_SCHEMA__nul_escape": start(argv=["a\u0000b"]).replace(b'a\x00b', b'a\\u0000b'),
        "E_SCHEMA__surrogat_einzeln": start(argv=["x"]).replace(b'"x"', b'"\\ud800"'),
        "E_SCHEMA__utf8_ungueltig": start(argv=["x"]).replace(b'"x"', b'"\xff"'),
        "E_SCHEMA__utf8_ueberlang": start(argv=["x"]).replace(b'"x"', b'"\xc0\xaf"'),
        "E_SCHEMA__utf8_surrogat_roh": start(argv=["x"]).replace(b'"x"', b'"\xed\xa0\x80"'),
        "E_SCHEMA__abgeschnitten": hello_ok[:-3],
        "E_SCHEMA__tief_verschachtelt": b'{"v":3,"id":2,"op":"status","args":{"job_id":"' + JOB.encode() + b'","x":' + b'[' * 3000 + b']' * 3000 + b'}}',
        "E_SCHEMA__job_id_grossbuchstaben": status({"job_id": JOB.upper()}),
        "E_SCHEMA__job_id_kurz": status({"job_id": JOB[:-1]}),
        "E_SCHEMA__job_id_ohne_striche": status({"job_id": JOB.replace("-", "")}),
        "E_SCHEMA__job_id_zahl": status({"job_id": 1}),
        "E_SCHEMA__approval_id_leer": start(approval_id=""),
        "E_SCHEMA__approval_id_leerzeichen": start(approval_id="a b"),
        "E_SCHEMA__approval_id_zu_lang": start(approval_id="a" * 65),
        "E_SCHEMA__programm_pfad": start(programm="C:\\tools\\hallo.exe"),
        "E_SCHEMA__programm_relativ": start(programm="..\\hallo"),
        "E_SCHEMA__programm_grossbuchstaben": start(programm="Hallo"),
        "E_SCHEMA__programm_leer": start(programm=""),
        "E_SCHEMA__programm_zu_lang": start(programm="a" * 33),
        "E_SCHEMA__argv_zu_viele": start(argv=["a"] * 129),
        "E_SCHEMA__argv_zu_lang": start(argv=["a" * 4097]),
        "E_SCHEMA__argv_kein_text": start(argv=[1]),
        "E_SCHEMA__argv_kein_array": start(argv="a b"),
        "E_SCHEMA__grenzen_null": start(grenzen={"wandzeit_ms": 0}),
        "E_SCHEMA__grenzen_negativ": start(grenzen={"prozesse": -1}),
        "E_SCHEMA__grenzen_zu_gross": start(grenzen={"prozesse": 4294967296}),
        "E_SCHEMA__grenzen_bool": start(grenzen={"prozesse": True}),
        "E_SCHEMA__grenzen_kein_objekt": start(grenzen=[1]),
        "E_SCHEMA__warten_unbekannt": start(warten="nie"),
        "E_SCHEMA__timeout_null": kompakt(anfrage("wait", {"job_id": JOB, "timeout_ms": 0})),
        "E_SCHEMA__timeout_zu_gross": kompakt(anfrage("wait", {"job_id": JOB, "timeout_ms": 30001})),
        "E_SCHEMA__laenge_null": kompakt(anfrage("output", {"job_id": JOB, "offset": 0, "laenge": 0})),
        "E_SCHEMA__laenge_zu_gross": kompakt(anfrage("output", {"job_id": JOB, "offset": 0, "laenge": 32769})),
        "E_SCHEMA__offset_zu_gross": kompakt(anfrage("output", {"job_id": JOB, "offset": 1048577, "laenge": 1})),
        "E_SCHEMA__grund_leer": bindung("recover", job_id=JOB, grund=""),
        "E_SCHEMA__grund_steuerzeichen": bindung("recover", job_id=JOB, grund="a\nb"),
        "E_SCHEMA__grund_zu_lang": bindung("recover", job_id=JOB, grund="a" * 257),
        "E_SCHEMA__recover_ohne_bindung": kompakt(anfrage("recover", {"job_id": JOB, "grund": "x"})),
        "E_SCHEMA__nonce_kurz": kompakt(anfrage("journal_anlegen", dict(BINDUNG, nonce=NONCE[:-1]))),
        "E_SCHEMA__nonce_gross": kompakt(anfrage("journal_anlegen", dict(BINDUNG, nonce=NONCE.upper()))),
        "E_SCHEMA__befund_kurz": kompakt(anfrage("integritaet_aufheben", dict(BINDUNG, befund_sha256="ab"))),
        "E_SCHEMA__bindung_extra": kompakt(anfrage("journal_anlegen", dict(BINDUNG, broker_id=BROKER_ID))),
        "E_SCHEMA__bindung_ohne_approval": kompakt(anfrage("integritaet_aufheben",
                                                           {"nonce": NONCE, "befund_sha256": SHA_HALLO})),
        "E_SCHEMA__anker_n_null": hello(anker={"broker_id": BROKER_ID, "n": 0, "sha256": SHA_HALLO}),
        "E_SCHEMA__anker_unvollstaendig": hello(anker={"broker_id": BROKER_ID, "n": 1}),
        "E_SCHEMA__anker_null": hello(anker=None),
        "E_SCHEMA__anker_extra": hello(anker={"broker_id": BROKER_ID, "n": 1, "sha256": SHA_HALLO, "x": 1}),
        "E_SCHEMA__anker_id_kurz": hello(anker={"broker_id": BROKER_ID[:-2], "n": 1, "sha256": SHA_HALLO}),
        "E_SCHEMA__journal_lesen_null": kompakt(anfrage("journal_lesen", {"ab": 0})),
        "E_SCHEMA__journal_lesen_extra": kompakt(anfrage("journal_lesen", {"ab": 1, "bis": 2})),
        "E_SCHEMA__abgleich_ende_sha_fehlt": kompakt(anfrage("abgleich_ende", {"n": 1})),
        "E_SCHEMA__integritaet_melden_leer": kompakt(anfrage("integritaet_melden", {})),
        "E_SCHEMA__client_steuerzeichen": hello(client="c\u001b"),
        "E_SCHEMA__client_nicht_ascii": hello(client="\u00e4"),
        "E_SCHEMA__token_grossbuchstaben": hello(token=TOKEN.upper()),
        "E_SCHEMA__token_kurz": hello(token=TOKEN[:-2]),
        "E_SCHEMA__proto_min_groesser_max": hello(proto_min=4, proto_max=3),
        "E_SCHEMA__proto_null": hello(proto_min=0),
        # AP 4: Kette
        "E_SCHEMA__kette_id_kurz": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE[:-1]})),
        "E_SCHEMA__kette_extra": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "x": 1})),
        "E_SCHEMA__start_kette_id_null": start(kette_id=None),
        "E_SCHEMA__datei_name_punkte": schreib(name="../a.c"),
        "E_SCHEMA__datei_name_absolut": schreib(name="/a.c"),
        "E_SCHEMA__datei_name_laufwerk": schreib(name="C:a.c"),
        "E_SCHEMA__datei_name_backslash": schreib(name="a\\b.c"),
        "E_SCHEMA__datei_name_geraet": schreib(name="NUL.c"),
        "E_SCHEMA__datei_name_stream": schreib(name="a.c:x"),
        "E_SCHEMA__datei_name_punkt_ende": schreib(name="a."),
        "E_SCHEMA__datei_name_leer": schreib(name=""),
        "E_SCHEMA__datei_name_tief": schreib(name="a/b/c/d/e.c"),
        "E_SCHEMA__datei_name_segment_lang": schreib(name="a" * 65),
        "E_SCHEMA__datei_name_leerzeichen": schreib(name="a b.c"),
        "E_SCHEMA__datei_b64_leer": schreib(daten_b64=""),
        "E_SCHEMA__datei_b64_nicht_kanonisch": schreib(daten_b64="SGFsbG9="),
        "E_SCHEMA__datei_b64_ohne_padding": schreib(daten_b64="SGFsbG8"),
        "E_SCHEMA__datei_b64_zu_gross": schreib(daten_b64="QUFB" * 10923),
        "E_SCHEMA__datei_offset_negativ": schreib(offset=-1),
        "E_SCHEMA__datei_lesen_unterordner": kompakt(anfrage("datei_lesen", {"kette_id": KETTE, "name": "src/a.o",
                                                                            "offset": 0, "laenge": 1})),
        "E_SCHEMA__datei_lesen_laenge_null": kompakt(anfrage("datei_lesen", {"kette_id": KETTE, "name": "a.o",
                                                                            "offset": 0, "laenge": 0})),
        "E_SCHEMA__datei_lesen_laenge_gross": kompakt(anfrage("datei_lesen", {"kette_id": KETTE, "name": "a.o",
                                                                             "offset": 0, "laenge": 32769})),
        # T-1b: Art der Kette und Umgebungswerte (ADR-046)
        "E_SCHEMA__kette_art_unbekannt": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": "c"})),
        "E_SCHEMA__kette_art_gross": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": "Rust"})),
        "E_SCHEMA__kette_art_laenger": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": "rust2"})),
        "E_SCHEMA__kette_art_leer": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": ""})),
        "E_SCHEMA__kette_art_null": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": None})),
        "E_SCHEMA__kette_art_liste": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": ["rust"]})),
        "E_SCHEMA__kette_art_doppelt": kompakt(anfrage("kette_oeffnen", {"kette_id": KETTE, "art": "rust"})).replace(
            b'"art":"rust"', b'"art":"rust","art":"rust"'),
        "E_SCHEMA__kette_art_beim_schliessen": kompakt(anfrage("kette_schliessen", {"kette_id": KETTE, "art": "rust"})),
        "E_SCHEMA__start_art": start(kette_id=KETTE, art="rust"),
        "E_SCHEMA__umgebung_null": start(kette_id=KETTE, umgebung=None),
        "E_SCHEMA__umgebung_leer": start(kette_id=KETTE, umgebung={}),
        "E_SCHEMA__umgebung_liste": start(kette_id=KETTE, umgebung=["CARGO_PKG_VERSION=1"]),
        "E_SCHEMA__umgebung_nur_version": start(kette_id=KETTE, umgebung={"CARGO_PKG_VERSION": "0.1.0"}),
        "E_SCHEMA__umgebung_nur_ordner": start(kette_id=KETTE, umgebung={"CARGO_MANIFEST_DIR": "a"}),
        "E_SCHEMA__umgebung_doppelt": umgebung(CARGO_PKG_VERSION="1").replace(
            b'"CARGO_PKG_VERSION":"1"', b'"CARGO_PKG_VERSION":"1","CARGO_PKG_VERSION":"2"'),
        "E_SCHEMA__umgebung_fremder_name": umgebung(RUSTC_WRAPPER="x"),
        "E_SCHEMA__umgebung_path": umgebung(PATH="x"),
        "E_SCHEMA__umgebung_rustflags": umgebung(RUSTFLAGS="x"),
        "E_SCHEMA__umgebung_name_klein": start(kette_id=KETTE, umgebung={"cargo_manifest_dir": "a",
                                                                       "cargo_pkg_version": "1"}),
        "E_SCHEMA__umgebung_name_mit_wert": umgebung(**{"CARGO_PKG_VERSION=1": "x"}),
        "E_SCHEMA__umgebung_zahl": umgebung(CARGO_PKG_VERSION=1),
        "E_SCHEMA__umgebung_wert_leer": umgebung(CARGO_MANIFEST_DIR=""),
        "E_SCHEMA__umgebung_wert_129": umgebung(CARGO_MANIFEST_DIR="a" * 129),
        "E_SCHEMA__umgebung_punkte": umgebung(CARGO_MANIFEST_DIR="crates/../../geheim"),
        "E_SCHEMA__umgebung_punkte_allein": umgebung(CARGO_MANIFEST_DIR=".."),
        "E_SCHEMA__umgebung_punkte_version": umgebung(CARGO_PKG_VERSION="1..2"),
        "E_SCHEMA__umgebung_laufwerk": umgebung(CARGO_MANIFEST_DIR="C:/Windows"),
        "E_SCHEMA__umgebung_laufwerk_relativ": umgebung(CARGO_MANIFEST_DIR="C:a"),
        "E_SCHEMA__umgebung_absolut": umgebung(CARGO_MANIFEST_DIR="/Windows"),
        "E_SCHEMA__umgebung_unc": umgebung(CARGO_MANIFEST_DIR="\\\\server\\x"),
        "E_SCHEMA__umgebung_backslash": umgebung(CARGO_MANIFEST_DIR="crates\\a"),
        "E_SCHEMA__umgebung_leerzeichen": umgebung(CARGO_MANIFEST_DIR="a b"),
        "E_SCHEMA__umgebung_gleichheitszeichen": umgebung(CARGO_PKG_VERSION="1=PATH"),
        "E_SCHEMA__umgebung_prozent": umgebung(CARGO_MANIFEST_DIR="%USERPROFILE%"),
        "E_SCHEMA__umgebung_semikolon": umgebung(CARGO_MANIFEST_DIR="a;b"),
        "E_SCHEMA__umgebung_zeilenumbruch": umgebung(CARGO_PKG_VERSION="1\nPATH"),
        "E_SCHEMA__umgebung_nullzeichen": umgebung(CARGO_PKG_VERSION="1@PATH").replace(b"1@PATH", b"1\\u0000PATH"),
        "E_SCHEMA__umgebung_umlaut": umgebung(CARGO_MANIFEST_DIR="\u00e4"),
        # ADR-048: Profil ist Pflicht, ohne Vorgabe; die Felder der Profile mischen sich nicht
        "E_SCHEMA__profil_fehlt": ohne(start(), "profil"),
        "E_SCHEMA__profil_unbekannt": start(profil="alles"),
        "E_SCHEMA__profil_gross": start(profil="Shell"),
        "E_SCHEMA__profil_leer": start(profil=""),
        "E_SCHEMA__profil_null": start(profil=None),
        "E_SCHEMA__profil_zahl": start(profil=1),
        "E_SCHEMA__profil_laenger": start(profil="nachweis2"),
        "E_SCHEMA__profil_liste": start(profil=["shell"]),
        "E_SCHEMA__profil_doppelt": start().replace(b'"profil":"nachweis"', b'"profil":"nachweis","profil":"shell"'),
        "E_SCHEMA__nachweis_mit_skript": start(skript_b64=SKRIPT),
        "E_SCHEMA__nachweis_mit_kopie": start(kopie_id=KOPIE),
        "E_SCHEMA__nachweis_prozesse_65": start(grenzen={"prozesse": 65}),
        "E_SCHEMA__shell_nur_profil_getauscht": start(profil="shell"),
        "E_SCHEMA__shell_mit_programm": shell(programm="cmd"),
        "E_SCHEMA__shell_mit_argv": shell(argv=[]),
        "E_SCHEMA__shell_mit_kette": shell(kette_id=KETTE),
        "E_SCHEMA__shell_mit_umgebung": shell(umgebung=umgebung_ok),
        "E_SCHEMA__shell_ohne_kopie": ohne(shell(), "kopie_id"),
        "E_SCHEMA__shell_ohne_skript": ohne(shell(), "skript_b64"),
        "E_SCHEMA__shell_ohne_approval": ohne(shell(), "approval_id"),
        "E_SCHEMA__shell_kopie_pfad": shell(kopie_id="..\\" + KOPIE[3:]),
        "E_SCHEMA__shell_kopie_gross": shell(kopie_id=KOPIE.upper()),
        "E_SCHEMA__shell_skript_leer": shell(skript_b64=""),
        "E_SCHEMA__shell_skript_klartext": shell(skript_b64="echo hallo"),
        "E_SCHEMA__shell_skript_nullbyte": shell(skript_b64="YQBi"),
        "E_SCHEMA__shell_skript_zu_gross": shell(skript_b64="QUFB" * 10923),
        "E_SCHEMA__shell_prozesse_257": shell(grenzen={"prozesse": 257}),
        "E_SCHEMA__shell_grenze_platte": shell(grenzen={"platte_mb": 1}),
        # Downgrade-Schutz: psb/1 und psb/2 werden nie gesprochen (Huelle und Protokollbereich)
        "E_VERSION__v_1": kompakt({"v": 1, "id": 2, "op": "status", "args": {"job_id": JOB}}),
        "E_VERSION__v_1_hello": kompakt({"v": 1, "id": 1, "op": "hello", "args": {"proto_min": 1, "proto_max": 1,
                                                                                  "client": "c", "token": TOKEN}}),
        "E_VERSION__v_0": kompakt({"v": 0, "id": 2, "op": "status", "args": {"job_id": JOB}}),
        "E_VERSION__v_4_andere_huelle": kompakt({"v": 4, "id": 2, "neu": True}),
        "E_VERSION__proto_nur_1": hello(proto_min=1, proto_max=1),
        "E_VERSION__proto_ohne_3": hello(proto_min=4, proto_max=5),
        # psb/2 kennt kein Profil: ein altes Harness startet nichts (ADR-048)
        "E_VERSION__v_2": kompakt({"v": 2, "id": 2, "op": "status", "args": {"job_id": JOB}}),
        "E_VERSION__v_2_start": kompakt({"v": 2, "id": 2, "op": "start", "args": {
            "job_id": JOB, "approval_id": "17", "programm": "hallo", "argv": [], "warten": "hauptprozess"}}),
        "E_VERSION__proto_nur_2": hello(proto_min=2, proto_max=2),
    }
    for name, daten in faelle.items():
        schreiben(u, name, daten)

    # ---------------- gueltige Antworten (Broker erzeugt genau diese Bytes) ----------------
    a = "antworten/gueltig"

    def ok(id_, result, n=7, sha=SHA_HALLO):
        return {"v": 3, "id": id_, "ok": True, "journal": {"n": n, "sha256": sha}, "result": result}

    def fehler(id_, code, detail, win32=0):
        return {"v": 3, "id": id_, "ok": False, "journal": {"n": 7, "sha256": SHA_HALLO},
                "error": {"code": code, "detail": detail, "win32": win32}}

    def befund(**kw):
        b = {"zustand": "bereit", "grund": "-", "konfig_sha256": SHA_LEER, "ort": ORT, "broker_id": BROKER_ID,
             "journal_n": 7, "journal_sha256": SHA_HALLO, "anker_broker_id": BROKER_ID, "anker_n": 6,
             "anker_sha256": SHA_LEER, "offener_job": "-"}
        b.update(kw)
        return b

    def modus(m, **kw):
        r = {"modus": m, "broker_id": kw.get("broker_id", BROKER_ID)}
        if m == "recovery":
            r.update({"offener_job": JOB, "offener_zustand": "gestartet"})
        r.update({"befund": befund(zustand=m, **kw), "befund_sha256": SHA_LEER})
        return r

    def shell_zustand(verfuegbar, grund, *werte):
        namen = ("wandzeit_ms", "cpu_ms", "prozesse", "speicher_prozess_mb", "speicher_job_mb", "platte_mb", "ausgabe_kb")
        return {"verfuegbar": verfuegbar, "grund": grund, "grenzen": dict(zip(namen, werte or [0] * 7))}

    shell_aus = shell_zustand(False, "nicht konfiguriert")
    shell_an = shell_zustand(True, "", 600000, 1200000, 64, 2048, 4096, 4096, 1024)

    def hello_r(m, programme, shell_r=None, **kw):
        r = {"proto": 3, "broker": "0.7.0", "konfig_sha256": SHA_LEER}
        r.update(modus(m, **kw))
        r["shell"] = shell_aus if shell_r is None else shell_r
        r["programme"] = programme
        return r

    schreiben(a, "hello__bereit", ok(1, hello_r("bereit", ["hallo", "gcc_15-2"])))
    schreiben(a, "hello__shell", ok(1, hello_r("bereit", ["hallo"], shell_r=shell_an)))
    schreiben(a, "hello__recovery", ok(1, hello_r("recovery", ["hallo"], offener_job=JOB)))
    schreiben(a, "hello__ohne_journal", ok(1, hello_r("ohne_journal", ["hallo"], broker_id="-", journal_n=0,
                                                      journal_sha256=NULL64, anker_broker_id="-", anker_n=0,
                                                      anker_sha256="-"), n=0, sha=NULL64))
    schreiben(a, "abgleich_ende__bereit", ok(3, modus("bereit")))
    schreiben(a, "integritaet_melden__integritaet", ok(3, modus("integritaet", grund="harness_befund")))
    schreiben(a, "journal_lesen__zeilen", ok(2, {"ab": 7, "zeilen": ['{"n":7}', '{"n":8,"x":"a\\"b"}']}))
    schreiben(a, "start__laeuft", ok(2, {"job_id": JOB, "zustand": "laeuft"}))
    schreiben(a, "status__laeuft", ok(3, {"job_id": JOB, "zustand": "laeuft"}))
    schreiben(a, "status__beendet", ok(3, {"job_id": JOB, "zustand": "beendet", "ergebnis": ERGEBNIS}))
    schreiben(a, "wait__bricht_ab", ok(4, {"job_id": JOB, "zustand": "bricht_ab"}))
    abbruch = dict(ERGEBNIS, ende="abbruch", abbruch="verbindung", exit_code=0xDEAD0003, alle_beendet=True,
                   ausgabe_erzeugt=70000, ausgabe_gespeichert=65536, ausgabe_gekuerzt=True, ausgabe_sha256=SHA_LEER)
    schreiben(a, "wait__beendet_abbruch", ok(4, {"job_id": JOB, "zustand": "beendet", "ergebnis": abbruch}))
    schreiben(a, "cancel__bricht_ab", ok(5, {"job_id": JOB, "zustand": "bricht_ab"}))
    schreiben(a, "output__teil", ok(6, {"job_id": JOB, "offset": 0, "daten_b64": "SGFsbG8=", "gespeichert": 5,
                                        "gekuerzt": False, "sha256": SHA_HALLO}))
    schreiben(a, "output__leer", ok(6, {"job_id": JOB, "offset": 5, "daten_b64": "", "gespeichert": 5,
                                        "gekuerzt": False, "sha256": SHA_HALLO}))
    schreiben(a, "release__freigegeben", ok(7, {"job_id": JOB, "zustand": "freigegeben"}))
    schreiben(a, "recover__bereit", ok(2, {"job_id": JOB, "modus": "bereit"}))
    schreiben(a, "kette_oeffnen__bereitstellen", ok(2, {"kette_id": KETTE, "phase": "bereitstellen"}))
    schreiben(a, "kette_schliessen__geschlossen", ok(2, {"kette_id": KETTE, "phase": "geschlossen"}))
    schreiben(a, "datei_schreiben__groesse", ok(2, {"kette_id": KETTE, "name": "src/a.c", "groesse": 5}))
    schreiben(a, "datei_lesen__teil", ok(2, {"kette_id": KETTE, "name": "a.o", "offset": 0, "daten_b64": "SGFsbG8=",
                                             "groesse": 5, "sha256": SHA_HALLO}))
    schreiben(a, "datei_lesen__ende", ok(2, {"kette_id": KETTE, "name": "a.o", "offset": 5, "daten_b64": "",
                                             "groesse": 5, "sha256": SHA_HALLO}))
    schreiben(a, "fehler__busy", fehler(2, "BUSY", "Slot belegt"))
    schreiben(a, "fehler__schema_id0", fehler(0, "E_SCHEMA", "args.job_id: ungueltig"))
    schreiben(a, "fehler__start_win32", fehler(2, "E_START", "CreateProcessW", 5))

    # ---------------- ungueltige Antworten (Rust muss ablehnen) ----------------
    n = "antworten/ungueltig"
    st = ok(3, {"job_id": JOB, "zustand": "beendet", "ergebnis": ERGEBNIS})
    roh = kompakt(st)
    schlecht = {
        "status__doppelter_schluessel": roh.replace(b'"exit_code":0', b'"exit_code":0,"exit_code":1'),
        "status__doppelter_schluessel_huelle": roh.replace(b'"ok":true', b'"ok":true,"ok":true'),
        "status__unbekanntes_feld": kompakt(ok(3, {"job_id": JOB, "zustand": "laeuft", "pid": 4})),
        "status__unbekanntes_feld_ergebnis": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                                            "ergebnis": dict(ERGEBNIS, extra=1)})),
        "status__ergebnis_null": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet", "ergebnis": None})),
        "status__exit_code_negativ": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                                    "ergebnis": dict(ERGEBNIS, exit_code=-1)})),
        "status__exit_code_zu_gross": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                                     "ergebnis": dict(ERGEBNIS, exit_code=4294967296)})),
        "status__exit_code_bruchteil": roh.replace(b'"exit_code":0', b'"exit_code":0.0'),
        "status__bool_als_zahl": roh.replace(b'"alle_beendet":true', b'"alle_beendet":1'),
        "status__ok_ohne_result": kompakt({"v": 3, "id": 3, "ok": True, "journal": st["journal"]}),
        "status__ok_mit_error": kompakt({"v": 3, "id": 3, "ok": True, "journal": st["journal"],
                                         "result": {"job_id": JOB, "zustand": "laeuft"},
                                         "error": {"code": "BUSY", "detail": "", "win32": 0}}),
        "status__fehler_ohne_error": kompakt({"v": 3, "id": 3, "ok": False, "journal": st["journal"]}),
        "status__fehler_mit_result": kompakt({"v": 3, "id": 3, "ok": False, "journal": st["journal"],
                                              "result": {"job_id": JOB, "zustand": "laeuft"},
                                              "error": {"code": "BUSY", "detail": "", "win32": 0}}),
        "status__v1": kompakt(dict(st, v=1)),
        "status__v2": kompakt(dict(st, v=2)),
        "status__ohne_journal": kompakt({k: v for k, v in st.items() if k != "journal"}),
        "status__journal_sha_kurz": kompakt(dict(st, journal={"n": 7, "sha256": "ab"})),
        "status__journal_n_negativ": kompakt(dict(st, journal={"n": -1, "sha256": SHA_HALLO})),
        "status__zustand_unbekannt": kompakt(ok(3, {"job_id": JOB, "zustand": "fertig"})),
        "status__beendet_ohne_ergebnis": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet"})),
        "status__laeuft_mit_ergebnis": kompakt(ok(3, {"job_id": JOB, "zustand": "laeuft", "ergebnis": ERGEBNIS})),
        "status__job_id_gross": kompakt(ok(3, {"job_id": JOB.upper(), "zustand": "laeuft"})),
        "status__sha_kurz": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                           "ergebnis": dict(ERGEBNIS, ausgabe_sha256="ab")})),
        "status__ende_unbekannt": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                                 "ergebnis": dict(ERGEBNIS, ende="explodiert")})),
        "status__gespeichert_zu_gross": kompakt(ok(3, {"job_id": JOB, "zustand": "beendet",
                                                       "ergebnis": dict(ERGEBNIS, ausgabe_gespeichert=1048577)})),
        "status__text_nach_json": roh + b"x",
        "status__utf8_ungueltig": roh.replace(b'"laeuft"', b'"\xff"') if b'"laeuft"' in roh else roh.replace(b'"normal"', b'"\xff"'),
        "hello__unbekanntes_feld": kompakt(ok(1, dict(hello_r("bereit", []), token=TOKEN))),
        "hello__proto_1": kompakt(ok(1, dict(hello_r("bereit", []), proto=1))),
        "hello__proto_2": kompakt(ok(1, dict(hello_r("bereit", []), proto=2))),
        "hello__ohne_shell": kompakt(ok(1, {k: v for k, v in hello_r("bereit", []).items() if k != "shell"})),
        "hello__shell_extra": kompakt(ok(1, hello_r("bereit", [], shell_r=dict(shell_an, pfad="C:\\x")))),
        "hello__shell_aus_ohne_grund": kompakt(ok(1, hello_r("bereit", [], shell_r=dict(shell_aus, grund="")))),
        "hello__shell_an_mit_grund": kompakt(ok(1, hello_r("bereit", [], shell_r=dict(shell_an, grund="x")))),
        "hello__shell_an_ohne_grenze": kompakt(ok(1, hello_r("bereit", [], shell_r=dict(
            shell_an, grenzen=shell_aus["grenzen"])))),
        "hello__shell_aus_mit_grenze": kompakt(ok(1, hello_r("bereit", [], shell_r=dict(
            shell_aus, grenzen=shell_an["grenzen"])))),
        "hello__recovery_ohne_job": kompakt(ok(1, {k: v for k, v in hello_r("recovery", []).items()
                                                   if k not in ("offener_job", "offener_zustand")})),
        "hello__bereit_mit_job": kompakt(ok(1, dict(hello_r("bereit", []), offener_job=JOB,
                                                    offener_zustand="gestartet"))),
        "hello__modus_unbekannt": kompakt(ok(1, hello_r("kaputt", []))),
        "hello__ohne_befund": kompakt(ok(1, {k: v for k, v in hello_r("bereit", []).items() if k != "befund"})),
        "hello__befund_extra": kompakt(ok(1, dict(hello_r("bereit", []), befund=dict(befund(), x=1)))),
        "hello__befund_n_text": kompakt(ok(1, dict(hello_r("bereit", []), befund=befund(journal_n="7")))),
        "hello__broker_id_kurz": kompakt(ok(1, dict(hello_r("bereit", []), broker_id="abc"))),
        "journal_lesen__zeile_kein_text": kompakt(ok(2, {"ab": 7, "zeilen": [7]})),
        "journal_lesen__ab_null": kompakt(ok(2, {"ab": 0, "zeilen": []})),
        "output__b64_ungueltig": kompakt(ok(6, {"job_id": JOB, "offset": 0, "daten_b64": "SGFsbG8", "gespeichert": 5,
                                                "gekuerzt": False, "sha256": SHA_HALLO})),
        "output__b64_zeichen": kompakt(ok(6, {"job_id": JOB, "offset": 0, "daten_b64": "SGFs*G8=", "gespeichert": 5,
                                              "gekuerzt": False, "sha256": SHA_HALLO})),
        "output__ueber_gespeichert": kompakt(ok(6, {"job_id": JOB, "offset": 4, "daten_b64": "SGFsbG8=", "gespeichert": 5,
                                                    "gekuerzt": False, "sha256": SHA_HALLO})),
        "kette_oeffnen__phase_unbekannt": kompakt(ok(2, {"kette_id": KETTE, "phase": "offen"})),
        "kette_oeffnen__extra": kompakt(ok(2, {"kette_id": KETTE, "phase": "bereitstellen", "pfad": "C:\\x"})),
        "datei_schreiben__groesse_negativ": kompakt(ok(2, {"kette_id": KETTE, "name": "a.c", "groesse": -1})),
        "datei_lesen__ueber_groesse": kompakt(ok(2, {"kette_id": KETTE, "name": "a.o", "offset": 4,
                                                     "daten_b64": "SGFsbG8=", "groesse": 5, "sha256": SHA_HALLO})),
        "datei_lesen__sha_kurz": kompakt(ok(2, {"kette_id": KETTE, "name": "a.o", "offset": 0, "daten_b64": "",
                                                "groesse": 5, "sha256": "ab"})),
        "datei_lesen__name_pfad": kompakt(ok(2, {"kette_id": KETTE, "name": "../a.o", "offset": 0, "daten_b64": "",
                                                 "groesse": 5, "sha256": SHA_HALLO})),
        "fehler__code_unbekannt": kompakt(fehler(3, "E_NEU", "")),
        "fehler__ohne_journal": kompakt({k: v for k, v in fehler(3, "BUSY", "").items() if k != "journal"}),
        "fehler__detail_steuerzeichen": kompakt(fehler(3, "BUSY", "a\nb")),
        "fehler__win32_negativ": kompakt(fehler(3, "E_START", "", -5)),
    }
    for name, daten in schlecht.items():
        schreiben(n, name, daten)


if __name__ == "__main__":
    main()
