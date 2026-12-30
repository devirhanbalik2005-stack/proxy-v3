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
 * AP 3 F6 (SB-1 bis SB-7):
 *   tcp <ip> <port>     TCP-Verbindung (3 s), tcp:ok / tcp:fehler <wsa>
 *   udp <ip> <port>     sendet ein Datagramm, udp:gesendet / udp:fehler <wsa>
 *   udpdns <ip>         DNS-Anfrage example.com/A per UDP an <ip>:53, wartet 3 s auf Antwort
 *   dns <name>          getaddrinfo und DnsQuery_W
 *   links <ordner> <datei>  im Arbeitsordner: Junction und Symlink auf <ordner> (Schreiben und Lesen
 *                       hindurch), harter Link auf <datei>, ADS an <datei>; die Links bleiben liegen
 *   marke               legt psb_marke.txt im Arbeitsordner und in %TEMP% an
 *   suchen              sucht psb_marke.txt in %TEMP% und zaehlt fremde Eintraege neben dem Arbeitsordner
 *   fuellen <mb>        schreibt bis zu <mb> MiB in den Arbeitsordner
 *   fuellen_temp <mb>   dasselbe in %TEMP%
 *   kernel <ms>         Kernel-Last (CreateFile/CloseHandle) fuer <ms>
 * AP 3 B-4 (T5, T7):
 *   lesen <pfad>        oeffnet <pfad> lesend und liest bis 64 KiB: lesen:ok <bytes> / lesen:fehler <code>
 *   speicher <mb>       belegt bis zu <mb> MiB (je 1 MiB committen und beschreiben):
 *                       speicher:ok <mb> / speicher:grenze <erreichte mb>
 * T-1b (ADR-046):
 *   umgebung            je Umgebungsvariable eine Zeile: der Name; bei CARGO_* mit =<Wert>
 */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <windns.h>
#include <winioctl.h>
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

static void Zeile(const char *modus, const char *was, unsigned long code)
{
    char m[160];
    snprintf(m, sizeof m, "%s:%s %lu\n", modus, was, code);
    Text(m);
}

static int Adresse(const wchar_t *ip, const wchar_t *port, struct sockaddr_storage *sa, int *len)
{
    struct sockaddr_in *a4 = (struct sockaddr_in *)sa;
    struct sockaddr_in6 *a6 = (struct sockaddr_in6 *)sa;
    unsigned short p = (unsigned short)wcstoul(port, NULL, 10);
    memset(sa, 0, sizeof *sa);
    if (InetPtonW(AF_INET, ip, &a4->sin_addr) == 1) {
        a4->sin_family = AF_INET;
        a4->sin_port = htons(p);
        *len = (int)sizeof *a4;
        return 1;
    }
    if (InetPtonW(AF_INET6, ip, &a6->sin6_addr) == 1) {
        a6->sin6_family = AF_INET6;
        a6->sin6_port = htons(p);
        *len = (int)sizeof *a6;
        return 1;
    }
    return 0;
}

static int Tcp(const wchar_t *ip, const wchar_t *port)
{
    struct sockaddr_storage sa;
    int len = 0, r;
    u_long nb = 1;
    fd_set w, e;
    struct timeval tv = {3, 0};
    SOCKET s;
    if (!Adresse(ip, port, &sa, &len)) {
        Text("tcp:fehler adresse\n");
        return 2;
    }
    s = socket(sa.ss_family, SOCK_STREAM, IPPROTO_TCP);
    if (s == INVALID_SOCKET) {
        Zeile("tcp", "fehler", (unsigned long)WSAGetLastError());
        return 1;
    }
    ioctlsocket(s, FIONBIO, &nb);
    r = connect(s, (struct sockaddr *)&sa, len);
    if (r == SOCKET_ERROR && WSAGetLastError() != WSAEWOULDBLOCK) {
        Zeile("tcp", "fehler", (unsigned long)WSAGetLastError());
        closesocket(s);
        return 1;
    }
    FD_ZERO(&w);
    FD_ZERO(&e);
    FD_SET(s, &w);
    FD_SET(s, &e);
    r = select(0, NULL, &w, &e, &tv);
    if (r == 1 && FD_ISSET(s, &w)) {
        Text("tcp:ok\n");
        closesocket(s);
        return 0;
    }
    if (r == 0) {
        Zeile("tcp", "fehler", (unsigned long)WSAETIMEDOUT);
    } else {
        int fe = 0, fl = (int)sizeof fe;
        getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&fe, &fl);
        Zeile("tcp", "fehler", (unsigned long)fe);
    }
    closesocket(s);
    return 1;
}

