# Projekt-Shell auf dem eigenen Rechner testen

Das Paket richtet einen eigenen Container `proxy.shelltest` ein und prüft ihn mit Angriffen, bevor ein Modell die Shell
bekommt (ADR-048, ADR-049). Ihre bisherige Einrichtung bleibt unverändert. Alles läuft in einer normalen PowerShell; nur die
Freigabe von `NUL` braucht Administratorrechte.

## Vorher

Drei Werkzeuge selbst herunterladen, in den Ordner `Downloads`:

- <https://cmake.org/files/v4.5/cmake-4.5.2-windows-x86_64.zip>
- <https://repo.msys2.org/mingw/ucrt64/mingw-w64-ucrt-x86_64-make-4.4.1-7-any.pkg.tar.zst>
- <https://static.rust-lang.org/dist/rust-1.95.0-x86_64-pc-windows-gnu.tar.gz>

Dazu wird die vorhandene Toolchain GCC 15.2.0 kopiert. Liegt sie nicht unter `E:\ProxySandbox\toolchain\gcc-15.2.0-ucrt64`,
geben Sie `-Gcc <Ordner>` an.

## Ablauf

Im entpackten Paket:

```powershell
function Test-Shell { powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Shell-Test.ps1 @args }

Test-Shell -Schritt Pruefen
Test-Shell -Schritt Einrichten
```

`Einrichten` nennt am Ende den Befehl für `NUL`. Führen Sie ihn in einer PowerShell als Administrator aus und schließen Sie das
Fenster danach. Dann weiter in der normalen PowerShell:

```powershell
Test-Shell -Schritt Stand
Test-Shell -Schritt Angriffe
Test-Shell -Schritt Projekte -Modellprofil <Pfad zu profile.toml>
```

`Stand` muss `STAND shell verfuegbar` melden, `Angriffe` muss mit `ANGRIFFE ok` enden. Sonst hier aufhören. Nach einem Neustart
zeigt `Stand`, ob die Freigabe von `NUL` noch gilt. `Projekte` gibt die Befehle für den Probelauf mit Ihrem Modell aus.

## Was die Angriffe auf Ihrem Rechner tun

- Jeder Angriff läuft auch außerhalb des Containers und muss dort gelingen. Dabei entstehen kurz Testdateien in `TEMP`, im
  Benutzerprofil (`psb_shell_*.txt`) und unter `E:\ProxyShellTest`. Bricht der Lauf ab, kann eine liegen bleiben.
- Die Netzprobe verbindet sich außerhalb mit `1.1.1.1` und `example.com`.
- Vier Läufe schreiben je bis zu 700 MB, bis die Plattengrenze greift.
- `angriff.exe` und `psb_testprog.exe` verhalten sich absichtlich wie Schadprogramme. Ein Virenscanner kann sie melden.
- **Ohne Gegenprobe** bleiben das Ändern der Rechte von `NUL` und, ohne Entwicklermodus, symbolische Links. **Gar nicht** laufen
  WMI, Aufgabenplanung und Autostart; dafür gilt nur der Nachweis aus der CI.

## Rückbau

```powershell
$E = 'E:\ProxyShellTest\programme\proxy-shell-einrichten.exe'
& $E nul-zuruecknehmen      # als Administrator
& $E container-entfernen    # als normaler Benutzer
```

`nul-zuruecknehmen` zeigt die Rechte danach; vorher standen sie in `protokolle\nul-vorher.txt`. Die Ordner
`E:\ProxyShellTest`, `E:\ProxyShellProjekte` und `%LOCALAPPDATA%\proxy-shelltest` löschen Sie selbst.
