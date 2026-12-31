/*
 * test_kern.c - Unit-Tests fuer den herausgeloesten AK2a-Kern (Paket 1).
 *
 * Laufen ohne AppContainer-Profil und ohne ACL-Aenderung; sie legen nur ein Job Object im eigenen
 * Prozess an und leiten eine SID fuer einen Testnamen ab (das liest nichts und schreibt nichts).
 */
#include "sb_kern.h"

#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include <shellapi.h>

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                         \
    do {                                                                                    \
        ++g_geprueft;                                                                       \
        if (!(bed)) {                                                                       \
            ++g_fehler;                                                                     \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                \
        }                                                                                   \
    } while (0)

/* --- sb_arg_an / sb_programm_an: Rundlauf gegen CommandLineToArgvW (Paket 2, B-3) ------- */
static int rundlauf(const wchar_t *const *args, int anzahl)
{
    wchar_t zeile[4096];
    LPWSTR *argv;
    int argc = 0, i, gleich;
    zeile[0] = L'\0';
    if (!sb_programm_an(zeile, 4096, L"C:\\Programme\\p r\\p.exe")) {
        return 0;
    }
    for (i = 0; i < anzahl; ++i) {
        if (!sb_arg_an(zeile, 4096, args[i])) {
            return 0;
        }
    }
    argv = CommandLineToArgvW(zeile, &argc);
    if (argv == NULL) {
        return 0;
    }
    gleich = (argc == anzahl + 1) && wcscmp(argv[0], L"C:\\Programme\\p r\\p.exe") == 0;
    for (i = 0; gleich && i < anzahl; ++i) {
        gleich = (wcscmp(argv[i + 1], args[i]) == 0);
    }
    LocalFree(argv);
    return gleich;
}

static void test_arg_an(void)
{
    wchar_t z[64];
    static const wchar_t *const faelle[] = {
        L"einfach", L"", L"mit leer", L"tab\there", L"zeile\numbruch", L"vt\vx", L"\"", L"\"\"",
        L"x\"y", L"a b\\", L"ohne\\", L"\\\\server\\freigabe", L"a\\\\\"b", L"\\\"", L"ende\\\\",
        L"a\\b c\\", L"& | < > ^ % !", L"%PATH%", L"\u00fc\u00e4\u00f6 \u00df", L"  ", L"\\", L"\\\\ \\\\",
        L"-o", L"C:\\Pfad mit Leer\\datei.c", L"\"in quotes\"", L"x \"\\\" y"};
    const int anzahl = (int)(sizeof faelle / sizeof faelle[0]);
    int i;

    /* Erwartete Kodierungen fuer die wichtigsten Faelle */
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"einfach") == 1 && wcscmp(z, L"einfach") == 0);
    PRUEFE(sb_arg_an(z, 64, L"mit leer") == 1 && wcscmp(z, L"einfach \"mit leer\"") == 0);
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"") == 1 && wcscmp(z, L"\"\"") == 0);
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"x\"y") == 1 && wcscmp(z, L"\"x\\\"y\"") == 0);
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"a b\\") == 1 && wcscmp(z, L"\"a b\\\\\"") == 0);
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"ohne\\") == 1 && wcscmp(z, L"ohne\\") == 0);

    /* Rundlauf: jedes Argument einzeln und alle zusammen */
    for (i = 0; i < anzahl; ++i) {
        PRUEFE(rundlauf(&faelle[i], 1));
    }
    PRUEFE(rundlauf(faelle, anzahl));

    /* Ueberlauf: abgelehnt, Zeile unveraendert */
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 8, L"1234567") == 1);
    PRUEFE(sb_arg_an(z, 8, L"x") == 0 && wcscmp(z, L"1234567") == 0);
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 8, L"a") == 1);
    PRUEFE(sb_arg_an(z, 8, L"\"\"\"") == 0 && wcscmp(z, L"a") == 0);
    PRUEFE(sb_arg_an(NULL, 8, L"a") == 0 && sb_arg_an(z, 8, NULL) == 0);

    /* Programmpfad */
    z[0] = L'\0';
    PRUEFE(sb_programm_an(z, 64, L"C:\\a\\b.exe") == 1 && wcscmp(z, L"C:\\a\\b.exe") == 0);
    z[0] = L'\0';
    PRUEFE(sb_programm_an(z, 64, L"C:\\a b\\c.exe") == 1 && wcscmp(z, L"\"C:\\a b\\c.exe\"") == 0);
    z[0] = L'\0';
    PRUEFE(sb_programm_an(z, 64, L"C:\\a\"b.exe") == 0 && z[0] == L'\0');
    PRUEFE(sb_programm_an(z, 64, L"") == 0);
    wcscpy(z, L"schon");
    PRUEFE(sb_programm_an(z, 64, L"C:\\x.exe") == 0);   /* nur am Anfang */
}

