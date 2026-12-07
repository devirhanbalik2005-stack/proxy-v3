/*
 * test_appcontainer.c - Integrationstest des Kerns mit echtem AppContainer, NUR fuer die CI.
 *
 * Der Test legt ein Wegwerf-Profil mit eigenem Namen an und entfernt es am Ende wieder. Damit er
 * nie versehentlich auf einem Entwicklungsrechner ein Profil anlegt, laeuft er nur, wenn
 * SB_CI_WEGWERFPROFIL=1 gesetzt ist (nur im CI-Workflow). Sonst meldet er NICHT AUSGEFUEHRT und
 * endet mit 77 (CTest: uebersprungen). Er aendert keine ACLs und verwendet nicht das AK2a-Profil.
 *
 * Geprueft:
 *   K1 cmd.exe /c echo laeuft im AppContainer, Ausgabe erfasst, Exit 0
 *   K2 Schreiben in einen Ordner ohne Freigabe fuer den Container scheitert (Datei entsteht nicht)
 *   K3 Endlosschleife endet an der Wandzeit mit SB_EXIT_WANDZEIT, Kernel- und User-Zeit gemeldet
 */
#include "sb_kern.h"

#include <userenv.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static int g_fehler = 0, g_geprueft = 0;

#define PRUEFE(bed)                                                                         \
    do {                                                                                    \
        ++g_geprueft;                                                                       \
        if (!(bed)) {                                                                       \
            ++g_fehler;                                                                     \
            fprintf(stderr, "FEHLER %s:%d: %s\n", __FILE__, __LINE__, #bed);                \
        }                                                                                   \
    } while (0)

static void log_stdout(void *ziel, const char *zeile)
{
    (void)ziel;
    printf("  | %s\n", zeile);
}

static void ausgabe_zeigen(const char *test, const sb_ergebnis *e)
{
    printf("%s gestartet=%d stelle=%s fehler=%lu exit=0x%08lX wandzeit=%d user_ms=%llu kernel_ms=%llu "
           "prozesse=%lu ausgabe=%llu Bytes\n",
           test, e->gestartet, e->startstelle ? e->startstelle : "", (unsigned long)e->startfehler,
           (unsigned long)e->exitcode, e->wandzeit_ueberschritten, e->cpu_100ns / 10000ULL,
           e->kernel_100ns / 10000ULL, (unsigned long)e->prozesse_gesamt, e->ausgabe_gesamt);
    if (e->ausgabe != NULL && e->ausgabe_laenge > 0) {
        printf("%s Ausgabe: %.*s\n", test, (int)(e->ausgabe_laenge > 400 ? 400 : e->ausgabe_laenge),
               e->ausgabe);
    }
}

int main(void)
{
    wchar_t name[SB_NAME_ZEICHEN + 1], cmd[MAX_PATH], sysroot[MAX_PATH], ziel[MAX_PATH], tempordner[MAX_PATH];
    char wert[8];
    sb_kontext k;
    sb_auftrag a;
    sb_ergebnis e;
    PSID sid = NULL;
    HRESULT hr, hr0;

    if (GetEnvironmentVariableA("SB_CI_WEGWERFPROFIL", wert, sizeof wert) != 1 || strcmp(wert, "1") != 0) {
        printf("NICHT AUSGEFUEHRT - nur in der CI (SB_CI_WEGWERFPROFIL=1)\n");
        return 77;
    }
    if (sb_ist_erhoeht()) {
        printf("Hinweis: Prozess laeuft erhoeht (CI-Runner); der Container selbst hat keine Rechte.\n");
    }
    swprintf(name, SB_NAME_ZEICHEN + 1, L"proxy.sandbox.ci.%lu", (unsigned long)GetCurrentProcessId());
    if (GetEnvironmentVariableW(L"SystemRoot", sysroot, MAX_PATH) == 0 ||
        swprintf(cmd, MAX_PATH, L"%ls\\System32\\cmd.exe", sysroot) < 0) {
        fprintf(stderr, "SystemRoot fehlt\n");
        return 2;
    }
    hr = CreateAppContainerProfile(name, L"proxy ci", L"proxy ci Wegwerfprofil", NULL, 0, &sid);
    if (FAILED(hr) || sid == NULL) {
        fprintf(stderr, "CreateAppContainerProfile fehlgeschlagen (HRESULT 0x%08lX)\n", (unsigned long)hr);
        return 2;
    }
    FreeSid(sid);

    PRUEFE(sb_kontext_init(&k, name, sysroot, log_stdout, NULL) == 1);
    PRUEFE(sb_sid_ableiten(&k, NULL) == 1);
    PRUEFE(sb_profil_registriert(&k, &hr0) == 1);
    PRUEFE(sb_umgebungswerte_ermitteln(&k) == 1);

    /* K1: Start, Ausgabe, Exit-Code */
    sb_auftrag_grundwerte(&a, k.actemp);
    a.programm = cmd;
    a.argumente[0] = L"/c";
    a.argumente[1] = L"echo";
    a.argumente[2] = L"SB_KERN_OK";
    a.wandzeit_ms = 30000;
    sb_ausfuehren(&k, &a, &e);
    ausgabe_zeigen("K1", &e);
    PRUEFE(e.gestartet == 1);
    PRUEFE(e.exitcode == 0);
    PRUEFE(e.ausgabe != NULL && strstr(e.ausgabe, "SB_KERN_OK") != NULL);
    PRUEFE(e.wandzeit_ueberschritten == 0);
    sb_ergebnis_frei(&e);

    /* K2: Schreiben ausserhalb (RUNNER_TEMP hat keine Freigabe fuer AppContainer) */
    if (GetEnvironmentVariableW(L"RUNNER_TEMP", tempordner, MAX_PATH) > 0 &&
        swprintf(ziel, MAX_PATH, L"%ls\\sb_k2_%lu.txt", tempordner, (unsigned long)GetCurrentProcessId()) > 0) {
        sb_auftrag_grundwerte(&a, k.actemp);
        a.programm = cmd;
        a.argumente[0] = L"/c";
        a.argumente[1] = L"echo";
        a.argumente[2] = L"x";
        a.argumente[3] = L">";
        a.argumente[4] = ziel;
        a.wandzeit_ms = 30000;
        sb_ausfuehren(&k, &a, &e);
        ausgabe_zeigen("K2", &e);
        PRUEFE(e.gestartet == 1);
        PRUEFE(e.exitcode != 0);
        PRUEFE(GetFileAttributesW(ziel) == INVALID_FILE_ATTRIBUTES);
        sb_ergebnis_frei(&e);
    } else {
        printf("K2 NICHT AUSGEFUEHRT - RUNNER_TEMP fehlt\n");
    }

    /* K3: Wandzeit beendet eine Endlosschleife */
    sb_auftrag_grundwerte(&a, k.actemp);
    a.programm = cmd;
    a.argumente[0] = L"/c";
    a.argumente[1] = L"for";
    a.argumente[2] = L"/L";
    a.argumente[3] = L"%i";
    a.argumente[4] = L"in";
    a.argumente[5] = L"(1,0,2)";
    a.argumente[6] = L"do";
    a.argumente[7] = L"@rem";
    a.wandzeit_ms = 3000;
    sb_ausfuehren(&k, &a, &e);
    ausgabe_zeigen("K3", &e);
    PRUEFE(e.gestartet == 1);
    PRUEFE(e.wandzeit_ueberschritten == 1);
    PRUEFE(e.exitcode == SB_EXIT_WANDZEIT);
    PRUEFE(e.cpu_100ns + e.kernel_100ns > 0);
    sb_ergebnis_frei(&e);

    sb_kontext_frei(&k);
    hr = DeleteAppContainerProfile(name);
    PRUEFE(SUCCEEDED(hr));
    printf("sb_kern AppContainer: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
