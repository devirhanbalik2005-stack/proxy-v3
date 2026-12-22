# Messung K2 auf dem Messrechner einrichten (AP 4.K-a, K-V5)

Diese Anleitung führt vom ausgepackten Programmpaket bis zu einem Probelauf mit drei Aufgaben. **Sie
ist auf keinem echten Messrechner ausgeführt.** Die CI stellt die Schritte 1 bis 12 mit genau diesen
Befehlen auf einem Wegwerf-Rechner nach, mit einem Skript-Server statt eines Modells.

**Vorher nötig, je mit eigener Freigabe:** die Einrichtung und der Probelauf (4.K-b) und der Weg von
Windows zum Modellserver in der VM (D-K5).

**So gehen Sie vor:** ein normales Fenster von Windows PowerShell, **nicht** als Administrator. Jeden
Block einzeln ausführen und die Ausgabe ansehen, bevor der nächste kommt. Meldet ein Schritt einen
Fehler, anhalten. In einem neuen Fenster zuerst Schritt 1 wiederholen.

**Was angelegt wird:** ein Ordner für die Messung in Ihrem Benutzerprofil, ein Ordner für das
Testprogramm und der Arbeitsordner im Profil des Containers. Nichts wird installiert, keine Rechte und
keine Systemeinstellung geändert, nichts gelöscht. Die vorhandene Konfiguration des Brokers und sein
Journal bleiben unberührt.

## Inhalt des Pakets

| Datei | Zweck |
|---|---|
| `proxy-goose.exe`, `proxy.exe` | der Proxy mit Goose und die Hilfsbefehle, statische Laufzeit |
| `proxy-sandbox-broker.exe` | Broker; dieselbe Datei wie im Abnahmepaket desselben CI-Laufs |
| `psb_testprog.exe` | Platzhalter für das Testprogramm (Schritt 5) |
| `k2-messpaket.zip` | Aufgaben, Arbeitskopien und Messablauf, ohne Prüfsätze und Lösungen |
| `broker.conf.vorlage` | Konfiguration des Brokers mit denselben Grenzen wie in der CI |
| `SHA256SUMS.txt` | Commit, CI-Lauf und SHA-256 aller Dateien |
| `ABHAENGIGKEITEN.txt` | DLL-Abhängigkeiten, nur Windows-Systembibliotheken |
| `LIZENZEN-*.md`, `LIZENZ-jansson.txt` | Hinweise zu fremdem Code |

## Schritte

### Schritt 1: Angaben

Die ersten sieben Zeilen anpassen. Containername und SID stehen in Ihrer vorhandenen Konfiguration des
Brokers (`container_name`, `erwartete_sid`), nur lesen. Der Ordner für das Testprogramm muss für den
Container lesbar, aber nicht beschreibbar sein; ein neuer Unterordner von `E:\ProxySandbox` erbt
dessen Rechte.

```powershell
$Paket = "$env:USERPROFILE\Downloads\proxy-k2-programme"
$Basis = "$env:USERPROFILE\proxy-k2"
$Toolchain = 'E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64'
$ContainerName = '<container_name>'
$ErwarteteSid = '<erwartete_sid>'
$PrueflingOrdner = 'E:\ProxySandbox\proxy-k2-pruefling'
$Von = '<Ihr Name>'
$Arbeit = "$env:LOCALAPPDATA\Packages\$ContainerName\AC\Temp\proxy-k2"
$Pruefling = "$PrueflingOrdner\pruefling.exe"
$ProxyGoose = "$Paket\proxy-goose.exe"
$Broker = "$Paket\proxy-sandbox-broker.exe"
$BrokerKonfig = "$Basis\broker.conf"
$Db = "$Basis\events.db"
$Profil = "$Basis\k2-messpaket\profile.toml"
```

### Schritt 2: Paket prüfen

Der erste Hash muss der sein, den ich Ihnen genannt habe; danach steht je Datei `ok`.

```powershell
(Get-FileHash "$Paket\SHA256SUMS.txt").Hash.ToLower()
foreach ($z in Get-Content "$Paket\SHA256SUMS.txt") {
    if ($z -notmatch '^([0-9a-f]{64})  (.+)$') { $z; continue }
    if ((Get-FileHash "$Paket\$($Matches[2])").Hash -ne $Matches[1]) { throw "veraendert: $($Matches[2])" }
    "ok $($Matches[2])"
}
```

### Schritt 3: Ordner anlegen

```powershell
foreach ($o in $Basis, "$Basis\zustand", $Arbeit, $PrueflingOrdner) {
    if (Test-Path $o) { "gibt es schon: $o" } else { [void](New-Item -ItemType Directory $o); "angelegt: $o" }
}
icacls $PrueflingOrdner
```

Beim ersten Mal muss überall `angelegt` stehen. Bei `icacls` dürfen Container (`ALL APPLICATION
PACKAGES`, `ALL RESTRICTED APPLICATION PACKAGES` oder die SID aus Schritt 1) nur `(RX)` oder `(R)`
haben, nie `(M)`, `(W)` oder `(F)`. Sonst anhalten.

