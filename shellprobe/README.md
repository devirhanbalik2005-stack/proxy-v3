# Probe: Shell im Container

Beantwortet eine Frage, bevor an Proxy etwas geändert wird: Reicht der vorhandene AppContainer für eine Shell mit
Kindprozessen, also für cmake, ctest, cargo und Git?

- `src/shellprobe.c` startet ein Programm mit dem unveränderten Kern des Brokers (`sb_kern`), aber mit erlaubten
  Kindprozessen. Dafür nutzt es das vorhandene Testfeld aus ADR-012. Der Broker selbst setzt es weiterhin nie.
- `probe.py` führt Werkzeuge (W), Angriffe aus Kindprozessen (A) und Grenzen (G) aus. Jeder Angriff muss zuerst
  außerhalb des Containers gelingen, sonst gilt sein Scheitern im Container nicht als Nachweis.
- NUL wird nur für die SID des Probecontainers freigegeben. Alle Angriffe laufen danach und im vorgeschlagenen
  eigenen Arbeitsordner.
- Läuft nur im Workflow `Shell-Probe` auf einem GitHub-Rechner. Nicht auf einem eigenen Rechner starten.

Gehört zu keinem Paket, ändert weder Broker noch Regeln noch ADRs und ist keine Freigabe einer Architekturänderung.
