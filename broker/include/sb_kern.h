/*
 * sb_kern.h - AK2a-Sandbox-Kern (AppContainer + Job Object, Windows).
 *
 * Herausgeloest aus dem Pruefprogramm sandbox_poc.c V5 (AK2a). Die Herkunft jeder Funktion und der
 * Hash des Originals stehen in broker/PROVENANCE.md. Paket 1 (M1) aendert das Verhalten nicht; es
 * ersetzt nur den globalen Zustand durch einen Kontext (B-1) und den statischen Umgebungspuffer
 * durch einen je Aufruf angelegten (B-2).
 *
 * Bewusst NICHT im Kern (bleiben Setup-Schritte ausserhalb des Brokers, B-9):
 *   - Anlegen und Entfernen des AppContainer-Profils
 *   - jede Aenderung an ACLs
 * Feste Werte (Pfade, Containername, erwartete SID) stehen nicht im Code, sondern kommen vom Aufrufer
 * (spaeter aus der lokalen Konfiguration auf E:, M2).
 */
#ifndef SB_KERN_H
#define SB_KERN_H

#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SB_AUSGABE_GRENZE   ((size_t)64 * 1024)        /* erfasste Ausgabe je Lauf (T10b) */
#define SB_MB               ((SIZE_T)1024 * 1024)
#define SB_EXIT_WANDZEIT    0xDEAD0001u                /* Exit-Code bei Abbruch durch Wandzeit */
#define SB_EXIT_AUFRAEUMEN  0xDEAD0002u                /* Exit-Code fuer Restprozesse am Ende */
#define SB_MAX_ARGUMENTE    24
#define SB_ZEILE_ZEICHEN    8192                       /* Befehlszeile, wie im PoC */
#define SB_UMGEBUNG_ZEICHEN 4096                       /* Umgebungsblock, wie im PoC */
#define SB_NAME_ZEICHEN     64                         /* AppContainer-Name, ohne Nullzeichen */

/* Protokollausgabe: eine Zeile ohne Zeilenende. Darf NULL sein (dann keine Ausgabe). */
typedef void (*sb_log_fn)(void *ziel, const char *zeile);

/* Zustand eines Kerns. Ersetzt die globalen Variablen g_sid, g_acordner, g_lokal, g_actemp des PoC. */
typedef struct {
    PSID sid;                                   /* abgeleitete AppContainer-SID, sb_kontext_frei gibt frei */
    wchar_t container_name[SB_NAME_ZEICHEN + 1];
    wchar_t toolchain[MAX_PATH];                /* Ordner der Toolchain; <toolchain>\bin kommt in PATH */
    wchar_t acordner[MAX_PATH];                 /* Profilordner des Containers (...\AC), leer = unbekannt */
    wchar_t lokal[MAX_PATH];                    /* LOCALAPPDATA-Basis (acordner ohne \Packages\<Name>\AC) */
    wchar_t actemp[MAX_PATH];                   /* TEMP/TMP im Container = acordner\Temp */
    sb_log_fn log;
    void *log_ziel;
} sb_kontext;

typedef struct {
    const wchar_t *programm;                    /* vollstaendiger Pfad der EXE */
    const wchar_t *argumente[SB_MAX_ARGUMENTE]; /* ohne Programmname, NULL-terminiert */
    const wchar_t *ordner;                      /* Arbeitsordner */
    DWORD wandzeit_ms;
    DWORD cpu_ms;                               /* 0 = keine CPU-Grenze (nur User-Zeit, B-4) */
    DWORD prozesse;                             /* aktive Prozesse im Job */
    SIZE_T speicher_prozess;
    SIZE_T speicher_job;
    int umgebung;                               /* 0 = Standard (V4); 1 und 3 nur fuer Diagnose */
} sb_auftrag;

typedef struct {
    int gestartet;
    DWORD startfehler;
    const char *startstelle;                    /* wo der Start scheiterte */
    DWORD exitcode;
    int wandzeit_ueberschritten;
    char *ausgabe;                              /* stdout+stderr, hoechstens SB_AUSGABE_GRENZE Bytes */
    size_t ausgabe_laenge;
    unsigned long long ausgabe_gesamt;
    int ausgabe_gekuerzt;
    unsigned long long cpu_100ns;               /* TotalUserTime, wie im PoC */
    unsigned long long kernel_100ns;            /* TotalKernelTime, nur gemeldet (Grundlage fuer SB-6) */
    DWORD prozesse_gesamt;
    DWORD prozesse_am_ende_aktiv;
} sb_ergebnis;

/* Kontext vorbereiten. 1 = in Ordnung, 0 = Name oder Toolchain-Pfad leer oder zu lang. */
int sb_kontext_init(sb_kontext *k, const wchar_t *container_name, const wchar_t *toolchain,
                    sb_log_fn log, void *log_ziel);
void sb_kontext_frei(sb_kontext *k);

/* Leitet die SID aus dem Containernamen ab (ohne Profil). Ist erwartete_sid nicht NULL, muss sie
 * gleich sein. 1 = abgeleitet (und gleich), 0 = Fehler oder Abweichung. */
int sb_sid_ableiten(sb_kontext *k, const wchar_t *erwartete_sid);

/* Nur lesend: 1 = Profil registriert (acordner gesetzt), 0 = nicht registriert, -1 = Fehler. */
int sb_profil_registriert(sb_kontext *k, HRESULT *hr_aus);

/* Leitet lokal und actemp aus acordner ab und prueft, dass <AC>\Temp existiert. Legt nichts an. */
int sb_umgebungswerte_ermitteln(sb_kontext *k);

/* Umgebungsblock (UTF-16, sortiert, doppelt nullterminiert). n in Zeichen. 1 = in Ordnung. */
int sb_umgebung_bauen(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *ordner, int modus);

/* Haengt ein Argument an eine Befehlszeile an (Regeln des PoC, Haertung folgt in M3, B-3). */
int sb_arg_an(wchar_t *zeile, size_t n, const wchar_t *arg);

/* Job Object mit allen Grenzen des Auftrags. NULL bei Fehler (GetLastError). */
HANDLE sb_job_erzeugen(const sb_auftrag *a);

/* Grundwerte des PoC: 120 s Wandzeit, 60 s CPU, 8 Prozesse, 512 MB je Prozess, 1 GB je Job. */
void sb_auftrag_grundwerte(sb_auftrag *a, const wchar_t *ordner);

/* Fuehrt einen Auftrag vollstaendig aus: Job, Pipe, Start, Warten, Aufraeumen, Abrechnung. */
void sb_ausfuehren(const sb_kontext *k, const sb_auftrag *a, sb_ergebnis *e);
void sb_ergebnis_frei(sb_ergebnis *e);

/* 1 = Prozess laeuft erhoeht (oder unbekannt: sicherer Abbruch), 0 = nicht erhoeht. */
int sb_ist_erhoeht(void);

#ifdef __cplusplus
}
#endif

#endif /* SB_KERN_H */
