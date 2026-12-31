# psb/3 – Protokoll zwischen Rust-Harness und Sandbox-Broker

Stand: ADR-048 (psb/3, Broker 0.7.0). psb/3 ersetzt psb/2 vollstaendig; ein Client mit psb/1 oder psb/2 wird mit
`E_VERSION` abgelehnt (kein Downgrade). Neu gegenueber psb/2: jeder Startauftrag nennt sein Profil (`nachweis` oder
`shell`, Abschnitt 8c), `hello` meldet den Zustand des Profils `shell`. Das Journalformat ist dasselbe wie bei psb/2
(`genesis.proto` bleibt 2): ein vorhandenes Journal gilt ohne Migration weiter. Verbindlich sind diese Beschreibung und die Beispieldateien unter
`beispiele/`; beide Seiten (C-Broker und Rust-Crate `proxy-sandbox`) pruefen sich in ihren Tests
gegen dieselben Dateien (Anfragen der Rust-Kette in `beispiele/anfragen/gueltig_rust/`).
`psb-v3.schema.json` beschreibt dieselben Regeln als JSON Schema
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
{"v":2,"id":1,"op":"hello","args":{...}}
```

| Feld | Regel |
|---|---|
| `v` | Ganzzahl. Ist sie nicht 2: `E_VERSION` (trennt). |
| `id` | Ganzzahl. Die erste Anfrage einer Sitzung hat 1, jede weitere genau 1 mehr. Sonst `E_SEQUENCE` (trennt). |
| `op` | `hello`, `start`, `status`, `wait`, `cancel`, `output`, `release`, `recover`, `journal_lesen`, `abgleich_ende`, `integritaet_melden`, `journal_anlegen`, `integritaet_aufheben` |
| `args` | Objekt, Inhalt je Operation (Abschnitt 6) |

Die erste Anfrage muss `hello` sein, `hello` ist nur einmal je Sitzung erlaubt (`E_SEQUENCE`).

## 5. Antwort

```json
{"v":2,"id":1,"ok":true,"journal":{"n":7,"sha256":"<64 Hex>"},"result":{...}}
{"v":2,"id":1,"ok":false,"journal":{"n":7,"sha256":"<64 Hex>"},"error":{"code":"BUSY","detail":"...","win32":0}}
```

* `id` ist die der Anfrage. Kann eine Anfrage nicht gelesen werden (Rahmen, JSON, Schema), ist `id` 0.
* `journal`: Position des Journals **nach** der Operation: `n` ist die Nummer der letzten Zeile,
  `sha256` deren Hash (SHA-256 der Zeilenbytes ohne `\n`). Ohne Journal `n = 0` und 64 Nullen; `n = 0`
  gilt genau dann, wenn `sha256` aus Nullen besteht. Das Harness verwirft eine Antwort, deren Position
  hinter die zuletzt gesehene zurueckfaellt (Ausnahme: nach erfolgreichem `journal_anlegen`).
* `detail`: ASCII, hoechstens 200 Zeichen, nur zur Diagnose.
* `win32`: Windows-Fehlercode oder 0.

### Fehlercodes

| Code | Bedeutung | trennt |
|---|---|---|
| `E_FRAME` | Rahmenlaenge ungueltig oder Rahmen unvollstaendig | ja |
| `E_SCHEMA` | JSON oder Schema ungueltig | ja |
| `E_SEQUENCE` | falsche `id`, `hello` fehlt oder doppelt | ja |
| `E_VERSION` | `v` oder Protokollbereich passt nicht (auch: psb/1-Client) | ja |
| `E_AUTH` | Token falsch. Der Broker beendet sich danach. | ja |
| `BUSY` | Slot belegt (laeuft, bricht ab oder beendet, nicht freigegeben) | nein |
| `E_DUPLICATE` | `job_id` wurde schon einmal verwendet (Journal) | nein |
| `E_UNKNOWN_JOB` | `job_id` ist nicht der Auftrag im Slot | nein |
| `E_STATE` | Operation im aktuellen Zustand nicht erlaubt | nein |
| `E_LIMIT` | Grenze ueber der Obergrenze der Konfiguration, Befehlszeile zu lang, `ab` hinter dem Journal | nein |
| `E_PATH` | Programmname nicht in der Allowlist oder Programmpruefung gescheitert | nein |
| `E_START` | Start gescheitert (`win32` gesetzt) | nein |
| `E_RECOVERY` | offener Auftrag, nur `recover` erlaubt | nein |
| `E_SETUP` | Laufordner nicht anlegbar | nein |
| `E_INTERNAL` | interner Fehler, auch: Journal nicht schreibbar. Der Broker beendet sich danach. | ja |
| `E_MODUS` | Modus `ohne_journal` oder `abgleich`: Betrieb noch nicht erlaubt | nein |
| `E_INTEGRITAET` | Broker im Integritaetsmodus | nein |
| `E_FREIGABE` | Bindung passt nicht: `befund_sha256` nicht der aktuelle Befund, `nonce` bereits verwendet, oder `abgleich_ende` nennt nicht das Ende des Journals | nein |

## 6. Modi und erlaubte Operationen

Der Broker kennt fuenf Modi (`modus` in `hello` und in den Antworten der Journal-Operationen):

| Modus | Wann | erlaubt (ausser `hello`) |
|---|---|---|
| `ohne_journal` | `jobs.log` fehlt, kein Anker im `hello` | `journal_anlegen` (Genesis mit Freigabe) |
| `abgleich` | Journal vorhanden, Harness hat noch nicht abgeglichen; auch nach Genesis und nach `integritaet_aufheben` | `journal_lesen`, `abgleich_ende`, `integritaet_melden` |
| `integritaet` | Befund (Abschnitt 7.2), bis eine Freigabe ihn aufhebt | `journal_lesen`, `journal_anlegen` (neu beginnen), `integritaet_aufheben` (uebernehmen, nur psb/2-Journal) |
| `bereit` | nach `abgleich_ende`, kein offener Auftrag | `start`, `status`, `wait`, `cancel`, `output`, `release`, `journal_lesen`, `kette_oeffnen`, `datei_schreiben`, `datei_lesen`, `kette_schliessen` |
| `recovery` | nach `abgleich_ende`, offener Auftrag im Journal | `recover` (mit Freigabe), `journal_lesen` |

Andere Operationen: `E_MODUS` (ohne_journal, abgleich), `E_INTEGRITAET` (integritaet), `E_RECOVERY`
bzw. `E_STATE` (recovery). Keiner dieser Fehler trennt.

Der Broker schreibt im Modus `abgleich` und `integritaet` nichts ins Journal; die einzigen
Schreibvorgaenge ausserhalb von `bereit`/`recovery` sind `journal_anlegen` und `integritaet_aufheben`,
beide nur mit gebundener Freigabe.

## 7. Befund und gebundene Freigaben

### 7.1 Befund

Jede Antwort auf `hello`, `abgleich_ende`, `integritaet_melden`, `journal_anlegen` und
`integritaet_aufheben` enthaelt `befund` und `befund_sha256`. `befund_sha256` ist der SHA-256 dieses
kanonischen Textes (UTF-8, jede Zeile mit `\n`, fehlende Werte als `-`):

```text
psb-befund/2
zustand=<modus>
grund=<grund oder ->
konfig_sha256=<64 Hex>
ort=<Kennung des Zustandsordners: Volume-Seriennummer und Datei-ID, oder ->
broker_id=<32 Hex oder ->
journal_n=<n>
journal_sha256=<64 Hex>
anker_broker_id=<32 Hex oder ->
anker_n=<n>
anker_sha256=<64 Hex oder ->
offener_job=<job_id oder ->
```

Beide Seiten berechnen den Text selbst (`psb_befund_text` im Broker, `Befund::text` im Harness); das
Harness prueft, dass `befund_sha256` zum gelieferten Befund passt.

### 7.2 Gruende fuer den Integritaetsmodus

| `grund` | Ausloeser |
|---|---|
| `journal_leer` | `jobs.log` existiert, hat aber keine Zeile |
| `journal_v1` | Journal aus psb/1 (erste Zeile `oeffnen`, keine `broker_id`). Nur `journal_anlegen` (Migration) |
| `journal_fehlt` | Harness nennt einen Anker, aber `jobs.log` fehlt (X1) |
| `anker_fehlt` | Broker im Betrieb, Harness ohne Anker |
| `broker_id_abweichend` | Anker gehoert zu einem anderen Journal |
| `journal_kuerzer_als_anker` | Journal endet vor der Anker-Zeile (gekuerzt, ersetzt) |
| `hash_abweichend` | Zeile `anker.n` hat einen anderen Hash als der Anker |
| `harness_befund` | Harness meldet einen Befund aus dem Abgleich (`integritaet_melden`) |

### 7.3 Bindung

`journal_anlegen`, `integritaet_aufheben` und `recover` tragen `approval_id`, `nonce` (32 Hex, 128 Bit
Zufall des Harness) und `befund_sha256`. Der Broker nimmt sie nur an, wenn `befund_sha256` gleich dem
jetzt berechneten Befund ist und `nonce` in diesem Journal noch nie verwendet wurde (`E_FREIGABE`). Alle
drei Werte werden in die Journal-Zeile geschrieben. Die Freigabe selbst (ein Mensch hat zugestimmt,
gueltig, nur einmal verwendbar) prueft und verbraucht das Harness im Event Store (ADR-013).

## 8. Operationen

Gemeinsame Formate:

* `job_id`: UUID in Kleinbuchstaben, `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` (Hex).
* `approval_id`: 1..64 Zeichen aus `A-Z a-z 0-9 . _ : -`.
* `broker_id`, `nonce`: 32 Hex-Zeichen, klein.

### hello

```json
"args":{"proto_min":3,"proto_max":3,"client":"proxy-sandbox/0.2.0","token":"<64 Hex, klein>",
        "anker":{"broker_id":"<32 Hex>","n":7,"sha256":"<64 Hex>"}}
