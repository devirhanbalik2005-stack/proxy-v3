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
#define SB_EXIT_ABBRUCH     0xDEAD0003u                /* Exit-Code bei Abbruch durch den Aufrufer */
#define SB_EXIT_FEHLER      0xDEAD0004u                /* Exit-Code bei Fehler im Warten des Kerns */
#define SB_EXIT_PLATTE      0xDEAD0005u                /* Exit-Code bei Ueberschreiten der Plattengrenze (SB-5) */
#define SB_EXIT_CPUZEIT     0xDEAD0006u                /* Exit-Code bei User+Kernel-Zeit ueber der Grenze (SB-6) */
#define SB_CPU_RATE         5000u                      /* E-6: harte CPU-Obergrenze 50 % (1/100 Prozent) */
#define SB_PLATTE_TAKT_MS   250u                       /* SB-5: Abfrage der Belegung */
#define SB_MAX_ARGUMENTE    129                        /* AP 4: 128 Argumente + NULL (GCC-Einzelschritte) */
#define SB_ZEILE_ZEICHEN    32767                      /* Befehlszeile: Grenze von CreateProcessW (AP 4) */
#define SB_UMGEBUNG_ZEICHEN 4096                       /* Umgebungsblock, wie im PoC */
#define SB_NAME_ZEICHEN     64                         /* AppContainer-Name, ohne Nullzeichen */
#define SB_CARGO_WERT_ZEICHEN 128                      /* T-1b: CARGO_PKG_VERSION, CARGO_MANIFEST_DIR */

#define SB_AUSGABE_MAX_SHELL ((size_t)1024 * 1024)     /* ADR-048: Obergrenze der Ausgabe im Profil shell */

/* ADR-048: Profil eines Laufs. 0 ist das strenge Profil; jeder andere unbekannte Wert wird abgelehnt. */
typedef enum {
    SB_PROFIL_NACHWEIS = 0,       /* Kindprozesse gesperrt (ADR-012), Allowlist, Einzelschritte */
    SB_PROFIL_SHELL = 1           /* Kindprozesse erlaubt; Startprogramm nur cmd.exe aus dem Systemordner */
} sb_profil;

/* Worauf das Warten endet (Paket 2). Beide Modi beenden am Ende ALLE Prozesse des Jobs. */
typedef enum {
    SB_WARTEN_HAUPTPROZESS = 0,   /* wie im PoC: Ende des Hauptprozesses, Restprozesse werden beendet */
    SB_WARTEN_JOB = 1             /* bis kein Prozess im Job mehr laeuft (B-5) */
} sb_warten;

/* Warum ein Lauf endete. */
typedef enum {
    SB_ENDE_UNBEKANNT = 0,        /* nicht gestartet */
    SB_ENDE_NORMAL,               /* Hauptprozess bzw. Job von selbst beendet */
    SB_ENDE_WANDZEIT,             /* Wandzeit abgelaufen, Job beendet (SB_EXIT_WANDZEIT) */
    SB_ENDE_CPUZEIT,              /* CPU-Grenze: JOB_TIME (User-Zeit) oder User+Kernel >= Grenze (SB-6) */
    SB_ENDE_ABBRUCH,              /* sb_lauf_abbrechen, Job beendet (SB_EXIT_ABBRUCH) */
    SB_ENDE_FEHLER,               /* Fehler beim Warten, Job beendet (SB_EXIT_FEHLER) */
    SB_ENDE_PLATTE                /* Plattengrenze ueberschritten, Job beendet (SB_EXIT_PLATTE, SB-5) */
} sb_ende;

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
    sb_warten warten;                           /* 0 = wie im PoC */
    /* S-1 (ADR-012): 0 = Kindprozesse gesperrt (CHILD_PROCESS_RESTRICTED, ohne Konsole). 1 nur fuer
     * test_appcontainer (Gegenproben K6a/K7/K8 der Job-Grenzen). Der Broker setzt das Feld nie; es ist
     * weder ueber das Protokoll noch ueber die Konfiguration erreichbar. */
    int kinder_erlaubt_nur_test;
    /* SB-5: Grenze fuer die Belegung von Arbeitsordner + <AC>\Temp in Bytes; 0 = keine (nur Tests). */
    unsigned long long platte;
    /* T-1b (ADR-046): CARGO_PKG_VERSION und CARGO_MANIFEST_DIR fuer rustc. Beide gesetzt oder beide NULL
     * (dann bleibt der Umgebungsblock wie bisher). Regeln: sb_umgebung_bauen_rust. */
    const wchar_t *cargo_pkg_version;
    const wchar_t *cargo_manifest_dir;
    /* ADR-048: nur sb_konfig_auftrag_shell setzt SB_PROFIL_SHELL. */
    sb_profil profil;
    const wchar_t *shell_pfade;                 /* nur shell: Ordner fuer PATH, mit ';' getrennt */
    size_t ausgabe_grenze;                      /* 0 = SB_AUSGABE_GRENZE; mehr nur im Profil shell */
    const wchar_t *platte_auch;                 /* nur shell: weiterer Ordner, der zur Plattengrenze zaehlt */
    /* nur shell: Kennung der Arbeitskopie als einzige Faehigkeit des Containers (S-1-15-3-1024-<8 Werte>); NULL = keine.
     * Windows verbindet damit kein Recht: sie oeffnet nur Ordner, deren DACL genau diese SID nennt. */
    PSID faehigkeit;
} sb_auftrag;

