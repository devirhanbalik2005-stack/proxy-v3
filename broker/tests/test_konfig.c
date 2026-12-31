/*
 * test_konfig.c - Unit-Tests fuer Konfiguration, Pfadregeln und Auftragspruefung (AP 3, Paket 2;
 * Paket 3: zustand_basis und Allowlist programm.<name>, PE-5/PE-6).
 * Keine AppContainer-Profile, keine ACL-Aenderungen. Die Dateitests schreiben nur in einen eigenen
 * Unterordner von %TEMP% und loeschen ihn am Ende.
 */
#include "sb_konfig.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                         \
    do {                                                                                    \
        ++g_geprueft;                                                                       \
        if (!(bed)) {                                                                       \
            ++g_fehler;                                                                     \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                \
        }                                                                                   \
    } while (0)

/* Eine gueltige Konfiguration; die Platzhalter-SID hat die Form einer AppContainer-SID. */
static const char *const ZEILEN[] = {
    "version = 1",
    "container_name = proxy.sandbox.test",
    "erwartete_sid = S-1-15-2-1-2-3-4-5-6-7",
    "toolchain = E:\\werkzeuge\\gcc",
    "arbeit_basis = E:\\sandbox\\arbeit",
    "wandzeit_ms = 120000",
    "cpu_ms = 60000",
    "prozesse = 8",
    "speicher_prozess_mb = 512",
    "speicher_job_mb = 1024",
    "platte_mb = 1024",
    "zustand_basis = E:\\sandbox\\zustand",
    "programm.hallo = E:\\werkzeuge\\gcc\\bin\\hallo.exe",
};
#define ANZAHL_ZEILEN ((int)(sizeof ZEILEN / sizeof ZEILEN[0]))

/* Baut den Text; Zeile ersetzen (ersetze >= 0) oder weglassen (ersatz == NULL), dazu eine Zusatzzeile. */
static int text_bauen(char *ziel, size_t n, int ersetze, const char *ersatz, const char *zusatz)
{
    size_t pos = 0;
    int i, r;
    ziel[0] = '\0';
    for (i = 0; i < ANZAHL_ZEILEN; ++i) {
        const char *z = (i == ersetze) ? ersatz : ZEILEN[i];
        if (z == NULL) {
            continue;
        }
        r = snprintf(ziel + pos, n - pos, "%s\n", z);
        if (r < 0 || (size_t)r >= n - pos) {
            return 0;
        }
        pos += (size_t)r;
    }
    if (zusatz != NULL) {
        r = snprintf(ziel + pos, n - pos, "%s\n", zusatz);
        if (r < 0 || (size_t)r >= n - pos) {
            return 0;
        }
    }
    return 1;
}

static int laden(int ersetze, const char *ersatz, const char *zusatz, sb_konfig *k)
{
    char text[4096], fehler[256];
    if (!text_bauen(text, sizeof text, ersetze, ersatz, zusatz)) {
        return -1;
    }
    return sb_konfig_aus_text(text, strlen(text), k, fehler, sizeof fehler);
}

static int ist_leer(const sb_konfig *k)
{
    sb_konfig leer;
    memset(&leer, 0, sizeof leer);
    return memcmp(k, &leer, sizeof leer) == 0;
}