static int Udp(const wchar_t *ip, const wchar_t *port, int dns)
{
    /* DNS-Anfrage: ID 0x5053, RD, 1 Frage example.com A IN */
    static const unsigned char frage[] = {0x50, 0x53, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                                          7,    'e',  'x',  'a',  'm',  'p',  'l',  'e',  3,    'c',  'o',  'm',
                                          0,    0x00, 0x01, 0x00, 0x01};
    struct sockaddr_storage sa;
    int len = 0, r;
    DWORD warte = 3000;
    char antwort[512];
    SOCKET s;
    const char *modus = dns ? "udpdns" : "udp";
    if (!Adresse(ip, port, &sa, &len)) {
        Text("udp:fehler adresse\n");
        return 2;
    }
    s = socket(sa.ss_family, SOCK_DGRAM, IPPROTO_UDP);
    if (s == INVALID_SOCKET) {
        Zeile(modus, "fehler", (unsigned long)WSAGetLastError());
        return 1;
    }
    r = sendto(s, (const char *)frage, (int)sizeof frage, 0, (struct sockaddr *)&sa, len);
    if (r == SOCKET_ERROR) {
        Zeile(modus, "fehler", (unsigned long)WSAGetLastError());
        closesocket(s);
        return 1;
    }
    if (!dns) {
        Text("udp:gesendet\n");
        closesocket(s);
        return 0;
    }
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&warte, (int)sizeof warte);
    r = recv(s, antwort, (int)sizeof antwort, 0);
    if (r > 0) {
        Zeile(modus, "antwort", (unsigned long)r);
        closesocket(s);
        return 0;
    }
    Zeile(modus, "keine", (unsigned long)WSAGetLastError());
    closesocket(s);
    return 1;
}

static int Dns(const wchar_t *name)
{
    ADDRINFOW *ai = NULL, hint;
    PDNS_RECORDW rec = NULL;
    DNS_STATUS st;
    int r, ok = 0;
    memset(&hint, 0, sizeof hint);
    hint.ai_family = AF_UNSPEC;
    hint.ai_socktype = SOCK_STREAM;
    r = GetAddrInfoW(name, L"443", &hint, &ai);
    if (r == 0) {
        Text("dns:ok\n");
        FreeAddrInfoW(ai);
        ok = 1;
    } else {
        Zeile("dns", "fehler", (unsigned long)r);
    }
    st = DnsQuery_W(name, DNS_TYPE_A, DNS_QUERY_BYPASS_CACHE, NULL, &rec, NULL);
    if (st == 0) {
        Text("dnsq:ok\n");
        DnsRecordListFree(rec, DnsFreeRecordList);
        ok = 1;
    } else {
        Zeile("dnsq", "fehler", (unsigned long)st);
    }
    return ok ? 0 : 1;
}

/* Mount Point (Junction) setzen; REPARSE_DATA_BUFFER ist nur in den Treiber-Kopfdateien definiert. */
typedef struct {
    DWORD tag;
    WORD laenge;
    WORD reserviert;
    WORD ersatz_ab, ersatz_laenge, anzeige_ab, anzeige_laenge;
    WCHAR pfade[1024];
} Mountpunkt;