typedef struct {
    int gestartet;
    DWORD startfehler;
    const char *startstelle;                    /* wo der Start scheiterte */
    DWORD exitcode;
    int wandzeit_ueberschritten;
    char *ausgabe;                              /* stdout+stderr, hoechstens ausgabe_grenze Bytes */
    size_t ausgabe_laenge;
    unsigned long long ausgabe_gesamt;
    int ausgabe_gekuerzt;
    unsigned long long cpu_100ns;               /* TotalUserTime, wie im PoC */
    unsigned long long kernel_100ns;            /* TotalKernelTime, nur gemeldet (Grundlage fuer SB-6) */
    DWORD prozesse_gesamt;
    DWORD prozesse_am_ende_aktiv;
    /* Paket 2: Auswertung ueber den Job-Completion-Port */
    sb_ende ende;
    int cpu_grenze_erreicht;                    /* Meldung END_OF_JOB_TIME oder User-Zeit >= Grenze */
    int prozess_grenze_erreicht;                /* Meldung ACTIVE_PROCESS_LIMIT */
    int speicher_grenze_erreicht;               /* Meldung PROCESS_MEMORY_LIMIT oder JOB_MEMORY_LIMIT */
    DWORD abnormale_enden;                      /* Meldungen ABNORMAL_EXIT_PROCESS */
    int restprozesse_beendet;                   /* Hauptprozess endete, andere liefen noch */
    int alle_beendet;                           /* am Ende lief kein Prozess des Jobs mehr */
    DWORD wartefehler;                          /* Windows-Fehler beim Warten, 0 = keiner */
    int platte_grenze_erreicht;                 /* SB-5 */
    unsigned long long platte_max;              /* hoechste gemessene Belegung in Bytes (SB-5) */
} sb_ergebnis;

/* Ein laufender Auftrag. Undurchsichtig; nur ueber die sb_lauf_*-Funktionen verwenden. */
typedef struct sb_lauf sb_lauf;

/* SB-5: Summe der Dateigroessen unter ordner (ohne ordner selbst). Reparse Points werden nicht
 * verfolgt (zaehlen 0). 1 = gemessen; 0 = zu tief (> 64 Ebenen) oder Pfad zu lang. */
int sb_belegung(const wchar_t *ordner, unsigned long long *summe);

/* SB-4/SB-7: Loescht den Inhalt von ordner (und ordner selbst, wenn selbst = 1), ohne je einem Reparse
 * Point zu folgen: Junctions, Symlinks und Mount Points werden als Eintrag geloescht, ihr Ziel bleibt
 * unberuehrt; harte Links verlieren nur diesen Namen; alternative Datenstroeme gehen mit der Datei.
 * Schreibgeschuetzte Eintraege werden trotzdem geloescht. ausser (darf NULL sein): ein direkter Eintrag
 * von ordner, der bleibt. Ist ordner eine Datei, wird sie mit selbst = 1
 * geloescht. Ordner unterhalb von 64 Ebenen werden dafuer nach oben verschoben. Voraussetzung: kein Prozess des Containers laeuft mehr (keine Wettlaeufe).
 * 1 = alles entfernt; 0 = Rest geblieben (fehler beschreibt den ersten). */
int sb_baum_leeren(const wchar_t *ordner, const wchar_t *ausser, int selbst, char *fehler, size_t fehler_n);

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