static void test_gueltig(void)
{
    sb_konfig k;
    char text[4096], fehler[256];
    PRUEFE(laden(-1, NULL, NULL, &k) == 1);
    PRUEFE(wcscmp(k.container_name, L"proxy.sandbox.test") == 0);
    PRUEFE(wcscmp(k.erwartete_sid, L"S-1-15-2-1-2-3-4-5-6-7") == 0);
    PRUEFE(wcscmp(k.toolchain, L"E:\\werkzeuge\\gcc") == 0);
    PRUEFE(wcscmp(k.arbeit_basis, L"E:\\sandbox\\arbeit") == 0);
    PRUEFE(k.wandzeit_ms == 120000 && k.cpu_ms == 60000 && k.prozesse == 8);
    PRUEFE(k.speicher_prozess == 512 * SB_MB && k.speicher_job == 1024 * SB_MB);
    PRUEFE(wcscmp(k.zustand_basis, L"E:\\sandbox\\zustand") == 0);
    PRUEFE(k.programme_n == 1 && wcscmp(k.programm_name[0], L"hallo") == 0 &&
           wcscmp(k.programm_pfad[0], L"E:\\werkzeuge\\gcc\\bin\\hallo.exe") == 0);
    PRUEFE(sb_konfig_programm(&k, L"hallo") == 0 && sb_konfig_programm(&k, L"Hallo") == -1);
    /* mehrere Programme, Reihenfolge bleibt */
    PRUEFE(laden(-1, NULL, "programm.gcc_15-2 = E:\\werkzeuge\\gcc\\bin\\gcc.EXE", &k) == 1);
    PRUEFE(k.programme_n == 2 && wcscmp(k.programm_name[1], L"gcc_15-2") == 0);

    /* Kommentare, Leerzeilen, CRLF, BOM, Leerraum um '=' und Nicht-ASCII im Pfad */
    PRUEFE(laden(-1, NULL, "# Kommentar", &k) == 1);
    PRUEFE(laden(-1, NULL, "   ", &k) == 1);
    PRUEFE(laden(3, "toolchain\t=\t E:\\werkzeuge\\gcc  ", NULL, &k) == 1);
    PRUEFE(laden(3, "toolchain = E:\\Werkzeuge\\\xC3\xBC", NULL, &k) == 1);
    PRUEFE(wcscmp(k.toolchain, L"E:\\Werkzeuge\\\u00fc") == 0);
    snprintf(text, sizeof text,
             "\xEF\xBB\xBFversion = 1\r\ncontainer_name = a\r\nerwartete_sid = S-1-15-2-1-2-3-4-5-6-7\r\n"
             "toolchain = E:\\t\r\narbeit_basis = E:\\a\r\nwandzeit_ms = 1000\r\ncpu_ms = 1000\r\n"
             "prozesse = 1\r\nspeicher_prozess_mb = 16\r\nspeicher_job_mb = 16\r\nplatte_mb = 16\r\nzustand_basis = E:\\z\r\n"
             "programm.x = E:\\t\\x.exe");
    PRUEFE(sb_konfig_aus_text(text, strlen(text), &k, fehler, sizeof fehler) == 1);
}

