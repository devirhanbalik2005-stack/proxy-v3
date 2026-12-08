/*
 * mess.c - Messprogramm der CI-Messphase S-1 (freigegeben am 08.12.2026). KEIN Produktionscode, nicht Teil
 * des Brokers. Laeuft nur mit MESS_CI=1 (Wegwerfprofil auf einem CI-Runner).
 *
 *   mess profil anlegen|entfernen <name>     Wegwerf-AppContainer-Profil (Ausgabe SID=, ORDNER=)
 *   mess ordner <art> <pfad> <paket-sid>     legt einen Messordner an:
 *        geschuetzt          geschuetzte DACL: Benutzer, SYSTEM voll; Paket-SID ohne FILE_EXECUTE (Dateien),
 *                            ohne WRITE_DAC/WRITE_OWNER; OWNER RIGHTS nur READ_CONTROL
 *        geschuetzt_ohne_ow  wie geschuetzt, aber ohne OWNER-RIGHTS-ACE
 *        deny                normaler (erbender) Ordner plus Deny-ACE FILE_EXECUTE fuer die Paket-SID
 *        normal              normaler (erbender) Ordner
 *   mess sddl <pfad>                         gibt die Sicherheitsbeschreibung als SDDL aus
 *   mess run [optionen] -- <exe> [arg...]    startet <exe> in einem Job (optional AppContainer, Child-Process-
 *                                            Policy, ACG, Debug-Torwache, Job-Ueberwachung) und schreibt einen
 *                                            JSON-Bericht.
 *
 * Optionen fuer run:
 *   --ac <name>          im AppContainer des Profils <name> (ohne Capabilities)
 *   --restricted         PROCESS_CREATION_CHILD_PROCESS_RESTRICTED
 *   --acg                PROCESS_CREATION_MITIGATION_POLICY_PROHIBIT_DYNAMIC_CODE_ALWAYS_ON
 *   --debug log|gate     DEBUG_PROCESS: alle Prozesse protokollieren | nicht erlaubte vor dem Lauf beenden
 *   --kill msg|poll      Job-Ueberwachung: nicht erlaubte Prozesse nach Meldung bzw. Abfrage beenden
 *   --allow <datei>      erlaubte Programme (UTF-8, ein absoluter Pfad je Zeile), Vergleich per Datei-ID
 *   --poll <ms>          Abfrageintervall Prozessliste/Abrechnung (0 = Dauerschleife, -1 = aus; Standard 5)
 *   --detached, --cwd, --stdout, --toolchain, --temp, --env K=V, --timeout <ms>, --limit <n>, --bericht <datei>
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
#include <userenv.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#define MAX_PROZ 4096
#define MAX_ERLAUBT 64
#define MAX_VERLAUF 8192

typedef struct {
    DWORD pid;
    wchar_t bild[MAX_PATH];
    LONGLONG t_msg, t_poll, t_debug, t_pruef, t_kill, t_exit_msg;
    int erlaubt;   /* 1 ja, 0 nein, -1 nicht pruefbar, -2 nicht geprueft */
    int getoetet;
    DWORD pruef_fehler;
} Proz;

static struct {
    CRITICAL_SECTION cs;
    Proz p[MAX_PROZ];
    int n;
    HANDLE job, port;
    LONGLONG verlauf_t[MAX_VERLAUF];
    DWORD verlauf_total[MAX_VERLAUF];
    int verlauf_n;
    DWORD liste_max_zugeordnet, liste_max_in_liste;
    LONG meldungen_new, meldungen_exit, meldungen_zero, meldungen_limit;
    volatile LONG stopp;
    HANDLE ereignis_null;
    int kill_msg, kill_poll, gate, debug;
    int poll_ms;
    FILE_ID_INFO erlaubt_id[MAX_ERLAUBT];
    HANDLE erlaubt_h[MAX_ERLAUBT];
    wchar_t erlaubt_pfad[MAX_ERLAUBT][MAX_PATH];
    int erlaubt_n;
    int debug_zeit_ueberschritten; /* DebugSchleife endete durch Zeitablauf, nicht durch Ende aller Prozesse */
    DWORD waechter_ms;
    /* M2-F (AP 3): Abgleich Job-Prozessliste gegen Torwache. Ein Prozess, der laenger als abgleich_ms in der
     * Liste steht, ohne dass die Torwache ihn gesehen hat, beendet den ganzen Job (nachtraeglich, fail-closed). */
    int abgleich_ms;
    volatile LONG abgleich_ausgeloest;
    DWORD abgleich_pid;
    LONGLONG t_abgleich;
    const char *debug_ende; /* Grund des Endes der Debug-Schleife */
} G;

static LONGLONG Qpc(void)
{
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}

static LONGLONG G_qpc_frequenz(void)
{
    static LONGLONG f = 0;
    if (f == 0) {
        LARGE_INTEGER x;
        QueryPerformanceFrequency(&x);
        f = x.QuadPart;
    }
    return f;
}

static int CiErlaubt(void)
{
    char w[8];
    return GetEnvironmentVariableA("MESS_CI", w, sizeof w) == 1 && w[0] == '1';
}

/* ------------------------------------------------------------------------------------------ */
/* JSON                                                                                       */
/* ------------------------------------------------------------------------------------------ */
static void JsonText(FILE *f, const wchar_t *w)
{
    char u[3 * MAX_PATH + 8];
    int i, n = WideCharToMultiByte(CP_UTF8, 0, w, -1, u, (int)sizeof u, NULL, NULL);
    fputc('"', f);
    for (i = 0; i < n - 1; ++i) {
        unsigned char c = (unsigned char)u[i];
        if (c == '"' || c == '\\') {
            fputc('\\', f);
            fputc(c, f);
        } else if (c < 0x20) {
            fprintf(f, "\\u%04x", c);
        } else {
            fputc(c, f);
        }
    }
    fputc('"', f);
}