/* Zufallsfaelle mit festem Startwert: 5000 Argumentlisten aus heiklen Zeichen */
static unsigned g_zufall = 0x2545F491u;
static unsigned zufall(void)
{
    g_zufall ^= g_zufall << 13;
    g_zufall ^= g_zufall >> 17;
    g_zufall ^= g_zufall << 5;
    return g_zufall;
}

static void test_arg_zufall(void)
{
    static const wchar_t zeichen[] = {L'a', L' ', L'\t', L'"', L'\\', L'\\', L'\n', L'\v', 0x00FC,
                                      L'&', L'%', L'^', L'!', L'*', L'?', 0x20AC, L'Z', L'\''};
    wchar_t puffer[4][16];
    const wchar_t *args[4];
    int runde, fehler = 0;
    for (runde = 0; runde < 5000; ++runde) {
        int anzahl = (int)(zufall() % 4u) + 1, i;
        for (i = 0; i < anzahl; ++i) {
            int len = (int)(zufall() % 15u), j;
            for (j = 0; j < len; ++j) {
                puffer[i][j] = zeichen[zufall() % (unsigned)(sizeof zeichen / sizeof zeichen[0])];
            }
            puffer[i][len] = L'\0';
            args[i] = puffer[i];
        }
        if (!rundlauf(args, anzahl)) {
            ++fehler;
        }
    }
    PRUEFE(fehler == 0);
}

/* --- sb_umgebung_bauen ------------------------------------------------------------------- */
static size_t eintraege_zaehlen(const wchar_t *b, const wchar_t **liste, size_t max)
{
    size_t n = 0;
    while (*b != L'\0' && n < max) {
        liste[n++] = b;
        b += wcslen(b) + 1;
    }
    return n;
}