"result":{"proto":3,"broker":"0.7.0","konfig_sha256":"<64 Hex>","modus":"abgleich","broker_id":"<32 Hex>",
          "befund":{...},"befund_sha256":"<64 Hex>",
          "shell":{"verfuegbar":false,"grund":"nicht konfiguriert","grenzen":{"wandzeit_ms":0,"cpu_ms":0,"prozesse":0,
                   "speicher_prozess_mb":0,"speicher_job_mb":0,"platte_mb":0,"ausgabe_kb":0}},
          "programme":["hallo"]}
```

* `proto_min` <= `proto_max`, beide 1..65535; 3 muss im Bereich liegen, sonst `E_VERSION`.
* `client`: 1..64 druckbare ASCII-Zeichen.
* `token`: der beim Start ueber stdin uebergebene Wert. Vergleich in konstanter Zeit.
  Falsch: `E_AUTH`, Broker beendet sich.
* `anker` (optional): letzte Journal-Position, die das Harness im Event Store verankert hat (`n` >= 1).
  Der Broker prueft sie gegen das Journal (Abschnitt 7.2) und wechselt bei einer Abweichung in den
  Integritaetsmodus.
* `broker_id`: Kennung des Journals aus der Genesis-Zeile, `-` ohne Journal oder bei psb/1-Journal.
* `modus` `recovery`: zusaetzlich `"offener_job":"<job_id>","offener_zustand":"gestartet"|"beendet"`;
  in allen anderen Modi fehlen beide Felder.
* `shell`: Zustand des Profils `shell` (Abschnitt 8c). `verfuegbar` `true`: `grund` ist leer, `grenzen` nennt die
  Obergrenzen der Konfiguration, alle >= 1. `false`: `grund` nennt die Ursache (druckbares ASCII, 1..200 Zeichen), alle
  Grenzen sind 0.
* `programme`: Namen der Allowlist in der Reihenfolge der Konfiguration.

### journal_lesen

```json
"args":{"ab":1}
"result":{"ab":1,"zeilen":["{\"n\":1,...}","{\"n\":2,...}"]}
```

* Nur mit Journal (sonst `E_MODUS`). `ab` 1..`journal.n`+1, sonst `E_LIMIT`; bei `journal.n`+1 ist
  `zeilen` leer.
* Hoechstens 256 Zeilen und etwa 24000 Rohbytes je Antwort; das Harness liest in Stuecken weiter.
* Zeilen ohne `\n`. Das Harness prueft jede Zeile selbst (Kette, Nummer, Feldsatz je `art`).

### abgleich_ende

```json
"args":{"n":7,"sha256":"<64 Hex>"}
"result":{"modus":"bereit","broker_id":"...","befund":{...},"befund_sha256":"..."}
```

* Nur im Modus `abgleich`. `n`/`sha256` muessen genau das Ende des Journals nennen (`E_FREIGABE`):
  das Harness bestaetigt, alle Zeilen gelesen und abgeglichen zu haben.
* Der Broker schreibt eine Zeile `oeffnen` und wechselt nach `bereit` bzw. `recovery`. Die neue
  Position steht in `journal`; das Harness verankert sie.

### integritaet_melden

```json
"args":{"befund_sha256":"<64 Hex>"}
```

* Nur im Modus `abgleich`; `befund_sha256` muss der aktuelle Befund sein (`E_FREIGABE`). Wechsel in
  `integritaet` mit `grund` `harness_befund`. Es wird nichts geschrieben.

### journal_anlegen

```json
"args":{"approval_id":"9","nonce":"<32 Hex>","befund_sha256":"<64 Hex>"}
```

* Nur im Modus `ohne_journal` ohne Anker (erste Genesis) oder im Modus `integritaet` (neu beginnen,
  auch Migration eines psb/1-Journals); sonst `E_STATE`. Slot belegt: `BUSY`.
* Ablauf: neue `broker_id` (128 Bit Zufall); ein vorhandenes `jobs.log` wird nach
  `jobs.archiv.<Zeit>.log` umbenannt (nie geloescht); die Genesis-Zeile wird in `jobs.log.neu`
  geschrieben, auf die Platte gebracht und ohne Ersetzen nach `jobs.log` umbenannt.
* Genesis-Zeile: `proto`, `broker_id`, `approval_id`, `nonce`, `befund_sha256`, `konfig_sha256`,
  `broker`, `vorgaenger_n` und `vorgaenger_sha256` (Position des archivierten Journals, 0 und Nullen
  ohne Vorgaenger).
* Danach Modus `abgleich`. Die `job_id` eines offenen Auftrags im alten Journal bleiben gesperrt.

### integritaet_aufheben

```json
"args":{"approval_id":"9","nonce":"<32 Hex>","befund_sha256":"<64 Hex>"}
```

* Nur im Modus `integritaet` und nur bei einem psb/2-Journal (sonst `E_STATE`).
* Schreibt `integritaet_aufgehoben` (Bindung, alter Anker) und wechselt nach `abgleich`; das Harness
  gleicht danach ab Zeile 1 ab und verankert neu.

### start

`profil` ist Pflicht: `nachweis` oder `shell`, jeder andere Wert und ein fehlendes Feld sind `E_SCHEMA`. Es gibt keine
Vorgabe. Dieser Abschnitt beschreibt `nachweis`; fuer `shell` gilt Abschnitt 8c. Felder des einen Profils sind im anderen
`E_SCHEMA`.

```json
"args":{"job_id":"...","approval_id":"17","profil":"nachweis","programm":"hallo","argv":["a","b"],
        "grenzen":{"wandzeit_ms":30000},"warten":"hauptprozess"}
