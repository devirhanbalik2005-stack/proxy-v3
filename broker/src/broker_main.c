/*
 * broker_main.c - Sandbox-Broker (AP 3, Paket 3). Wird nur vom Rust-Harness als Kindprozess gestartet
 * (PE-1) und lebt nicht laenger als der Elternprozess.
 *
 *   proxy-sandbox-broker.exe --konfig <Pfad> --pipe \\.\pipe\proxy-psb-<32 Hex> --eltern <PID>
 *
 * Ablauf
 *   1. Argumente streng pruefen; erhoeht laufen nur, wenn PSB_ERHOEHT_ERLAUBT=ci (CI-Runner).
 *   2. Token (64 Hex + '\n') von stdin lesen, hoechstens 10 s. stdin bleibt danach offen: sein Ende
 *      (EOF, auch beim Tod des Harness) ist die Aufforderung, sich geordnet zu beenden.
 *   3. Elternprozess pruefen (wirklich Eltern, aelter, gleicher Benutzer, kein AppContainer).
 *   4. Konfiguration laden (SHA-256 der Datei), Kontext, Profil, Arbeits- und Zustandsordner,
 *      jedes Programm der Allowlist pruefen, Journal oeffnen und pruefen.
 *   5. Pipe anlegen, "BEREIT\n" auf stdout, stdout schliessen.
 *   6. Verbindungen nacheinander annehmen: Client-PID muss die des Elternprozesses sein.
 *      Rahmen lesen (angefangene Rahmen hoechstens 5 s), verarbeiten, antworten.
 *      Trennung waehrend eines Auftrags: Abbruch (PE-2), Ergebnis bleibt bis zur Freigabe.
 *   7. Ende von stdin oder des Elternprozesses, E_AUTH, E_INTERNAL: laufenden Auftrag abbrechen, Ende abwarten
 *      (Journal "ende"), beenden.
 *
 * Exit-Codes: 0 normal (stdin oder Elternprozess beendet), 2 Aufruf, 3 erhoeht, 4 Token, 5 Eltern,
 *             6 Konfiguration/Einrichtung, 7 Journal, 8 Pipe, 9 Abbruch nach E_AUTH/E_INTERNAL.
 */
#include "psb_win.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#define RAHMEN_FRIST_MS   5000u
#define TOKEN_FRIST_MS    10000u
#define ENDE_FRIST_MS     30000u

static void Log(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    fputs("psb: ", stderr);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
    fflush(stderr);
}

static void KernLog(void *ziel, const char *zeile)
{
    (void)ziel;
    Log("kern: %s", zeile);
}

/* ------------------------------------------------------------------------------------------ */
/* Token von stdin                                                                            */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    HANDLE ein;
    char puffer[65];
    DWORD n;
} TokenLeser;

/* Liest genau 65 Bytes (nicht mehr: was danach kommt, gehoert zum Ende-Signal). */
static DWORD WINAPI TokenThread(LPVOID p)
{
    TokenLeser *t = (TokenLeser *)p;
    while (t->n < sizeof t->puffer) {
        DWORD r = 0;
        if (!ReadFile(t->ein, t->puffer + t->n, (DWORD)sizeof t->puffer - t->n, &r, NULL) || r == 0) {
            return 0;
        }
        t->n += r;
    }
    return 0;
}

/* Nach dem Token: jedes Ereignis auf stdin (EOF, Fehler oder weitere Bytes) heisst "beenden". */
static DWORD WINAPI EndeThread(LPVOID p)
{
    HANDLE *h = (HANDLE *)p;
    char b;
    DWORD r = 0;
    ReadFile(h[0], &b, 1, &r, NULL);
    SetEvent(h[1]);
    return 0;
}

static HANDLE g_ende_daten[2];