### Schritt 4: Messpaket auspacken

```powershell
Expand-Archive "$Paket\k2-messpaket.zip" $Basis
(Get-FileHash "$Basis\k2-messpaket\MANIFEST.sha256").Hash.ToLower()
```

### Schritt 5: Platzhalter für das Testprogramm

Der Broker verlangt beim Start, dass die Datei vorhanden ist. Der Platzhalter läuft nie; jeder Testlauf
ersetzt ihn durch sein eigenes Programm.

```powershell
if (Test-Path $Pruefling) { throw "gibt es schon: $Pruefling" }
Copy-Item "$Paket\psb_testprog.exe" $Pruefling
```

### Schritt 6: Konfiguration des Brokers schreiben

```powershell
if (Test-Path $BrokerKonfig) { throw "gibt es schon: $BrokerKonfig" }
$t = [IO.File]::ReadAllText("$Paket\broker.conf.vorlage")
$t = $t.Replace('@CONTAINER_NAME@', $ContainerName).Replace('@ERWARTETE_SID@', $ErwarteteSid)
$t = $t.Replace('@TOOLCHAIN@', $Toolchain).Replace('@ARBEIT@', $Arbeit)
$t = $t.Replace('@ZUSTAND@', "$Basis\zustand").Replace('@PRUEFLING@', $Pruefling)
[IO.File]::WriteAllText($BrokerKonfig, $t)
$t
```

### Schritt 7: Event Store anlegen

Der Befehl lehnt ab, wenn andere Benutzer in den Ordner schreiben dürfen. Deshalb liegt er im
Benutzerprofil.

```powershell
& $ProxyGoose store anlegen --db $Db
```

### Schritt 8: Broker einrichten

Der Befehl zeigt den Befund und wartet. Zum Bestätigen die ersten 16 Zeichen des angezeigten
`finding sha256` eintippen.

```powershell
& $ProxyGoose broker einrichten --db $Db --von $Von --grund "measurement K2" --broker $Broker --broker-konfig $BrokerKonfig
```

### Schritt 9: Lage des Brokers

Erwartet: `"lage": "bereit"`.

```powershell
& $ProxyGoose broker zeigen --db $Db --broker $Broker --broker-konfig $BrokerKonfig
```

### Schritt 10: Modellserver prüfen

Der Server läuft wie bei K1 und ist unter der Adresse aus `profile.toml` erreichbar (4.K-b, D-K5). Der
Schlüssel gilt nur in diesem Fenster und wird nirgends gespeichert.

```powershell
if (-not $env:PROXY_MODELL_SCHLUESSEL) {
    $s = Read-Host 'Schluessel des Modellservers' -AsSecureString
    $env:PROXY_MODELL_SCHLUESSEL = (New-Object Net.NetworkCredential('', $s)).Password
}
& $ProxyGoose profil pruefen --profile $Profil --profil tief
```

### Schritt 11: Probelauf mit drei Aufgaben

Der Ablauf zeigt eine Freigabeliste. Zum Bestätigen die ersten 16 Zeichen ihres SHA-256 eintippen. Die
Sätze heißen `TROCKEN-PROBE` und zählen nicht zur Messung.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$Basis\k2-messpaket\k2_block.ps1" `
    -Block probe1 -Wiederholung 1 -Von $Von -Ziel $Basis -EventStore $Db `
    -ProxyGoose $ProxyGoose -Proxy "$Paket\proxy.exe" -Broker $Broker -BrokerKonfig $BrokerKonfig `
    -Pruefling $Pruefling -Aufgaben 'A01,D01,E01' -Konfiguration TROCKEN-PROBE
```

`-ExecutionPolicy Bypass` gilt nur für diesen Aufruf und ändert keine Einstellung. Höchstens 30 Minuten
je Aufgabe. Währenddessen kein Strg+C, kein Ruhezustand und kein anderes Programm, das den Container
benutzt.

### Schritt 12: Ergebnis

Diese Datei und ihren Hash schicken Sie mir. Sie enthält Mitschriften, Arbeitskopien und den Event
Store, keinen Schlüssel.

```powershell
Get-FileHash "$Basis\probe1-ergebnis.zip" | Format-List Hash, Path
```

## Wenn etwas anhält

- **„Modellserver nicht bereit“:** Server prüfen (Schritt 10). Der Lauf davor ist gültig, die übrigen
  Aufgaben laufen in einem neuen Block mit neuem Namen (`-Block probe2`, `-Aufgaben` mit der Liste aus
  der Meldung).
- **„Broker nicht bereit“:** Ein Auftrag blieb offen, etwa nach einem Absturz. Lage ansehen (Schritt 9)
  und mir schicken. Danach entscheiden Sie mit `proxy-goose broker recover` (dieselben Angaben wie in
  Schritt 8), ebenfalls mit Bestätigung.
- **„Nicht bestaetigt“:** Nichts ist freigegeben oder gelaufen. Neuer Block mit neuem Namen.
- **Rechner aus oder neu gestartet:** Schritt 1, dann Schritt 9.

Alle angelegten Ordner bleiben liegen, bis Sie sie selbst löschen.