/* T-1b (ADR-046): Block von Modus 0, davor CARGO_MANIFEST_DIR und CARGO_PKG_VERSION. Die Namen stehen fest
 * im Code. Werte: 1..128 Zeichen [A-Za-z0-9._+/-], ohne "..", nicht mit '/' am Anfang; sonst 0. */
int sb_umgebung_bauen_rust(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *cargo_pkg_version,
                           const wchar_t *cargo_manifest_dir);

/* ADR-048: Block von Modus 0, aber PATH=<pfade>;<System32>;<Windows>, ohne die Toolchain der Einzelschritte. */
int sb_umgebung_bauen_shell(const sb_kontext *k, wchar_t *block, size_t n, const wchar_t *pfade);

/* Haengt ein Argument so an eine Befehlszeile an, dass CommandLineToArgvW und die C-Laufzeit es
 * unveraendert zuruecklesen (Paket 2, B-3). Leere Argumente und Argumente mit Leerzeichen, Tab,
 * Zeilenumbruch oder '"' werden in Anfuehrungszeichen gesetzt; Backslashes vor '"' und am Ende werden
 * verdoppelt. 1 = angehaengt; 0 = kein Platz, dann ist die Zeile unveraendert.
 * ACHTUNG: cmd.exe wertet & | < > ^ % und ! selbst aus; diese Regeln schuetzen davor NICHT. */
int sb_arg_an(wchar_t *zeile, size_t n, const wchar_t *arg);

/* Programmpfad als erstes Element: argv[0] kennt keine Escape-Regeln. Abgelehnt werden '"' und
 * leere Pfade; mit Leerzeichen oder Tab wird er in Anfuehrungszeichen gesetzt. */
int sb_programm_an(wchar_t *zeile, size_t n, const wchar_t *programm);

/* Job Object mit allen Grenzen des Auftrags. NULL bei Fehler (GetLastError). */
HANDLE sb_job_erzeugen(const sb_auftrag *a);

/* Grundwerte des PoC: 120 s Wandzeit, 60 s CPU, 8 Prozesse, 512 MB je Prozess, 1 GB je Job. */
void sb_auftrag_grundwerte(sb_auftrag *a, const wchar_t *ordner);

/* 1 = sid hat die Form S-1-15-3-1024-<8 Werte>, die der Broker fuer Arbeitskopien bildet. Damit ist jede Faehigkeit
 * ausgeschlossen, an die Windows Rechte bindet und die eine kurze SID hat (S-1-15-3-1 ff., z. B. Netz). */
int sb_faehigkeit_gueltig(PSID sid);

/* Startet einen Auftrag. 1 = gestartet (*lauf gesetzt), 0 = Start gescheitert (Angaben in *e, *lauf
 * NULL). *e muss bis sb_lauf_warten dasselbe Objekt bleiben (die Ausgabe wird dorthin geschrieben). */
int sb_lauf_starten(const sb_kontext *k, const sb_auftrag *a, sb_lauf **lauf, sb_ergebnis *e);

/* Wartet ueber den Job-Completion-Port bis zum Ende (Wandzeit, CPU, Abbruch, Fehler), beendet alle
 * Prozesse des Jobs und fuellt *e. Die Meldungen des Ports sind laut Windows nicht garantiert; jede
 * Entscheidung wird deshalb zusaetzlich alle 250 ms ueber Prozess-Handle und Job-Abrechnung geprueft. */
void sb_lauf_warten(sb_lauf *lauf, sb_ergebnis *e);

/* Bricht einen Lauf ab. Darf aus einem anderen Thread aufgerufen werden, solange sb_lauf_frei noch
 * nicht aufgerufen wurde. 1 = Abbruch gemeldet. */
int sb_lauf_abbrechen(sb_lauf *lauf);
void sb_lauf_frei(sb_lauf *lauf);

/* Fuehrt einen Auftrag vollstaendig aus: starten, warten, freigeben. */
void sb_ausfuehren(const sb_kontext *k, const sb_auftrag *a, sb_ergebnis *e);
void sb_ergebnis_frei(sb_ergebnis *e);

/* 1 = Prozess laeuft erhoeht (oder unbekannt: sicherer Abbruch), 0 = nicht erhoeht. */
int sb_ist_erhoeht(void);

#ifdef __cplusplus
}
#endif

#endif /* SB_KERN_H */
