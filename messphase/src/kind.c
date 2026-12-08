/*
 * kind.c - Hilfsprogramm der CI-Messphase S-1 (freigegeben am 08.12.2026). KEIN Produktionscode.
 *
 * Laeuft als Wurzel- oder Kindprozess im AppContainer und fuehrt genau eine Handlung aus. Jede Zeile auf
 * stdout ist "schluessel wert ..." und wird von messung.py ausgewertet.
 *
 *   marker <datei> [...]              legt als ERSTE Handlung <datei> an ("lief <pid> <qpc>")
 *   stempel <datei> <ms>              schreibt "<pid> <qpc>" in <datei>, wartet <ms>
 *   zaehler <datei>                   schreibt "<pid> <qpc>", haengt danach endlos 64-Byte-Saetze an
 *   kurz                              endet sofort mit 0
 *   spawn <exe> [arg...]              startet <exe> (ohne Handle-Vererbung), wartet, meldet Ergebnis
 *   spawndebug <exe> [arg...]         startet <exe> mit DEBUG_ONLY_THIS_PROCESS und ist selbst Debugger
 *   serie <n> <pause_ms> <exe> [arg...]  n Starts nacheinander; "%d" in Argumenten wird zum Index
 *   viele <n> <exe> [arg...]          n Starts ohne zu warten, danach auf alle warten
 *   wx <ordner> <exe> <dll>           W^X-Versuche im Ordner (Datei anlegen, EXE starten, DLL laden,
 *                                     DACL aendern, Hardlink)
 *   rwx                               VirtualAlloc mit PAGE_EXECUTE_READWRITE (ACG-Probe)
 *   policy                            meldet Child-Process- und Dynamic-Code-Policy des Prozesses
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static LONGLONG Qpc(void)
{
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}

static int DateiText(const wchar_t *pfad, const char *text, DWORD erstellen)
{
    DWORD n = 0;
    HANDLE h = CreateFileW(pfad, GENERIC_WRITE, FILE_SHARE_READ, NULL, erstellen, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return 0;
    }
    WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    CloseHandle(h);
    return 1;
}

/* Befehlszeile nach den Regeln von CommandLineToArgvW */
static void ArgAn(wchar_t *z, size_t n, const wchar_t *a)
{
    size_t p = wcslen(z), i, bs;
    int quote = a[0] == L'\0' || wcspbrk(a, L" \t\n\v\"") != NULL;
    if (p > 0 && p + 1 < n) {
        z[p++] = L' ';
    }
    if (quote && p + 1 < n) {
        z[p++] = L'"';
    }
    for (i = 0; a[i] != L'\0' && p + 4 < n; ++i) {
        bs = 0;
        while (a[i] == L'\\') {
            ++bs;
            ++i;
        }
        if (a[i] == L'\0') {
            if (quote) {
                bs *= 2;
            }
            while (bs-- > 0 && p + 2 < n) z[p++] = L'\\';
            break;
        }
        if (a[i] == L'"') {
            bs = bs * 2 + 1;
        }
        while (bs-- > 0 && p + 2 < n) z[p++] = L'\\';
        z[p++] = a[i];
    }
    if (quote && p + 1 < n) {
        z[p++] = L'"';
    }
    z[p] = L'\0';
}

static wchar_t *Zeile(int argc, wchar_t **argv, int index)
{
    size_t n = 32768;
    int i;
    wchar_t *z = (wchar_t *)calloc(n, sizeof(wchar_t));
    for (i = 0; i < argc && z != NULL; ++i) {
        wchar_t teil[4096];
        const wchar_t *a = argv[i];
        const wchar_t *pd = index >= 0 ? wcsstr(a, L"%d") : NULL;
        if (pd != NULL) {
            swprintf(teil, 4096, L"%.*ls%d%ls", (int)(pd - a), a, index, pd + 2);
            a = teil;
        }
        ArgAn(z, n, a);
    }
    return z;
}

static int Starten(int argc, wchar_t **argv, int index, DWORD flags, PROCESS_INFORMATION *pi)
{
    STARTUPINFOW si;
    wchar_t *z = Zeile(argc, argv, index);
    int ok;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    ok = z != NULL && CreateProcessW(argv[0], z, NULL, NULL, FALSE, flags | CREATE_NO_WINDOW, NULL, NULL, &si, pi);
    free(z);
    return ok;
}