static void test_umgebung(void)
{
    sb_kontext k;
    wchar_t block[SB_UMGEBUNG_ZEICHEN], sysroot[MAX_PATH], erwartet[1024];
    const wchar_t *e[8];
    size_t n, i;
    PRUEFE(sb_kontext_init(&k, L"proxy.sandbox.test", L"T:\\tool", NULL, NULL) == 1);
    PRUEFE(GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH) > 0);

    /* Modus 0 ohne abgeleitete Werte: abgelehnt */
    PRUEFE(sb_umgebung_bauen(&k, block, SB_UMGEBUNG_ZEICHEN, L"W:\\arbeit", 0) == 0);

    wcscpy(k.acordner, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC");
    wcscpy(k.lokal, L"L:\\lokal");
    wcscpy(k.actemp, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC\\Temp");
    PRUEFE(sb_umgebung_bauen(&k, block, SB_UMGEBUNG_ZEICHEN, L"W:\\arbeit", 0) == 1);
    n = eintraege_zaehlen(block, e, 8);
    PRUEFE(n == 5);
    if (n == 5) {
        PRUEFE(wcscmp(e[0], L"LOCALAPPDATA=L:\\lokal") == 0);
        swprintf(erwartet, 1024, L"PATH=T:\\tool\\bin;%ls\\System32;%ls", sysroot, sysroot);
        PRUEFE(wcscmp(e[1], erwartet) == 0);
        swprintf(erwartet, 1024, L"SystemRoot=%ls", sysroot);
        PRUEFE(wcscmp(e[2], erwartet) == 0);
        PRUEFE(wcscmp(e[3], L"TEMP=L:\\lokal\\Packages\\proxy.sandbox.test\\AC\\Temp") == 0);
        PRUEFE(wcscmp(e[4], L"TMP=L:\\lokal\\Packages\\proxy.sandbox.test\\AC\\Temp") == 0);
        for (i = 1; i < n; ++i) {
            PRUEFE(_wcsicmp(e[i - 1], e[i]) < 0);           /* sortiert, ohne Gross/klein */
        }
    }

    /* Modus 1 (Diagnose V2): kein LOCALAPPDATA, TEMP unter dem Arbeitsordner */
    PRUEFE(sb_umgebung_bauen(&k, block, SB_UMGEBUNG_ZEICHEN, L"W:\\arbeit", 1) == 1);
    n = eintraege_zaehlen(block, e, 8);
    PRUEFE(n == 4);
    if (n == 4) {
        PRUEFE(wcscmp(e[2], L"TEMP=W:\\arbeit\\tmp") == 0);
    }

    /* Unbekannter Modus und zu kleiner Puffer: abgelehnt */
    PRUEFE(sb_umgebung_bauen(&k, block, SB_UMGEBUNG_ZEICHEN, L"W:\\arbeit", 2) == 0);
    PRUEFE(sb_umgebung_bauen(&k, block, 40, L"W:\\arbeit", 0) == 0);
    sb_kontext_frei(&k);
}

/* --- sb_umgebung_bauen_rust (T-1b, ADR-046) ------------------------------------------------ */
static void test_umgebung_rust(void)
{
    static const wchar_t *const schlecht[] = {
        L"", L"..", L"a/..", L"../a", L"1..2", L"/a", L"C:/x", L"a:b", L"a\\b", L"a b", L"a=b", L"a;b", L"%A%", L"a\nb",
        L"\x00e4"};
    sb_kontext k;
    wchar_t block[SB_UMGEBUNG_ZEICHEN], grund[SB_UMGEBUNG_ZEICHEN], lang[SB_CARGO_WERT_ZEICHEN + 2];
    const wchar_t *e[16];
    size_t n, i, laenge, grundlaenge = 0;
    PRUEFE(sb_kontext_init(&k, L"proxy.sandbox.test", L"T:\\tool", NULL, NULL) == 1);
    /* ohne abgeleitete Werte abgelehnt wie Modus 0 */
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", L"crates/a") == 0);
    wcscpy(k.acordner, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC");
    wcscpy(k.lokal, L"L:\\lokal");
    wcscpy(k.actemp, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC\\Temp");
    PRUEFE(sb_umgebung_bauen(&k, grund, SB_UMGEBUNG_ZEICHEN, L"W:\\arbeit", 0) == 1);
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", L"crates/a") == 1);
    n = eintraege_zaehlen(block, e, 16);
    PRUEFE(n == 7);
    if (n == 7) {
        PRUEFE(wcscmp(e[0], L"CARGO_MANIFEST_DIR=crates/a") == 0);
        PRUEFE(wcscmp(e[1], L"CARGO_PKG_VERSION=0.1.0") == 0);
        for (i = 1; i < n; ++i) {
            PRUEFE(_wcsicmp(e[i - 1], e[i]) < 0);           /* sortiert, ohne Gross/klein */
        }
        /* dahinter genau der Block von Modus 0, Zeichen fuer Zeichen samt Ende */
        while (grund[grundlaenge] != L'\0') {
            grundlaenge += wcslen(grund + grundlaenge) + 1;
        }
        PRUEFE(memcmp(e[2], grund, (grundlaenge + 1) * sizeof(wchar_t)) == 0);
        laenge = (size_t)(e[2] - block) + grundlaenge + 1;
        /* jeder zu kleine Puffer wird abgelehnt, der genau passende nicht */
        for (i = 0; i < laenge; ++i) {
            if (sb_umgebung_bauen_rust(&k, block, i, L"0.1.0", L"crates/a") != 0) {
                break;
            }
        }
        PRUEFE(i == laenge);
        PRUEFE(sb_umgebung_bauen_rust(&k, block, laenge, L"0.1.0", L"crates/a") == 1);
    }
    /* Werte: dieselbe Regel wie im Protokoll, hier noch einmal */
    for (i = 0; i < sizeof schlecht / sizeof schlecht[0]; ++i) {
        PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, schlecht[i], L"crates/a") == 0);
        PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", schlecht[i]) == 0);
    }
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, NULL, L"crates/a") == 0);
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", NULL) == 0);
    for (i = 0; i <= SB_CARGO_WERT_ZEICHEN; ++i) {
        lang[i] = L'a';
    }
    lang[SB_CARGO_WERT_ZEICHEN + 1] = L'\0';
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", lang) == 0);
    lang[SB_CARGO_WERT_ZEICHEN] = L'\0';
    PRUEFE(sb_umgebung_bauen_rust(&k, block, SB_UMGEBUNG_ZEICHEN, L"0.1.0", lang) == 1);
    sb_kontext_frei(&k);
}

