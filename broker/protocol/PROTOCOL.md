# psb/1 – Protokoll zwischen Rust-Harness und Sandbox-Broker

Stand: AP 3 Paket 3. Verbindlich sind diese Beschreibung und die Beispieldateien unter
`beispiele/`; beide Seiten (C-Broker und Rust-Crate `proxy-sandbox`) pruefen sich in ihren Tests
gegen dieselben Dateien. `psb-v1.schema.json` beschreibt dieselben Regeln als JSON Schema
(Dokumentation; die Durchsetzung geschieht im Code, siehe unten).

## 1. Transport

* Ein Named Pipe `\\.\pipe\proxy-psb-<32 Hex-Zeichen>`, Name vom Harness zufaellig erzeugt.
* Der Broker legt ihn mit `FILE_FLAG_FIRST_PIPE_INSTANCE`, `nMaxInstances = 1`,
  `PIPE_REJECT_REMOTE_CLIENTS` und einer DACL nur fuer den eigenen Benutzer und SYSTEM an.
* Genau ein Client zur Zeit. Nach einer Trennung nimmt der Broker eine neue Verbindung an
  (neue Sitzung, Begruessung erneut noetig).

## 2. Rahmen

```
+----------------------+---------------------------------+
| Laenge (uint32, LE)  | UTF-8-JSON, genau <Laenge> Bytes |
+----------------------+---------------------------------+
```

* 2 <= Laenge <= 65536 (64 KiB). Sonst `E_FRAME`, Verbindung wird getrennt.
* Ein angefangener Rahmen muss innerhalb von 5 s vollstaendig sein, sonst `E_FRAME`.
* Kein BOM, kein abschliessendes Nullbyte, nach dem JSON-Wert nichts weiter.
* Antworten halten dieselbe Grenze ein.

## 3. JSON-Regeln (beide Richtungen)

Abgelehnt werden (`E_SCHEMA`, Verbindung wird getrennt):

* ungueltiges UTF-8, ueberlange Kodierungen, Surrogate (auch als `\uD800` ohne Partner), `\u0000`
* doppelte Schluessel auf jeder Ebene
* unbekannte Schluessel, fehlende Pflichtschluessel
* falsche Typen; `null` ist nirgends erlaubt
* Zahlen mit Bruchteil oder Exponent (`1.0`, `1e2`), Zahlen ausserhalb der Bereiche
* Steuerzeichen (< 0x20, 0x7F) in Textfeldern, soweit unten nicht anders angegeben
* andere Werte als ein Objekt auf oberster Ebene

Parser im Broker: Jansson 2.15.1 (`JSON_REJECT_DUPLICATES`, ohne `JSON_ALLOW_NUL`,
ohne `JSON_DECODE_ANY`), danach eigene Schemapruefung je Operation (alle Schluessel, Typen und
Bereiche). Parser im Harness: `serde_json` mit `deny_unknown_fields` und typisierten Strukturen;
`null` wird ueber eigene Deserialisierer abgelehnt.

## 4. Anfrage

```json
{"v":1,"id":1,"op":"hello","args":{...}}
```

| Feld | Regel |
|---|---|
| `v` | Ganzzahl. Ist sie nicht 1: `E_VERSION` (trennt). |
| `id` | Ganzzahl. Die erste Anfrage einer Sitzung hat 1, jede weitere genau 1 mehr. Sonst `E_SEQUENCE` (trennt). |
| `op` | `hello`, `start`, `status`, `wait`, `cancel`, `output`, `release`, `recover` |
| `args` | Objekt, Inhalt je Operation (Abschnitt 6) |

Die erste Anfrage muss `hello` sein, `hello` ist nur einmal je Sitzung erlaubt (`E_SEQUENCE`).

## 5. Antwort

```json
{"v":1,"id":1,"ok":true,"result":{...}}
{"v":1,"id":1,"ok":false,"error":{"code":"BUSY","detail":"...","win32":0}}
```

* `id` ist die der Anfrage. Kann eine Anfrage nicht gelesen werden (Rahmen, JSON, Schema), ist `id` 0.
* `detail`: ASCII, hoechstens 200 Zeichen, nur zur Diagnose.
* `win32`: Windows-Fehlercode oder 0.

### Fehlercodes

