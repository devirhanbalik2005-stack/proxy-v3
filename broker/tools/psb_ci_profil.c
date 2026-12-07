/*
 * psb_ci_profil.c - Legt fuer die End-to-End-Tests ein Wegwerf-AppContainer-Profil an und entfernt es
 * wieder. NUR fuer die CI: ohne SB_CI_WEGWERFPROFIL=1 tut es nichts (Exit 77). Aendert keine ACLs.
 *
 *   psb_ci_profil anlegen <name>     Ausgabe: SID=<sid> und ORDNER=<AC-Ordner>, je eine Zeile
 *   psb_ci_profil entfernen <name>
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <sddl.h>
#include <userenv.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

int wmain(int argc, wchar_t **argv)
{
    char wert[8];
    HRESULT hr;
    if (GetEnvironmentVariableA("SB_CI_WEGWERFPROFIL", wert, sizeof wert) != 1 || strcmp(wert, "1") != 0) {
        printf("NICHT AUSGEFUEHRT - nur in der CI (SB_CI_WEGWERFPROFIL=1)\n");
        return 77;
    }
    if (argc != 3 || wcsncmp(argv[2], L"proxy.psb.ci.", 13) != 0) {
        fprintf(stderr, "Aufruf: psb_ci_profil anlegen|entfernen proxy.psb.ci.<name>\n");
        return 2;
    }
    if (wcscmp(argv[1], L"anlegen") == 0) {
        PSID sid = NULL;
        wchar_t *text = NULL, *ordner = NULL;
        hr = CreateAppContainerProfile(argv[2], L"proxy psb ci", L"proxy psb ci Wegwerfprofil", NULL, 0, &sid);
        if (FAILED(hr) || sid == NULL) {
            fprintf(stderr, "CreateAppContainerProfile 0x%08lX\n", (unsigned long)hr);
            return 3;
        }
        if (!ConvertSidToStringSidW(sid, &text) || FAILED(GetAppContainerFolderPath(text, &ordner))) {
            fprintf(stderr, "SID oder Ordner nicht ermittelbar\n");
            FreeSid(sid);
            return 4;
        }
        wprintf(L"SID=%ls\nORDNER=%ls\n", text, ordner);
        LocalFree(text);
        CoTaskMemFree(ordner);
        FreeSid(sid);
        return 0;
    }
    if (wcscmp(argv[1], L"entfernen") == 0) {
        hr = DeleteAppContainerProfile(argv[2]);
        if (FAILED(hr)) {
            fprintf(stderr, "DeleteAppContainerProfile 0x%08lX\n", (unsigned long)hr);
            return 5;
        }
        printf("entfernt\n");
        return 0;
    }
    fprintf(stderr, "unbekannter Befehl\n");
    return 2;
}
