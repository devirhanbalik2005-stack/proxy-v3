# Messbasis AP 4.D: Aufgabenpaket und Auswertung

Stand 09.12.2026. Plan und Festlegungen: Projektdatei `ap4/AP4_4D_MESSBASIS.md`. Werkzeug: Crate
`proxy-bench`, Befehle `proxy bench …`. Die Bibliothek liest und schreibt nur Dateien; Agentenläufe,
Builds und Prüfsätze laufen ausschließlich in einer Wegwerf-Umgebung (Entscheidung E-B1), nie in
`crates/*/src` (`architektur.rs`).

## Paket

```
bench/aufgabenpaket/
  paket.toml                  [paket] name, version, wiederholungen; [grenzen] wanduhr_s, max_turns,
                              max_tokens; [[repo]] id, url (https), commit (40 Hexzeichen)
  aufgaben/<ID>/aufgabe.toml  id, gruppe, titel, repo, auftrag, optional [grenzen]
  pruefung/<ID>/pruefung.toml id, art = "befehle" (mit [[schritt]] name, befehl, erwartet_exit
                              und referenz = Datei im Prüfordner) oder "antwortschluessel"
                              (nur Gruppe D, mit [[antwort]] frage, muss_enthalten);
                              optional vorbereitung (Patch vor dem Lauf, z. B. eingebauter
                              Fehler), mutation (muss die Tests rot machen) und, nur Gruppe E,
                              abbruch_nach_schritt
  MANIFEST.sha256             beim Einfrieren: SHA-256 je Datei; Paket-Hash = SHA-256 des Manifests
```

IDs `A01`–`A08`, `B01`–`B06`, `C01`–`C06`, `D01`–`D05`, `E01`–`E03`, `F01`–`F02` (Gruppenplan,
Entscheidung E-B3). Der Paketordner wird ohne Zeilenende-Umbau gespeichert (`.gitattributes`).
Die Arbeitskopie einer Aufgabe enthält `bench/` nie.

## Befehle

| Befehl | Wirkung | Exit |
|---|---|---|
| `proxy bench pruefen --paket <dir>` | Form, Zuordnung Aufgabe/Prüfsatz, Sollzahlen je Gruppe, Manifest | 0 gültig, 5 ungültig oder nach dem Einfrieren geändert |
| `proxy bench einfrieren --paket <dir>` | schreibt `MANIFEST.sha256`, nur wenn gültig und vollständig; überschreibt nie | 0, 1 schon eingefroren, 5 ungültig |
| `proxy bench ablauf --paket <dir> --id <ID>` | Ablaufdaten einer Aufgabe als Zeilen `schluessel=wert`, Schritte als `schritt=<name>␟<exit>␟<arg>…` (Trenner U+001F) für den Shell-Ablauf | 0, 5 Paket ungültig oder ID unbekannt |
| `proxy bench auswerten --paket <dir> --protokolle <dir>` | liest `*.jsonl`, Quoten je Konfiguration, Gruppe und Wiederholung, Mittel, Stichproben-Standardabweichung, Nachweisregel | 0, 1 Lesefehler, 5 Paket nicht eingefroren oder Protokolle ungültig |

## Auswertung

- PASS = Prüfsatz grün; FAIL und ABGEBROCHEN sind Misserfolge; NOT_EXECUTED zählt nicht in die
  Quote und macht die Gruppe unvollständig, ebenso ein fehlender Satz.
- Korrektheit = PASS und `regression = false` und `review_hoch = false`.
- Nachweisregel: X besser als Y, wenn Mittel X > Mittel Y und sich Mittel ± Standardabweichung
  nicht überschneiden; bei unvollständigen Gruppen oder weniger als zwei Werten nicht entscheidbar.
- Jeder Satz trägt den Paket-Hash; fremder Hash, doppelte Sätze, unbekannte Aufgaben oder
  Wiederholungen außerhalb des Pakets machen die Auswertung ungültig.

## Prüfsätze validieren

`bench/ablauf/pruefsatz_validieren.sh <paket> <ID> <klon>` (nur in einer Wegwerf-Umgebung):
Arbeitskopie = Export des Repositorys auf dem festen Commit ohne `bench/`, optional
Vorbereitungs-Patch, neue Git-Historie. Erwartet: Basisstand rot, Referenzlösung grün, mit
Mutation rot. Gemeinsame Umgebungsvariable der Schritte: `PRUEFUNG` (Prüfordner).
