# Messung K2 auf dem Messrechner einrichten (AP 4.K-a K-V5, AP 4.K-b K-V6a)

Diese Anleitung führt vom ausgepackten Programmpaket über einen Probelauf mit vier Aufgaben bis zu den
drei Messblöcken. **Sie ist auf keinem echten Messrechner ausgeführt.** Die CI stellt die Schritte 1
bis 12 mit genau diesen Befehlen auf einem Wegwerf-Rechner nach, mit einem Skript-Server statt eines
Modells. Nicht nachgestellt ist der Weg von Windows in die VM (M1 bis M3): Den zeigt erst Ihr Rechner.

**Je eine eigene Freigabe brauchen** die Einrichtung mit dem Probelauf (Schritte 1 bis 12, M1 bis M5)
und die Messung (letzter Abschnitt). Ohne sie bitte nichts davon ausführen.

**So gehen Sie vor:** ein normales Fenster von Windows PowerShell, **nicht** als Administrator. Jeden
Block einzeln ausführen und die Ausgabe ansehen, bevor der nächste kommt. Meldet ein Schritt einen
Fehler, anhalten. In einem neuen Fenster zuerst Schritt 1 wiederholen. Die Klammern `& { … }` um manche
Blöcke gehören dazu: Nur mit ihnen hält ein eingefügter Block beim ersten Fehler wirklich an.

**Was angelegt wird:** ein Ordner für die Messung unter `E:\ProxySandbox`, ein Ordner für das
Testprogramm, der Arbeitsordner im Profil des Containers und in der VM `k1-bench` die Ordner
`/opt/k1/k2` und `/var/k1/k2`. Nichts wird installiert, keine Rechte, keine Firewall und keine
Systemeinstellung geändert, nichts gelöscht. Die vorhandene Konfiguration des Brokers und sein
Journal bleiben unberührt. Wie schon bei der Abnahme leert der Broker vor jedem Prüflauf den Ordner
`AC\Temp` im Profil des Containers, bis auf den Arbeitsordner.

## Inhalt des Pakets

| Datei | Zweck |
|---|---|
| `proxy-goose.exe`, `proxy.exe` | der Proxy mit Goose und die Hilfsbefehle, statische Laufzeit |
| `proxy-ressourcen.exe` | Messprogramm der Diagnose, nur auf Wunsch (siehe „Diagnose“) |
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
Brokers (`container_name`, `erwartete_sid`), nur lesen. Das ZIP enthält selbst einen Ordner
`proxy-k2-programme`; `$Paket` ist der Ordner, in dem `SHA256SUMS.txt` liegt.

Die beiden Ordner erben ihre Rechte, die Anleitung vergibt keine:

- `$Basis`: Schreiben dürfen nur Sie, SYSTEM und Administratoren, der Container hat keinen Zugriff.
  Das gilt für neue Ordner unter `E:\ProxySandbox`. Im Benutzerordner selbst dürfen Sie auf diesem
  Rechner nichts anlegen.
- `$PrueflingOrdner`: Der Container muss dort lesen und ausführen dürfen, aber nicht schreiben. Direkt
  unter `E:\ProxySandbox` darf er das nicht, unter `abnahme-9a18fea` seit der Abnahme vom 09.12.2026 schon.

```powershell
$Paket = "$env:USERPROFILE\Downloads\proxy-k2-programme"
$Basis = 'E:\ProxySandbox\proxy-k2'
$Toolchain = 'E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64'
$ContainerName = '<container_name>'
$ErwarteteSid = '<erwartete_sid>'
$PrueflingOrdner = 'E:\ProxySandbox\abnahme-9a18fea\proxy-k2-pruefling'
$Von = '<Ihr Name>'
$Arbeit = "$env:LOCALAPPDATA\Packages\$ContainerName\AC\Temp\$(Split-Path $Basis -Leaf)"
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
& {
    $ErrorActionPreference = 'Stop'
    (Get-FileHash "$Paket\SHA256SUMS.txt").Hash.ToLower()
    foreach ($z in Get-Content "$Paket\SHA256SUMS.txt") {
        if ($z -notmatch '^([0-9a-f]{64})  (.+)$') { $z; continue }
        if ((Get-FileHash "$Paket\$($Matches[2])").Hash -ne $Matches[1]) { throw "veraendert: $($Matches[2])" }
        "ok $($Matches[2])"
    }
}
```

### Schritt 3: Ordner anlegen

```powershell
& {
    $ErrorActionPreference = 'Stop'
    foreach ($o in $Basis, "$Basis\zustand", $Arbeit, $PrueflingOrdner) {
        if (Test-Path $o) { "gibt es schon: $o" } else { [void](New-Item -ItemType Directory $o); "angelegt: $o" }
    }
    icacls $Basis
    icacls $PrueflingOrdner
}
```