static int TokenLesen(unsigned char token[32], HANDLE *ende_ereignis)
{
    TokenLeser t;
    HANDLE th;
    int i;
    memset(&t, 0, sizeof t);
    *ende_ereignis = NULL;
    t.ein = GetStdHandle(STD_INPUT_HANDLE);
    if (t.ein == NULL || t.ein == INVALID_HANDLE_VALUE) {
        return 0;
    }
    th = CreateThread(NULL, 0, TokenThread, &t, 0, NULL);
    if (th == NULL || WaitForSingleObject(th, TOKEN_FRIST_MS) != WAIT_OBJECT_0) {
        return 0;   /* Thread bleibt blockiert; der Prozess endet ohnehin */
    }
    CloseHandle(th);
    if (t.n != 65 || t.puffer[64] != '\n' || !psb_hex64_gueltig(t.puffer, 64)) {
        SecureZeroMemory(t.puffer, sizeof t.puffer);
        return 0;
    }
    for (i = 0; i < 32; ++i) {
        char h = t.puffer[2 * i], l = t.puffer[2 * i + 1];
        int hv = h <= '9' ? h - '0' : h - 'a' + 10, lv = l <= '9' ? l - '0' : l - 'a' + 10;
        token[i] = (unsigned char)((hv << 4) | lv);
    }
    SecureZeroMemory(t.puffer, sizeof t.puffer);
    g_ende_daten[0] = t.ein;
    g_ende_daten[1] = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (g_ende_daten[1] == NULL) {
        return 0;
    }
    th = CreateThread(NULL, 0, EndeThread, g_ende_daten, 0, NULL);
    if (th == NULL) {
        return 0;
    }
    CloseHandle(th);
    *ende_ereignis = g_ende_daten[1];
    return 1;
}

/* ------------------------------------------------------------------------------------------ */
/* Pipe-Ein-/Ausgabe                                                                          */
/* ------------------------------------------------------------------------------------------ */
typedef struct {
    HANDLE pipe;
    HANDLE eltern;
    HANDLE ende;        /* stdin beendet: geordnet beenden */
    HANDLE io;          /* Ereignis fuer OVERLAPPED */
    psb_win *w;
    psb_broker *br;
} Lage;

enum { IO_OK = 1, IO_GETRENNT = 0, IO_FRIST = -1, IO_ELTERN = -2, IO_KAPUTT = -3 };

/* Wartet auf den Abschluss einer ueberlappenden Operation; bearbeitet dabei das Ende des Auftrags. */
static int IoWarten(Lage *l, OVERLAPPED *ov, DWORD frist_ms, DWORD *n)
{
    ULONGLONG ende = frist_ms == INFINITE ? 0 : GetTickCount64() + frist_ms;
    for (;;) {
        HANDLE warte[4];
        DWORD r, rest = INFINITE;
        warte[0] = l->io;
        warte[1] = l->eltern;
        warte[2] = psb_win_job_ereignis(l->w);
        warte[3] = l->ende;
        if (frist_ms != INFINITE) {
            ULONGLONG jetzt = GetTickCount64();
            rest = jetzt >= ende ? 0 : (DWORD)(ende - jetzt);
        }
        r = WaitForMultipleObjects(4, warte, FALSE, rest);
        if (r == WAIT_OBJECT_0) {
            if (!GetOverlappedResult(l->pipe, ov, n, FALSE)) {
                return IO_GETRENNT;
            }
            return IO_OK;
        }
        if (r == WAIT_OBJECT_0 + 2) {
            psb_win_job_pruefen(l->w);
            if (psb_broker_kaputt(l->br)) {
                CancelIoEx(l->pipe, ov);
                GetOverlappedResult(l->pipe, ov, n, TRUE);
                return IO_KAPUTT;
            }
            continue;
        }
        CancelIoEx(l->pipe, ov);
        GetOverlappedResult(l->pipe, ov, n, TRUE);
        return (r == WAIT_OBJECT_0 + 1 || r == WAIT_OBJECT_0 + 3) ? IO_ELTERN
                                                                  : (r == WAIT_TIMEOUT ? IO_FRIST : IO_GETRENNT);
    }
}

static int Lesen(Lage *l, unsigned char *ziel, DWORD n, DWORD frist_ms)
{
    DWORD gelesen = 0;
    while (gelesen < n) {
        OVERLAPPED ov;
        DWORD stueck = 0;
        int r;
        memset(&ov, 0, sizeof ov);
        ov.hEvent = l->io;
        ResetEvent(l->io);
        if (ReadFile(l->pipe, ziel + gelesen, n - gelesen, &stueck, &ov)) {
            if (!GetOverlappedResult(l->pipe, &ov, &stueck, FALSE)) {
                return IO_GETRENNT;
            }
        } else if (GetLastError() == ERROR_IO_PENDING) {
            r = IoWarten(l, &ov, frist_ms, &stueck);
            if (r != IO_OK) {
                return r;
            }
        } else {
            return IO_GETRENNT;
        }
        if (stueck == 0) {
            return IO_GETRENNT;
        }
        gelesen += stueck;
    }
    return IO_OK;
}