/* ------------------------------------------------------------------------------------------ */
/* Prozesstabelle und Pruefung                                                                */
/* ------------------------------------------------------------------------------------------ */
static Proz *Eintrag(DWORD pid)
{
    int i;
    for (i = G.n - 1; i >= 0; --i) {
        if (G.p[i].pid == pid) {
            return &G.p[i];
        }
    }
    if (G.n >= MAX_PROZ) {
        return NULL;
    }
    memset(&G.p[G.n], 0, sizeof G.p[0]);
    G.p[G.n].pid = pid;
    G.p[G.n].erlaubt = -2;
    return &G.p[G.n++];
}

static int IdGleich(const FILE_ID_INFO *a, const FILE_ID_INFO *b)
{
    return a->VolumeSerialNumber == b->VolumeSerialNumber && memcmp(&a->FileId, &b->FileId, sizeof a->FileId) == 0;
}

static int HandleErlaubt(HANDLE datei)
{
    FILE_ID_INFO id;
    int i;
    if (!GetFileInformationByHandleEx(datei, FileIdInfo, &id, sizeof id)) {
        return -1;
    }
    for (i = 0; i < G.erlaubt_n; ++i) {
        if (IdGleich(&id, &G.erlaubt_id[i])) {
            return 1;
        }
    }
    return 0;
}

/* Prueft einen Prozess des Jobs ueber Prozess-Handle und Bildpfad (Job-Ueberwachung). */
static void ProzessPruefen(DWORD pid, int toeten)
{
    HANDLE h, d;
    wchar_t bild[MAX_PATH];
    DWORD n = MAX_PATH, fehler = 0;
    int erlaubt = -1;
    BOOL im_job = FALSE;
    Proz *e;
    h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE, FALSE, pid);
    bild[0] = L'\0';
    if (h == NULL) {
        fehler = GetLastError();
    } else if (!IsProcessInJob(h, G.job, &im_job) || !im_job) {
        fehler = 0xFFFF0001;   /* PID gehoert nicht (mehr) zum Job */
    } else if (!QueryFullProcessImageNameW(h, 0, bild, &n)) {
        fehler = GetLastError();
    } else {
        d = CreateFileW(bild, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                        OPEN_EXISTING, 0, NULL);
        if (d == INVALID_HANDLE_VALUE) {
            fehler = GetLastError();
        } else {
            erlaubt = HandleErlaubt(d);
            CloseHandle(d);
        }
    }
    EnterCriticalSection(&G.cs);
    e = Eintrag(pid);
    if (e != NULL) {
        if (e->erlaubt == -2 || e->erlaubt == -1) {
            e->erlaubt = erlaubt;
            e->pruef_fehler = fehler;
            e->t_pruef = Qpc();
            if (bild[0] != L'\0') {
                wcsncpy(e->bild, bild, MAX_PATH - 1);
            }
        }
    }
    LeaveCriticalSection(&G.cs);
    if (toeten && erlaubt != 1 && h != NULL) {
        if (TerminateProcess(h, 0xDEAD0005)) {
            EnterCriticalSection(&G.cs);
            e = Eintrag(pid);
            if (e != NULL && e->t_kill == 0) {
                e->t_kill = Qpc();
                e->getoetet = 1;
            }
            LeaveCriticalSection(&G.cs);
        }
    }
    if (h != NULL) {
        CloseHandle(h);
    }
}

static DWORD WINAPI MeldungsThread(LPVOID p)
{
    DWORD msg;
    ULONG_PTR key;
    LPOVERLAPPED ov;
    (void)p;
    while (GetQueuedCompletionStatus(G.port, &msg, &key, &ov, INFINITE)) {
        LONGLONG t = Qpc();
        DWORD pid = (DWORD)(ULONG_PTR)ov;
        Proz *e;
        if (key == 2) {
            break;   /* Stopp */
        }
        switch (msg) {
        case JOB_OBJECT_MSG_NEW_PROCESS:
            InterlockedIncrement(&G.meldungen_new);
            EnterCriticalSection(&G.cs);
            e = Eintrag(pid);
            if (e != NULL && e->t_msg == 0) e->t_msg = t;
            LeaveCriticalSection(&G.cs);
            if (G.kill_msg) {
                ProzessPruefen(pid, 1);
            }
            break;
        case JOB_OBJECT_MSG_EXIT_PROCESS:
        case JOB_OBJECT_MSG_ABNORMAL_EXIT_PROCESS:
            InterlockedIncrement(&G.meldungen_exit);
            EnterCriticalSection(&G.cs);
            e = Eintrag(pid);
            if (e != NULL && e->t_exit_msg == 0) e->t_exit_msg = t;
            LeaveCriticalSection(&G.cs);
            break;
        case JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO:
            InterlockedIncrement(&G.meldungen_zero);
            SetEvent(G.ereignis_null);
            break;
        case JOB_OBJECT_MSG_ACTIVE_PROCESS_LIMIT:
            InterlockedIncrement(&G.meldungen_limit);
            break;
        default:
            break;
        }
    }
    return 0;
}