static void test_abgelehnt(void)
{
    static const struct {
        int zeile;
        const char *ersatz;
        const char *zusatz;
    } faelle[] = {
        {0, NULL, NULL},                                          /* version fehlt */
        {0, "version = 2", NULL},
        {0, "version = 01", NULL},
        {1, NULL, NULL},                                          /* Schluessel fehlt */
        {1, "container_name = Proxy.Sandbox", NULL},              /* Grossbuchstaben */
        {1, "container_name = .proxy", NULL},
        {1, "container_name = proxy sandbox", NULL},
        {1, "container_name = ", NULL},                           /* Wert fehlt */
        {1, "container_name = aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", NULL},
        {2, "erwartete_sid = S-1-5-21-1-2-3-4", NULL},            /* keine AppContainer-SID */
        {2, "erwartete_sid = S-1-15-2-1-2-3-4-5-6", NULL},        /* 6 statt 7 Gruppen */
        {2, "erwartete_sid = S-1-15-2-1-2-3-4-5-6-4294967296", NULL},
        {2, "erwartete_sid = S-1-15-2-1-2-3-4-5-6-07", NULL},
        {2, "erwartete_sid = S-1-15-2-1-2-3-4-5-6-7-", NULL},
        {3, "toolchain = werkzeuge\\gcc", NULL},                  /* relativ */
        {3, "toolchain = \\\\server\\freigabe\\gcc", NULL},       /* UNC */
        {3, "toolchain = \\\\?\\E:\\gcc", NULL},                  /* Geraetepfad */
        {3, "toolchain = E:\\a\\..\\b", NULL},
        {3, "toolchain = E:\\a\\.\\b", NULL},
        {3, "toolchain = E:\\a\\\\b", NULL},                      /* leeres Segment */
        {3, "toolchain = E:\\a\\", NULL},
        {3, "toolchain = E:/a/b", NULL},
        {3, "toolchain = E:\\a\\b.", NULL},
        {3, "toolchain = E:\\a\\b \\c", NULL},                   /* Segment endet mit Leerzeichen */
        {3, "toolchain = E:\\a\\NUL", NULL},
        {3, "toolchain = E:\\a\\com1.txt", NULL},
        {3, "toolchain = E:\\a\\datei:strom", NULL},              /* Datenstrom */
        {3, "toolchain = E:\\a\\b*c", NULL},
        {3, "toolchain = E:\\", NULL},                            /* Laufwerkswurzel */
        {4, "arbeit_basis = 1:\\a", NULL},
        {5, "wandzeit_ms = 999", NULL},
        {5, "wandzeit_ms = 3600001", NULL},
        {5, "wandzeit_ms = -1", NULL},
        {5, "wandzeit_ms = +5000", NULL},
        {5, "wandzeit_ms = 0x1000", NULL},
        {5, "wandzeit_ms = 5000ms", NULL},
        {5, "wandzeit_ms = 99999999999", NULL},
        {5, "wandzeit_ms = 5 000", NULL},
        {6, "cpu_ms = 0", NULL},
        {7, "prozesse = 0", NULL},
        {7, "prozesse = 65", NULL},
        {8, "speicher_prozess_mb = 15", NULL},
        {9, "speicher_job_mb = 256", NULL},                       /* kleiner als je Prozess */
        {-1, NULL, "prozesse = 4"},                               /* doppelt */
        {-1, NULL, "unbekannt = 1"},
        {-1, NULL, "Version = 1"},                                /* Gross/klein zaehlt */
        {-1, NULL, "ohne gleichheitszeichen"},
        {-1, NULL, "netz = an"},
        /* Paket 3: zustand_basis (PE-5) */
        {10, NULL, NULL},                                         /* fehlt */
        {10, "zustand_basis = zustand", NULL},                    /* relativ */
        {10, "zustand_basis = E:\\sandbox\\arbeit", NULL},        /* gleich arbeit_basis */
        {10, "zustand_basis = E:\\sandbox\\arbeit\\z", NULL},     /* in arbeit_basis */
        {10, "zustand_basis = E:\\SANDBOX", NULL},                /* enthaelt arbeit_basis */
        /* Paket 3: Allowlist (PE-6) */
        {11, NULL, NULL},                                         /* kein Programm */
        {11, "programm.hallo = hallo.exe", NULL},                 /* relativ */
        {11, "programm.hallo = .\\hallo.exe", NULL},
        {11, "programm.hallo = E:\\w\\..\\hallo.exe", NULL},
        {11, "programm.hallo = E:\\w\\hallo", NULL},              /* keine .exe */
        {11, "programm.hallo = E:\\w\\hallo.bat", NULL},
        {11, "programm.hallo = E:\\w\\hallo.cmd", NULL},
        {11, "programm.hallo = E:\\w\\hallo.exe:strom", NULL},
        {11, "programm.hallo = \"E:\\w\\hallo.exe\"", NULL},
        {11, "programm.hallo = E:\\w\\hallo.exe -x", NULL},
        {11, "programm.hallo = \\\\server\\s\\hallo.exe", NULL},
        {11, "programm.cmd = C:\\Windows\\System32\\cmd.exe", NULL},
        {11, "programm.ps = C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\PowerShell.exe", NULL},
        {11, "programm.py = E:\\python\\python.exe", NULL},
        {11, "programm.r = C:\\Windows\\System32\\rundll32.exe", NULL},
        {11, "programm.b = E:\\msys\\usr\\bin\\bash.exe", NULL},
        {11, "programm.e = E:\\msys\\usr\\bin\\env.exe", NULL},
        {11, "programm.hallo = E:\\sandbox\\arbeit\\hallo.exe", NULL},  /* in arbeit_basis */
        {11, "programm.hallo = E:\\sandbox\\zustand\\h.exe", NULL},     /* in zustand_basis */
        {11, "programm.Hallo = E:\\w\\hallo.exe", NULL},          /* Grossbuchstaben im Namen */
        {11, "programm.hal lo = E:\\w\\hallo.exe", NULL},
        {11, "programm. = E:\\w\\hallo.exe", NULL},
        {11, "programm.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa = E:\\w\\h.exe", NULL},   /* 33 Zeichen */
        {11, "programm.hallo = ", NULL},
        {11, "programm = E:\\w\\hallo.exe", NULL},
        {-1, NULL, "programm.hallo = E:\\w\\anderes.exe"},          /* Name doppelt */
    };
    size_t i;
    sb_konfig k;
    for (i = 0; i < sizeof faelle / sizeof faelle[0]; ++i) {
        int r = laden(faelle[i].zeile, faelle[i].ersatz, faelle[i].zusatz, &k);
        if (!(r == 0 && ist_leer(&k))) {
            fprintf(stderr, "  Fall %u wurde nicht abgelehnt\n", (unsigned)i);
        }
        PRUEFE(r == 0 && ist_leer(&k));
    }
}

