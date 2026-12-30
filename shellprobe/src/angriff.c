/*
 * angriff.c - ergaenzt psb_testprog um Pruefungen, die nur mit Kindprozessen Sinn haben. NUR fuer die CI.
 * Jede Zeile hat die Form <was>:ok [zahl] oder <was>:fehler <windows-fehler>.
 *
 *   token            container:<0|1> faehigkeiten:<n> im_job:<0|1> des eigenen Prozesses
 *   ausbruch         startet sich selbst mit CREATE_BREAKAWAY_FROM_JOB (soll scheitern)
 *   prozess <pid>    oeffnet einen fremden Prozess ausserhalb des Containers (soll scheitern)
 *   pipe <name>      oeffnet eine Pipe mit den Rechten des Brokers (soll scheitern)
 *   frei <exe> ...   startet das Programm losgeloest (DETACHED_PROCESS, eigene Gruppe) und wartet nicht
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static int Meldung(const char *was, int ok, DWORD fehler)
{
    if (ok) {
        printf("%s:ok\n", was);
        return 0;
    }
    printf("%s:fehler %lu\n", was, (unsigned long)fehler);
    return 1;
}

static int Token(void)
{
    HANDLE t = NULL;
    DWORD ist = 0, n = 0;
    BOOL job = FALSE;
    union {
        TOKEN_GROUPS g;
        BYTE platz[4096];
    } f;
    memset(&f, 0, sizeof f);
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        return Meldung("token", 0, GetLastError());
    }
    if (!GetTokenInformation(t, TokenIsAppContainer, &ist, sizeof ist, &n) ||
        !GetTokenInformation(t, TokenCapabilities, &f, sizeof f, &n) ||
        !IsProcessInJob(GetCurrentProcess(), NULL, &job)) {
        DWORD e = GetLastError();
        CloseHandle(t);
        return Meldung("token", 0, e);
    }
    CloseHandle(t);
    printf("container:%lu faehigkeiten:%lu im_job:%d\n", (unsigned long)ist, (unsigned long)f.g.GroupCount, job ? 1 : 0);
    return 0;
}

static int Starten(const char *was, wchar_t *zeile, DWORD schalter)
{
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (!CreateProcessW(NULL, zeile, NULL, NULL, FALSE, schalter, NULL, NULL, &si, &pi)) {
        return Meldung(was, 0, GetLastError());
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return Meldung(was, 1, 0);
}

int wmain(int argc, wchar_t **argv)
{
    wchar_t zeile[2048], selbst[MAX_PATH];
    int i;
    if (argc >= 2 && wcscmp(argv[1], L"token") == 0) {
        return Token();
    }
    if (argc == 2 && wcscmp(argv[1], L"ausbruch") == 0) {
        if (GetModuleFileNameW(NULL, selbst, MAX_PATH) == 0 ||
            swprintf(zeile, 2048, L"\"%ls\" token", selbst) < 0) {
            return 2;
        }
        return Starten("ausbruch", zeile, CREATE_BREAKAWAY_FROM_JOB);
    }
    if (argc == 3 && wcscmp(argv[1], L"prozess") == 0) {
        HANDLE h = OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, FALSE, wcstoul(argv[2], NULL, 10));
        DWORD e = GetLastError();
        if (h != NULL) {
            CloseHandle(h);
        }
        return Meldung("prozess", h != NULL, e);
    }
    if (argc == 3 && wcscmp(argv[1], L"pipe") == 0) {
        HANDLE h = CreateFileW(argv[2], GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        return Meldung("pipe", h != INVALID_HANDLE_VALUE, e);
    }
    if (argc >= 3 && wcscmp(argv[1], L"frei") == 0) {
        size_t l = 0;
        zeile[0] = L'\0';
        for (i = 2; i < argc; ++i) {
            size_t n = wcslen(argv[i]);
            if (l + n + 4 >= 2048) {
                return 2;
            }
            l += (size_t)swprintf(zeile + l, 2048 - l, L"%ls\"%ls\"", i > 2 ? L" " : L"", argv[i]);
        }
        return Starten("frei", zeile, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    fprintf(stderr, "angriff: unbekannter Aufruf\n");
    return 2;
}