static DWORD WINAPI AbfrageThread(LPVOID p)
{
    struct {
        JOBOBJECT_BASIC_PROCESS_ID_LIST l;
        ULONG_PTR mehr[1023];
    } liste;
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    DWORD letzter_total = 0;
    (void)p;
    while (!G.stopp) {
        LONGLONG t = Qpc();
        DWORD i;
        if (QueryInformationJobObject(G.job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL) &&
            acc.TotalProcesses != letzter_total) {
            letzter_total = acc.TotalProcesses;
            EnterCriticalSection(&G.cs);
            if (G.verlauf_n < MAX_VERLAUF) {
                G.verlauf_t[G.verlauf_n] = t;
                G.verlauf_total[G.verlauf_n] = acc.TotalProcesses;
                ++G.verlauf_n;
            }
            LeaveCriticalSection(&G.cs);
        }
        memset(&liste, 0, sizeof liste);
        if (QueryInformationJobObject(G.job, JobObjectBasicProcessIdList, &liste, sizeof liste, NULL) ||
            GetLastError() == ERROR_MORE_DATA) {
            if (liste.l.NumberOfAssignedProcesses > G.liste_max_zugeordnet)
                G.liste_max_zugeordnet = liste.l.NumberOfAssignedProcesses;
            if (liste.l.NumberOfProcessIdsInList > G.liste_max_in_liste)
                G.liste_max_in_liste = liste.l.NumberOfProcessIdsInList;
            for (i = 0; i < liste.l.NumberOfProcessIdsInList; ++i) {
                DWORD pid = (DWORD)liste.l.ProcessIdList[i];
                Proz *e;
                int neu;
                int ungesehen = 0;
                EnterCriticalSection(&G.cs);
                e = Eintrag(pid);
                neu = e != NULL && e->t_poll == 0;
                if (neu) e->t_poll = t;
                if (G.gate && G.abgleich_ms > 0 && e != NULL && e->t_debug == 0 && e->t_poll != 0 &&
                    (t - e->t_poll) * 1000 > (LONGLONG)G.abgleich_ms * G_qpc_frequenz())
                    ungesehen = 1;
                LeaveCriticalSection(&G.cs);
                if (ungesehen && InterlockedCompareExchange(&G.abgleich_ausgeloest, 1, 0) == 0) {
                    /* Prozess im Job, den die Torwache nie gesehen hat: ganzen Job beenden */
                    TerminateJobObject(G.job, 0xDEAD0009);
                    G.t_abgleich = Qpc();
                    G.abgleich_pid = pid;
                }
                if (neu && G.kill_poll) {
                    ProzessPruefen(pid, 1);
                } else if (neu && !G.kill_msg && !G.gate) {
                    ProzessPruefen(pid, 0);   /* nur Bildpfad erfassen */
                }
            }
        }
        if (G.poll_ms > 0) {
            Sleep((DWORD)G.poll_ms);
        } else {
            SwitchToThread();
        }
    }
    return 0;
}

/* ------------------------------------------------------------------------------------------ */
/* Allowlist                                                                                  */
/* ------------------------------------------------------------------------------------------ */
static int AllowLaden(const wchar_t *datei)
{
    FILE *f = _wfopen(datei, L"rb");
    char zeile[2048];
    if (f == NULL) {
        fwprintf(stderr, L"allow: %ls nicht lesbar\n", datei);
        return 0;
    }
    while (fgets(zeile, sizeof zeile, f) != NULL && G.erlaubt_n < MAX_ERLAUBT) {
        size_t l = strlen(zeile);
        wchar_t *w = G.erlaubt_pfad[G.erlaubt_n];
        HANDLE h;
        while (l > 0 && (zeile[l - 1] == '\n' || zeile[l - 1] == '\r' || zeile[l - 1] == ' ')) zeile[--l] = '\0';
        if (l == 0 || zeile[0] == '#') continue;
        if (MultiByteToWideChar(CP_UTF8, 0, zeile, -1, w, MAX_PATH) == 0) continue;
        /* gehalten mit FILE_SHARE_READ: waehrend des Laufs nicht austauschbar */
        h = CreateFileW(w, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        if (h == INVALID_HANDLE_VALUE ||
            !GetFileInformationByHandleEx(h, FileIdInfo, &G.erlaubt_id[G.erlaubt_n], sizeof(FILE_ID_INFO))) {
            fwprintf(stderr, L"allow: %ls nicht oeffenbar (%lu)\n", w, GetLastError());
            if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
            continue;
        }
        G.erlaubt_h[G.erlaubt_n++] = h;
    }
    fclose(f);
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Befehlszeile und Umgebung                                                                  */
/* ------------------------------------------------------------------------------------------ */
static void ArgAn(wchar_t *z, size_t n, const wchar_t *a)
{
    size_t p = wcslen(z), i, bs;
    int quote = a[0] == L'\0' || wcspbrk(a, L" \t\n\v\"") != NULL;
    if (p > 0 && p + 1 < n) z[p++] = L' ';
    if (quote && p + 1 < n) z[p++] = L'"';
    for (i = 0; a[i] != L'\0' && p + 4 < n; ++i) {
        bs = 0;
        while (a[i] == L'\\') {
            ++bs;
            ++i;
        }
        if (a[i] == L'\0') {
            if (quote) bs *= 2;
            while (bs-- > 0 && p + 2 < n) z[p++] = L'\\';
            break;
        }
        if (a[i] == L'"') bs = bs * 2 + 1;
        while (bs-- > 0 && p + 2 < n) z[p++] = L'\\';
        z[p++] = a[i];
    }
    if (quote && p + 1 < n) z[p++] = L'"';
    z[p] = L'\0';
}

static int Vergleich(const void *a, const void *b)
{
    return _wcsicmp(*(const wchar_t *const *)a, *(const wchar_t *const *)b);
}

/* LOCALAPPDATA fuer einen AppContainer-Start: Windows bildet daraus im Container
 * <LOCALAPPDATA>\Packages\<Name>\AC. Fehlt die Variable im Block, scheitert CreateProcessW mit 203
 * (ERROR_ENVVAR_NOT_FOUND; Messlauf 47954761566). Der Broker setzt sie ebenso (sb_kern.c, Modus 0).
 * Ableitung aus dem Profilordner, sonst Wert des Aufrufers. */
static int LokalAusProfil(PSID sid, wchar_t *aus, size_t n)
{
    wchar_t *text = NULL, *ordner = NULL, *p;
    int ok = 0;
    aus[0] = L'\0';
    if (ConvertSidToStringSidW(sid, &text) && SUCCEEDED(GetAppContainerFolderPath(text, &ordner))) {
        p = wcsstr(ordner, L"\\Packages\\");
        if (p != NULL && (size_t)(p - ordner) < n) {
            wcsncpy(aus, ordner, (size_t)(p - ordner));
            aus[p - ordner] = L'\0';
            ok = 1;
        }
    }
    if (ordner != NULL) CoTaskMemFree(ordner);
    if (text != NULL) LocalFree(text);
    if (!ok) ok = GetEnvironmentVariableW(L"LOCALAPPDATA", aus, (DWORD)n) > 0;
    return ok;
}

static wchar_t *Umgebung(const wchar_t *toolchain, const wchar_t *temp, const wchar_t *lokal, wchar_t **extra,
                         int extra_n)
{
    static wchar_t e_path[4096], e_root[MAX_PATH + 16], e_temp[MAX_PATH + 8], e_tmp[MAX_PATH + 8],
        e_lad[MAX_PATH + 16];
    wchar_t sysroot[MAX_PATH];
    const wchar_t *e[40];
    int n = 0, i;
    size_t gesamt = 1, pos = 0;
    wchar_t *block;
    GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH);
    if (toolchain != NULL) {
        swprintf(e_path, 4096, L"PATH=%ls\\bin;%ls\\System32;%ls", toolchain, sysroot, sysroot);
    } else {
        swprintf(e_path, 4096, L"PATH=%ls\\System32;%ls", sysroot, sysroot);
    }
    swprintf(e_root, MAX_PATH + 16, L"SystemRoot=%ls", sysroot);
    e[n++] = e_path;
    e[n++] = e_root;
    if (lokal != NULL && lokal[0] != L'\0') {
        swprintf(e_lad, MAX_PATH + 16, L"LOCALAPPDATA=%ls", lokal);
        e[n++] = e_lad;
    }
    if (temp != NULL) {
        swprintf(e_temp, MAX_PATH + 8, L"TEMP=%ls", temp);
        swprintf(e_tmp, MAX_PATH + 8, L"TMP=%ls", temp);
        e[n++] = e_temp;
        e[n++] = e_tmp;
    }
    for (i = 0; i < extra_n && n < 40; ++i) e[n++] = extra[i];
    qsort((void *)e, (size_t)n, sizeof e[0], Vergleich);
    for (i = 0; i < n; ++i) gesamt += wcslen(e[i]) + 1;
    block = (wchar_t *)calloc(gesamt + 1, sizeof(wchar_t));
    if (block == NULL) return NULL;
    for (i = 0; i < n; ++i) {
        wcscpy(block + pos, e[i]);
        pos += wcslen(e[i]) + 1;
    }
    block[pos] = L'\0';
    return block;
}

/* ------------------------------------------------------------------------------------------ */
/* Unterbefehle                                                                               */
/* ------------------------------------------------------------------------------------------ */
static int Profil(int argc, wchar_t **argv)
{
    PSID sid = NULL;
    HRESULT hr;
    if (argc != 4) return 2;
    if (wcscmp(argv[2], L"anlegen") == 0) {
        wchar_t *text = NULL, *ordner = NULL;
        hr = CreateAppContainerProfile(argv[3], argv[3], L"proxy messphase", NULL, 0, &sid);
        if (hr == HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)) {
            hr = DeriveAppContainerSidFromAppContainerName(argv[3], &sid);
        }
        if (FAILED(hr) || !ConvertSidToStringSidW(sid, &text) || FAILED(GetAppContainerFolderPath(text, &ordner))) {
            fprintf(stderr, "profil: 0x%08lX\n", (unsigned long)hr);
            return 3;
        }
        wprintf(L"SID=%ls\nORDNER=%ls\n", text, ordner);
        LocalFree(text);
        CoTaskMemFree(ordner);
        FreeSid(sid);
        return 0;
    }
    if (wcscmp(argv[2], L"entfernen") == 0) {
        hr = DeleteAppContainerProfile(argv[3]);
        printf("entfernt 0x%08lX\n", (unsigned long)hr);
        return SUCCEEDED(hr) ? 0 : 3;
    }
    return 2;
}