/* --- sb_kontext_init --------------------------------------------------------------------- */
/* --- ADR-048: Umgebung des Profils shell ------------------------------------------------- */
static void test_umgebung_shell(void)
{
    sb_kontext k;
    wchar_t block[SB_UMGEBUNG_ZEICHEN], sysroot[MAX_PATH], pfad[3 * MAX_PATH];
    const wchar_t *e[16];
    size_t n, i;
    PRUEFE(sb_kontext_init(&k, L"proxy.sandbox.test", L"T:\\tool", NULL, NULL) == 1);
    PRUEFE(sb_umgebung_bauen_shell(&k, block, SB_UMGEBUNG_ZEICHEN, L"P:\\a") == 0);   /* ohne abgeleitete Werte */
    wcscpy(k.acordner, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC");
    wcscpy(k.lokal, L"L:\\lokal");
    wcscpy(k.actemp, L"L:\\lokal\\Packages\\proxy.sandbox.test\\AC\\Temp");
    PRUEFE(GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH) > 0);
    PRUEFE(sb_umgebung_bauen_shell(&k, block, SB_UMGEBUNG_ZEICHEN, L"P:\\a b;P:\\c") == 1);
    n = eintraege_zaehlen(block, e, 16);
    PRUEFE(n == 5);
    if (n == 5) {
        swprintf(pfad, 3 * MAX_PATH, L"PATH=P:\\a b;P:\\c;%ls\\System32;%ls", sysroot, sysroot);
        PRUEFE(wcscmp(e[0], L"LOCALAPPDATA=L:\\lokal") == 0);
        PRUEFE(wcscmp(e[1], pfad) == 0);                            /* ohne die Toolchain der Einzelschritte */
        PRUEFE(wcsncmp(e[2], L"SystemRoot=", 11) == 0 && wcscmp(e[2] + 11, sysroot) == 0);
        PRUEFE(wcsncmp(e[3], L"TEMP=", 5) == 0 && wcscmp(e[3] + 5, k.actemp) == 0);
        PRUEFE(wcsncmp(e[4], L"TMP=", 4) == 0 && wcscmp(e[4] + 4, k.actemp) == 0);
        for (i = 1; i < n; ++i) {
            PRUEFE(_wcsicmp(e[i - 1], e[i]) < 0);
        }
    }
    PRUEFE(sb_umgebung_bauen_shell(&k, block, 40, L"P:\\a") == 0);
    PRUEFE(sb_umgebung_bauen_shell(&k, block, 0, L"P:\\a") == 0);
    PRUEFE(sb_umgebung_bauen_shell(&k, block, SB_UMGEBUNG_ZEICHEN, L"") == 0);
    PRUEFE(sb_umgebung_bauen_shell(&k, block, SB_UMGEBUNG_ZEICHEN, NULL) == 0);
    sb_kontext_frei(&k);
}

/* ADR-048: Der Kern lehnt ein unbekanntes Profil und zu grosse Ausgabepuffer ab, bevor etwas startet. */
static void test_profil(void)
{
    sb_kontext k;
    sb_auftrag a;
    sb_ergebnis e;
    int i;
    PRUEFE(sb_kontext_init(&k, L"proxy.sandbox.unittest", L"T:\\tool", NULL, NULL) == 1);
    PRUEFE(sb_sid_ableiten(&k, NULL) == 1);
    for (i = 0; i < 4; ++i) {
        memset(&a, 0, sizeof a);
        a.programm = L"C:\\Windows\\System32\\hostname.exe";
        a.ordner = L"C:\\Windows";
        a.wandzeit_ms = 1000;
        a.prozesse = 1;
        a.speicher_prozess = 64 * SB_MB;
        a.speicher_job = 64 * SB_MB;
        if (i == 0) a.profil = (sb_profil)2;
        if (i == 1) a.profil = (sb_profil)-1;
        if (i == 2) a.ausgabe_grenze = SB_AUSGABE_GRENZE + 1;
        if (i == 3) {
            a.profil = SB_PROFIL_SHELL;
            a.shell_pfade = L"C:\\x";
            a.ausgabe_grenze = SB_AUSGABE_MAX_SHELL + 1;
        }
        sb_ausfuehren(&k, &a, &e);
        PRUEFE(e.gestartet == 0 && e.startstelle != NULL);
        if (e.startstelle != NULL) printf("Profil-Fall %d: %s (%lu)\n", i, e.startstelle, (unsigned long)e.startfehler);
        PRUEFE(e.startfehler == ERROR_INVALID_PARAMETER);
        sb_ergebnis_frei(&e);
    }
    sb_kontext_frei(&k);
}