"result":{"job_id":"...","zustand":"laeuft"}
```

* `programm`: Name aus der Allowlist (`[a-z0-9_-]`, 1..32). Kein Pfad.
* `kette_id` (optional, ab Broker 0.5.0): Schritt der offenen Kette (Abschnitt 8a); der Auftrag laeuft im
  Ordner der Kette statt in einem neuen Laufordner.
* `umgebung` (optional, ab Broker 0.6.0): zwei Werte fuer `rustc`, nur in der Rust-Kette (Abschnitt 8b).
* `argv`: 0..128 Texte (bis Broker 0.4.0: 24), je 0..4096 Bytes; Befehlszeile hoechstens 32767 Zeichen. Steuerzeichen sind hier erlaubt (ausser `\u0000`).
  Der Broker setzt sie nach den Regeln von `CommandLineToArgvW` zusammen und startet nie eine Shell.
* `grenzen` (optional, jedes Feld optional): `wandzeit_ms`, `cpu_ms`, `prozesse`,
  `speicher_prozess_mb`, `speicher_job_mb`. Jeder Wert >= 1 und <= Obergrenze der Konfiguration,
  sonst `E_LIMIT`. Fehlende Felder: Obergrenze der Konfiguration.
* `warten`: `hauptprozess` oder `job`.
* Nur im Modus `bereit` (Abschnitt 6).
* Reihenfolge im Broker: Slot frei? (`BUSY`/`E_RECOVERY`) -> `job_id` neu? (`E_DUPLICATE`) ->
  verwaiste Kette verwerfen (`E_SETUP`) -> `kette_id` passt zur offenen Kette, ohne `kette_id` ist keine
  Kette offen (`E_STATE`) ->
  Programm in Allowlist? (`E_PATH`) -> Programm passt zur Art der Kette (`E_PATH`, 8b) -> `umgebung` nur in
  der Rust-Kette (`E_STATE`) -> Grenzen (`E_LIMIT`) -> Journal `start` (sonst `E_INTERNAL`,
  Broker endet) -> Programmpruefung, Befehlszeile, Laufordner und Start (`E_PATH`, `E_LIMIT`,
  `E_SETUP`, `E_START`; dann Journal `ende` mit `startfehler` + `release`, Slot frei, `job_id` bleibt
  gesperrt).
  Mit `kette_id` prueft der Broker vor dem Start den Kettenordner ohne Linkverfolgung (P-1): erlaubt
  sind nur Ordner und Dateien mit Endungen der Eingaben sowie `.s` und `.o`; jede andere Datei (`.dll`,
  `.exe`, `.local`, `.manifest` ...) und jeder Reparse Point ergeben `E_SETUP` (Journal `startfehler`).
  In der Rust-Kette gelten stattdessen die Endungen aus Abschnitt 8b.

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
| `ende` | `normal`, `wandzeit`, `cpuzeit` (User- plus Kernel-Zeit, SB-6), `abbruch`, `fehler`, `platte` (Plattengrenze, SB-5) |
| `abbruch` | `keiner`, `auftrag`, `verbindung`, `beenden` |
| `exit_code` | 0..4294967295 |
| `wall_ms`, `user_ms`, `kernel_ms` | Ganzzahl >= 0 |
| `prozesse_gesamt`, `abnormale_enden`, `wartefehler` | 0..4294967295 |
| `cpu_grenze`, `prozess_grenze`, `speicher_grenze`, `restprozesse_beendet`, `alle_beendet` | bool |
| `ausgabe_erzeugt` | Ganzzahl >= 0 (Bytes, die das Programm geschrieben hat) |
| `ausgabe_gespeichert` | 0..65536, im Profil `shell` 0..1048576 (Bytes, die der Broker haelt; immer der Anfang der Ausgabe) |
| `ausgabe_gekuerzt` | bool |
| `ausgabe_sha256` | 64 Hex, SHA-256 der gespeicherten Bytes |

### output

```json
"args":{"job_id":"...","offset":0,"laenge":32768}
"result":{"job_id":"...","offset":0,"daten_b64":"...","gespeichert":12,"gekuerzt":false,"sha256":"<64 Hex>"}
```

* Nur bei `beendet` (`E_STATE`). `offset` 0..1048576, `laenge` 1..32768.
* `offset` > `gespeichert`: `E_LIMIT`. Geliefert wird `min(laenge, gespeichert - offset)` Bytes, Base64
  (RFC 4648, mit `=`).

### recover

```json
"args":{"job_id":"...","grund":"Lauf nach Absturz geprueft","approval_id":"9","nonce":"<32 Hex>",
        "befund_sha256":"<64 Hex>"}