| Code | Bedeutung | trennt |
|---|---|---|
| `E_FRAME` | Rahmenlaenge ungueltig oder Rahmen unvollstaendig | ja |
| `E_SCHEMA` | JSON oder Schema ungueltig | ja |
| `E_SEQUENCE` | falsche `id`, `hello` fehlt oder doppelt | ja |
| `E_VERSION` | `v` oder Protokollbereich passt nicht | ja |
| `E_AUTH` | Token falsch. Der Broker beendet sich danach. | ja |
| `BUSY` | Slot belegt (laeuft, bricht ab oder beendet, nicht freigegeben) | nein |
| `E_DUPLICATE` | `job_id` wurde schon einmal verwendet (Journal) | nein |
| `E_UNKNOWN_JOB` | `job_id` ist nicht der Auftrag im Slot | nein |
| `E_STATE` | Operation im aktuellen Zustand nicht erlaubt | nein |
| `E_LIMIT` | Grenze ueber der Obergrenze der Konfiguration, Befehlszeile zu lang | nein |
| `E_PATH` | Programmname nicht in der Allowlist oder Programmpruefung gescheitert | nein |
| `E_START` | Start gescheitert (`win32` gesetzt) | nein |
| `E_RECOVERY` | Broker im Wiederherstellungsmodus, nur `recover` erlaubt | nein |
| `E_SETUP` | Laufordner nicht anlegbar | nein |
| `E_INTERNAL` | interner Fehler, auch: Journal nicht schreibbar. Der Broker beendet sich danach. | ja |

## 6. Operationen

Gemeinsame Formate:

* `job_id`: UUID in Kleinbuchstaben, `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` (Hex).
* `approval_id`: 1..64 Zeichen aus `A-Z a-z 0-9 . _ : -`.

### hello

```json
"args":{"proto_min":1,"proto_max":1,"client":"proxy-sandbox/0.1.0","token":"<64 Hex, klein>"}
"result":{"proto":1,"broker":"0.3.0","konfig_sha256":"<64 Hex>","modus":"bereit","programme":["hallo"]}
```

* `proto_min` <= `proto_max`, beide 1..65535; 1 muss im Bereich liegen, sonst `E_VERSION`.
* `client`: 1..64 druckbare ASCII-Zeichen.
* `token`: der beim Start ueber stdin uebergebene Wert. Vergleich in konstanter Zeit.
  Falsch: `E_AUTH`, Broker beendet sich.
* `modus`: `bereit` oder `recovery`. Bei `recovery` zusaetzlich
  `"offener_job":"<job_id>","offener_zustand":"gestartet"|"beendet"`.
* `programme`: Namen der Allowlist in der Reihenfolge der Konfiguration.

### start

```json
"args":{"job_id":"...","approval_id":"17","programm":"hallo","argv":["a","b"],
        "grenzen":{"wandzeit_ms":30000},"warten":"hauptprozess"}
"result":{"job_id":"...","zustand":"laeuft"}
```

* `programm`: Name aus der Allowlist (`[a-z0-9_-]`, 1..32). Kein Pfad.
* `argv`: 0..24 Texte, je 0..4096 Bytes. Steuerzeichen sind hier erlaubt (ausser `\u0000`).
  Der Broker setzt sie nach den Regeln von `CommandLineToArgvW` zusammen und startet nie eine Shell.
* `grenzen` (optional, jedes Feld optional): `wandzeit_ms`, `cpu_ms`, `prozesse`,
  `speicher_prozess_mb`, `speicher_job_mb`. Jeder Wert >= 1 und <= Obergrenze der Konfiguration,
  sonst `E_LIMIT`. Fehlende Felder: Obergrenze der Konfiguration.
* `warten`: `hauptprozess` oder `job`.
* Reihenfolge im Broker: Slot frei? (`BUSY`/`E_RECOVERY`) -> `job_id` neu? (`E_DUPLICATE`) ->
  Programm in Allowlist? (`E_PATH`) -> Grenzen (`E_LIMIT`) -> Journal `start` (sonst `E_INTERNAL`,
  Broker endet) -> Programmpruefung, Befehlszeile, Laufordner und Start (`E_PATH`, `E_LIMIT`,
  `E_SETUP`, `E_START`; dann Journal `ende` mit `startfehler` + `release`, Slot frei, `job_id` bleibt
  gesperrt).

### status / wait / cancel / release

```json
"args":{"job_id":"..."}                      (status, cancel, release)
"args":{"job_id":"...","timeout_ms":5000}    (wait, 1..30000)
"result":{"job_id":"...","zustand":"laeuft"}
"result":{"job_id":"...","zustand":"beendet","ergebnis":{...}}
"result":{"job_id":"...","zustand":"freigegeben"}         (release)
```

* `zustand`: `laeuft`, `bricht_ab`, `beendet`; `ergebnis` genau dann, wenn `beendet`.
* `wait` kehrt beim Ende des Auftrags oder nach `timeout_ms` zurueck.
* `cancel`: bei `laeuft` -> `bricht_ab`; bei `bricht_ab` unveraendert; bei `beendet` `E_STATE`.
* `release`: nur bei `beendet`, sonst `E_STATE`. Schreibt Journal `release`, Slot wird frei,
  Ausgabe wird verworfen.