static void test_kontext(void)
{
    sb_kontext k;
    wchar_t lang[SB_NAME_ZEICHEN + 2];
    size_t i;
    for (i = 0; i < SB_NAME_ZEICHEN + 1; ++i) {
        lang[i] = L'a';
    }
    lang[SB_NAME_ZEICHEN + 1] = L'\0';
    PRUEFE(sb_kontext_init(&k, L"", L"T:\\tool", NULL, NULL) == 0);
    PRUEFE(sb_kontext_init(&k, L"name", L"", NULL, NULL) == 0);
    PRUEFE(sb_kontext_init(&k, lang, L"T:\\tool", NULL, NULL) == 0);
    lang[SB_NAME_ZEICHEN] = L'\0';
    PRUEFE(sb_kontext_init(&k, lang, L"T:\\tool", NULL, NULL) == 1);
    PRUEFE(k.sid == NULL && k.acordner[0] == L'\0');
}

/* --- sb_job_erzeugen: alle Grenzen wie im PoC -------------------------------------------- */
static void test_job(void)
{
    sb_auftrag a;
    HANDLE job;
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION ext;
    JOBOBJECT_BASIC_UI_RESTRICTIONS ui;
    const DWORD basis = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION |
                        JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY |
                        JOB_OBJECT_LIMIT_JOB_MEMORY;
    const DWORD ui_soll = JOB_OBJECT_UILIMIT_DESKTOP | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS |
                          JOB_OBJECT_UILIMIT_EXITWINDOWS | JOB_OBJECT_UILIMIT_GLOBALATOMS |
                          JOB_OBJECT_UILIMIT_HANDLES | JOB_OBJECT_UILIMIT_READCLIPBOARD |
                          JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS | JOB_OBJECT_UILIMIT_WRITECLIPBOARD;

    sb_auftrag_grundwerte(&a, L"W:\\arbeit");
    PRUEFE(a.wandzeit_ms == 120000 && a.cpu_ms == 60000 && a.prozesse == 8);
    PRUEFE(a.speicher_prozess == 512 * SB_MB && a.speicher_job == 1024 * SB_MB);
    PRUEFE(a.warten == SB_WARTEN_HAUPTPROZESS);

    job = sb_job_erzeugen(&a);
    PRUEFE(job != NULL);
    if (job != NULL) {
        memset(&ext, 0, sizeof ext);
        PRUEFE(QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &ext, sizeof ext, NULL));
        PRUEFE(ext.BasicLimitInformation.LimitFlags == (basis | JOB_OBJECT_LIMIT_JOB_TIME));
        PRUEFE(ext.BasicLimitInformation.ActiveProcessLimit == 8);
        PRUEFE(ext.BasicLimitInformation.PerJobUserTimeLimit.QuadPart == 60000LL * 10000LL);
        PRUEFE(ext.ProcessMemoryLimit == 512 * SB_MB);
        PRUEFE(ext.JobMemoryLimit == 1024 * SB_MB);
        memset(&ui, 0, sizeof ui);
        PRUEFE(QueryInformationJobObject(job, JobObjectBasicUIRestrictions, &ui, sizeof ui, NULL));
        PRUEFE(ui.UIRestrictionsClass == ui_soll);
        CloseHandle(job);
    }

    a.cpu_ms = 0;   /* ohne CPU-Grenze: kein JOB_TIME */
    job = sb_job_erzeugen(&a);
    PRUEFE(job != NULL);
    if (job != NULL) {
        memset(&ext, 0, sizeof ext);
        PRUEFE(QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &ext, sizeof ext, NULL));
        PRUEFE(ext.BasicLimitInformation.LimitFlags == basis);
        CloseHandle(job);
    }
}

/* --- sb_sid_ableiten: nur Ableitung, kein Profil ----------------------------------------- */
static void test_sid(void)
{
    sb_kontext k;
    PRUEFE(sb_kontext_init(&k, L"proxy.sandbox.unittest", L"T:\\tool", NULL, NULL) == 1);
    PRUEFE(sb_sid_ableiten(&k, NULL) == 1);
    PRUEFE(k.sid != NULL);
    PRUEFE(sb_sid_ableiten(&k, L"S-1-15-2-0") == 0);        /* Abweichung erkannt */
    sb_kontext_frei(&k);
    PRUEFE(k.sid == NULL);
}

int main(void)
{
    test_arg_an();
    test_arg_zufall();
    test_umgebung();
    test_umgebung_rust();
    test_umgebung_shell();
    test_profil();
    test_kontext();
    test_job();
    test_sid();
    printf("sb_kern: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