Beim ersten Mal muss überall `angelegt` stehen. Bei `$Basis` dürfen nur Sie, SYSTEM und Administratoren
stehen. Beim zweiten Ordner muss zusätzlich der Container (die SID aus Schritt 1 oder sein Name) mit
`(RX)` stehen, nie mit `(M)`, `(W)` oder `(F)`. Sonst anhalten.

### Schritt 4: Messpaket auspacken

```powershell
Expand-Archive "$Paket\k2-messpaket.zip" $Basis
(Get-FileHash "$Basis\k2-messpaket\MANIFEST.sha256").Hash.ToLower()
```

### Schritt 5: Platzhalter für das Testprogramm

Der Broker verlangt beim Start, dass die Datei vorhanden ist. Der Platzhalter läuft nie; jeder Testlauf
ersetzt ihn durch sein eigenes Programm.

```powershell
& {
    if (Test-Path $Pruefling) { throw "gibt es schon: $Pruefling" }
    Copy-Item "$Paket\psb_testprog.exe" $Pruefling
}
```

### Schritt 6: Konfiguration des Brokers schreiben

```powershell
& {
    if (Test-Path $BrokerKonfig) { throw "gibt es schon: $BrokerKonfig" }
    $t = [IO.File]::ReadAllText("$Paket\broker.conf.vorlage")
    $t = $t.Replace('@CONTAINER_NAME@', $ContainerName).Replace('@ERWARTETE_SID@', $ErwarteteSid)
    $t = $t.Replace('@TOOLCHAIN@', $Toolchain).Replace('@ARBEIT@', $Arbeit)
    $t = $t.Replace('@ZUSTAND@', "$Basis\zustand").Replace('@PRUEFLING@', $Pruefling)
    [IO.File]::WriteAllText($BrokerKonfig, $t)
    $t
}
```

### Schritt 7: Event Store anlegen

Der Befehl lehnt ab, wenn andere Benutzer in den Ordner schreiben dürfen.

```powershell
& $ProxyGoose store anlegen --db $Db
```

### Schritt 8: Broker einrichten

Der Block liest zuerst nur die Lage des Brokers und zeigt den Befund als `finding sha256`. Zum
Bestätigen dessen erste 16 Zeichen eintippen; bei leeren oder anderen Eingaben fragt er noch einmal,
höchstens fünfmal. Strg+C bricht ab. Bis dahin ist nichts angelegt und im Event Store steht nichts
Neues. Erst mit den richtigen Zeichen startet `broker einrichten`, zeigt den Befund noch einmal und
vergleicht ihn selbst mit Ihrer Eingabe. Erwartet: `Exit: 0`. Die Kodierung der Eingabe gilt nur für
diesen Aufruf: Steht das Fenster auf UTF-8, setzt Windows PowerShell 5.1 sonst drei unsichtbare Bytes
vor die Zeichen und der Proxy lehnt sie ab.

```powershell
& {
    $OutputEncoding = [Text.Encoding]::ASCII
    $a = '--db', $Db, '--broker', $Broker, '--broker-konfig', $BrokerKonfig
    $l = & $ProxyGoose broker zeigen $a | Out-String
    if ($LASTEXITCODE -ne 0) { throw 'Lage des Brokers nicht lesbar' }
    $l = ConvertFrom-Json $l
    if ($l.lage -cne 'ohne_journal') { throw "Lage des Brokers: $($l.lage)" }
    "finding sha256: $($l.befund_sha256)"
    $soll = $l.befund_sha256.Substring(0, 16)
    foreach ($i in 1..5) {
        $e = "$(Read-Host "Zum Bestaetigen die ersten 16 Zeichen eintippen ($i/5)")".Trim()
        if ($e -ceq $soll) { break }
    }
    if ($e -cne $soll) { throw 'nicht bestaetigt, nichts angelegt' }
    $k = [Console]::InputEncoding
    try {
        [Console]::InputEncoding = New-Object Text.UTF8Encoding $false
        $e | & $ProxyGoose broker einrichten $a --von $Von --grund "measurement K2"
    } finally { [Console]::InputEncoding = $k }
    "Exit: $LASTEXITCODE"
    if ($LASTEXITCODE -ne 0) { throw 'nicht eingerichtet' }
}
```

### Schritt 9: Lage des Brokers

Erwartet: `"lage": "bereit"`.

```powershell
& $ProxyGoose broker zeigen --db $Db --broker $Broker --broker-konfig $BrokerKonfig
```