static void test_abgelehnt_roh(void)
{
    sb_konfig k;
    char fehler[256], text[4096], *gross;
    size_t i;
    /* Nullbyte, ungueltiges UTF-8, einzelnes CR, leer, zu lange Zeile, zu gross */
    PRUEFE(text_bauen(text, sizeof text, -1, NULL, NULL));
    PRUEFE(sb_konfig_aus_text(text, strlen(text) + 1, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_text("version = 1\n\xC3\x28\n", 15, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_text("version = 1\rprozesse = 1\n", 26, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_text("", 0, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_text("\xEF\xBB\xBF", 3, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_text(NULL, 5, &k, fehler, sizeof fehler) == 0);
    gross = (char *)malloc(SB_KONFIG_MAX_BYTES + 2);
    PRUEFE(gross != NULL);
    if (gross != NULL) {
        for (i = 0; i < 2000; ++i) {
            gross[i] = '#';
        }
        gross[2000] = '\n';
        PRUEFE(sb_konfig_aus_text(gross, 2001, &k, fehler, sizeof fehler) == 0);   /* Zeile zu lang */
        for (i = 0; i < SB_KONFIG_MAX_BYTES + 1; ++i) {
            gross[i] = (i % 80 == 79) ? '\n' : '#';
        }
        PRUEFE(sb_konfig_aus_text(gross, SB_KONFIG_MAX_BYTES + 1, &k, fehler, sizeof fehler) == 0);
        free(gross);
    }
    /* Meldung nennt die Zeile */
    PRUEFE(laden(5, "wandzeit_ms = 1", NULL, &k) == 0);
    {
        char t[4096];
        PRUEFE(text_bauen(t, sizeof t, 5, "wandzeit_ms = 1", NULL));
        PRUEFE(sb_konfig_aus_text(t, strlen(t), &k, fehler, sizeof fehler) == 0);
        PRUEFE(strstr(fehler, "Zeile 6") != NULL);
    }
}

static void test_allowlist(void)
{
    char text[8192], zeile[128];
    size_t pos;
    int i;
    sb_konfig k;
    char fehler[256];
    /* 16 Programme erlaubt, 17 nicht */
    PRUEFE(text_bauen(text, sizeof text, -1, NULL, NULL));
    pos = strlen(text);
    for (i = 1; i < 16; ++i) {
        snprintf(zeile, sizeof zeile, "programm.p%d = E:\\w\\p%d.exe\n", i, i);
        memcpy(text + pos, zeile, strlen(zeile) + 1);
        pos += strlen(zeile);
    }
    PRUEFE(sb_konfig_aus_text(text, strlen(text), &k, fehler, sizeof fehler) == 1 && k.programme_n == 16);
    strcpy(text + pos, "programm.p16 = E:\\w\\p16.exe\n");
    PRUEFE(sb_konfig_aus_text(text, strlen(text), &k, fehler, sizeof fehler) == 0 && ist_leer(&k));
    /* Hilfsfunktionen */
    PRUEFE(sb_programm_verboten(L"C:\\Windows\\System32\\CMD.EXE") == 1);
    PRUEFE(sb_programm_verboten(L"E:\\gcc\\bin\\gcc.exe") == 0);
    PRUEFE(sb_programm_verboten(L"E:\\cmd.exe\\gcc.exe") == 0);
    PRUEFE(sb_pfad_in(L"E:\\a\\b", L"E:\\a") == 1);
    PRUEFE(sb_pfad_in(L"E:\\A\\B", L"e:\\a") == 1);
    PRUEFE(sb_pfad_in(L"E:\\a", L"E:\\a") == 1);
    PRUEFE(sb_pfad_in(L"E:\\ab", L"E:\\a") == 0);
    PRUEFE(sb_pfad_in(L"E:\\a", L"E:\\a\\b") == 0);
}

static void test_auftrag(void)
{
    sb_konfig k;
    sb_auftrag a;
    char fehler[256];
    PRUEFE(laden(-1, NULL, NULL, &k) == 1);
    sb_konfig_auftrag(&k, &a, L"E:\\sandbox\\arbeit\\lauf_1");
    a.programm = L"E:\\werkzeuge\\gcc\\bin\\gcc.exe";
    a.argumente[0] = L"-v";
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 1);
    PRUEFE(a.wandzeit_ms == k.wandzeit_ms && a.cpu_ms == k.cpu_ms && a.prozesse == k.prozesse);
    PRUEFE(a.kinder_erlaubt_nur_test == 0);         /* ADR-012: Kinder gesperrt */
    a.kinder_erlaubt_nur_test = 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.kinder_erlaubt_nur_test = 0;

    a.wandzeit_ms = k.wandzeit_ms + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.wandzeit_ms = 0;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.wandzeit_ms = 1000;
    a.cpu_ms = 0;                                   /* "keine CPU-Grenze" gibt es ueber den Broker nicht */
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.cpu_ms = k.cpu_ms + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.cpu_ms = 1000;
    a.prozesse = k.prozesse + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.prozesse = 1;
    a.speicher_prozess = k.speicher_prozess + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.speicher_prozess = 64 * SB_MB;
    a.speicher_job = 32 * SB_MB;                    /* Job kleiner als Prozess */
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.speicher_job = 64 * SB_MB;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 1);
    a.umgebung = 1;                                 /* Diagnosemodus */
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.umgebung = 0;
    a.warten = (sb_warten)7;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.warten = SB_WARTEN_JOB;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 1);
    a.programm = L"gcc.exe";                        /* relativ */
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
    a.programm = L"E:\\werkzeuge\\gcc\\bin\\gcc.exe";
    a.ordner = NULL;
    PRUEFE(sb_auftrag_pruefen(&k, &a, fehler, sizeof fehler) == 0);
}

/* ADR-048: Abschnitt shell.* */
static const char *const SHELL_ZEILEN[] = {
    "shell.kopie_basis = E:\\sandbox\\kopien",
    "shell.pfade = E:\\werkzeuge\\cmake\\bin;E:\\werkzeuge\\gcc\\bin",
    "shell.wandzeit_ms = 600000",
    "shell.cpu_ms = 1200000",
    "shell.prozesse = 256",
    "shell.speicher_prozess_mb = 2048",
    "shell.speicher_job_mb = 4096",
    "shell.platte_mb = 2048",
    "shell.ausgabe_kb = 1024",
};
#define ANZAHL_SHELL ((int)(sizeof SHELL_ZEILEN / sizeof SHELL_ZEILEN[0]))

static int shell_laden(int ersetze, const char *ersatz, sb_konfig *k, char *fehler, size_t fn)
{
    char zusatz[2048], text[4096];
    size_t pos = 0;
    int i;
    zusatz[0] = '\0';
    for (i = 0; i < ANZAHL_SHELL; ++i) {
        const char *z = i == ersetze ? ersatz : SHELL_ZEILEN[i];
        int r;
        if (z == NULL) {
            continue;
        }
        r = snprintf(zusatz + pos, sizeof zusatz - pos, "%s\n", z);
        if (r < 0 || (size_t)r >= sizeof zusatz - pos) {
            return -1;
        }
        pos += (size_t)r;
    }
    if (!text_bauen(text, sizeof text, -1, NULL, zusatz)) {
        return -1;
    }
    return sb_konfig_aus_text(text, strlen(text), k, fehler, fn);
}

static void test_shell(void)
{
    static const struct {
        int zeile;
        const char *wert;
    } schlecht[] = {
        {0, "shell.kopie_basis = kopien"},
        {0, "shell.kopie_basis = E:\\sandbox"},                       /* enthaelt arbeit_basis */
        {0, "shell.kopie_basis = E:\\sandbox\\arbeit\\kopien"},
        {0, "shell.kopie_basis = e:\\SANDBOX\\Zustand"},
        {0, "shell.kopie_basis = E:\\werkzeuge\\gcc\\kopien"},        /* Toolchain */
        {0, "shell.kopie_basis = E:\\werkzeuge\\cmake"},              /* enthaelt einen Ordner fuer PATH */
        {1, "shell.pfade = "},
        {1, "shell.pfade = E:\\a;"},
        {1, "shell.pfade = ;E:\\a"},
        {1, "shell.pfade = E:\\a;;E:\\b"},
        {1, "shell.pfade = E:\\a; E:\\b"},
        {1, "shell.pfade = relativ"},
        {1, "shell.pfade = E:\\sandbox\\arbeit\\bin"},
        {1, "shell.pfade = E:\\sandbox\\kopien"},
        {1, "shell.pfade = E:\\a;E:\\sandbox\\zustand"},
        {1, "shell.pfade = E:\\1;E:\\2;E:\\3;E:\\4;E:\\5;E:\\6;E:\\7;E:\\8;E:\\9"},
        {2, "shell.wandzeit_ms = 999"},
        {2, "shell.wandzeit_ms = 3600001"},
        {3, "shell.cpu_ms = 0"},
        {4, "shell.prozesse = 1"},
        {4, "shell.prozesse = 257"},
        {5, "shell.speicher_prozess_mb = 15"},
        {6, "shell.speicher_job_mb = 1024"},                          /* kleiner als je Prozess */
        {7, "shell.platte_mb = 15"},
        {8, "shell.ausgabe_kb = 15"},
        {8, "shell.ausgabe_kb = 1025"},
        {8, "shell.ausgabe_kb = 64\nshell.ausgabe_kb = 64"},
        {8, "shell.ausgabe_kb = 64\nshell.cmd = E:\\x\\cmd.exe"},     /* Startprogramm ist nicht einstellbar */
    };
    sb_konfig k, ohne;
    sb_auftrag a;
    char f[256];
    wchar_t cmd[MAX_PATH];
    size_t i;
    int j;
    /* ohne Abschnitt: gueltig und keine Shell */
    PRUEFE(laden(-1, NULL, NULL, &ohne) == 1 && ohne.shell.vorhanden == 0);
    PRUEFE(shell_laden(-1, NULL, &k, f, sizeof f) == 1);
    PRUEFE(k.shell.vorhanden == 1 && wcscmp(k.shell.kopie_basis, L"E:\\sandbox\\kopien") == 0 &&
           wcscmp(k.shell.pfade, L"E:\\werkzeuge\\cmake\\bin;E:\\werkzeuge\\gcc\\bin") == 0);
    PRUEFE(k.shell.wandzeit_ms == 600000 && k.shell.cpu_ms == 1200000 && k.shell.prozesse == 256 &&
           k.shell.speicher_prozess == 2048 * SB_MB && k.shell.speicher_job == 4096 * SB_MB &&
           k.shell.platte == 2048ULL * 1024 * 1024 && k.shell.ausgabe == 1024 * 1024);
    /* die Grenzen des Profils nachweis bleiben */
    PRUEFE(k.wandzeit_ms == 120000 && k.prozesse == 8);
    /* jeder Schluessel ist Pflicht, wenn einer da ist */
    for (j = 0; j < ANZAHL_SHELL; ++j) {
        PRUEFE(shell_laden(j, NULL, &k, f, sizeof f) == 0 && ist_leer(&k) && strstr(f, "nur ganz oder gar nicht"));
    }
    for (i = 0; i < sizeof schlecht / sizeof schlecht[0]; ++i) {
        int r = shell_laden(schlecht[i].zeile, schlecht[i].wert, &k, f, sizeof f);
        if (r != 0) {
            fprintf(stderr, "angenommen: %s\n", schlecht[i].wert);
        }
        PRUEFE(r == 0 && ist_leer(&k));
    }

    /* Auftrag */
    PRUEFE(shell_laden(-1, NULL, &k, f, sizeof f) == 1);
    PRUEFE(sb_shell_programm(cmd, MAX_PATH) == 1);
    PRUEFE(sb_programm_verboten(cmd) == 1);                       /* fuer nachweis bleibt cmd.exe verboten */
    PRUEFE(sb_shell_programm(cmd, 4) == 0);
    PRUEFE(sb_shell_programm(cmd, MAX_PATH) == 1);
    PRUEFE(sb_konfig_auftrag_shell(&ohne, &a, cmd, L"E:\\sandbox\\kopien\\kopie_1") == 0);
    PRUEFE(sb_konfig_auftrag_shell(&k, &a, cmd, L"E:\\sandbox\\kopien\\kopie_1") == 1);
    PRUEFE(a.profil == SB_PROFIL_SHELL && a.kinder_erlaubt_nur_test == 0);
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 1);
    PRUEFE(sb_auftrag_pruefen(&ohne, &a, f, sizeof f) == 0);       /* Konfiguration ohne Shell */
    a.kinder_erlaubt_nur_test = 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.kinder_erlaubt_nur_test = 0;
    a.programm = L"E:\\werkzeuge\\cmd.exe";
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.programm = NULL;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.programm = cmd;
    a.shell_pfade = L"E:\\anders";
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.shell_pfade = k.shell.pfade;
    a.ausgabe_grenze = k.shell.ausgabe + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.ausgabe_grenze = 0;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.ausgabe_grenze = k.shell.ausgabe;
    a.cargo_pkg_version = L"0.1.0";
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.cargo_pkg_version = NULL;
    a.prozesse = k.shell.prozesse + 1;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.prozesse = k.shell.prozesse;
    a.platte = 0;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.platte = k.shell.platte;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 1);
    a.profil = (sb_profil)2;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    /* nachweis: keine Felder des Profils shell, eigene Grenzen */
    sb_konfig_auftrag(&k, &a, L"E:\\sandbox\\arbeit\\lauf_1");
    a.programm = L"E:\\werkzeuge\\gcc\\bin\\gcc.exe";
    PRUEFE(a.profil == SB_PROFIL_NACHWEIS && sb_auftrag_pruefen(&k, &a, f, sizeof f) == 1);
    a.shell_pfade = k.shell.pfade;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.shell_pfade = NULL;
    a.ausgabe_grenze = 1024;
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.ausgabe_grenze = 0;
    a.platte_auch = L"E:\\x";
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
    a.platte_auch = NULL;
    a.prozesse = 9;                                              /* Grenze von nachweis, nicht von shell */
    PRUEFE(sb_auftrag_pruefen(&k, &a, f, sizeof f) == 0);
}