static int Sddl(const wchar_t *pfad)
{
    PSECURITY_DESCRIPTOR sd = NULL;
    wchar_t *text = NULL;
    DWORD r = GetNamedSecurityInfoW(pfad, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                                    NULL, NULL, NULL, NULL, &sd);
    if (r != ERROR_SUCCESS ||
        !ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1,
                                                              OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                                                              &text, NULL)) {
        fprintf(stderr, "sddl: %lu\n", (unsigned long)(r != ERROR_SUCCESS ? r : GetLastError()));
        return 3;
    }
    wprintf(L"%ls\n", text);
    LocalFree(text);
    LocalFree(sd);
    return 0;
}

static wchar_t *EigeneSid(void)
{
    HANDLE t;
    BYTE puffer[256];
    DWORD n = 0;
    wchar_t *text = NULL;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        if (GetTokenInformation(t, TokenUser, puffer, sizeof puffer, &n)) {
            ConvertSidToStringSidW(((TOKEN_USER *)puffer)->User.Sid, &text);
        }
        CloseHandle(t);
    }
    return text;
}

static int Ordner(int argc, wchar_t **argv)
{
    wchar_t sddl[1024];
    wchar_t *user;
    SECURITY_ATTRIBUTES sa;
    PSECURITY_DESCRIPTOR sd = NULL;
    const wchar_t *art, *pfad, *pkg;
    if (argc != 5) return 2;
    art = argv[2];
    pfad = argv[3];
    pkg = argv[4];
    user = EigeneSid();
    if (user == NULL) return 3;
    /* Ordner (CI, ohne IO): 0x1301FF = Liste, Datei/Ordner anlegen, EA, Traverse, Kind loeschen, Attribute,
     * DELETE, READ_CONTROL, SYNCHRONIZE.  Dateien (OI IO): 0x13019F = lesen, schreiben, anhaengen, EA,
     * Attribute, DELETE, READ_CONTROL, SYNCHRONIZE - OHNE FILE_EXECUTE (0x20), WRITE_DAC, WRITE_OWNER. */
    if (wcscmp(art, L"geschuetzt") == 0 || wcscmp(art, L"geschuetzt_ohne_ow") == 0) {
        swprintf(sddl, 1024, L"D:P(A;OICI;FA;;;%ls)(A;OICI;FA;;;SY)(A;CI;0x1301FF;;;%ls)(A;OICIIO;0x13019F;;;%ls)%ls",
                 user, pkg, pkg, wcscmp(art, L"geschuetzt") == 0 ? L"(A;OICI;RC;;;OW)" : L"");
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL)) {
            fprintf(stderr, "sddl ungueltig %lu\n", (unsigned long)GetLastError());
            return 3;
        }
        sa.nLength = sizeof sa;
        sa.lpSecurityDescriptor = sd;
        sa.bInheritHandle = FALSE;
        if (!CreateDirectoryW(pfad, &sa)) {
            fprintf(stderr, "anlegen %lu\n", (unsigned long)GetLastError());
            return 3;
        }
        LocalFree(sd);
    } else if (wcscmp(art, L"deny") == 0 || wcscmp(art, L"normal") == 0) {
        if (!CreateDirectoryW(pfad, NULL)) {
            fprintf(stderr, "anlegen %lu\n", (unsigned long)GetLastError());
            return 3;
        }
        if (wcscmp(art, L"deny") == 0) {
            PACL dacl = NULL;
            BOOL vorhanden = FALSE, standard = FALSE;
            DWORD r;
            swprintf(sddl, 1024, L"D:(D;OICI;0x20;;;%ls)", pkg);
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &sd, NULL) ||
                !GetSecurityDescriptorDacl(sd, &vorhanden, &dacl, &standard)) {
                return 3;
            }
            /* UNPROTECTED: die vererbten ACEs (Paket-SID Vollzugriff im AC-Profil) bleiben erhalten */
            r = SetNamedSecurityInfoW((LPWSTR)pfad, SE_FILE_OBJECT,
                                      DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION, NULL, NULL,
                                      dacl, NULL);
            LocalFree(sd);
            if (r != ERROR_SUCCESS) {
                fprintf(stderr, "deny %lu\n", (unsigned long)r);
                return 3;
            }
        }
    } else {
        return 2;
    }
    LocalFree(user);
    return Sddl(pfad);
}