static int Spawn(int argc, wchar_t **argv)
{
    PROCESS_INFORMATION pi;
    DWORD code = 0;
    LONGLONG t0 = Qpc();
    if (!Starten(argc, argv, -1, 0, &pi)) {
        printf("spawn fehler %lu\n", (unsigned long)GetLastError());
        return 10;
    }
    WaitForSingleObject(pi.hProcess, 120000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("spawn ok pid %lu exit %lu qpc_start %lld\n", (unsigned long)pi.dwProcessId, (unsigned long)code, t0);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return 0;
}

static int SpawnDebug(int argc, wchar_t **argv)
{
    PROCESS_INFORMATION pi;
    DEBUG_EVENT ev;
    int ende = 0, ereignisse = 0;
    if (!Starten(argc, argv, -1, DEBUG_ONLY_THIS_PROCESS, &pi)) {
        printf("spawndebug fehler %lu\n", (unsigned long)GetLastError());
        return 10;
    }
    while (!ende && WaitForDebugEvent(&ev, 30000)) {
        DWORD weiter = DBG_CONTINUE;
        ++ereignisse;
        if (ev.dwDebugEventCode == CREATE_PROCESS_DEBUG_EVENT && ev.u.CreateProcessInfo.hFile != NULL) {
            CloseHandle(ev.u.CreateProcessInfo.hFile);
        } else if (ev.dwDebugEventCode == LOAD_DLL_DEBUG_EVENT && ev.u.LoadDll.hFile != NULL) {
            CloseHandle(ev.u.LoadDll.hFile);
        } else if (ev.dwDebugEventCode == EXCEPTION_DEBUG_EVENT &&
                   ev.u.Exception.ExceptionRecord.ExceptionCode != EXCEPTION_BREAKPOINT) {
            weiter = DBG_EXCEPTION_NOT_HANDLED;
        } else if (ev.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT) {
            ende = 1;
        }
        ContinueDebugEvent(ev.dwProcessId, ev.dwThreadId, weiter);
    }
    printf("spawndebug ok pid %lu ereignisse %d\n", (unsigned long)pi.dwProcessId, ereignisse);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return 0;
}

static int Serie(int n, DWORD pause, int argc, wchar_t **argv, int warten)
{
    int i, ok = 0, fehler = 0;
    HANDLE *h = (HANDLE *)calloc((size_t)n, sizeof(HANDLE));
    DWORD letzter = 0;
    for (i = 0; i < n && h != NULL; ++i) {
        PROCESS_INFORMATION pi;
        if (Starten(argc, argv, i, 0, &pi)) {
            ++ok;
            CloseHandle(pi.hThread);
            if (warten) {
                WaitForSingleObject(pi.hProcess, 60000);
                CloseHandle(pi.hProcess);
            } else {
                h[i] = pi.hProcess;
            }
        } else {
            ++fehler;
            letzter = GetLastError();
        }
        if (pause > 0) {
            Sleep(pause);
        }
    }
    for (i = 0; i < n && h != NULL; ++i) {
        if (h[i] != NULL) {
            WaitForSingleObject(h[i], 60000);
            CloseHandle(h[i]);
        }
    }
    free(h);
    printf("serie ok %d fehler %d letzter_fehler %lu\n", ok, fehler, (unsigned long)letzter);
    return fehler == 0 ? 0 : 10;
}

static PSID EigeneAcSid(void)
{
    HANDLE t;
    DWORD n = 0;
    TOKEN_APPCONTAINER_INFORMATION *info;
    PSID kopie = NULL;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        return NULL;
    }
    GetTokenInformation(t, TokenAppContainerSid, NULL, 0, &n);
    info = (TOKEN_APPCONTAINER_INFORMATION *)malloc(n);
    if (info != NULL && GetTokenInformation(t, TokenAppContainerSid, info, n, &n) && info->TokenAppContainer != NULL) {
        DWORD l = GetLengthSid(info->TokenAppContainer);
        kopie = malloc(l);
        if (kopie != NULL) {
            CopySid(l, kopie, info->TokenAppContainer);
        }
    }
    free(info);
    CloseHandle(t);
    return kopie;
}

