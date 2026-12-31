/*
 * shellprobe.c - startet ein Programm mit dem unveraenderten Kern des Brokers im AppContainer, aber MIT
 * erlaubten Kindprozessen, und schreibt einen JSON-Bericht. NUR fuer die CI (Wegwerfprofil).
 *
 *   shellprobe <bericht.json> <ausgabe> <profil> <toolchain> <arbeitsordner>
 *              <prozesse> <wandzeit_ms> <speicher_job_mb> <platte_mb> <kinder 0|1> -- <exe> [arg...]
 *
 * kinder = 1 setzt kinder_erlaubt_nur_test, das Testfeld aus ADR-012. Der Broker setzt es nie, daran aendert
 * die Probe nichts. Vor dem Start legt das Programm eine Pipe mit denselben Rechten an wie der Broker
 * (nur eigener Benutzer und SYSTEM); der Angriffstest versucht, sie aus dem Container zu oeffnen.
 */
#include "sb_kern.h"

#include <sddl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static void LogStderr(void *ziel, const char *zeile)
{
    (void)ziel;
    fprintf(stderr, "  | %s\n", zeile);
}

/* Rechte wie psb_win.c: D:P(A;;GA;;;<eigene SID>)(A;;GA;;;SY) */
static HANDLE PipeAnlegen(void)
{
    union {
        TOKEN_USER u;
        BYTE platz[256];
    } tu;
    wchar_t sddl[256], *sid = NULL;
    SECURITY_ATTRIBUTES sa;
    PSECURITY_DESCRIPTOR sd = NULL;
    HANDLE token = NULL, h = INVALID_HANDLE_VALUE;
    DWORD n = 0;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) {
        return h;
    }
    if (GetTokenInformation(token, TokenUser, &tu, sizeof tu, &n) && ConvertSidToStringSidW(tu.u.User.Sid, &sid)) {
        if (swprintf(sddl, 256, L"D:P(A;;GA;;;%ls)(A;;GA;;;SY)", sid) > 0 &&
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL)) {
            sa.nLength = sizeof sa;
            sa.lpSecurityDescriptor = sd;
            sa.bInheritHandle = FALSE;
            h = CreateNamedPipeW(L"\\\\.\\pipe\\proxy-shellprobe", PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                                 PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 4, 4096, 4096, 0, &sa);
            LocalFree(sd);
        }
        LocalFree(sid);
    }
    CloseHandle(token);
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
    HANDLE pipe;
    HRESULT hr = S_OK;
    ULONGLONG t0, dauer;
    FILE *f;
    int i, n = 0;

    if (GetEnvironmentVariableA("SB_CI_WEGWERFPROFIL", wert, sizeof wert) != 1 || strcmp(wert, "1") != 0) {
        printf("NICHT AUSGEFUEHRT - nur in der CI (SB_CI_WEGWERFPROFIL=1)\n");
        return 77;
    }
    if (argc < 13 || wcscmp(argv[11], L"--") != 0 || wcsncmp(argv[3], L"proxy.psb.ci.", 13) != 0) {
        fprintf(stderr, "Aufruf: shellprobe <bericht.json> <ausgabe> proxy.psb.ci.<name> <toolchain> <arbeitsordner> "
                        "<prozesse> <wandzeit_ms> <speicher_job_mb> <platte_mb> <kinder> -- <exe> [arg...]\n");
        return 2;
    }
    if (!sb_kontext_init(&k, argv[3], argv[4], LogStderr, NULL) || !sb_sid_ableiten(&k, NULL) ||
        sb_profil_registriert(&k, &hr) != 1 || !sb_umgebungswerte_ermitteln(&k)) {
        fprintf(stderr, "Profil nicht verwendbar (HRESULT 0x%08lX)\n", (unsigned long)hr);
        return 3;
    }
    pipe = PipeAnlegen();
    if (pipe == INVALID_HANDLE_VALUE) {
        fprintf(stderr, "Pipe nicht angelegt (%lu)\n", (unsigned long)GetLastError());
        return 3;
    }

    sb_auftrag_grundwerte(&a, argv[5]);
    a.programm = argv[12];
    for (i = 13; i < argc; ++i) {
        if (n >= SB_MAX_ARGUMENTE - 1) {
            fprintf(stderr, "zu viele Argumente\n");
            return 2;
        }
        a.argumente[n++] = argv[i];
    }
    a.prozesse = wcstoul(argv[6], NULL, 10);
    a.wandzeit_ms = wcstoul(argv[7], NULL, 10);
    a.cpu_ms = 0;
    a.speicher_job = (SIZE_T)wcstoul(argv[8], NULL, 10) * SB_MB;
    a.speicher_prozess = a.speicher_job;
    a.platte = (unsigned long long)wcstoul(argv[9], NULL, 10) * SB_MB;
    a.kinder_erlaubt_nur_test = wcscmp(argv[10], L"1") == 0;
    a.warten = SB_WARTEN_HAUPTPROZESS;

    t0 = GetTickCount64();
    sb_ausfuehren(&k, &a, &e);
    dauer = GetTickCount64() - t0;
    CloseHandle(pipe);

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
            " \"alle_beendet\": %d, \"rest_beendet\": %d, \"wartefehler\": %lu, \"ausgabe\": %llu,\n"
            " \"ausgabe_gekuerzt\": %d, \"speicher_grenze\": %d, \"prozess_grenze\": %d, \"platte_grenze\": %d,\n"
            " \"platte_max\": %llu}\n",
            e.gestartet, e.startstelle != NULL ? e.startstelle : "", (unsigned long)e.startfehler,
            (unsigned long)e.exitcode, (int)e.ende, dauer, e.cpu_100ns / 10000ULL, e.kernel_100ns / 10000ULL,
            (unsigned long)e.prozesse_gesamt, e.alle_beendet, e.restprozesse_beendet, (unsigned long)e.wartefehler,
            e.ausgabe_gesamt, e.ausgabe_gekuerzt, e.speicher_grenze_erreicht, e.prozess_grenze_erreicht,
            e.platte_grenze_erreicht, e.platte_max);
    fclose(f);
    sb_ergebnis_frei(&e);
    sb_kontext_frei(&k);
    return 0;
}
