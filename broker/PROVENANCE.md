# Herkunft des Sandbox-Kerns

Der Kern in `src/sb_kern.c` stammt aus dem AK2a-Prüfprogramm `sandbox_poc.c`,
Version V5 vom 03.12.2026. Er wurde nicht neu geschrieben. Das Original liegt
nur lokal auf dem Entwicklungsrechner (Laufwerk E:) und bleibt dort
unverändert. Ins Repository kommt es nicht, weil es feste lokale Pfade, den
Profilnamen mit der zugehörigen SID und die ACL-Struktur der Testumgebung
enthält. Dieses Repository ist öffentlich.

## Original

| Datei | Zeilen | SHA-256 |
|---|---|---|
| `sandbox_poc.c` (V5) | 1.850 | `33f8c49b39d0fb5c6c6e2715ae134654d444e0a52b13c26d9bb5c992f8be473c` |
| `probe.c` (V5) | – | `8f8ee11931f5691b0001374866d1aca1684564436d373bad1582442a8b266111` |
| `hello.c` (V5) | – | `5701b54e99c13eb0b7fa89a35a91396de997b6f524f0071bdb82130921eb412d` |
| `fehler_klein.c` (V5) | – | `c73d8e170d71e1ead37d6fe03e24fcfdfd885d1c120acf0dc8db6f52bb1ac54b` |

Zur Prüfung auf dem Entwicklungsrechner:
`Get-FileHash -Algorithm SHA256 <Datei>` muss den Wert oben ergeben.

## Zuordnung der Funktionen

| PoC-Funktion (Zeile) | Kern | Änderung in Paket 1 |
|---|---|---|
| `Log` (135) | `Log` (static) | schreibt über einen Rückruf im Kontext statt auf stdout und in eine Datei |
| `A` (153) | `A` (static) | keine |
| `Pfad` (184) | `Pfad` (static) | keine |
| `ArgAn` (204) | `sb_arg_an`, `sb_programm_an` | Paket 1: Prüfung `len >= n`. Paket 2 (B-3): neue Kodierung nach den Regeln von CommandLineToArgvW; `"` und Backslash-Folgen werden kodiert statt abgelehnt; Programmpfad mit eigenen Regeln |
| `IstErhoeht` (219) | `sb_ist_erhoeht` | keine |
| `SidAbleiten` (262) | `sb_sid_ableiten` | erwartete SID ist ein Parameter statt einer Konstante; SID liegt im Kontext |
| `ProfilRegistriert` (293) | `sb_profil_registriert` | fragt mit der abgeleiteten SID statt mit der festen erwarteten SID; Ordner liegt im Kontext |
| `UmgebungsWerteErmitteln` (334) | `sb_umgebungswerte_ermitteln` | Containername aus dem Kontext; setzt bei Fehlern beide Werte zurück |
| `JobErzeugen` (506) | `sb_job_erzeugen` | erhält den Windows-Fehlercode beim Abbruch (vorher durch `CloseHandle` überschrieben) |
| `UmgebungBauen` (552) | `sb_umgebung_bauen` | Toolchain und Ordner aus dem Kontext; unbekannter Modus wird abgelehnt |
| `LeserThread` (489) | `LeserThread` (static) | keine |
| `ImContainerStarten` (602) | `ImContainerStarten` (static) | Befehlszeile und Umgebungsblock je Aufruf auf dem Heap statt `static` bzw. Stack (B-2); ein Aufräumpfad für alle Fehler |
| `EingabeNul` (699) | `EingabeNul` (static) | keine |
| `Ausfuehren` (710) | `sb_lauf_starten`, `sb_lauf_warten`, `sb_lauf_abbrechen`, `sb_ausfuehren` | Paket 1: meldet zusätzlich `TotalKernelTime`. Paket 2 (B-5): Warten über den Job-Completion-Port mit Gegenprüfung alle 250 ms; Abbruch von außen; Wartemodus `SB_WARTEN_HAUPTPROZESS` entspricht dem PoC |
| `AuftragGrundwerte` (843) | `sb_auftrag_grundwerte` | Arbeitsordner als Parameter |

## Nicht übernommen

| PoC-Teil | Grund |
|---|---|
| `ProfilAnlegen`, `ProfilEntfernen`, `JaEingabe` | Setup-Schritte mit Rückfrage; der Broker legt keine Profile an und ändert keine ACLs (B-9) |
| `Bericht`, `Urteil`, Ergebnisordner unter `%TEMP%` | Ergebnisse gehen künftig als Ereignisse in den Event Store (B-10) |
| T0–T11, `DiagnoseStart`, `D3Sonde`, `wmain` | Prüfprogramm; T0–T11 laufen künftig über den Broker (M7) |
| feste Werte für Pfade, Containername und SID | kommen aus der lokalen Konfiguration, `sb_konfig` (Paket 2) |

## Prüfregel

Jede spätere Änderung am Kern nennt im Commit die betroffene PoC-Funktion
oder die Lücke (B-n, SB-n), die sie behebt.