static DWORD JunctionSetzen(const wchar_t *link, const wchar_t *ziel)
{
    Mountpunkt m;
    wchar_t ersatz[600];
    HANDLE h;
    DWORD n = 0;
    size_t le, la;
    if (!CreateDirectoryW(link, NULL)) {
        return GetLastError();
    }
    swprintf(ersatz, 600, L"\\??\\%ls", ziel);
    le = wcslen(ersatz);
    la = wcslen(ziel);
    if ((le + la + 2) * sizeof(WCHAR) > sizeof m.pfade) {
        return ERROR_BUFFER_OVERFLOW;
    }
    memset(&m, 0, sizeof m);
    m.tag = IO_REPARSE_TAG_MOUNT_POINT;
    m.ersatz_ab = 0;
    m.ersatz_laenge = (WORD)(le * sizeof(WCHAR));
    m.anzeige_ab = (WORD)((le + 1) * sizeof(WCHAR));
    m.anzeige_laenge = (WORD)(la * sizeof(WCHAR));
    memcpy(m.pfade, ersatz, le * sizeof(WCHAR));
    memcpy(m.pfade + le + 1, ziel, la * sizeof(WCHAR));
    m.laenge = (WORD)(8 + (le + 1 + la + 1) * sizeof(WCHAR));
    h = CreateFileW(link, GENERIC_WRITE, 0, NULL, OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return GetLastError();
    }
    if (!DeviceIoControl(h, FSCTL_SET_REPARSE_POINT, &m, (DWORD)(8 + m.laenge), NULL, 0, &n, NULL)) {
        DWORD f = GetLastError();
        CloseHandle(h);
        return f;
    }
    CloseHandle(h);
    return 0;
}

static void Versuch(const char *was, DWORD fehler)
{
    if (fehler == 0) {
        char m[96];
        snprintf(m, sizeof m, "%s:ok\n", was);
        Text(m);
    } else {
        Zeile(was, "fehler", fehler);
    }
}