`ergebnis`:

| Feld | Typ |
|---|---|
| `ende` | `normal`, `wandzeit`, `cpuzeit`, `abbruch`, `fehler` |
| `abbruch` | `keiner`, `auftrag`, `verbindung`, `beenden` |
| `exit_code` | 0..4294967295 |
| `wall_ms`, `user_ms`, `kernel_ms` | Ganzzahl >= 0 |
| `prozesse_gesamt`, `abnormale_enden`, `wartefehler` | 0..4294967295 |
| `cpu_grenze`, `prozess_grenze`, `speicher_grenze`, `restprozesse_beendet`, `alle_beendet` | bool |
| `ausgabe_erzeugt` | Ganzzahl >= 0 (Bytes, die das Programm geschrieben hat) |
| `ausgabe_gespeichert` | 0..65536 (Bytes, die der Broker haelt) |
| `ausgabe_gekuerzt` | bool |
| `ausgabe_sha256` | 64 Hex, SHA-256 der gespeicherten Bytes |

### output

```json
"args":{"job_id":"...","offset":0,"laenge":32768}
"result":{"job_id":"...","offset":0,"daten_b64":"...","gespeichert":12,"gekuerzt":false,"sha256":"<64 Hex>"}
```

* Nur bei `beendet` (`E_STATE`). `offset` 0..65536, `laenge` 1..32768.
* `offset` > `gespeichert`: `E_LIMIT`. Geliefert wird `min(laenge, gespeichert - offset)` Bytes, Base64
  (RFC 4648, mit `=`).

### recover

```json
"args":{"job_id":"...","grund":"Lauf nach Absturz geprueft"}
"result":{"job_id":"...","modus":"bereit"}
```

* Nur im Modus `recovery` und nur fuer `offener_job` (`E_STATE` / `E_UNKNOWN_JOB`).
* `grund`: 1..256 Bytes, keine Steuerzeichen. Schreibt Journal `recover`.
* Der offene Auftrag wird **nicht** erneut ausgefuehrt; seine `job_id` bleibt gesperrt
  (`E_DUPLICATE`). Ein neuer Versuch braucht eine neue `job_id` und eine neue Freigabe im Harness.

## 7. Verbindungsverlust (PE-2)

Trennt der Client die Verbindung (oder schreibt der Broker vergeblich), waehrend ein Auftrag laeuft,
bricht der Broker ihn ab (`abbruch: verbindung`), schreibt das Journal `ende` und behaelt das
Ergebnis bis zur Freigabe. Das Harness verbindet sich neu und liest den Zustand ueber `status`.

## 8. Journal (Zustandsordner, PE-5)

Datei `<zustand_basis>\jobs.log`, nur Anhaengen. Eine Zeile je Ereignis, kompaktes JSON (ASCII),
Zeilenende `\n`:

```json
{"n":1,"vor":"000...000","zeit":"2026-12-08T00:00:00.000Z","art":"oeffnen","konfig_sha256":"...","broker":"0.3.0"}
{"n":2,"vor":"<sha256 der Zeile 1>","zeit":"...","art":"start","job_id":"...","approval_id":"17","programm":"hallo","warten":"hauptprozess"}
{"n":3,"vor":"...","zeit":"...","art":"ende","job_id":"...","ende":"normal","abbruch":"keiner","exit_code":0,"ausgabe_sha256":"..."}
{"n":4,"vor":"...","zeit":"...","art":"release","job_id":"..."}
{"n":5,"vor":"...","zeit":"...","art":"recover","job_id":"...","grund":"..."}
```

* `vor` ist der SHA-256 der vorigen Zeile (ohne `\n`), bei Zeile 1 64 Nullen; `n` zaehlt lueckenlos.
* `start` wird geschrieben und auf die Platte gebracht, **bevor** der Prozess entsteht.
* `ende.ende` kennt zusaetzlich `startfehler` (Start gescheitert, es lief kein Prozess).
* Scheitert das Schreiben einer Zeile, beendet sich der Broker (`E_INTERNAL`): der Zustand der Datei
  ist dann unbekannt. Laufende Prozesse beendet `KILL_ON_JOB_CLOSE`.
* Beim Start prueft der Broker die ganze Datei (Kette, Nummern, Schema, Abfolge). Jeder Fehler und
  eine unvollstaendige letzte Zeile verhindern den Start des Brokers (Fehlermeldung auf stderr).
  Der Broker repariert das Journal nie selbst.
* Ein `start` ohne spaeteres `release` oder `recover` versetzt den Broker in den Modus `recovery`.
  Der Auftrag wird nie automatisch wiederholt.
* Hoechstens 16 MiB und 4096 Bytes je Zeile.