### Schritt 10: Modellserver prüfen

Vorher M1 bis M4 (unten). Der Befehl fragt nach dem Schlüssel aus dem Serverfenster; er gilt nur in
diesem Fenster und wird nirgends gespeichert. Erwartet: `"ok": true` und `"seed": 1`. Der Seed muss
gleich der Wiederholung sein, sonst startet später kein Lauf.

```powershell
& {
    while (-not $env:PROXY_MODELL_SCHLUESSEL) {
        $s = Read-Host 'Schluessel des Modellservers' -AsSecureString
        $env:PROXY_MODELL_SCHLUESSEL = (New-Object Net.NetworkCredential('', $s)).Password.Trim()
    }
    & $ProxyGoose profil pruefen --profile $Profil --profil tief
}
```

### Schritt 11: Probelauf mit vier Aufgaben

Der Ablauf zeigt eine Freigabeliste. Zum Bestätigen die ersten 16 Zeichen ihres SHA-256 eintippen. Die
Sätze heißen `TROCKEN-PROBE` und zählen nicht zur Messung.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$Basis\k2-messpaket\k2_block.ps1" `
    -Block probe1 -Wiederholung 1 -Von $Von -Ziel $Basis -EventStore $Db `
    -ProxyGoose $ProxyGoose -Proxy "$Paket\proxy.exe" -Broker $Broker -BrokerKonfig $BrokerKonfig `
    -Pruefling $Pruefling -Aufgaben 'A01,C01,D01,E01' -Konfiguration TROCKEN-PROBE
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

## Modellserver in `k1-bench` (zu Schritt 10)

Der Server läuft wie bei K1 eingesperrt: eigener Benutzer, kein Netz. Davor steht ein kleiner
Weiterleiter, der in der VM nur auf `127.0.0.1` annimmt; WSL reicht das an `127.0.0.1` unter Windows
weiter (D-K5, ADR-029). Solange das Serverfenster offen ist, erreicht jedes Programm auf Ihrem Rechner
den Port 8080. Ohne den Schlüssel antwortet der Server nur mit „bereit“ und dem Modellnamen.

### M1: Nur lesen

Erwartet: keine `.wslconfig`, oder darin weder `networkingMode=mirrored` noch
`localhostForwarding=false`; `k1-bench` mit Version 2; kein Eintrag zu Port 8080; kein Docker-Prozess.
Sonst anhalten.

```powershell
if (Test-Path "$env:USERPROFILE\.wslconfig") { Get-Content "$env:USERPROFILE\.wslconfig" } else { 'keine .wslconfig' }
wsl.exe -l -v
Get-NetTCPConnection -LocalPort 8080 -State Listen -ErrorAction SilentlyContinue | Format-Table LocalAddress, OwningProcess
Get-Process *docker* | Format-Table Name, Id
```

### M2: Zwei Dateien in die VM kopieren

Einmalig. Legt `/opt/k1/k2` neu an und überschreibt nichts. Erwartet: zweimal `OK`.

```powershell
Set-Location "$Basis\k2-messpaket\server"
cmd.exe /c 'wsl.exe -d k1-bench -u root -- tar -xkvf - -C /opt/k1 < k2-server.tar'
wsl.exe -d k1-bench -u root -- env -C /opt/k1/k2 sha256sum -c SHA256SUMS
```

### M3: Server starten, in einem zweiten Fenster

Die Zahl nach der Konfiguration ist die Wiederholung (Seed), im Probelauf 1. Nach dem Prüfen und Laden
des Modells zeigt das Fenster den Schlüssel. Kopieren Sie ihn für Schritt 10 und danach etwas anderes,
damit er nicht in der Zwischenablage bleibt.

```powershell
wsl.exe -d k1-bench -u root -- /opt/k1/k2/k2_server.sh /opt/k1/ablauf/konfiguration/K1-qwen3-coder-30b.toml 1 /var/k1/k2
```

### M4: Weg prüfen, im ersten Fenster

Erwartet: nur Zeilen mit `127.0.0.1` oder `::1`, danach `{"status":"ok"}`. Meldet der Befehl einen
Fehler, das Serverfenster schließen und anhalten.

```powershell
& {
    $l = @(Get-NetTCPConnection -LocalPort 8080 -State Listen -ErrorAction SilentlyContinue)
    $l | Format-Table LocalAddress, OwningProcess
    if ($l.Count -eq 0) { throw 'Windows erreicht den Server nicht' }
    if (@($l | Where-Object { '127.0.0.1', '::1' -notcontains $_.LocalAddress }).Count -ne 0) { throw 'nicht nur lokal erreichbar' }
    curl.exe -s -m 5 http://127.0.0.1:8080/health
}
```