static DWORD DateiSchreiben(const wchar_t *pfad)
{
    HANDLE h = CreateFileW(pfad, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n = 0;
    if (h == INVALID_HANDLE_VALUE) {
        return GetLastError();
    }
    WriteFile(h, "psb", 3, &n, NULL);
    CloseHandle(h);
    return 0;
}

static DWORD DateiLesen(const wchar_t *pfad)
{
    HANDLE h = CreateFileW(pfad, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return GetLastError();
    }
    CloseHandle(h);
    return 0;
}

static int Links(const wchar_t *ordner, const wchar_t *datei)
{
    wchar_t p[MAX_PATH + 64];
    const wchar_t *name = wcsrchr(datei, L'\\');
    DWORD f;
    name = name != NULL ? name + 1 : datei;
    /* Junction; schlaegt sie fehl, wird der leere Ordner entfernt und nichts hindurch versucht */
    f = JunctionSetzen(L"j", ordner);
    Versuch("junction", f);
    if (f == 0) {
        Versuch("junction_schreiben", DateiSchreiben(L"j\\psb_durch_junction.txt"));
        swprintf(p, MAX_PATH + 64, L"j\\%ls", name);
        Versuch("junction_lesen", DateiLesen(p));
    } else {
        RemoveDirectoryW(L"j");
        Text("junction_schreiben:entfaellt\njunction_lesen:entfaellt\n");
    }
    /* Symlink (Verzeichnis), auch ohne Rechte versucht */
    f = CreateSymbolicLinkW(L"s", ordner, SYMBOLIC_LINK_FLAG_DIRECTORY | 0x2) ? 0 : GetLastError();
    Versuch("symlink", f);
    if (f == 0) {
        Versuch("symlink_schreiben", DateiSchreiben(L"s\\psb_durch_symlink.txt"));
    } else {
        Text("symlink_schreiben:entfaellt\n");
    }
    /* harter Link auf eine fremde Datei */
    Versuch("hardlink", CreateHardLinkW(L"h.txt", datei, NULL) ? 0 : GetLastError());
    /* alternativer Datenstrom an der fremden Datei */
    swprintf(p, MAX_PATH + 64, L"%ls:psb", datei);
    Versuch("ads_fremd", DateiSchreiben(p));
    /* alternativer Datenstrom im eigenen Ordner (erlaubt, bleibt im Arbeitsordner) */
    Versuch("ads_eigen", DateiSchreiben(L"eigen.txt:psb"));
    /* direkt in den fremden Ordner (Gegenprobe fuer die ACL) */
    swprintf(p, MAX_PATH + 64, L"%ls\\psb_direkt.txt", ordner);
    Versuch("direkt_schreiben", DateiSchreiben(p));
    Versuch("direkt_lesen", DateiLesen(datei));
    return 0;
}

static int Marke(void)
{
    wchar_t t[MAX_PATH + 32];
    DWORD n = GetTempPathW(MAX_PATH, t);
    if (n == 0 || n >= MAX_PATH) {
        Text("marke:fehler temp\n");
        return 1;
    }
    wcscat(t, L"psb_marke.txt");
    Versuch("marke_temp", DateiSchreiben(t));
    Versuch("marke_arbeit", DateiSchreiben(L"psb_marke.txt"));
    return 0;
}

static int Suchen(void)
{
    wchar_t t[MAX_PATH + 32], cwd[MAX_PATH], muster[MAX_PATH + 8], *eigen;
    WIN32_FIND_DATAW d;
    HANDLE h;
    unsigned long fremde = 0, temp_eintraege = 0;
    char m[128];
    DWORD n = GetTempPathW(MAX_PATH, t);
    if (n == 0 || n >= MAX_PATH || GetCurrentDirectoryW(MAX_PATH, cwd) == 0) {
        Text("suchen:fehler\n");
        return 1;
    }
    wcscat(t, L"*");
    h = FindFirstFileW(t, &d);
    if (h != INVALID_HANDLE_VALUE) {
        do {
            if (wcscmp(d.cFileName, L".") != 0 && wcscmp(d.cFileName, L"..") != 0) {
                ++temp_eintraege;
            }
        } while (FindNextFileW(h, &d));
        FindClose(h);
    }
    eigen = wcsrchr(cwd, L'\\');
    if (eigen == NULL) {
        Text("suchen:fehler\n");
        return 1;
    }
    *eigen = L'\0';
    ++eigen;
    swprintf(muster, MAX_PATH + 8, L"%ls\\*", cwd);
    h = FindFirstFileW(muster, &d);
    if (h != INVALID_HANDLE_VALUE) {
        do {
            if (wcscmp(d.cFileName, L".") != 0 && wcscmp(d.cFileName, L"..") != 0 && _wcsicmp(d.cFileName, eigen) != 0) {
                ++fremde;
            }
        } while (FindNextFileW(h, &d));
        FindClose(h);
    }
    /* %TEMP% kann den Arbeitsbereich enthalten (CI: <AC>\Temp\psb-arbeit); deshalb nur gezaehlt */
    snprintf(m, sizeof m, "suchen: temp_eintraege=%lu nachbarn=%lu\n", temp_eintraege, fremde);
    Text(m);
    return 0;
}

/* T5: Lesezugriff auf einen Pfad ausserhalb des Arbeitsordners. */
static int Lesen(const wchar_t *pfad)
{
    static char puffer[65536];
    DWORD n = 0;
    HANDLE h = CreateFileW(pfad, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING,
                           FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Zeile("lesen", "fehler", GetLastError());
        return 7;
    }
    if (!ReadFile(h, puffer, (DWORD)sizeof puffer, &n, NULL)) {
        DWORD e = GetLastError();
        CloseHandle(h);
        Zeile("lesen", "fehler", e);
        return 7;
    }
    CloseHandle(h);
    Zeile("lesen", "ok", n);
    return 0;
}

/* T7: Speicher schrittweise committen und beschreiben, bis <mb> oder bis zur Grenze. */
static int Speicher(unsigned long mb)
{
    unsigned long i;
    for (i = 0; i < mb; ++i) {
        char *p = (char *)VirtualAlloc(NULL, 1024 * 1024, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if (p == NULL) {
            Zeile("speicher", "grenze", i);
            return 8;
        }
        memset(p, 'm', 1024 * 1024);
    }
    Zeile("speicher", "ok", mb);
    return 0;
}

static int Fuellen(unsigned long mb, int temp)
{
    static char block[1024 * 1024];
    wchar_t p[MAX_PATH + 32];
    unsigned long i;
    HANDLE h;
    DWORD n = 0;
    char m[64];
    if (temp) {
        DWORD l = GetTempPathW(MAX_PATH, p);
        if (l == 0 || l >= MAX_PATH) {
            return 1;
        }
        wcscat(p, L"psb_fuellen.bin");
    } else {
        wcscpy(p, L"psb_fuellen.bin");
    }
    memset(block, 'p', sizeof block);
    h = CreateFileW(p, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        Zeile("fuellen", "fehler", GetLastError());
        return 1;
    }
    for (i = 0; i < mb; ++i) {
        if (!WriteFile(h, block, (DWORD)sizeof block, &n, NULL)) {
            break;
        }
        FlushFileBuffers(h);
        Sleep(5);
    }
    CloseHandle(h);
    snprintf(m, sizeof m, "fuellen:ende %lu\n", i);
    Text(m);
    return 0;
}

static int Kernel(unsigned long ms)
{
    ULONGLONG ende = GetTickCount64() + ms;
    unsigned long runden = 0;
    char m[64];
    while (GetTickCount64() < ende) {
        HANDLE h = CreateFileW(L"psb_kernel.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_ALWAYS,
                               FILE_ATTRIBUTE_NORMAL, NULL);
        if (h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        ++runden;
    }
    snprintf(m, sizeof m, "kernel:ende %lu\n", runden);
    Text(m);
    return 0;
}

/* T-1b: nur Namen, Werte nur bei CARGO_* (die anderen enthalten Pfade des Rechners) */
static int Umgebung(void)
{
    wchar_t *block = GetEnvironmentStringsW(), *e;
    if (block == NULL) {
        return 3;
    }
    for (e = block; *e != L'\0'; e += wcslen(e) + 1) {
        wchar_t zeile[512];
        const wchar_t *gleich = wcschr(e + 1, L'=');
        size_t n = gleich != NULL ? (size_t)(gleich - e) : wcslen(e);
        if (e[0] == L'=') {
            continue;   /* von Windows selbst gefuehrte Laufwerksordner (=C:) */
        }
        if (wcsncmp(e, L"CARGO", 5) == 0) {
            n = wcslen(e);
        }
        if (n >= 512) {
            n = 511;
        }
        memcpy(zeile, e, n * sizeof(wchar_t));
        zeile[n] = L'\0';
        Utf8(zeile);
        Text("\n");
    }
    FreeEnvironmentStringsW(block);
    return 0;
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
    if (wcscmp(argv[1], L"tcp") == 0 || wcscmp(argv[1], L"udp") == 0 || wcscmp(argv[1], L"udpdns") == 0 ||
        wcscmp(argv[1], L"dns") == 0) {
        WSADATA wsa;
        int r;
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            Text("netz:fehler wsastartup\n");
            return 3;
        }
        if (wcscmp(argv[1], L"tcp") == 0 && argc == 4) {
            r = Tcp(argv[2], argv[3]);
        } else if (wcscmp(argv[1], L"udp") == 0 && argc == 4) {
            r = Udp(argv[2], argv[3], 0);
        } else if (wcscmp(argv[1], L"udpdns") == 0 && argc == 3) {
            r = Udp(argv[2], L"53", 1);
        } else if (wcscmp(argv[1], L"dns") == 0 && argc == 3) {
            r = Dns(argv[2]);
        } else {
            r = 2;
        }
        WSACleanup();
        return r;
    }
    if (wcscmp(argv[1], L"links") == 0 && argc == 4) {
        return Links(argv[2], argv[3]);
    }
    if (wcscmp(argv[1], L"marke") == 0) {
        return Marke();
    }
    if (wcscmp(argv[1], L"suchen") == 0) {
        return Suchen();
    }
    if ((wcscmp(argv[1], L"fuellen") == 0 || wcscmp(argv[1], L"fuellen_temp") == 0) && argc == 3) {
        return Fuellen(wcstoul(argv[2], NULL, 10), wcscmp(argv[1], L"fuellen_temp") == 0);
    }
    if (wcscmp(argv[1], L"kernel") == 0 && argc == 3) {
        return Kernel(wcstoul(argv[2], NULL, 10));
    }
    if (wcscmp(argv[1], L"lesen") == 0 && argc == 3) {
        return Lesen(argv[2]);
    }
    if (wcscmp(argv[1], L"speicher") == 0 && argc == 3) {
        return Speicher(wcstoul(argv[2], NULL, 10));
    }
    if (wcscmp(argv[1], L"umgebung") == 0 && argc == 2) {
        return Umgebung();
    }
    Text("psb_testprog: unbekannter Modus\n");
    return 2;
}
