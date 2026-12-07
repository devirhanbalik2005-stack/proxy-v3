/*
 * psb_testprog.c - Testprogramm fuer die End-to-End-Tests des Brokers (nur CI). Laeuft im
 * AppContainer; jede Ausgabe in UTF-8 auf stdout.
 *
 *   echo <text...>      Argumente mit Leerzeichen verbunden, Exit 0
 *   argv <a...>         jedes Argument als [<a>] auf einer Zeile (prueft das Quoting ueber psb/1)
 *   exit <n>            Exit-Code n
 *   schlafen <ms>       wartet
 *   schleife            rechnet endlos (Wandzeit, CPU-Grenze, Abbruch)
 *   ausgabe <n>         schreibt n Bytes 'x' (Kuerzung der Ausgabe)
 *   kind                startet sich selbst als Kind ("schlafen 100") und meldet kind:ok / kind:fehler
 *   schreiben <pfad>    legt eine Datei an und meldet schreiben:ok / schreiben:fehler
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static void Utf8(const wchar_t *w)
{
    char puffer[8192];
    DWORD n = 0;
    int l = WideCharToMultiByte(CP_UTF8, 0, w, -1, puffer, (int)sizeof puffer, NULL, NULL);
    if (l > 1) {
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), puffer, (DWORD)(l - 1), &n, NULL);
    }
}

static void Text(const char *s)
{
    DWORD n = 0;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), s, (DWORD)strlen(s), &n, NULL);
}

int wmain(int argc, wchar_t **argv)
{
    int i;
    if (argc < 2) {
        Text("psb_testprog: Modus fehlt\n");
        return 2;
    }
    if (wcscmp(argv[1], L"echo") == 0) {
        for (i = 2; i < argc; ++i) {
            if (i > 2) {
                Text(" ");
            }
            Utf8(argv[i]);
        }
        Text("\n");
        return 0;
    }
    if (wcscmp(argv[1], L"argv") == 0) {
        for (i = 2; i < argc; ++i) {
            Text("[");
            Utf8(argv[i]);
            Text("]\n");
        }
        return 0;
    }
    if (wcscmp(argv[1], L"exit") == 0 && argc == 3) {
        return (int)wcstoul(argv[2], NULL, 10);
    }
    if (wcscmp(argv[1], L"schlafen") == 0 && argc == 3) {
        Sleep((DWORD)wcstoul(argv[2], NULL, 10));
        Text("ausgeschlafen\n");
        return 0;
    }
    if (wcscmp(argv[1], L"schleife") == 0) {
        volatile unsigned long long x = 0;
        Text("schleife\n");
        /* praktisch endlos; x wird gelesen, damit GCC 15 nicht "set but not used" meldet */
        while (x != ~0ULL) {
            x = x + 1;
        }
        return (int)(x & 1u);
    }
    if (wcscmp(argv[1], L"ausgabe") == 0 && argc == 3) {
        unsigned long n = wcstoul(argv[2], NULL, 10);
        char block[4096];
        memset(block, 'x', sizeof block);
        while (n > 0) {
            DWORD s = n > sizeof block ? (DWORD)sizeof block : (DWORD)n, w = 0;
            if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), block, s, &w, NULL)) {
                return 3;
            }
            n -= w;
        }
        return 0;
    }
    if (wcscmp(argv[1], L"kind") == 0) {
        wchar_t selbst[MAX_PATH], zeile[MAX_PATH + 32];
        STARTUPINFOW si;
        PROCESS_INFORMATION pi;
        char meldung[64];
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        if (GetModuleFileNameW(NULL, selbst, MAX_PATH) == 0) {
            return 4;
        }
        swprintf(zeile, MAX_PATH + 32, L"\"%ls\" schlafen 100", selbst);
        if (CreateProcessW(selbst, zeile, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 10000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Text("kind:ok\n");
            return 0;
        }
        snprintf(meldung, sizeof meldung, "kind:fehler %lu\n", (unsigned long)GetLastError());
        Text(meldung);
        return 5;
    }
    if (wcscmp(argv[1], L"schreiben") == 0 && argc == 3) {
        HANDLE h = CreateFileW(argv[2], GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
        char meldung[64];
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
            Text("schreiben:ok\n");
            return 0;
        }
        snprintf(meldung, sizeof meldung, "schreiben:fehler %lu\n", (unsigned long)GetLastError());
        Text(meldung);
        return 6;
    }
    Text("psb_testprog: unbekannter Modus\n");
    return 2;
}