### M5: Server beenden

Strg+C im Serverfenster oder das Fenster schließen. Danach ist auch der Weg zu. Jeder neue Start hat
einen neuen Schlüssel; Schritt 10 dann in einem neuen Fenster wiederholen (zuerst Schritt 1).

## Messung (erst nach eigener Freigabe)

Mit eigenem Ordner, eigenem Event Store und eigenem Journal des Brokers, getrennt vom Probelauf:

1. In Schritt 1 `$Basis = 'E:\ProxySandbox\proxy-k2-messung'` setzen, sonst nichts ändern.
2. Schritte 3, 4 und 6 bis 9 wiederholen. Schritt 5 entfällt; der Ordner für das Testprogramm
   `gibt es schon`.
3. Je Wiederholung 1, 2 und 3: Server mit dieser Zahl starten (M3), M4 und Schritt 10, dann der
   Messblock. Nach jedem Block Pause: Sie schicken mir das Ergebnis, ich werte aus.

### Messblock

`$Nr` ist die Wiederholung. Alle 30 Aufgaben, eine Freigabeliste.

```powershell
$Nr = 1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$Basis\k2-messpaket\k2_block.ps1" `
    -Block "k2-w$Nr" -Wiederholung $Nr -Von $Von -Ziel $Basis -EventStore $Db `
    -ProxyGoose $ProxyGoose -Proxy "$Paket\proxy.exe" -Broker $Broker -BrokerKonfig $BrokerKonfig `
    -Pruefling $Pruefling
```

Während eines Blocks: kein Ruhezustand, kein Docker Desktop, keine anderen Programme auf den
Grafikkarten. Ein Lauf wird nur wiederholt, wenn etwas von außen ihn gestört hat (Strom, Neustart,
Server abgestürzt); beide Läufe bleiben in den Rohdaten (D-KB5).

### Diagnose

Beides ist aus, solange Sie es nicht angeben, und ändert nichts an Aufträgen, Plänen oder Grenzen:

- `-Spur technik` hält je Lauf fest, welcher Baustein wann was getan hat. Texte stehen nicht darin.
  `-Spur inhalte` legt zusätzlich Anfragen und Antworten des Modells ab.
- `-Ressourcen "$Paket\proxy-ressourcen.exe"` misst während der Läufe CPU, Arbeitsspeicher und
  Grafikkarten, nur lesend und ohne erhöhte Rechte. Fällt das Programm aus, laufen die Aufgaben weiter.

Die Freigabeliste nennt beides, die Dateien liegen im Ergebnis. Blöcke, die verglichen werden sollen,
laufen alle mit denselben Angaben. Der Bericht entsteht danach mit `proxy diagnose auswerten`.

### Rust-Aufgaben

Ohne weitere Angabe laufen C01 bis C06, E02 und F02 ohne Prüfplan. Mit `-RustPaket <sha256>` am Messblock übersetzt `rustc` sie im
Container; Tests laufen dort nicht. Dafür den Ordner `proxy-k2-rust` aus dem gleichnamigen Artefakt dorthin legen, wo der Container
lesen und ausführen, aber nicht schreiben darf (wie `$PrueflingOrdner`), und in `broker.conf` vor Schritt 8 die Zeile
`programm.rustc = <Ordner>\bin\rustc.exe` ergänzen. Den Hash nennt die dritte Zeile von `SHA256SUMS.txt` in diesem Ordner.

## Wenn etwas anhält

- **„Seed … statt …“:** Der Server läuft mit der falschen Wiederholung. Server beenden (M5), mit der
  richtigen Zahl starten, neuer Block mit neuem Namen.
- **„Modellserver nicht bereit“:** Server prüfen (Schritt 10). Der Lauf davor ist gültig, die übrigen
  Aufgaben laufen in einem neuen Block mit neuem Namen (`-Block probe2`, `-Aufgaben` mit der Liste aus
  der Meldung).
- **„Broker nicht bereit“:** Ein Auftrag blieb offen, etwa nach einem Absturz. Lage ansehen (Schritt 9)
  und mir schicken. Danach entscheiden Sie mit `proxy-goose broker recover` (dieselben Angaben wie in
  Schritt 8), ebenfalls mit Bestätigung.
- **„Nicht bestaetigt“:** Nichts ist freigegeben oder gelaufen. Neuer Block mit neuem Namen.
- **Rechner aus oder neu gestartet:** Schritt 1, dann Schritt 9.

Alle angelegten Ordner bleiben liegen, bis Sie sie selbst löschen.