"result":{"job_id":"...","modus":"bereit"}
```

* Nur im Modus `recovery` und nur fuer `offener_job` (`E_STATE` / `E_UNKNOWN_JOB`), Bindung nach 7.3.
* `grund`: 1..256 Bytes, keine Steuerzeichen. Schreibt Journal `recover` mit Bindung.
* Der offene Auftrag wird **nicht** erneut ausgefuehrt; seine `job_id` bleibt gesperrt
  (`E_DUPLICATE`). Ein neuer Versuch braucht eine neue `job_id` und eine neue Freigabe im Harness.

## 8a. Kette: Arbeitsordner ueber mehrere Auftraege (Broker 0.5.0; AP 3 kontrollierte Dateioperationen)

Fuer GCC-Einzelschritte (ADR-012, `docs/GCC_EINZELSCHRITTE.md`). Hoechstens eine Kette je Broker. Sie
steht **nicht** im Journal (Format unveraendert); jeder Schritt ist ein gewoehnlicher Auftrag mit
`start`/`ende`/`release`.

```json
kette_oeffnen    "args":{"kette_id":"<UUID>"}            "result":{"kette_id":"...","phase":"bereitstellen"}
datei_schreiben  "args":{"kette_id":"...","name":"src/a.c","offset":0,"daten_b64":"..."}
                                                          "result":{"kette_id":"...","name":"src/a.c","groesse":5}
