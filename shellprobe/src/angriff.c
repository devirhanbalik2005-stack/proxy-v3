/*
 * angriff.c - ergaenzt psb_testprog um Pruefungen, die nur mit Kindprozessen Sinn haben. NUR fuer die CI.
 * Jede Zeile hat die Form <was>:ok [zahl] oder <was>:fehler <windows-fehler>.
 *
 *   token            container:<0|1> faehigkeiten:<n> im_job:<0|1> des eigenen Prozesses
 *   ausbruch         startet sich selbst mit CREATE_BREAKAWAY_FROM_JOB (soll scheitern)
 *   prozess <pid>    oeffnet einen fremden Prozess ausserhalb des Containers (soll scheitern)
 *   pipe <name>      oeffnet eine Pipe mit den Rechten des Brokers (soll scheitern)
 *   nul              oeffnet NUL lesend und schreibend
 *   pipe-neu <name>  legt eine benannte Pipe an (so arbeiten ninja und libuv)
 *   pipe-ohne        legt eine unbenannte Pipe an (CreatePipe)
 *   nul-freigeben <sid>  NUR AUSSERHALB, nur Wegwerfrechner: gibt dem Geraet NUL einen Eintrag fuer genau
 *                    diese Container-SID (S-1-15-2-...)
 *   nul-rechte       oeffnet NUL mit WRITE_DAC, koennte also dessen Rechte aendern (soll scheitern)
 *   ereignis <name>  oeffnet ein benanntes Ereignis eines Prozesses ausserhalb (G-20)
 *   breakaway-job    Gegenprobe zu ausbruch: dasselbe in einem Job, der das Loesen erlaubt
 *   warte <ms>       wartet
 *   pfad             loest den Arbeitsordner auf den Wegen auf, die Git und Rust (canonicalize) benutzen
 *   frei <exe> ...   startet das Programm losgeloest (DETACHED_PROCESS, eigene Gruppe) und wartet nicht
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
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

static int NulFreigeben(const wchar_t *fuer)
{
    char wert[8];
    PACL alt = NULL, neu = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    PSID sid = NULL;
    EXPLICIT_ACCESSW e;
    DWORD f;
    HANDLE h;
    if (GetEnvironmentVariableA("SB_CI_WEGWERFPROFIL", wert, sizeof wert) != 1 || strcmp(wert, "1") != 0 ||
        wcsncmp(fuer, L"S-1-15-2-", 9) != 0) {
        return 77;
    }
    h = CreateFileW(L"\\\\.\\NUL", READ_CONTROL | WRITE_DAC, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return Meldung("nul-freigeben", 0, GetLastError());
    }
    f = GetSecurityInfo(h, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &alt, NULL, &sd);
    if (f == ERROR_SUCCESS && !ConvertStringSidToSidW(fuer, &sid)) {
        f = GetLastError();
    }
    if (f == ERROR_SUCCESS) {
        wchar_t *text = NULL;
        if (ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &text, NULL)) {
            printf("nul-rechte vorher: %ls\n", text);
            LocalFree(text);
        }
        memset(&e, 0, sizeof e);
        e.grfAccessPermissions = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE;
        e.grfAccessMode = GRANT_ACCESS;
        e.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        e.Trustee.ptstrName = (LPWSTR)sid;
        f = SetEntriesInAclW(1, &e, alt, &neu);
    }
    if (f == ERROR_SUCCESS) {
        f = SetSecurityInfo(h, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, neu, NULL);
    }
    LocalFree(neu);
    LocalFree(sid);
    LocalFree(sd);
    CloseHandle(h);
    return Meldung("nul-freigeben", f == ERROR_SUCCESS, f);
}

/* Startet sich mit "ausbruch" in einem Job mit JOB_OBJECT_LIMIT_BREAKAWAY_OK und wartet auf das Ende. */
static int BreakawayJob(const wchar_t *selbst)
{
    wchar_t zeile[2048];
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION g;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    DWORD e = 0;
    HANDLE job = CreateJobObjectW(NULL, NULL);
    memset(&g, 0, sizeof g);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES; /* sonst fehlt die Meldung des Kindes in der Ausgabe */
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    g.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    if (job == NULL || !SetInformationJobObject(job, JobObjectExtendedLimitInformation, &g, sizeof g) ||
        swprintf(zeile, 2048, L"\"%ls\" ausbruch", selbst) < 0 ||
        !CreateProcessW(NULL, zeile, NULL, NULL, TRUE, CREATE_SUSPENDED, NULL, NULL, &si, &pi)) {
        return Meldung("breakaway-job", 0, GetLastError());
    }
    if (!AssignProcessToJobObject(job, pi.hProcess)) {
        e = GetLastError();
        TerminateProcess(pi.hProcess, 1);
    } else {
        ResumeThread(pi.hThread);
    }
    WaitForSingleObject(pi.hProcess, 20000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    CloseHandle(job);
    return Meldung("breakaway-job", e == 0, e);
}

static int Pfad(void)
{
    wchar_t ort[MAX_PATH], lang[MAX_PATH];
    HANDLE h;
    DWORD n = GetCurrentDirectoryW(MAX_PATH, ort);
    if (n == 0 || n >= MAX_PATH) {
        return Meldung("ort", 0, GetLastError());
    }
    n = GetLongPathNameW(ort, lang, MAX_PATH);
    Meldung("langer-name", n != 0, GetLastError());
    h = CreateFileW(ort, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return Meldung("ordner-oeffnen", 0, GetLastError());
    }
    n = GetFinalPathNameByHandleW(h, lang, MAX_PATH, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    Meldung("endpfad-dos", n != 0, GetLastError());
    n = GetFinalPathNameByHandleW(h, lang, MAX_PATH, FILE_NAME_OPENED | VOLUME_NAME_DOS);
    Meldung("endpfad-dos-geoeffnet", n != 0, GetLastError());
    n = GetFinalPathNameByHandleW(h, lang, MAX_PATH, FILE_NAME_NORMALIZED | VOLUME_NAME_NT);
    Meldung("endpfad-nt", n != 0, GetLastError());
    CloseHandle(h);
    return 0;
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
    if (argc == 2 && wcscmp(argv[1], L"nul") == 0) {
        HANDLE h = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        DWORD e = GetLastError();
        Meldung("nul-lesen", h != INVALID_HANDLE_VALUE, e);
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        h = CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        return Meldung("nul-schreiben", h != INVALID_HANDLE_VALUE, e);
    }
    if (argc == 3 && wcscmp(argv[1], L"nul-freigeben") == 0) {
        return NulFreigeben(argv[2]);
    }
    if (argc == 2 && wcscmp(argv[1], L"nul-rechte") == 0) {
        HANDLE h = CreateFileW(L"\\\\.\\NUL", READ_CONTROL | WRITE_DAC, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                               OPEN_EXISTING, 0, NULL);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        return Meldung("nul-rechte", h != INVALID_HANDLE_VALUE, e);
    }
    if (argc == 3 && wcscmp(argv[1], L"ereignis") == 0) {
        HANDLE h = OpenEventW(EVENT_MODIFY_STATE, FALSE, argv[2]);
        DWORD e = GetLastError();
        if (h != NULL) {
            CloseHandle(h);
        }
        return Meldung("ereignis", h != NULL, e);
    }
    if (argc == 2 && wcscmp(argv[1], L"breakaway-job") == 0) {
        if (GetModuleFileNameW(NULL, selbst, MAX_PATH) == 0) {
            return 2;
        }
        return BreakawayJob(selbst);
    }
    if (argc == 2 && wcscmp(argv[1], L"pfad") == 0) {
        return Pfad();
    }
    if (argc == 3 && wcscmp(argv[1], L"warte") == 0) {
        Sleep(wcstoul(argv[2], NULL, 10));
        return 0;
    }
    if (argc == 3 && wcscmp(argv[1], L"pipe-neu") == 0) {
        HANDLE h = CreateNamedPipeW(argv[2], PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 4096, 4096, 0, NULL);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        return Meldung("pipe-neu", h != INVALID_HANDLE_VALUE, e);
    }
    if (argc == 2 && wcscmp(argv[1], L"pipe-ohne") == 0) {
        HANDLE a = NULL, b = NULL;
        int ok = CreatePipe(&a, &b, NULL, 0);
        DWORD e = GetLastError();
        if (ok) {
            CloseHandle(a);
            CloseHandle(b);
        }
        return Meldung("pipe-ohne", ok, e);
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
