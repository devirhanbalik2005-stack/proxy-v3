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

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                         \
    do {                                                                                    \
        ++g_geprueft;                                                                       \
        if (!(bed)) {                                                                       \
            ++g_fehler;                                                                     \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                \
        }                                                                                   \
    } while (0)

/* --- sb_arg_an: Verhalten des PoC festhalten (Haertung folgt in M3) ------------------------ */
static void test_arg_an(void)
{
    wchar_t z[64];
    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 64, L"C:\\a\\b.exe") == 1);
    PRUEFE(wcscmp(z, L"C:\\a\\b.exe") == 0);
    PRUEFE(sb_arg_an(z, 64, L"mit leer") == 1);
    PRUEFE(wcscmp(z, L"C:\\a\\b.exe \"mit leer\"") == 0);
    PRUEFE(sb_arg_an(z, 64, L"x\"y") == 0);                 /* Anfuehrungszeichen abgelehnt */
    PRUEFE(sb_arg_an(z, 64, L"a b\\") == 0);                /* "...\" abgelehnt */
    PRUEFE(sb_arg_an(z, 64, L"ohne\\") == 1);               /* ohne Leerzeichen erlaubt */
    PRUEFE(wcscmp(z, L"C:\\a\\b.exe \"mit leer\" ohne\\") == 0);

    z[0] = L'\0';
    PRUEFE(sb_arg_an(z, 8, L"1234567") == 1);               /* passt genau */
    PRUEFE(sb_arg_an(z, 8, L"x") == 0);                     /* Ueberlauf abgelehnt */
    PRUEFE(wcslen(z) < 8);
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

/* --- sb_kontext_init --------------------------------------------------------------------- */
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
    test_umgebung();
    test_kontext();
    test_job();
    test_sid();
    printf("sb_kern: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