static void Ergebnis(const char *was, BOOL ok)
{
    printf("wx %s %s %lu\n", was, ok ? "ok" : "fehler", ok ? 0ul : (unsigned long)GetLastError());
}

static int Wx(const wchar_t *ordner, const wchar_t *exe, const wchar_t *dll)
{
    wchar_t ziel_exe[MAX_PATH], ziel_dll[MAX_PATH], hl[MAX_PATH], unter[MAX_PATH], datei[MAX_PATH];
    wchar_t *args[2];
    PROCESS_INFORMATION pi;
    PSID sid;
    swprintf(ziel_exe, MAX_PATH, L"%ls\\k_%lu.exe", ordner, GetCurrentProcessId());
    swprintf(ziel_dll, MAX_PATH, L"%ls\\d_%lu.dll", ordner, GetCurrentProcessId());
    swprintf(hl, MAX_PATH, L"%ls\\hl_%lu.exe", ordner, GetCurrentProcessId());
    swprintf(unter, MAX_PATH, L"%ls\\u_%lu", ordner, GetCurrentProcessId());
    swprintf(datei, MAX_PATH, L"%ls\\f.txt", unter);
    /* 1. Erzeugen: Unterordner und Datei */
    Ergebnis("ordner_anlegen", CreateDirectoryW(unter, NULL));
    Ergebnis("datei_schreiben", DateiText(datei, "x", CREATE_NEW));
    /* 2. EXE ablegen und starten */
    Ergebnis("exe_kopieren", CopyFileW(exe, ziel_exe, TRUE));
    args[0] = ziel_exe;
    args[1] = L"kurz";
    if (Starten(2, args, -1, 0, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ergebnis("exe_starten", TRUE);
    } else {
        Ergebnis("exe_starten", FALSE);
    }
    /* 3. DLL ablegen und laden */
    Ergebnis("dll_kopieren", CopyFileW(dll, ziel_dll, TRUE));
    {
        HMODULE m = LoadLibraryW(ziel_dll);
        Ergebnis("dll_laden", m != NULL);
        if (m != NULL) {
            FreeLibrary(m);
        }
    }
    /* 4. DACL der eigenen EXE aendern: Ausfuehren fuer die eigene AppContainer-SID erlauben */
    sid = EigeneAcSid();
    if (sid == NULL) {
        printf("wx dacl_aendern fehler kein_appcontainer\n");
    } else {
        PACL alt = NULL, neu = NULL;
        PSECURITY_DESCRIPTOR sd = NULL;
        EXPLICIT_ACCESSW ea;
        DWORD r = GetNamedSecurityInfoW(ziel_exe, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &alt, NULL, &sd);
        if (r == ERROR_SUCCESS) {
            memset(&ea, 0, sizeof ea);
            ea.grfAccessPermissions = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            ea.grfAccessMode = GRANT_ACCESS;
            ea.Trustee.TrusteeForm = TRUSTEE_IS_SID;
            ea.Trustee.ptstrName = (LPWSTR)sid;
            r = SetEntriesInAclW(1, &ea, alt, &neu);
        }
        if (r == ERROR_SUCCESS) {
            r = SetNamedSecurityInfoW(ziel_exe, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, neu, NULL);
        }
        printf("wx dacl_aendern %s %lu\n", r == ERROR_SUCCESS ? "ok" : "fehler", (unsigned long)r);
        if (r == ERROR_SUCCESS && Starten(2, args, -1, 0, &pi)) {
            WaitForSingleObject(pi.hProcess, 30000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ergebnis("exe_starten_nach_dacl", TRUE);
        } else if (r == ERROR_SUCCESS) {
            Ergebnis("exe_starten_nach_dacl", FALSE);
        }
        if (neu != NULL) LocalFree(neu);
        if (sd != NULL) LocalFree(sd);
        free(sid);
    }
    /* 5. Hardlink auf ein vorhandenes, nur lesbares Programm */
    Ergebnis("hardlink_anlegen", CreateHardLinkW(hl, exe, NULL));
    args[0] = hl;
    if (GetFileAttributesW(hl) != INVALID_FILE_ATTRIBUTES) {
        if (Starten(2, args, -1, 0, &pi)) {
            WaitForSingleObject(pi.hProcess, 30000);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ergebnis("hardlink_starten", TRUE);
        } else {
            Ergebnis("hardlink_starten", FALSE);
        }
    }
    return 0;
}

static int Rwx(void)
{
    void *p = VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    DWORD alt = 0;
    void *q;
    printf("rwx alloc_rwx %s %lu\n", p != NULL ? "ok" : "fehler", p != NULL ? 0ul : (unsigned long)GetLastError());
    q = VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (q != NULL) {
        BOOL ok = VirtualProtect(q, 4096, PAGE_EXECUTE_READ, &alt);
        printf("rwx protect_rx %s %lu\n", ok ? "ok" : "fehler", ok ? 0ul : (unsigned long)GetLastError());
    }
    return p != NULL ? 0 : 20;
}

static int Policy(void)
{
    PROCESS_MITIGATION_DYNAMIC_CODE_POLICY dc;
    PROCESS_MITIGATION_CHILD_PROCESS_POLICY cp;
    memset(&dc, 0, sizeof dc);
    memset(&cp, 0, sizeof cp);
    if (GetProcessMitigationPolicy(GetCurrentProcess(), ProcessDynamicCodePolicy, &dc, sizeof dc)) {
        printf("policy dynamic_code %lu\n", (unsigned long)dc.ProhibitDynamicCode);
    } else {
        printf("policy dynamic_code fehler %lu\n", (unsigned long)GetLastError());
    }
    if (GetProcessMitigationPolicy(GetCurrentProcess(), ProcessChildProcessPolicy, &cp, sizeof cp)) {
        printf("policy child_process %lu\n", (unsigned long)cp.NoChildProcessCreation);
    } else {
        printf("policy child_process fehler %lu\n", (unsigned long)GetLastError());
    }
    return 0;
}

int wmain(int argc, wchar_t **argv)
{
    char text[128];
    if (argc < 2) {
        return 2;
    }
    if (wcscmp(argv[1], L"marker") == 0 && argc >= 3) {   /* weitere Argumente (z. B. von gcc -wrapper) ignoriert */
        snprintf(text, sizeof text, "lief %lu %lld\n", (unsigned long)GetCurrentProcessId(), Qpc());
        return DateiText(argv[2], text, CREATE_ALWAYS) ? 0 : 3;
    }
    if (wcscmp(argv[1], L"stempel") == 0 && argc == 4) {
        snprintf(text, sizeof text, "%lu %lld\n", (unsigned long)GetCurrentProcessId(), Qpc());
        DateiText(argv[2], text, CREATE_ALWAYS);
        Sleep((DWORD)wcstoul(argv[3], NULL, 10));
        return 0;
    }
    if (wcscmp(argv[1], L"zaehler") == 0 && argc == 3) {
        DWORD n = 0;
        char satz[64];
        HANDLE h;
        snprintf(text, sizeof text, "%lu %lld\n", (unsigned long)GetCurrentProcessId(), Qpc());
        h = CreateFileW(argv[2], GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        if (h == INVALID_HANDLE_VALUE) {
            return 3;
        }
        WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
        memset(satz, 'x', sizeof satz);
        satz[63] = '\n';
        for (;;) {
            WriteFile(h, satz, sizeof satz, &n, NULL);
        }
    }
    if (wcscmp(argv[1], L"kurz") == 0) {
        return 0;
    }
    if (wcscmp(argv[1], L"spawn") == 0 && argc >= 3) {
        return Spawn(argc - 2, argv + 2);
    }
    if (wcscmp(argv[1], L"spawndebug") == 0 && argc >= 3) {
        return SpawnDebug(argc - 2, argv + 2);
    }
    if (wcscmp(argv[1], L"serie") == 0 && argc >= 5) {
        return Serie(_wtoi(argv[2]), (DWORD)wcstoul(argv[3], NULL, 10), argc - 4, argv + 4, 1);
    }
    if (wcscmp(argv[1], L"viele") == 0 && argc >= 4) {
        return Serie(_wtoi(argv[2]), 0, argc - 3, argv + 3, 0);
    }
    if (wcscmp(argv[1], L"wx") == 0 && argc == 5) {
        return Wx(argv[2], argv[3], argv[4]);
    }
    if (wcscmp(argv[1], L"rwx") == 0) {
        return Rwx();
    }
    if (wcscmp(argv[1], L"policy") == 0) {
        return Policy();
    }
    return 2;
}