datei_lesen      "args":{"kette_id":"...","name":"a.o","offset":0,"laenge":32768}
                 "result":{"kette_id":"...","name":"a.o","offset":0,"daten_b64":"...","groesse":5,"sha256":"<64 Hex>"}
kette_schliessen "args":{"kette_id":"..."}               "result":{"kette_id":"...","phase":"geschlossen"}
```

* `kette_oeffnen`: Slot frei (`BUSY`), keine Kette offen (`E_STATE`), `kette_id` je Broker-Prozess neu
  (`E_DUPLICATE`). Raeumt auf wie vor jedem Start und legt `<arbeit_basis>\kette_<id>` neu an (`E_SETUP`).
* `datei_schreiben`: nur vor dem ersten Schritt (`E_STATE`), nur Anhaengen: `offset` 0 legt neu an,
  sonst muss `offset` die aktuelle Groesse sein (`E_STATE`). 1..32768 Bytes kanonisches Base64. Je Kette
  hoechstens 256 Dateien und 64 MiB (`E_LIMIT`).
  Nur Quellen und Header (`E_PATH`): Endung `.c .h .cc .cpp .cxx .hh .hpp .hxx .inc` (Gross-/Kleinschreibung
  egal), Zwischenordner ohne `.`. Grund (P-1): `cc1` sucht DLLs im aktuellen Verzeichnis vor `PATH`.
* `datei_lesen`: nur ein Segment; `offset` > `groesse`: `E_LIMIT`; `sha256` ueber die ganze Datei.
  Abgelehnt (`E_PATH`): fehlt, Reparse Point, harter Link (mehr als ein Name), keine normale Datei,
  kanonischer Pfad ausserhalb des Kettenordners, ueber 64 MiB (`E_LIMIT`).
* `name`: 1..4 Segmente `[A-Za-z0-9_][A-Za-z0-9._+-]{0,63}`, Trenner `/`, bis 128 Bytes; kein Segment
  endet auf `.`; keine Geraetenamen (`CON`, `PRN`, `AUX`, `NUL`, `COM0-9`, `LPT0-9`, `CONIN$`, `CONOUT$`,
  `CLOCK$`, auch mit Endung). Sonst `E_SCHEMA`.
* `datei_*` und `kette_schliessen`: nur bei freiem Slot (`BUSY`) und nur fuer die offene Kette
  (`E_STATE`). `kette_schliessen` loescht den Ordner ohne Reparse Points zu folgen; misslingt das
  (`E_SETUP`), gilt die Kette trotzdem als geschlossen und das naechste Aufraeumen entfernt den Rest.
* Neue Verbindung: eine offene Kette wird **verwaist**. Jede Operation mit ihrer `kette_id` liefert
  `E_STATE`; der naechste `start` oder `kette_oeffnen` verwirft sie zuerst.
* Aufraeumen (SB-7) bei offener Kette: `<AC>\Temp` wird geleert, in `arbeit_basis` bleibt nur der Ordner
  der offenen Kette; andere `lauf_*`- und `kette_*`-Eintraege werden entfernt, jeder andere Eintrag ist
  ein Rest (`E_SETUP`).

## 8b. Rust-Kette (Broker 0.6.0; ADR-046)

Eine Kette mit eigener Art, damit der Rust-Compiler Quelltext pruefen kann (`rustc --emit=metadata`, dabei
entsteht kein ausfuehrbarer Code). Alles aus Abschnitt 8a gilt weiter; ohne `art` und ohne `umgebung`
verhaelt sich der Broker wie 0.5.0. Ein aelterer Broker lehnt beide Felder mit `E_SCHEMA` ab.

```json
kette_oeffnen    "args":{"kette_id":"<UUID>","art":"rust"}      "result":{"kette_id":"...","phase":"bereitstellen"}
start            "args":{...,"programm":"rustc","kette_id":"<UUID>",
                         "umgebung":{"CARGO_MANIFEST_DIR":"crates/a","CARGO_PKG_VERSION":"0.1.0"}}
