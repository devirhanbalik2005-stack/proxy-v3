/*
 * sb_konfig.h - Konfiguration des Sandbox-Brokers (AP 3, Paket 2, M2).
 *
 * Die Konfiguration ersetzt die festen Werte des PoC (Containername, erwartete SID, Pfade, Grenzen).
 * Sie liegt lokal auf dem Zielrechner und nie im Repository. Format: UTF-8, eine Angabe je Zeile
 * "schluessel = wert", Kommentare mit '#'. Jeder Schluessel ist Pflicht und darf nur einmal vorkommen;
 * unbekannte Schluessel, ungueltige Werte und Werte ausserhalb der Bereiche werden abgelehnt. Es gibt
 * keine stillen Standardwerte.
 *
 *   version             = 1
 *   container_name      = [a-z0-9.-], 1..64 Zeichen, nicht mit '.' oder '-' beginnend/endend
 *   erwartete_sid       = S-1-15-2-<7 Dezimalgruppen>
 *   toolchain           = absoluter Pfad  X:\...
 *   arbeit_basis        = absoluter Pfad  X:\...  (Laufordner lauf_<job_id> entstehen hier)
 *   zustand_basis       = absoluter Pfad  X:\...  (Journal; ab Paket 3, PE-5)
 *   wandzeit_ms         = 1000..3600000
 *   cpu_ms              = 1000..3600000   (User- plus Kernel-Zeit, SB-6)
 *   prozesse            = 1..64
 *   speicher_prozess_mb = 16..65536
 *   speicher_job_mb     = speicher_prozess_mb..262144
 *   platte_mb           = 16..1048576     (SB-5: Arbeitsordner + <AC>\Temp, ab AP 3 F6)
 *   programm.<name>     = absoluter Pfad einer .exe  (1..16 Eintraege, ab Paket 3, PE-6)
 *
 * Profil shell (ADR-048): entweder fehlen alle Schluessel, dann gibt es keine Shell, oder alle stehen da:
 *
 *   shell.kopie_basis         = absoluter Pfad  X:\...  (Arbeitskopien kopie_<id>; der Broker loescht dort nie;
 *                               AppContainer duerfen dort hoechstens lesen, jede Kopie nennt ihre Kennung, psb_win.h)
 *   shell.pfade               = 1..8 absolute Pfade, mit ';' getrennt, ohne Leerraum (PATH im Container)
 *   shell.wandzeit_ms, shell.cpu_ms, shell.speicher_prozess_mb, shell.speicher_job_mb, shell.platte_mb
 *                             = Bereiche wie oben
 *   shell.prozesse            = 2..256
 *   shell.ausgabe_kb          = 16..1024
 *
 * kopie_basis darf arbeit_basis, zustand_basis und toolchain weder enthalten noch darin liegen; dasselbe gilt fuer
 * jeden Ordner aus shell.pfade gegenueber den drei Schreib- und Zustandsordnern. Das Startprogramm steht nicht in
 * der Konfiguration: es ist immer cmd.exe aus dem Systemordner.
 *
 * Allowlist (PE-6): <name> aus [a-z0-9_-], 1..32 Zeichen, eindeutig. Der Pfad muss auf .exe enden und
 * darf keine Shell und kein Skript-Host sein (sb_programm_verboten). Er darf weder in arbeit_basis noch
 * in zustand_basis liegen; arbeit_basis und zustand_basis duerfen sich nicht enthalten. Die Pruefung
 * der Datei selbst (kanonischer Pfad, kein Link, keine Schreibrechte fuer AppContainer) folgt beim
 * Start des Brokers und vor jedem Start eines Programms (psb_win.c).
 *
 * Die Werte sind die OBERGRENZEN des Brokers. Ein Auftrag darf sie nur unterschreiten (sb_auftrag_pruefen).
 */
#ifndef SB_KONFIG_H
#define SB_KONFIG_H

#include "sb_kern.h"

