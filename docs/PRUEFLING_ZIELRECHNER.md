# Prüfling auf dem Zielrechner einrichten (AP 4.E-b) – Anleitung, nicht ausgeführt

Stand: 14.12.2026. Grundlage: Spezifikation 4.E-b (freigegeben am 11.12.2026, 17:42; F-B1 A,
F-B4), ADR-010, ADR-011 (PE-6), ADR-019. **Nichts davon ist auf dem Zielrechner ausgeführt.** Die
Einrichtung braucht deine gesonderte Freigabe (F-B4); du führst jeden Befehl selbst aus, einzeln, und
gibst mir die Ausgabe, bevor der nächste kommt. Es werden keine Rechte vergeben und nichts gelöscht.

Kennzeichnung: [Code] im Repository nachgelesen, [CI] im CI-Lauf belegt, [Annahme], [offen].

## 1. Was gebraucht wird

| Nr. | Was | Warum |
|---|---|---|
| Z-1 | Ein Ordner für `pruefling.exe`, den der Container **lesen und ausführen**, aber **nicht beschreiben** kann; kein Link, keine Junction, nicht im AppContainer-Profil | Der Broker prüft das vor jedem Start (PE-6) und lehnt sonst ab [Code, CI: VERIFY-11] |
| Z-2 | Dein Benutzer (der Harness) darf in diesem Ordner Dateien anlegen und umbenennen | Der Harness legt das Programm jeder Ziehung dort ab (`DateiAblage`: neue Datei, dann Umbenennen) [Code] |
| Z-3 | Eine Zeile `programm.pruefling = <Ordner>\pruefling.exe` in der Broker-Konfiguration | Allowlist-Eintrag (F-B1 A). Der Konfigurations-Hash ändert sich; vorgelegte Pläne werden dadurch ungültig (W-8, fail closed) |
| Z-3a | Vor dem Start des Brokers liegt dort schon eine Datei `pruefling.exe` (Platzhalter) | Der Broker prüft beim Start jede Datei der Allowlist (PE-6) und beendet sich sonst mit Exit 6 [Code: `broker_main.c`]. Der Platzhalter läuft nie: `pruefling` startet nur aus einer Testziehung mit dem Hash des Programms dieser Ziehung (WT-5), nie über eine Einzelfreigabe |
| Z-4 | Der Harness kennt denselben Pfad | Ablage (`Verbindung::ablage`). [offen] Wo `proxy-goose` ihn liest, gehört zur Klärung vor 4.G (Start des Brokers aus `proxy-goose`) |

Vorbild ist der T2-Ordner der Abnahme vom 09.12.2026 (`abnahme/ANLEITUNG.md`, V-2 und V-3): Dort lief
ein gebautes Programm aus einem Ordner, der seine Rechte erbt, mit PASS. [Annahme] Ein Unterordner
desselben Ordners erfüllt Z-1 und Z-2 ebenso; das wird in Schritt 2 nur lesend geprüft.

**Nachtrag 22.12.2026:** Direkt unter `E:\ProxySandbox` hat der Container laut den Rechte-Protokollen vom
03.12.2026 keine Rechte, ein neuer Ordner dort erfüllt Z-1 also nicht. Unter `abnahme-9a18fea` erbt er
Lesen und Ausführen (Freigabe vom 09.12.2026). Für den Probelauf K2 (4.K-b) liegt der Ordner deshalb unter
`E:\ProxySandbox\abnahme-9a18fea\proxy-k2-pruefling`.

## 2. Ablauf (erst nach deiner Freigabe)

1. **Ordner wählen** (du): ein neuer Unterordner neben dem T2-Ordner, z. B.
   `E:\ProxySandbox\pruefling`. Ich nenne ihn unten `<Ordner>`.
2. **Ordner anlegen** (du, ohne Rechtevergabe): `New-Item -ItemType Directory "<Ordner>"`.
3. **Rechte nur lesen** (du): `icacls "<Ordner>"`. Erwartung: Einträge für
   `ALL APPLICATION PACKAGES` oder die Container-SID höchstens mit `(RX)` bzw. `(R)`, nirgends
   `(M)`, `(W)` oder `(F)`; dein Benutzer mit Schreibrecht. Passt das nicht, halten wir an; eine neue
   ACL-Vergabe wäre eine eigene Entscheidung.
4. **Konfiguration ergänzen** (du): eine Zeile `programm.pruefling = <Ordner>\pruefling.exe` in die
   Broker-Konfiguration, die der Harness später benutzt (nicht in eine Konfiguration eines
   laufenden Brokers). Danach den SHA-256 der Konfiguration notieren:
   `Get-FileHash -Algorithm SHA256 "<Konfiguration>"`.
5. **Platzhalter ablegen** (du): eine vorhandene Datei aus dem Abnahmepaket kopieren, z. B.
   `Copy-Item "<T2-Ordner>\t2-<Lauf>.exe" "<Ordner>\pruefling.exe"` (Z-3a).
6. **Broker-Start prüfen** (du): Broker wie bisher aus einer normalen Konsole starten; das `hello`
   muss `pruefling` in der Allowlist nennen. Ohne Platzhalter oder mit Schreibrecht für den
   Container startet er nicht (PE-6) [Code].
7. **Erster Testlauf**: erst wenn geklärt ist, wie `proxy-goose` den Broker startet (vor 4.G). Bis
   dahin gibt es auf dem Zielrechner keinen Weg, der den Prüfling ablegt.

## 3. Was in der CI belegt ist

Job `gcc einzelschritte` (Wegwerf-Runner, Wegwerf-Profil): Ordner
`C:\Program Files\proxy-verify-pruefling` (erbt Lesen/Ausführen), Zeile `programm.pruefling` in der
Verify-Konfiguration, Platzhalter `psb_testprog.exe` als `pruefling.exe` vor dem Start des Brokers; E2E `goose-bridge/crates/proxy-goose-bridge/tests/e2e_verify.rs` VERIFY-06 bis
VERIFY-12: Test rot, Stop-Gate ohne Ziehung, Test grün mit Abschluss und Hash der abgelegten Datei,
B-7, B-9, B-6 (nur dort mit `icacls` beschreibbar gemacht und durch eine Junction ersetzt, danach
zurückgesetzt).

## 4. Zurück

Ohne die Zeile `programm.pruefling` ist ein Plan mit Testschritt ungültig, bevor eine Freigabe
angefordert wird (B-12); Pläne der Version 1 laufen wie bisher. Den Ordner und die Datei
`pruefling.exe` entfernst nur du selbst, wenn du sie nicht mehr brauchst.