```

* `art`: einziger Wert ist `rust`; jeder andere ist `E_SCHEMA`. Die Art gilt bis zum Ende der Kette, die
  Antworten nennen sie nicht.

| | Kette ohne `art` (C) | Rust-Kette |
|---|---|---|
| Programme | Allowlist ohne `rustc` | nur `rustc` |
| Eingaben (`datei_schreiben`) | `.c .h .cc .cpp .cxx .hh .hpp .hxx .inc` | nur `.rs` |
| dazu im Ordner vor einem Schritt | `.s .o` | nur `.rmeta` |
| `umgebung` | nie (`E_STATE`) | erlaubt |

* Programm: `rustc` ist der feste Name eines Eintrags der Allowlist. Ohne diesen Eintrag gibt es keine Schritte
  in der Rust-Kette (`E_PATH`). `rustc` ausserhalb der Rust-Kette und jedes andere Programm in ihr: `E_PATH`,
  ohne Journalzeile. Welche Datei hinter dem Namen steht, legt wie bisher die Konfiguration fest.
* Eine andere Endung bei `datei_schreiben` ist `E_PATH`, eine andere Datei im Ordner vor einem Schritt
  `E_SETUP`. `.rlib`, `.dll`, `.exe`, `.o` und alle C-Dateien sind in der Rust-Kette also verboten, `.rs` und
  `.rmeta` in der C-Kette.
* `umgebung`: genau die zwei Namen `CARGO_MANIFEST_DIR` und `CARGO_PKG_VERSION`, beide Pflicht; ein weiterer,
  fehlender oder doppelter Name ist `E_SCHEMA`. Der Broker setzt sie zusaetzlich zu seiner festen Umgebung,
  nur fuer diesen einen Schritt.
* Wert: 1..128 Zeichen aus `A-Z a-z 0-9 . _ + - /`, nicht mit `/` am Anfang und ohne `..` (`E_SCHEMA`). Damit
  sind Laufwerke, absolute Pfade, UNC-Pfade, Steuerzeichen und `%` ausgeschlossen. `.` steht fuer den Ordner
  der Kette.
* Der Broker prueft Programm und Werte im Protokollteil und unmittelbar vor dem Start noch einmal, den Ordner
  vor jedem Schritt.
* Die Argumente prueft der Broker wie in der C-Kette nicht. Schreibt `rustc` etwas anderes als `.rmeta`,
  scheitert der naechste Schritt; Kindprozesse (also auch ein Linker) bleiben gesperrt. `datei_lesen` ist
  unveraendert.
* Journal: unveraendert. Die Zeile `start` nennt `rustc`; Art und Werte stehen dort nicht, sie gehoeren in den
  Event Store des Harness.

## 8c. Profil `shell` (Broker 0.7.0; ADR-048)

Ein Skript fuer `cmd.exe` mit erlaubten Kindprozessen, im selben AppContainer und im selben Job Object wie
`nachweis`. Fuer `nachweis` aendert sich nichts: Kindprozesse bleiben dort gesperrt, Allowlist und Verbotsliste gelten weiter.

```json
start   "args":{"job_id":"<UUID>","approval_id":"17","profil":"shell","kopie_id":"<UUID>","skript_b64":"...",
                "grenzen":{"wandzeit_ms":600000},"warten":"hauptprozess"}
        "result":{"job_id":"...","zustand":"laeuft"}