#ifdef __cplusplus
extern "C" {
#endif

#define SB_KONFIG_VERSION        1
#define SB_KONFIG_MAX_BYTES      ((size_t)64 * 1024)
#define SB_KONFIG_MAX_ZEILE      1024              /* Zeichen je Zeile */
#define SB_SID_ZEICHEN           191
#define SB_PFAD_MAX              (MAX_PATH - 32)   /* Platz fuer Unterordner wie lauf_<Zeit> */
#define SB_MAX_PROGRAMME         16
#define SB_PROGRAMMNAME_ZEICHEN  32

#define SB_SHELL_PFADE_ZEICHEN   2048
#define SB_SHELL_MAX_PFADE       8
#define SB_SHELL_MAX_PROZESSE    256

/* Grenzen und Ordner des Profils shell (ADR-048). vorhanden = 0: keine Shell. */
typedef struct {
    int vorhanden;
    wchar_t kopie_basis[MAX_PATH];
    wchar_t pfade[SB_SHELL_PFADE_ZEICHEN];
    DWORD wandzeit_ms;
    DWORD cpu_ms;
    DWORD prozesse;
    SIZE_T speicher_prozess;    /* Bytes */
    SIZE_T speicher_job;        /* Bytes */
    unsigned long long platte;  /* Bytes */
    size_t ausgabe;             /* Bytes */
} sb_shell_konfig;

typedef struct {
    wchar_t container_name[SB_NAME_ZEICHEN + 1];
    wchar_t erwartete_sid[SB_SID_ZEICHEN + 1];
    wchar_t toolchain[MAX_PATH];
    wchar_t arbeit_basis[MAX_PATH];
    wchar_t zustand_basis[MAX_PATH];
    DWORD wandzeit_ms;
    DWORD cpu_ms;
    DWORD prozesse;
    SIZE_T speicher_prozess;    /* Bytes */
    SIZE_T speicher_job;        /* Bytes */
    unsigned long long platte;  /* Bytes (SB-5) */
    int programme_n;
    wchar_t programm_name[SB_MAX_PROGRAMME][SB_PROGRAMMNAME_ZEICHEN + 1];
    wchar_t programm_pfad[SB_MAX_PROGRAMME][MAX_PATH];
    sb_shell_konfig shell;
} sb_konfig;

/* Liest die Konfiguration aus einem UTF-8-Text. 1 = gueltig, 0 = abgelehnt; dann steht in fehler
 * eine Meldung mit Zeilennummer und *k ist vollstaendig geleert. */
int sb_konfig_aus_text(const char *text, size_t laenge, sb_konfig *k, char *fehler, size_t fehler_n);

/* Liest eine Konfigurationsdatei. Abgelehnt werden zusaetzlich: Reparse Points (Symlink, Junction),
 * harte Links (Link-Anzahl > 1), Dateien ueber SB_KONFIG_MAX_BYTES, Ordner und Geraete. */
int sb_konfig_aus_datei(const wchar_t *pfad, sb_konfig *k, char *fehler, size_t fehler_n);

/* Pfadregeln: absoluter Laufwerkspfad X:\..., keine '/', keine leeren Segmente, kein '.' oder '..',
 * kein Segment mit Punkt oder Leerzeichen am Ende, keine Geraetenamen (CON, NUL, COM1 ...), keine
 * Zeichen < 0x20 oder <>:"|?*, kein abschliessendes '\', Laenge hoechstens SB_PFAD_MAX. */
int sb_pfad_gueltig(const wchar_t *pfad);
int sb_containername_gueltig(const wchar_t *name);
int sb_appcontainer_sid_gueltig(const wchar_t *sid);

/* Wie sb_konfig_aus_datei; liefert zusaetzlich den gelesenen Inhalt (malloc, *inhalt_n Bytes), damit
 * der Aufrufer genau diese Bytes hashen kann. Bei Ablehnung ist *inhalt NULL. */
int sb_konfig_aus_datei_inhalt(const wchar_t *pfad, sb_konfig *k, char *fehler, size_t fehler_n, char **inhalt,
                               size_t *inhalt_n);

/* 1 = Dateiname (letztes Segment) ist eine Shell, ein Skript-Host oder ein Programm, das beliebige
 * andere Programme startet (cmd, powershell, wscript, rundll32, python, env, ...). */
int sb_programm_verboten(const wchar_t *pfad);

/* 1 = innen ist gleich aussen oder liegt darin (ohne Gross-/Kleinschreibung, an Segmentgrenzen). */
int sb_pfad_in(const wchar_t *innen, const wchar_t *aussen);

/* Index des Allowlist-Eintrags oder -1. */
int sb_konfig_programm(const sb_konfig *k, const wchar_t *name);

/* Fuellt einen Auftrag mit den Obergrenzen der Konfiguration. */
void sb_konfig_auftrag(const sb_konfig *k, sb_auftrag *a, const wchar_t *ordner);

/* ADR-048: Pfad von cmd.exe im Systemordner von Windows, das einzige Startprogramm des Profils shell. 1 = bestimmt. */
int sb_shell_programm(wchar_t *aus, size_t n);

/* Fuellt einen Auftrag im Profil shell mit dessen Obergrenzen. programm: aus sb_shell_programm.
 * 1 = gefuellt, 0 = die Konfiguration hat kein Profil shell (dann ist der Auftrag leer). */
int sb_konfig_auftrag_shell(const sb_konfig *k, sb_auftrag *a, const wchar_t *programm, const wchar_t *ordner);

/* Prueft einen Auftrag gegen die Obergrenzen: 1 = zulaessig, 0 = abgelehnt (mit Meldung).
 * Verlangt: Programm und Ordner als gueltige Pfade, 1 <= Wert <= Obergrenze fuer Wandzeit, CPU,
 * Prozesse und Speicher, Umgebungsmodus 0 (Diagnosemodi nicht ueber den Broker). Im Profil shell gelten die
 * Obergrenzen des Abschnitts shell.*, und das Programm muss cmd.exe aus dem Systemordner sein. */
int sb_auftrag_pruefen(const sb_konfig *k, const sb_auftrag *a, char *fehler, size_t fehler_n);

#ifdef __cplusplus
}
#endif

#endif /* SB_KONFIG_H */
