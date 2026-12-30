/*
 * rustprobe.c - T-1a: startet ein Programm (rustc) mit dem Kern des Brokers im AppContainer und schreibt
 * einen JSON-Bericht. NUR fuer die CI (Wegwerfprofil, SB_CI_WEGWERFPROFIL=1), kein Produktionscode.
 *
 *   rustprobe <bericht.json> <ausgabe> <profil> <toolchain> <arbeitsordner> <speicher_mb> -- <exe> [arg...]
 *
 * Der Start ist derselbe wie im Broker: sb_ausfuehren aus broker/src/sb_kern.c, unveraendert, mit
 * gesperrten Kindprozessen (ADR-012), ohne Faehigkeiten des Containers, mit Job-Grenzen wie in der
 * Konfiguration der GCC-Einzelschritte. Das Programm setzt kinder_erlaubt_nur_test nie.
 *
 * Eigen ist nur die Messung des Speichers: Ein zweiter Handle auf den gestarteten Prozess liefert nach
 * dessen Ende die Hoechstwerte. Der Handle darf nur abfragen.
 */
#include "sb_kern.h"

#include <psapi.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static void LogStderr(void *ziel, const char *zeile)
{
    (void)ziel;
    fprintf(stderr, "  | %s\n", zeile);
}

/* Handle auf den einen Kindprozess dieses Programms; NULL, wenn er nicht gefunden wird. */
static HANDLE KindOeffnen(void)
{
    PROCESSENTRY32W e;
    HANDLE h = NULL, liste = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (liste == INVALID_HANDLE_VALUE) {
        return NULL;
    }
    memset(&e, 0, sizeof e);
    e.dwSize = sizeof e;
    if (Process32FirstW(liste, &e)) {
        do {
            if (e.th32ParentProcessID == GetCurrentProcessId() && wcscmp(e.szExeFile, L"conhost.exe") != 0) {
                h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, e.th32ProcessID);
                break;
            }
        } while (Process32NextW(liste, &e));
    }
    CloseHandle(liste);
    return h;
}

static FILE *Anlegen(const wchar_t *pfad)
{
    FILE *f = _wfopen(pfad, L"wb");
    if (f == NULL) {
        fwprintf(stderr, L"nicht schreibbar: %ls\n", pfad);
    }
    return f;
}

int wmain(int argc, wchar_t **argv)
{
    char wert[8];
    sb_kontext k;
    sb_auftrag a;
    sb_ergebnis e;
    sb_lauf *lauf = NULL;
    HANDLE kind = NULL;
    HRESULT hr = S_OK;
    PROCESS_MEMORY_COUNTERS_EX m;
    ULONGLONG t0, dauer;
    FILE *f;
    int i, n = 0;

    if (GetEnvironmentVariableA("SB_CI_WEGWERFPROFIL", wert, sizeof wert) != 1 || strcmp(wert, "1") != 0) {
        printf("NICHT AUSGEFUEHRT - nur in der CI (SB_CI_WEGWERFPROFIL=1)\n");
        return 77;
    }
    if (argc < 9 || wcscmp(argv[7], L"--") != 0 || wcsncmp(argv[3], L"proxy.psb.ci.", 13) != 0) {
        fprintf(stderr, "Aufruf: rustprobe <bericht.json> <ausgabe> proxy.psb.ci.<name> <toolchain> "
                        "<arbeitsordner> <speicher_mb> -- <exe> [arg...]\n");
        return 2;
    }
    if (!sb_kontext_init(&k, argv[3], argv[4], LogStderr, NULL) || !sb_sid_ableiten(&k, NULL) ||
        sb_profil_registriert(&k, &hr) != 1 || !sb_umgebungswerte_ermitteln(&k)) {
        fprintf(stderr, "Profil nicht verwendbar (HRESULT 0x%08lX)\n", (unsigned long)hr);
        return 3;
    }

    /* Grenzen wie "Wegwerfprofil, Ordner und Konfiguration" im Job gcc-einzelschritte */
    sb_auftrag_grundwerte(&a, argv[5]);
    a.programm = argv[8];
    for (i = 9; i < argc; ++i) {
        if (n >= SB_MAX_ARGUMENTE - 1) {
            fprintf(stderr, "zu viele Argumente\n");
            return 2;
        }
        a.argumente[n++] = argv[i];
    }
    a.wandzeit_ms = 150000;
    a.cpu_ms = 150000;
    a.prozesse = 4;
    a.speicher_prozess = (SIZE_T)wcstoul(argv[6], NULL, 10) * SB_MB;
    a.speicher_job = 4096 * SB_MB;
    a.platte = 1024ULL * SB_MB;
    a.warten = SB_WARTEN_JOB;

    memset(&m, 0, sizeof m);
    t0 = GetTickCount64();
    if (sb_lauf_starten(&k, &a, &lauf, &e)) {
        kind = KindOeffnen();
        sb_lauf_warten(lauf, &e);
        sb_lauf_frei(lauf);
    }
    dauer = GetTickCount64() - t0;
    if (kind != NULL) {
        m.cb = sizeof m;
        if (!GetProcessMemoryInfo(kind, (PROCESS_MEMORY_COUNTERS *)&m, sizeof m)) {
            memset(&m, 0, sizeof m);
        }
        CloseHandle(kind);
    }

    f = Anlegen(argv[2]);
    if (f == NULL) {
        return 4;
    }
    if (e.ausgabe != NULL && e.ausgabe_laenge > 0) {
        fwrite(e.ausgabe, 1, e.ausgabe_laenge, f);
    }
    fclose(f);
    f = Anlegen(argv[1]);
    if (f == NULL) {
        return 4;
    }
    fprintf(f,
            "{\"gestartet\": %d, \"startstelle\": \"%s\", \"startfehler\": %lu, \"exit\": %lu, \"ende\": %d,\n"
            " \"dauer_ms\": %llu, \"user_ms\": %llu, \"kernel_ms\": %llu, \"prozesse\": %lu,\n"
            " \"alle_beendet\": %d, \"wartefehler\": %lu, \"ausgabe\": %llu, \"ausgabe_gekuerzt\": %d,\n"
            " \"speicher_grenze\": %d, \"prozess_grenze\": %d, \"platte_max\": %llu,\n"
            " \"spitze_arbeitssatz\": %llu, \"spitze_belegt\": %llu}\n",
            e.gestartet, e.startstelle != NULL ? e.startstelle : "", (unsigned long)e.startfehler,
            (unsigned long)e.exitcode, (int)e.ende, dauer, e.cpu_100ns / 10000ULL, e.kernel_100ns / 10000ULL,
            (unsigned long)e.prozesse_gesamt, e.alle_beendet, (unsigned long)e.wartefehler, e.ausgabe_gesamt,
            e.ausgabe_gekuerzt, e.speicher_grenze_erreicht, e.prozess_grenze_erreicht, e.platte_max,
            (unsigned long long)m.PeakWorkingSetSize, (unsigned long long)m.PeakPagefileUsage);
    fclose(f);
    sb_ergebnis_frei(&e);
    sb_kontext_frei(&k);
    return 0;
}