```

* Programm und Argumente bestimmt der Broker: immer `cmd.exe` aus dem Systemordner von Windows mit `/d /c call <Skript>`.
* `kopie_id`: Arbeitskopie `<shell.kopie_basis>\kopie_<kopie_id>`. Sie muss bestehen und darf kein Link sein (`E_PATH`). Der
  Broker legt sie nicht an, leert sie nicht und loescht sie nicht. Waehrend des Laufs haelt er sie offen: niemand kann sie
  umbenennen oder ersetzen.
* Rechte der Arbeitskopie: Unter allen AppContainer-SIDs darf ihre DACL nur die **Kennung** dieser Kopie nennen, und sie muss
  sie nennen (`E_PATH`). Die Kennung ist `S-1-15-3-1024-<w0>-...-<w7>`; `w0..w7` sind SHA-256 von
  `proxy-psb-kopie-v1:<kopie_id>` (ASCII) als acht 32-Bit-Zahlen, niedrigstes Byte zuerst. Der Lauf traegt sie als einzige
  Faehigkeit. Windows verbindet damit kein Recht; sie oeffnet nur Ordner, die sie nennen, also keine andere Arbeitskopie. Der
  Broker aendert keine Rechte: wer die Kopie anlegt, setzt sie beim Anlegen (`proxy_sandbox::arbeitskopie::anlegen`). Dateien
  muessen darin neu entstehen, denn eine hinein verschobene Datei behaelt ihre alten Rechte.
* `skript_b64`: Inhalt der Skriptdatei, 1..32768 Bytes ohne Nullbyte (`E_SCHEMA`). Der Broker schreibt sie als `proxy.cmd` in
  einen neuen Laufordner; Arbeitsordner des Skripts ist die Arbeitskopie. Der Inhalt wird nicht geprueft: was im Container
  laufen darf, begrenzen Container und Job, nicht der Text.
* `cd` mit einem absoluten Pfad scheitert im Skript mit „Access is denied“, solange der Container die Wurzel des Laufwerks
  nicht auflisten darf. Relative Pfade und absolute Pfade in anderen Kommandos sind davon nicht betroffen.
* `grenzen`: wie bei `nachweis`, aber mit den Obergrenzen aus `shell.*`; `prozesse` bis 256.
* Umgebung: `LOCALAPPDATA`, `PATH` (`shell.pfade`, dahinter System32 und Windows), `SystemRoot`, `TEMP`, `TMP`. Nichts aus der
  Umgebung des Harness.
* Plattengrenze: zaehlt Arbeitskopie, Laufordner und den ganzen Paketordner des Containers (`Packages\<Name>`) samt Bestand.
* Vor und nach jedem Lauf leert der Broker den Paketordner. Stehen bleiben nur die leeren Ordner, die Windows dort anlegt oder
  vorsieht. Links darin entfernt er, ohne sie zu betreten. `<AC>\Temp` legt er neu an, wenn ein Skript den Ordner geloescht oder
  ersetzt hat. Bleibt ein Rest, startet nichts mehr (`E_SETUP`).
* `prozess_grenze` kann `false` sein, obwohl die Grenze wirkte: Windows stellt diese Meldung nicht zuverlaessig zu.
* Endet das Skript, beendet der Broker alle uebrigen Prozesse (bei `"warten":"job"` wartet er auf sie). Danach leert er
  `<AC>\Temp` und `arbeit_basis` vollstaendig.
* Eine offene Kette schliesst `shell` aus (`E_STATE`). Es gibt weiterhin genau einen Slot.
* Reihenfolge: Slot frei? -> `job_id` neu? -> Kette offen? (`E_STATE`) -> Profil verfuegbar? (`E_SETUP`, mit Grund) ->
  Grenzen (`E_LIMIT`) -> Journal `start` -> Ordner und Arbeitskopie (`E_PATH`, `E_SETUP`) -> Start (`E_START`).

Verfuegbar ist das Profil nur, wenn beim Start des Brokers alles davon zutrifft; sonst nennt `hello.shell.grund` die Ursache,
und `nachweis` arbeitet weiter:

1. Die Konfiguration enthaelt alle Schluessel `shell.*` (`include/sb_konfig.h`).
2. `shell.kopie_basis` und jeder Ordner aus `shell.pfade` bestehen und sind keine Links; keiner davon gibt AppContainern
   Schreibrechte. `shell.kopie_basis` liegt nicht im Paketordner des Containers, `arbeit_basis` dort hoechstens in `<AC>\Temp`.
3. Eine Probe im Container (`cmd.exe` liest und schreibt `NUL`) gelingt. Dafuer braucht das Geraet `NUL` einen Eintrag fuer
   genau die SID des Containers. Der Broker setzt ihn nicht. Windows vergisst ihn beim Neustart.

Darf der Container `shell.kopie_basis` auflisten, sieht ein Skript die Namen anderer Arbeitskopien, nicht ihren Inhalt.

## 9. Verbindungsverlust (PE-2)

Trennt der Client die Verbindung (oder schreibt der Broker vergeblich), waehrend ein Auftrag laeuft,
bricht der Broker ihn ab (`abbruch: verbindung`), schreibt das Journal `ende` und behaelt das
Ergebnis bis zur Freigabe. Das Harness verbindet sich neu und liest den Zustand ueber `status`.

## 10. Journal (Zustandsordner, PE-5)

Datei `<zustand_basis>\jobs.log`, nur Anhaengen. Eine Zeile je Ereignis, kompaktes JSON (ASCII),
Zeilenende `\n`:

```json
{"n":1,"vor":"000...000","zeit":"2026-12-08T00:00:00.000Z","art":"genesis","proto":2,"broker_id":"<32 Hex>","approval_id":"9","nonce":"<32 Hex>","befund_sha256":"...","konfig_sha256":"...","broker":"0.7.0","vorgaenger_n":0,"vorgaenger_sha256":"000...000"}
{"n":2,"vor":"<sha256 der Zeile 1>","zeit":"...","art":"oeffnen","konfig_sha256":"...","broker":"0.7.0"}
{"n":3,"vor":"...","zeit":"...","art":"start","job_id":"...","approval_id":"17","programm":"hallo","warten":"hauptprozess"}
{"n":4,"vor":"...","zeit":"...","art":"ende","job_id":"...","ende":"normal","abbruch":"keiner","exit_code":0,"ausgabe_sha256":"..."}
{"n":5,"vor":"...","zeit":"...","art":"release","job_id":"..."}
{"n":6,"vor":"...","zeit":"...","art":"recover","job_id":"...","grund":"...","approval_id":"...","nonce":"...","befund_sha256":"..."}
{"n":7,"vor":"...","zeit":"...","art":"integritaet_aufgehoben","approval_id":"...","nonce":"...","befund_sha256":"...","anker_n":5,"anker_sha256":"..."}
```

* `vor` ist der SHA-256 der vorigen Zeile (ohne `\n`), bei Zeile 1 64 Nullen; `n` zaehlt lueckenlos.
* Im Profil `shell` nennt `start` `"programm":"cmd"` und nach `warten` zusaetzlich `"profil":"shell"`, `"kopie_id"` und
  `"skript_sha256"` (SHA-256 der Skriptdatei). Zeilen des Profils `nachweis` sind dieselben wie bei psb/2, ohne `profil`.
* `start` wird geschrieben und auf die Platte gebracht, **bevor** der Prozess entsteht.
* `ende.ende` kennt zusaetzlich `startfehler` (Start gescheitert, es lief kein Prozess).
* Scheitert das Schreiben einer Zeile, beendet sich der Broker (`E_INTERNAL`): der Zustand der Datei
  ist dann unbekannt. Laufende Prozesse beendet `KILL_ON_JOB_CLOSE`.
* Zeile 1 ist immer `genesis` (Journalformat 2, `proto` 2, auch mit psb/3); `genesis` kommt nur in Zeile 1 vor. Ein Journal mit `oeffnen`
  in Zeile 1 ist ein psb/1-Journal: Integritaetsmodus `journal_v1`, nur Migration ueber `journal_anlegen`.
* Der Broker legt `jobs.log` nie selbst an (`OPEN_EXISTING`); nur `journal_anlegen` erzeugt es.
* Eine Sperrdatei `broker.lock` verhindert zwei Broker auf demselben Zustandsordner.
* Beim Start prueft der Broker die ganze Datei (Kette, Nummern, Schema, Abfolge). Jeder Fehler und
  eine unvollstaendige letzte Zeile verhindern den Start des Brokers (Fehlermeldung auf stderr).
  Der Broker repariert das Journal nie selbst.
* Ein `start` ohne spaeteres `release` oder `recover` versetzt den Broker nach dem Abgleich in den
  Modus `recovery`.
  Der Auftrag wird nie automatisch wiederholt.
* Hoechstens 16 MiB und 4096 Bytes je Zeile.

## 11. Abgleich im Harness (Kurzfassung, Einzelheiten ADR-013)

1. `hello` mit dem Anker aus dem Event Store (`sandbox.anker`).
2. Modus `abgleich`: `journal_lesen` ab Zeile 1 (ohne Anker) oder ab Anker+1; jede Zeile wird geprueft
   und gegen die `sandbox.*`-Ereignisse abgeglichen. Automatisch geschieht nur: neue Position verankern,
   eine Aufgabe im Zustand RUNNING ohne Ende nach RECOVERY_REQUIRED setzen. Eine Zeile ohne passende
   Absicht im Event Store fuehrt zu `integritaet_melden`.
3. `abgleich_ende` mit dem Ende des Journals; die Effekte und der neue Anker werden in einer Transaktion
   geschrieben.
4. Erst danach sind Laeufe erlaubt; vor jedem Lauf muss der Anker gleich der Position des Brokers sein.