/* Waechter: beendet den Job und das Messprogramm, falls ein Lauf haengt (Lauf 47976776558). */
static DWORD WINAPI Waechter(LPVOID p)
{
    (void)p;
    Sleep(G.waechter_ms);
    if (G.job != NULL) TerminateJobObject(G.job, 0xDEAD0008);
    fprintf(stderr, "Waechter: Lauf nach %lu ms abgebrochen\n", (unsigned long)G.waechter_ms);
    fflush(stderr);
    ExitProcess(1003);
}

/* ------------------------------------------------------------------------------------------ */
/* run                                                                                        */
/* ------------------------------------------------------------------------------------------ */
static void Bericht(const wchar_t *datei, DWORD root_pid, DWORD root_exit, LONGLONG t0, LONGLONG t1,
                    int debug_prozesse, int rest_beendet, DWORD start_fehler)
{
    FILE *f = _wfopen(datei, L"wb");
    LARGE_INTEGER fr;
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    int i, geprueft = 0;
    if (f == NULL) return;
    QueryPerformanceFrequency(&fr);
    memset(&acc, 0, sizeof acc);
    QueryInformationJobObject(G.job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL);
    for (i = 0; i < G.n; ++i) {
        if (G.p[i].erlaubt == 1 || G.p[i].erlaubt == 0) ++geprueft;
    }
    fprintf(f, "{\"qpc_frequenz\":%lld,\"t_start\":%lld,\"t_ende\":%lld,\"root_pid\":%lu,\"root_exit\":%lu,"
               "\"start_fehler\":%lu,\"total_processes\":%lu,\"total_terminated\":%lu,\"active\":%lu,"
               "\"meldungen_new\":%ld,\"meldungen_exit\":%ld,\"meldungen_zero\":%ld,\"meldungen_limit\":%ld,"
               "\"liste_max_zugeordnet\":%lu,\"liste_max_in_liste\":%lu,\"debug_prozesse\":%d,\"geprueft\":%d,"
               "\"rest_beendet\":%d,\"poll_ms\":%d,\"debug_zeit_ueberschritten\":%d,\"debug_ende\":\"%s\","
               "\"abgleich_ms\":%d,\"abgleich_ausgeloest\":%ld,\"abgleich_pid\":%lu,\"t_abgleich\":%lld,"
               "\"waechter_ms\":%lu,\"verlauf\":[",
            fr.QuadPart, t0, t1, (unsigned long)root_pid, (unsigned long)root_exit, (unsigned long)start_fehler,
            (unsigned long)acc.TotalProcesses, (unsigned long)acc.TotalTerminatedProcesses,
            (unsigned long)acc.ActiveProcesses, G.meldungen_new, G.meldungen_exit, G.meldungen_zero,
            G.meldungen_limit, (unsigned long)G.liste_max_zugeordnet, (unsigned long)G.liste_max_in_liste,
            debug_prozesse, geprueft, rest_beendet, G.poll_ms, G.debug_zeit_ueberschritten,
            G.debug_ende != NULL ? G.debug_ende : "", G.abgleich_ms, G.abgleich_ausgeloest,
            (unsigned long)G.abgleich_pid, G.t_abgleich, (unsigned long)G.waechter_ms);
    for (i = 0; i < G.verlauf_n; ++i) {
        fprintf(f, "%s[%lu,%lld]", i ? "," : "", (unsigned long)G.verlauf_total[i], G.verlauf_t[i]);
    }
    fprintf(f, "],\"prozesse\":[");
    for (i = 0; i < G.n; ++i) {
        Proz *e = &G.p[i];
        fprintf(f, "%s{\"pid\":%lu,\"bild\":", i ? "," : "", (unsigned long)e->pid);
        JsonText(f, e->bild);
        fprintf(f, ",\"t_msg\":%lld,\"t_poll\":%lld,\"t_debug\":%lld,\"t_pruef\":%lld,\"t_kill\":%lld,"
                   "\"t_exit_msg\":%lld,\"erlaubt\":%d,\"getoetet\":%d,\"pruef_fehler\":%lu}",
                e->t_msg, e->t_poll, e->t_debug, e->t_pruef, e->t_kill, e->t_exit_msg, e->erlaubt, e->getoetet,
                (unsigned long)e->pruef_fehler);
    }
    fprintf(f, "]}\n");
    fclose(f);
}