static int datei_schreiben(const wchar_t *pfad, const char *text)
{
    HANDLE h = CreateFileW(pfad, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n = 0;
    int ok;
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    ok = WriteFile(h, text, (DWORD)strlen(text), &n, NULL) && n == (DWORD)strlen(text);
    CloseHandle(h);
    return ok;
}

static void test_datei(void)
{
    wchar_t temp[MAX_PATH], ordner[MAX_PATH], datei[MAX_PATH], link[MAX_PATH], ohne[MAX_PATH];
    char text[4096], fehler[256];
    sb_konfig k;
    DWORD r = GetTempPathW(MAX_PATH, temp);
    PRUEFE(r > 0 && r < MAX_PATH);
    if (r == 0 || r >= MAX_PATH) {
        return;
    }
    if (temp[r - 1] == L'\\') {
        temp[r - 1] = L'\0';
    }
    swprintf(ordner, MAX_PATH, L"%ls\\sb_konfig_%lu", temp, (unsigned long)GetCurrentProcessId());
    swprintf(datei, MAX_PATH, L"%ls\\broker.conf", ordner);
    swprintf(link, MAX_PATH, L"%ls\\hardlink.conf", ordner);
    swprintf(ohne, MAX_PATH, L"%ls\\fehlt.conf", ordner);
    if (!sb_pfad_gueltig(datei)) {
        printf("Dateitests NICHT AUSGEFUEHRT - TEMP-Pfad erfuellt die Pfadregeln nicht\n");
        return;
    }
    PRUEFE(CreateDirectoryW(ordner, NULL));
    PRUEFE(text_bauen(text, sizeof text, -1, NULL, NULL));
    PRUEFE(datei_schreiben(datei, text));
    PRUEFE(sb_konfig_aus_datei(datei, &k, fehler, sizeof fehler) == 1);
    PRUEFE(sb_konfig_aus_datei(ohne, &k, fehler, sizeof fehler) == 0 && ist_leer(&k));
    PRUEFE(sb_konfig_aus_datei(ordner, &k, fehler, sizeof fehler) == 0);
    PRUEFE(sb_konfig_aus_datei(L"relativ.conf", &k, fehler, sizeof fehler) == 0);
    /* Harter Link: beide Namen werden abgelehnt */
    if (CreateHardLinkW(link, datei, NULL)) {
        PRUEFE(sb_konfig_aus_datei(datei, &k, fehler, sizeof fehler) == 0);
        PRUEFE(sb_konfig_aus_datei(link, &k, fehler, sizeof fehler) == 0);
        PRUEFE(DeleteFileW(link));
        PRUEFE(sb_konfig_aus_datei(datei, &k, fehler, sizeof fehler) == 1);
    } else {
        printf("Hardlink-Test NICHT AUSGEFUEHRT - CreateHardLinkW Fehler %lu\n", (unsigned long)GetLastError());
    }
    /* Symlink (braucht Recht oder Entwicklermodus; sonst nicht ausgefuehrt) */
    if (CreateSymbolicLinkW(link, datei, 0x2 /* ALLOW_UNPRIVILEGED_CREATE */)) {
        PRUEFE(sb_konfig_aus_datei(link, &k, fehler, sizeof fehler) == 0);
        PRUEFE(DeleteFileW(link));
    } else {
        printf("Symlink-Test NICHT AUSGEFUEHRT - CreateSymbolicLinkW Fehler %lu\n", (unsigned long)GetLastError());
    }
    PRUEFE(DeleteFileW(datei));
    PRUEFE(RemoveDirectoryW(ordner));
}

int main(void)
{
    test_gueltig();
    test_abgelehnt();
    test_abgelehnt_roh();
    test_allowlist();
    test_auftrag();
    test_shell();
    test_datei();
    printf("sb_konfig: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