static int Schreiben(Lage *l, const unsigned char *daten, size_t n)
{
    unsigned char *p = (unsigned char *)malloc(n + 4);
    OVERLAPPED ov;
    DWORD geschrieben = 0;
    int r = IO_GETRENNT;
    if (p == NULL || n > PSB_MAX_NACHRICHT) {
        free(p);
        return IO_GETRENNT;
    }
    psb_rahmen_kopf((uint32_t)n, p);
    memcpy(p + 4, daten, n);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = l->io;
    ResetEvent(l->io);
    if (WriteFile(l->pipe, p, (DWORD)(n + 4), &geschrieben, &ov)) {
        r = GetOverlappedResult(l->pipe, &ov, &geschrieben, FALSE) ? IO_OK : IO_GETRENNT;
    } else if (GetLastError() == ERROR_IO_PENDING) {
        r = IoWarten(l, &ov, RAHMEN_FRIST_MS, &geschrieben);
    }
    if (r == IO_OK && geschrieben != (DWORD)(n + 4)) {
        r = IO_GETRENNT;
    }
    free(p);
    return r;
}

static int Verbinden(Lage *l)
{
    OVERLAPPED ov;
    DWORD n = 0;
    memset(&ov, 0, sizeof ov);
    ov.hEvent = l->io;
    ResetEvent(l->io);
    if (ConnectNamedPipe(l->pipe, &ov)) {
        return IO_OK;
    }
    switch (GetLastError()) {
    case ERROR_PIPE_CONNECTED:
        return IO_OK;
    case ERROR_IO_PENDING:
        return IoWarten(l, &ov, INFINITE, &n);
    default:
        return IO_GETRENNT;
    }
}

/* Eine Sitzung. Rueckgabe: 1 = naechste Verbindung annehmen, 0 = Broker beenden. */
static int Sitzung(Lage *l, DWORD eltern_pid)
{
    ULONG client = 0;
    unsigned char kopf[4], *daten = NULL, *antwort = NULL;
    size_t antwort_n = 0;
    uint32_t laenge = 0;
    int weiter = 1;
    if (!GetNamedPipeClientProcessId(l->pipe, &client) || client != eltern_pid) {
        Log("Verbindung von fremdem Prozess %lu abgewiesen", (unsigned long)client);
        return 1;
    }
    psb_sitzung_neu(l->br);
    for (;;) {
        int r, flags;
        /* Erstes Byte ohne Frist (Leerlauf), der Rest des Rahmens innerhalb RAHMEN_FRIST_MS */
        r = Lesen(l, kopf, 1, INFINITE);
        if (r == IO_OK) {
            r = Lesen(l, kopf + 1, 3, RAHMEN_FRIST_MS);
        }
        if (r != IO_OK) {
            if (r == IO_FRIST) {
                flags = psb_rahmenfehler(l->br, "Rahmen unvollstaendig", &antwort, &antwort_n);
                (void)flags;
                if (antwort != NULL) {
                    Schreiben(l, antwort, antwort_n);
                }
            }
            weiter = (r == IO_GETRENNT || r == IO_FRIST);
            break;
        }
        if (psb_rahmen_laenge(kopf, &laenge) != PSB_OK) {
            psb_rahmenfehler(l->br, "Laenge ausserhalb 2..65536", &antwort, &antwort_n);
            if (antwort != NULL) {
                Schreiben(l, antwort, antwort_n);
            }
            break;
        }
        daten = (unsigned char *)malloc(laenge);
        if (daten == NULL) {
            weiter = 0;
            break;
        }
        r = Lesen(l, daten, laenge, RAHMEN_FRIST_MS);
        if (r != IO_OK) {
            if (r == IO_FRIST) {
                psb_rahmenfehler(l->br, "Rahmen unvollstaendig", &antwort, &antwort_n);
                if (antwort != NULL) {
                    Schreiben(l, antwort, antwort_n);
                }
            }
            weiter = (r == IO_GETRENNT || r == IO_FRIST);
            break;
        }
        flags = psb_verarbeiten(l->br, daten, laenge, &antwort, &antwort_n);
        free(daten);
        daten = NULL;
        if (antwort != NULL) {
            r = Schreiben(l, antwort, antwort_n);
            free(antwort);
            antwort = NULL;
            if (r != IO_OK) {
                weiter = (r == IO_GETRENNT || r == IO_FRIST);
                break;
            }
        }
        if (flags & PSB_F_BEENDEN) {
            Log("Broker beendet sich (Authentisierung gescheitert oder interner Fehler)");
            weiter = 0;
            break;
        }
        if (flags & PSB_F_TRENNEN) {
            break;
        }
    }
    free(daten);
    free(antwort);
    if (psb_broker_kaputt(l->br)) {
        weiter = 0;
    }
    /* PE-2: ohne Gegenueber laeuft kein Auftrag weiter */
    psb_broker_abbrechen(l->br, weiter ? PSB_ABBRUCH_VERBINDUNG : PSB_ABBRUCH_BEENDEN);
    FlushFileBuffers(l->pipe);
    DisconnectNamedPipe(l->pipe);
    return weiter;
}