/* Ende der Debug-Schleife: Wurzel beendet und kein aktiver Prozess mehr im Job. Die Zaehlung ueber
 * EXIT_PROCESS_DEBUG_EVENT allein endete nie, wenn die Torwache einen Prozess im
 * CREATE_PROCESS_DEBUG_EVENT beendet hatte (Lauf 48010155566: 50 von 50 Laeufen bis zum Zeitlimit). */
static int JobLeer(void)
{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
    return QueryInformationJobObject(G.job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL) &&
           acc.ActiveProcesses == 0;
}

/* AP 3, M2-K: Ende der Schleife. Lauf 48035638250 (M2): alle 50 Laeufe bis zum Zeitlimit von 60 s, weil
 * root_weg nur nach einem Debug-Ereignis gesetzt wurde. Ist das EXIT-Ereignis der Wurzel das letzte Ereignis
 * (Wurzel ohne Konsole, kein conhost), ist die Wurzel beim Pruefen direkt nach ContinueDebugEvent oft noch nicht
 * signalisiert; danach kam kein Ereignis mehr, der Zeitablauf-Zweig pruefte die Wurzel nicht neu.
 * Jetzt: Zustand der Wurzel und des Jobs wird in jedem Durchlauf, auch nach Zeitablauf, neu ermittelt. */
static int DebugFertig(HANDLE root, int aktiv, int *root_weg)
{
    if (!*root_weg && WaitForSingleObject(root, 0) == WAIT_OBJECT_0) *root_weg = 1;
    if (!*root_weg) return 0;
    if (aktiv <= 0) { G.debug_ende = "wurzel_und_zaehler"; return 1; }
    if (JobLeer()) { G.debug_ende = "wurzel_und_job_leer"; return 1; }
    return 0;
}

static int DebugSchleife(HANDLE root, DWORD timeout_ms, int *debug_prozesse)
{
    DEBUG_EVENT ev;
    ULONGLONG bis = GetTickCount64() + timeout_ms;
    DWORD root_pid = GetProcessId(root);
    int aktiv = 0, root_weg = 0;
    while (GetTickCount64() < bis) {
        DWORD weiter = DBG_CONTINUE;
        if (!WaitForDebugEvent(&ev, 50)) {
            if (DebugFertig(root, aktiv, &root_weg)) return 1;
            if (G.abgleich_ausgeloest && JobLeer()) { G.debug_ende = "abgleich_job_beendet"; return 1; }
            continue;
        }
        switch (ev.dwDebugEventCode) {
        case CREATE_PROCESS_DEBUG_EVENT: {
            LONGLONG t = Qpc();
            Proz *e;
            wchar_t bild[MAX_PATH];
            int erlaubt = -1;
            bild[0] = L'\0';
            ++aktiv;
            ++*debug_prozesse;
            if (ev.u.CreateProcessInfo.hFile != NULL) {
                if (GetFinalPathNameByHandleW(ev.u.CreateProcessInfo.hFile, bild, MAX_PATH, FILE_NAME_NORMALIZED) == 0)
                    bild[0] = L'\0';
                erlaubt = HandleErlaubt(ev.u.CreateProcessInfo.hFile);
                CloseHandle(ev.u.CreateProcessInfo.hFile);
            }
            EnterCriticalSection(&G.cs);
            e = Eintrag(ev.dwProcessId);
            if (e != NULL) {
                e->t_debug = t;
                if (bild[0] != L'\0') wcsncpy(e->bild, bild, MAX_PATH - 1);
                if (G.gate) {
                    e->erlaubt = erlaubt;
                    e->t_pruef = Qpc();
                }
            }
            LeaveCriticalSection(&G.cs);
            if (G.gate && erlaubt != 1) {
                /* Torwache: der Prozess steht im Debug-Ereignis; beenden, bevor er weiterlaeuft */
                HANDLE h = OpenProcess(PROCESS_TERMINATE, FALSE, ev.dwProcessId);
                if (h != NULL && TerminateProcess(h, 0xDEAD0006)) {
                    EnterCriticalSection(&G.cs);
                    e = Eintrag(ev.dwProcessId);
                    if (e != NULL) {
                        e->t_kill = Qpc();
                        e->getoetet = 1;
                    }
                    LeaveCriticalSection(&G.cs);
                }
                if (h != NULL) CloseHandle(h);
            }
            break;
        }
        case LOAD_DLL_DEBUG_EVENT:
            if (ev.u.LoadDll.hFile != NULL) CloseHandle(ev.u.LoadDll.hFile);
            break;
        case EXCEPTION_DEBUG_EVENT:
            if (ev.u.Exception.ExceptionRecord.ExceptionCode != EXCEPTION_BREAKPOINT &&
                ev.u.Exception.ExceptionRecord.ExceptionCode != 0x4000001F /* STATUS_WX86_BREAKPOINT */) {
                weiter = DBG_EXCEPTION_NOT_HANDLED;
            }
            break;
        case EXIT_PROCESS_DEBUG_EVENT:
            --aktiv;
            if (ev.dwProcessId == root_pid) root_weg = 1;   /* EXIT der Wurzel selbst */
            break;
        default:
            break;
        }
        ContinueDebugEvent(ev.dwProcessId, ev.dwThreadId, weiter);
        if (DebugFertig(root, aktiv, &root_weg)) return 1;
    }
    G.debug_ende = "zeitlimit";
    return DebugFertig(root, aktiv, &root_weg);
}