/* ------------------------------------------------------------------------------------------ */
/* Start                                                                                      */
/* ------------------------------------------------------------------------------------------ */
static int ZahlLesen(const wchar_t *s, DWORD *aus)
{
    unsigned long long w = 0;
    size_t i, n = wcslen(s);
    if (n == 0 || n > 10 || (n > 1 && s[0] == L'0')) {
        return 0;
    }
    for (i = 0; i < n; ++i) {
        if (s[i] < L'0' || s[i] > L'9') {
            return 0;
        }
        w = w * 10 + (unsigned long long)(s[i] - L'0');
    }
    if (w == 0 || w > 0xFFFFFFFFULL) {
        return 0;
    }
    *aus = (DWORD)w;
    return 1;
}

static int ErhoehtErlaubt(void)
{
    char wert[8];
    DWORD n = GetEnvironmentVariableA("PSB_ERHOEHT_ERLAUBT", wert, sizeof wert);
    return n == 2 && strcmp(wert, "ci") == 0;
}

int wmain(int argc, wchar_t **argv)
{
    static sb_konfig k;
    static sb_kontext kx;
    psb_broker_konfig bk;
    psb_backend backend;
    const wchar_t *konfig_pfad = NULL, *pipe_name = NULL;
    DWORD eltern_pid = 0;
    HANDLE eltern = NULL, journal = INVALID_HANDLE_VALUE, aus, ende_ereignis = NULL, sperre = INVALID_HANDLE_VALUE;
    int journal_da = 0;
    char fehler[512], *inhalt = NULL, *jtext = NULL;
    size_t inhalt_n = 0, jn = 0;
    unsigned char hash[32];
    HRESULT hr = S_OK;
    Lage l;
    int i, code = 0;
    psb_win *w = NULL;
    psb_broker *br = NULL;

    memset(&l, 0, sizeof l);
    memset(&bk, 0, sizeof bk);
    /* 1. Argumente: genau diese drei Paare */
    if (argc != 7) {
        Log("Aufruf: --konfig <Pfad> --pipe <Name> --eltern <PID>");
        return 2;
    }
    for (i = 1; i + 1 < argc; i += 2) {
        if (wcscmp(argv[i], L"--konfig") == 0 && konfig_pfad == NULL) {
            konfig_pfad = argv[i + 1];
        } else if (wcscmp(argv[i], L"--pipe") == 0 && pipe_name == NULL) {
            pipe_name = argv[i + 1];
        } else if (wcscmp(argv[i], L"--eltern") == 0 && eltern_pid == 0) {
            if (!ZahlLesen(argv[i + 1], &eltern_pid)) {
                Log("--eltern ist keine PID");
                return 2;
            }
        } else {
            Log("unbekanntes oder doppeltes Argument");
            return 2;
        }
    }
    if (konfig_pfad == NULL || pipe_name == NULL || eltern_pid == 0 || !psb_win_pipe_name_gueltig(pipe_name)) {
        Log("Argumente unvollstaendig oder Pipe-Name ungueltig");
        return 2;
    }
    if (sb_ist_erhoeht()) {
        if (!ErhoehtErlaubt()) {
            Log("laeuft erhoeht - abgelehnt (nur die CI darf PSB_ERHOEHT_ERLAUBT=ci setzen)");
            return 3;
        }
        Log("WARNUNG: laeuft erhoeht (PSB_ERHOEHT_ERLAUBT=ci)");
    }
    /* 2. Token */
    if (!TokenLesen(bk.token, &ende_ereignis)) {
        Log("kein gueltiges Token auf stdin");
        return 4;
    }
    /* 3. Elternprozess */
    eltern = psb_win_eltern_pruefen(eltern_pid, fehler, sizeof fehler);
    if (eltern == NULL) {
        Log("Elternprozess: %s", fehler);
        SecureZeroMemory(bk.token, sizeof bk.token);
        return 5;
    }
    /* 4. Konfiguration und Einrichtung (nur lesen, keine ACL-Aenderung) */
    if (!sb_konfig_aus_datei_inhalt(konfig_pfad, &k, fehler, sizeof fehler, &inhalt, &inhalt_n)) {
        Log("Konfiguration: %s", fehler);
        code = 6;
        goto ende;
    }
    if (!psb_win_sha256(inhalt, inhalt_n, hash)) {
        Log("SHA-256 nicht verfuegbar");
        code = 6;
        goto ende;
    }
    psb_hex(hash, 32, bk.konfig_sha256);
    free(inhalt);
    inhalt = NULL;
    if (!sb_kontext_init(&kx, k.container_name, k.toolchain, KernLog, NULL) ||
        !sb_sid_ableiten(&kx, k.erwartete_sid)) {
        Log("AppContainer-SID weicht von erwartete_sid ab oder ist nicht ableitbar");
        code = 6;
        goto ende;
    }
    if (sb_profil_registriert(&kx, &hr) != 1 || !sb_umgebungswerte_ermitteln(&kx)) {
        Log("AppContainer-Profil nicht registriert oder <AC>\\Temp fehlt (HRESULT 0x%08lX); der Broker legt "
            "keine Profile an",
            (unsigned long)hr);
        code = 6;
        goto ende;
    }
    if (!psb_win_arbeit_pruefen(k.arbeit_basis, fehler, sizeof fehler) ||
        !psb_win_zustand_pruefen(k.zustand_basis, fehler, sizeof fehler)) {
        Log("%s", fehler);
        code = 6;
        goto ende;
    }
    for (i = 0; i < k.programme_n; ++i) {
        HANDLE h;
        if (!psb_win_programm_oeffnen(k.programm_pfad[i], kx.acordner, &h, fehler, sizeof fehler)) {
            Log("Programm %ls: %s", k.programm_name[i], fehler);
            code = 6;
            goto ende;
        }
        CloseHandle(h);
        WideCharToMultiByte(CP_UTF8, 0, k.programm_name[i], -1, bk.programme[i], PSB_PROGRAMM_ZEICHEN + 1, NULL,
                            NULL);
    }
    bk.programme_n = k.programme_n;
    bk.max_wandzeit_ms = k.wandzeit_ms;
    bk.max_cpu_ms = k.cpu_ms;
    bk.max_prozesse = k.prozesse;
    bk.max_speicher_prozess_mb = (uint32_t)(k.speicher_prozess / SB_MB);
    bk.max_speicher_job_mb = (uint32_t)(k.speicher_job / SB_MB);
    sperre = psb_win_sperre(k.zustand_basis, fehler, sizeof fehler);
    if (sperre == INVALID_HANDLE_VALUE) {
        Log("%s", fehler);
        code = 7;
        goto ende;
    }
    if (!psb_win_journal_oeffnen(k.zustand_basis, &journal, &jtext, &jn, &journal_da, fehler, sizeof fehler)) {
        Log("Journal: %s", fehler);
        code = 7;
        goto ende;
    }
    /* ADR-048: erst hinter der Sperre, denn die Probe startet cmd.exe im Container. Scheitert etwas, bleibt nur
     * die Shell aus; das Profil nachweis arbeitet weiter. */
    if (!psb_win_shell_pruefen(&k, &kx, bk.shell.grund, sizeof bk.shell.grund) ||
        !psb_win_shell_aufraeumen(&k, &kx, 0, bk.shell.grund, sizeof bk.shell.grund) ||
        !psb_win_shell_probe(&k, &kx, bk.shell.grund, sizeof bk.shell.grund)) {
        if (k.shell.vorhanden) {
            Log("Profil shell aus: %s", bk.shell.grund);
        }
    } else {
        bk.shell.verfuegbar = 1;
        bk.shell.grund[0] = '\0';
        bk.shell.wandzeit_ms = k.shell.wandzeit_ms;
        bk.shell.cpu_ms = k.shell.cpu_ms;
        bk.shell.prozesse = k.shell.prozesse;
        bk.shell.speicher_prozess_mb = (uint32_t)(k.shell.speicher_prozess / SB_MB);
        bk.shell.speicher_job_mb = (uint32_t)(k.shell.speicher_job / SB_MB);
        bk.shell.platte_mb = (uint32_t)(k.shell.platte / SB_MB);
        bk.shell.ausgabe_kb = (uint32_t)(k.shell.ausgabe / 1024);
        Log("Profil shell verfuegbar");
    }
    w = psb_win_neu(&k, &kx, journal, eltern);
    if (w == NULL) {
        code = 6;
        goto ende;
    }
    backend = psb_win_backend(w);
    br = psb_broker_neu(&bk, &backend, journal_da, jtext, jn, fehler, sizeof fehler);
    SecureZeroMemory(bk.token, sizeof bk.token);
    free(jtext);
    jtext = NULL;
    if (br == NULL) {
        Log("Journal: %s", fehler);
        code = 7;
        goto ende;
    }
    psb_win_broker_setzen(w, br);
    Log("Modus %s%s", psb_broker_modus(br),
        psb_broker_slot(br) == PSB_SLOT_RECOVERY ? " (Journal enthaelt einen offenen Auftrag)" : "");
    /* 5. Pipe */
    l.pipe = psb_win_pipe_anlegen(pipe_name, fehler, sizeof fehler);
    if (l.pipe == INVALID_HANDLE_VALUE) {
        Log("%s", fehler);
        code = 8;
        goto ende;
    }
    l.io = CreateEventW(NULL, TRUE, FALSE, NULL);
    l.eltern = eltern;
    l.ende = ende_ereignis;
    l.w = w;
    l.br = br;
    if (l.io == NULL) {
        code = 8;
        goto ende;
    }
    aus = GetStdHandle(STD_OUTPUT_HANDLE);
    {
        DWORD n = 0;
        if (aus == NULL || aus == INVALID_HANDLE_VALUE || !WriteFile(aus, "BEREIT\n", 7, &n, NULL) || n != 7) {
            Log("stdout nicht schreibbar");
            code = 8;
            goto ende;
        }
        CloseHandle(aus);
        SetStdHandle(STD_OUTPUT_HANDLE, NULL);
    }
    /* 6. Verbindungen */
    for (;;) {
        int r = Verbinden(&l);
        if (r == IO_ELTERN) {
            Log(WaitForSingleObject(eltern, 0) == WAIT_OBJECT_0 ? "Elternprozess beendet" : "stdin beendet: Ende");
            break;
        }
        if (r == IO_KAPUTT) {
            code = 9;
            break;
        }
        if (r != IO_OK) {
            DisconnectNamedPipe(l.pipe);
            continue;
        }
        if (!Sitzung(&l, eltern_pid)) {
            if (WaitForSingleObject(eltern, 0) != WAIT_OBJECT_0 && WaitForSingleObject(ende_ereignis, 0) != WAIT_OBJECT_0) {
                code = 9;
            }
            break;
        }
    }
ende:
    /* 7. Laufenden Auftrag beenden und das Ende ins Journal schreiben */
    if (br != NULL && w != NULL) {
        ULONGLONG bis = GetTickCount64() + ENDE_FRIST_MS;
        psb_broker_abbrechen(br, PSB_ABBRUCH_BEENDEN);
        while ((psb_broker_slot(br) == PSB_SLOT_LAEUFT || psb_broker_slot(br) == PSB_SLOT_BRICHT_AB) &&
               GetTickCount64() < bis) {
            if (WaitForSingleObject(psb_win_job_ereignis(w), 1000) == WAIT_OBJECT_0) {
                psb_win_job_pruefen(w);
            }
        }
    }
    psb_broker_frei(br);
    psb_win_frei(w);
    if (l.pipe != NULL && l.pipe != INVALID_HANDLE_VALUE) CloseHandle(l.pipe);
    if (l.io != NULL) CloseHandle(l.io);
    if (w == NULL && journal != INVALID_HANDLE_VALUE) CloseHandle(journal);
    if (sperre != INVALID_HANDLE_VALUE) CloseHandle(sperre);
    if (eltern != NULL) CloseHandle(eltern);
    free(inhalt);
    free(jtext);
    sb_kontext_frei(&kx);
    SecureZeroMemory(bk.token, sizeof bk.token);
    return code;
}