static int Run(int argc, wchar_t **argv)
{
    const wchar_t *ac = NULL, *cwd = NULL, *aus = NULL, *toolchain = NULL, *temp = NULL, *bericht = NULL;
    const wchar_t *allow = NULL;
    wchar_t *extra[32];
    int extra_n = 0, restricted = 0, acg = 0, detached = 0, rt = 0, i, start = -1, debug_prozesse = 0, rest = 0;
    HANDLE rt_token = NULL;
    BOOL gestartet;
    DWORD timeout = 600000, limit = 64, root_exit = 0xFFFFFFFF, start_fehler = 0;
    PSID sid = NULL;
    SECURITY_CAPABILITIES sc;
    STARTUPINFOEXW si;
    PROCESS_INFORMATION pi;
    SIZE_T groesse = 0;
    HANDLE erben[2], ein, ausgabe, threads[2];
    SECURITY_ATTRIBUTES sa;
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION ext;
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT acp;
    DWORD policy = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
    DWORD64 mitigation = PROCESS_CREATION_MITIGATION_POLICY_PROHIBIT_DYNAMIC_CODE_ALWAYS_ON;
    wchar_t *zeile, *umgebung, lokal[MAX_PATH];
    LONGLONG t0, t1;
    DWORD flags;

    G.poll_ms = 5;
    for (i = 2; i < argc; ++i) {
        const wchar_t *a = argv[i];
        const wchar_t *w = i + 1 < argc ? argv[i + 1] : NULL;
        if (wcscmp(a, L"--") == 0) { start = i + 1; break; }
        else if (wcscmp(a, L"--restricted") == 0) restricted = 1;
        else if (wcscmp(a, L"--acg") == 0) acg = 1;
        else if (wcscmp(a, L"--detached") == 0) detached = 1;
        else if (wcscmp(a, L"--rt") == 0) rt = 1;
        else if (w == NULL) return 2;
        else if (wcscmp(a, L"--ac") == 0) { ac = w; ++i; }
        else if (wcscmp(a, L"--debug") == 0) { G.debug = 1; G.gate = wcscmp(w, L"gate") == 0; ++i; }
        else if (wcscmp(a, L"--kill") == 0) { G.kill_msg = wcscmp(w, L"msg") == 0; G.kill_poll = wcscmp(w, L"poll") == 0; ++i; }
        else if (wcscmp(a, L"--allow") == 0) { allow = w; ++i; }
        else if (wcscmp(a, L"--poll") == 0) { G.poll_ms = _wtoi(w); ++i; }
        else if (wcscmp(a, L"--abgleich") == 0) { G.abgleich_ms = _wtoi(w); ++i; }
        else if (wcscmp(a, L"--cwd") == 0) { cwd = w; ++i; }
        else if (wcscmp(a, L"--stdout") == 0) { aus = w; ++i; }
        else if (wcscmp(a, L"--toolchain") == 0) { toolchain = w; ++i; }
        else if (wcscmp(a, L"--temp") == 0) { temp = w; ++i; }
        else if (wcscmp(a, L"--env") == 0) { if (extra_n < 32) extra[extra_n++] = (wchar_t *)w; ++i; }
        else if (wcscmp(a, L"--timeout") == 0) { timeout = (DWORD)wcstoul(w, NULL, 10); ++i; }
        else if (wcscmp(a, L"--limit") == 0) { limit = (DWORD)wcstoul(w, NULL, 10); ++i; }
        else if (wcscmp(a, L"--bericht") == 0) { bericht = w; ++i; }
        else return 2;
    }
    if (start < 0 || start >= argc) return 2;
    if (allow != NULL && !AllowLaden(allow)) return 3;

    InitializeCriticalSection(&G.cs);
    G.ereignis_null = CreateEventW(NULL, TRUE, FALSE, NULL);
    G.job = CreateJobObjectW(NULL, NULL);
    G.port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    memset(&ext, 0, sizeof ext);
    ext.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    ext.BasicLimitInformation.ActiveProcessLimit = limit;
    acp.CompletionKey = (PVOID)1;
    acp.CompletionPort = G.port;
    if (G.job == NULL || G.port == NULL ||
        !SetInformationJobObject(G.job, JobObjectExtendedLimitInformation, &ext, sizeof ext) ||
        !SetInformationJobObject(G.job, JobObjectAssociateCompletionPortInformation, &acp, sizeof acp)) {
        fprintf(stderr, "job %lu\n", (unsigned long)GetLastError());
        return 3;
    }
    G.waechter_ms = timeout + 30000;   /* AP 3: 120 s je Start, Waechter bei 150 s */
    CloseHandle(CreateThread(NULL, 0, Waechter, NULL, 0, NULL));
    threads[0] = CreateThread(NULL, 0, MeldungsThread, NULL, 0, NULL);
    threads[1] = G.poll_ms >= 0 ? CreateThread(NULL, 0, AbfrageThread, NULL, 0, NULL) : NULL;

    sa.nLength = sizeof sa;
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    ein = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
    ausgabe = aus != NULL ? CreateFileW(aus, GENERIC_WRITE, FILE_SHARE_READ, &sa, CREATE_ALWAYS, 0, NULL)
                          : CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
    erben[0] = ein;
    erben[1] = ausgabe;

    memset(&si, 0, sizeof si);
    si.StartupInfo.cb = sizeof si;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = ein;
    si.StartupInfo.hStdOutput = ausgabe;
    si.StartupInfo.hStdError = ausgabe;
    InitializeProcThreadAttributeList(NULL, 4, 0, &groesse);
    si.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, groesse);
    if (si.lpAttributeList == NULL || !InitializeProcThreadAttributeList(si.lpAttributeList, 4, 0, &groesse) ||
        !UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, erben, sizeof erben,
                                   NULL, NULL)) {
        fprintf(stderr, "attribute %lu\n", (unsigned long)GetLastError());
        return 3;
    }
    if (ac != NULL) {
        if (FAILED(DeriveAppContainerSidFromAppContainerName(ac, &sid))) return 3;
        memset(&sc, 0, sizeof sc);
        sc.AppContainerSid = sid;
        if (!LokalAusProfil(sid, lokal, MAX_PATH)) {
            fprintf(stderr, "LOCALAPPDATA nicht ermittelbar\n");
            return 3;
        }
        if (!UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &sc,
                                       sizeof sc, NULL, NULL)) return 3;
    }
    if (restricted && !UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                                                 &policy, sizeof policy, NULL, NULL)) {
        fprintf(stderr, "child policy %lu\n", (unsigned long)GetLastError());
        return 3;
    }
    if (acg && !UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                                          &mitigation, sizeof mitigation, NULL, NULL)) {
        fprintf(stderr, "mitigation %lu\n", (unsigned long)GetLastError());
        return 3;
    }
    zeile = (wchar_t *)calloc(32768, sizeof(wchar_t));
    for (i = start; i < argc && zeile != NULL; ++i) ArgAn(zeile, 32768, argv[i]);
    umgebung = Umgebung(toolchain, temp, sid != NULL ? lokal : NULL, extra, extra_n);
    /* --detached: ohne Konsole und damit ohne conhost.exe als Kindprozess (Lauf 47976776558: mit
     * CHILD_PROCESS_RESTRICTED scheitert ein Konsolenprogramm mit CREATE_NO_WINDOW an 0xC0000142). */
    flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT |
            (detached ? DETACHED_PROCESS : CREATE_NO_WINDOW) |
            (G.debug ? DEBUG_PROCESS : 0);
    /* --rt (M7b-RT): Restricted Token aus dem eigenen Token, Administratoren nur noch Deny-only, keine
     * Privilegien ausser SeChangeNotify (DISABLE_MAX_PRIVILEGE), LUA_TOKEN. Nur Messung, ob die Kombination mit
     * AppContainer startet; keine Aussage ueber die Schutzwirkung. */
    if (rt) {
        HANDLE eigen = NULL;
        SID_AND_ATTRIBUTES aus_sids[1];
        BYTE admin[SECURITY_MAX_SID_SIZE];
        DWORD admin_n = sizeof admin;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY, &eigen) ||
            !CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, admin, &admin_n)) {
            fprintf(stderr, "rt vorbereiten %lu\n", (unsigned long)GetLastError());
            return 3;
        }
        aus_sids[0].Sid = admin;
        aus_sids[0].Attributes = 0;
        if (!CreateRestrictedToken(eigen, DISABLE_MAX_PRIVILEGE | LUA_TOKEN, 1, aus_sids, 0, NULL, 0, NULL,
                                   &rt_token)) {
            fprintf(stderr, "CreateRestrictedToken %lu\n", (unsigned long)GetLastError());
            CloseHandle(eigen);
            return 3;
        }
        CloseHandle(eigen);
    }
    t0 = Qpc();
    gestartet = rt_token != NULL
                    ? CreateProcessAsUserW(rt_token, argv[start], zeile, NULL, NULL, TRUE, flags, umgebung, cwd,
                                           &si.StartupInfo, &pi)
                    : CreateProcessW(argv[start], zeile, NULL, NULL, TRUE, flags, umgebung, cwd, &si.StartupInfo,
                                     &pi);
    if (!gestartet) {
        start_fehler = GetLastError();
        t1 = Qpc();
        if (bericht != NULL) Bericht(bericht, 0, root_exit, t0, t1, 0, 0, start_fehler);
        fprintf(stderr, "CreateProcessW %lu\n", (unsigned long)start_fehler);
        return 1000;
    }
    if (!AssignProcessToJobObject(G.job, pi.hProcess)) {
        TerminateProcess(pi.hProcess, 1);
        fprintf(stderr, "AssignProcessToJobObject %lu\n", (unsigned long)GetLastError());
        return 1001;
    }
    ResumeThread(pi.hThread);
    if (G.debug) {
        G.debug_zeit_ueberschritten = !DebugSchleife(pi.hProcess, timeout, &debug_prozesse);
    } else {
        WaitForSingleObject(pi.hProcess, timeout);
    }
    /* auf das Ende aller Prozesse warten (hoechstens 5 s), dann den Rest beenden */
    if (WaitForSingleObject(G.ereignis_null, 5000) != WAIT_OBJECT_0) {
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION acc;
        if (QueryInformationJobObject(G.job, JobObjectBasicAccountingInformation, &acc, sizeof acc, NULL) &&
            acc.ActiveProcesses > 0) {
            rest = (int)acc.ActiveProcesses;
            TerminateJobObject(G.job, 0xDEAD0007);
        }
    }
    t1 = Qpc();
    Sleep(50);
    WaitForSingleObject(pi.hProcess, 5000);
    GetExitCodeProcess(pi.hProcess, &root_exit);
    G.stopp = 1;
    if (threads[1] != NULL) WaitForSingleObject(threads[1], 5000);
    PostQueuedCompletionStatus(G.port, 0, 2, NULL);
    WaitForSingleObject(threads[0], 5000);
    if (bericht != NULL) Bericht(bericht, pi.dwProcessId, root_exit, t0, t1, debug_prozesse, rest, 0);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return (int)(root_exit > 999 ? 999 : root_exit);
}

int wmain(int argc, wchar_t **argv)
{
    if (!CiErlaubt()) {
        printf("NICHT AUSGEFUEHRT - nur in der CI-Messphase (MESS_CI=1)\n");
        return 77;
    }
    if (argc >= 2 && wcscmp(argv[1], L"profil") == 0) return Profil(argc, argv);
    if (argc >= 2 && wcscmp(argv[1], L"ordner") == 0) return Ordner(argc, argv);
    if (argc == 3 && wcscmp(argv[1], L"sddl") == 0) return Sddl(argv[2]);
    if (argc >= 2 && wcscmp(argv[1], L"run") == 0) return Run(argc, argv);
    fprintf(stderr, "Aufruf: mess profil|ordner|sddl|run ...\n");
    return 2;
}
