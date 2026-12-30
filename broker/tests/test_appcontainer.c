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
 * Paket 2 (Job-Completion-Port):
 *   K4 Abbruch aus einem anderen Thread beendet den Lauf (SB_ENDE_ABBRUCH, SB_EXIT_ABBRUCH)
 *   K5 CPU-Grenze (JOB_TIME, nur User-Zeit) beendet eine Endlosschleife vor der Wandzeit
 *   K6 Prozessgrenze 1: ein Kindprozess wird verweigert und gemeldet
 *   K7 Wartemodus HAUPTPROZESS: Hintergrund-Kind wird nach Ende des Hauptprozesses beendet
 *   K8 Wartemodus JOB: dasselbe Kind haelt den Lauf bis zur Wandzeit
 *   (K6a, K6b, K7, K8 pruefen die Job-Grenzen als zweite Linie und laufen deshalb mit
 *    kinder_erlaubt_nur_test = 1; im Betrieb sind Kindprozesse gesperrt, ADR-012)
 * S-1:
 *   K9 Standard (Kinder gesperrt): cmd /c start /b /wait cmd /c echo -> das Kind laeuft nicht,
 *      nur ein Prozess im Job
 * T-1b (ADR-046):
 *   K10 Umgebungswerte fuer rustc: mit beiden Werten sieht das Programm im Container genau CARGO_MANIFEST_DIR
 *       und CARGO_PKG_VERSION, ohne sie keine Variable mit CARGO; ein einzelner oder ungueltiger Wert
 *       verhindert den Start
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

static DWORD WINAPI abbrechen_spaeter(LPVOID p)
{
    Sleep(1000);
    return (DWORD)sb_lauf_abbrechen((sb_lauf *)p);
}

static void ausgabe_zeigen(const char *test, const sb_ergebnis *e)
{
    printf("%s gestartet=%d stelle=%s fehler=%lu exit=0x%08lX wandzeit=%d user_ms=%llu kernel_ms=%llu "
           "prozesse=%lu ausgabe=%llu Bytes ende=%d cpu=%d proz=%d speicher=%d abnormal=%lu rest=%d alle=%d "
           "wartefehler=%lu\n",
           test, e->gestartet, e->startstelle ? e->startstelle : "", (unsigned long)e->startfehler,
           (unsigned long)e->exitcode, e->wandzeit_ueberschritten, e->cpu_100ns / 10000ULL,
           e->kernel_100ns / 10000ULL, (unsigned long)e->prozesse_gesamt, e->ausgabe_gesamt, (int)e->ende,
           e->cpu_grenze_erreicht, e->prozess_grenze_erreicht, e->speicher_grenze_erreicht,
           (unsigned long)e->abnormale_enden, e->restprozesse_beendet, e->alle_beendet,
           (unsigned long)e->wartefehler);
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
    PRUEFE(e.ende == SB_ENDE_NORMAL && e.alle_beendet == 1 && e.wartefehler == 0);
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
    PRUEFE(e.ende == SB_ENDE_WANDZEIT && e.alle_beendet == 1);
    sb_ergebnis_frei(&e);

    /* K4: Abbruch aus einem anderen Thread */
    {
        sb_lauf *lauf = NULL;
        HANDLE t;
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
        a.wandzeit_ms = 30000;
        PRUEFE(sb_lauf_starten(&k, &a, &lauf, &e) == 1);
        if (lauf != NULL) {
            ULONGLONG t0 = GetTickCount64();
            t = CreateThread(NULL, 0, abbrechen_spaeter, lauf, 0, NULL);
            PRUEFE(t != NULL);
            sb_lauf_warten(lauf, &e);
            if (t != NULL) {
                DWORD rc = 0;
                WaitForSingleObject(t, INFINITE);
                GetExitCodeThread(t, &rc);
                PRUEFE(rc == 1);
                CloseHandle(t);
            }
            printf("K4 Dauer bis zum Ende: %llu ms\n", GetTickCount64() - t0);
            PRUEFE(GetTickCount64() - t0 < 15000);
            sb_lauf_frei(lauf);
        }
        ausgabe_zeigen("K4", &e);
        PRUEFE(e.ende == SB_ENDE_ABBRUCH && e.exitcode == SB_EXIT_ABBRUCH && e.alle_beendet == 1);
        PRUEFE(e.wandzeit_ueberschritten == 0);
        sb_ergebnis_frei(&e);
    }

    /* K5: CPU-Grenze vor der Wandzeit */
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
    a.cpu_ms = 1500;
    a.wandzeit_ms = 30000;
    {
        ULONGLONG t0 = GetTickCount64();
        sb_ausfuehren(&k, &a, &e);
        printf("K5 Dauer bis zum Ende: %llu ms (CPU-Grenze 1500 ms)\n", GetTickCount64() - t0);
    }
    ausgabe_zeigen("K5", &e);
    PRUEFE(e.gestartet == 1);
    PRUEFE(e.ende == SB_ENDE_CPUZEIT && e.cpu_grenze_erreicht == 1);
    PRUEFE(e.wandzeit_ueberschritten == 0 && e.alle_beendet == 1);
    sb_ergebnis_frei(&e);

    /* K6: Kindprozess mit Prozessgrenze 8 (Gegenprobe) und 1. Sicherheitsrelevant ist, dass das Kind
     * bei Grenze 1 nicht laeuft; der Merker prozess_grenze_erreicht haengt an einer Windows-Meldung,
     * die nicht garantiert ist, und wird nur ausgegeben. */
    {
        int runde;
        for (runde = 0; runde < 2; ++runde) {
            sb_auftrag_grundwerte(&a, k.actemp);
            a.programm = cmd;
            a.argumente[0] = L"/c";
            a.argumente[1] = L"start";
            a.argumente[2] = L"/b";
            a.argumente[3] = L"/wait";
            a.argumente[4] = cmd;
            a.argumente[5] = L"/c";
            a.argumente[6] = L"echo";
            a.argumente[7] = L"SB_KIND_LIEF";
            a.prozesse = (runde == 0) ? 8 : 1;
            a.wandzeit_ms = 30000;
            a.kinder_erlaubt_nur_test = 1;
            sb_ausfuehren(&k, &a, &e);
            ausgabe_zeigen(runde == 0 ? "K6a" : "K6b", &e);
            PRUEFE(e.gestartet == 1 && e.ende == SB_ENDE_NORMAL && e.alle_beendet == 1);
            if (runde == 0) {
                PRUEFE(e.ausgabe != NULL && strstr(e.ausgabe, "SB_KIND_LIEF") != NULL);   /* Gegenprobe */
            } else {
                PRUEFE(e.ausgabe != NULL && strstr(e.ausgabe, "SB_KIND_LIEF") == NULL);
            }
            sb_ergebnis_frei(&e);
        }
    }

    /* K7/K8: Hintergrund-Kind (start /b) in beiden Wartemodi */
    {
        int modus;
        for (modus = 0; modus < 2; ++modus) {
            sb_auftrag_grundwerte(&a, k.actemp);
            a.programm = cmd;
            a.argumente[0] = L"/c";
            a.argumente[1] = L"start";
            a.argumente[2] = L"/b";
            a.argumente[3] = cmd;
            a.argumente[4] = L"/c";
            a.argumente[5] = L"for";
            a.argumente[6] = L"/L";
            a.argumente[7] = L"%i";
            a.argumente[8] = L"in";
            a.argumente[9] = L"(1,0,2)";
            a.argumente[10] = L"do";
            a.argumente[11] = L"@rem";
            a.wandzeit_ms = 4000;
            a.warten = (modus == 0) ? SB_WARTEN_HAUPTPROZESS : SB_WARTEN_JOB;
            a.kinder_erlaubt_nur_test = 1;
            sb_ausfuehren(&k, &a, &e);
            ausgabe_zeigen(modus == 0 ? "K7" : "K8", &e);
            PRUEFE(e.gestartet == 1 && e.alle_beendet == 1);
            PRUEFE(e.prozesse_gesamt >= 2);
            if (modus == 0) {
                PRUEFE(e.ende == SB_ENDE_NORMAL && e.restprozesse_beendet == 1 && e.wandzeit_ueberschritten == 0);
            } else {
                PRUEFE(e.ende == SB_ENDE_WANDZEIT && e.wandzeit_ueberschritten == 1);
            }
            sb_ergebnis_frei(&e);
        }
    }

    /* K9: Standard: Kindprozesse gesperrt (CHILD_PROCESS_RESTRICTED), auch mit Prozessgrenze 8 */
    sb_auftrag_grundwerte(&a, k.actemp);
    a.programm = cmd;
    a.argumente[0] = L"/c";
    a.argumente[1] = L"start";
    a.argumente[2] = L"/b";
    a.argumente[3] = L"/wait";
    a.argumente[4] = cmd;
    a.argumente[5] = L"/c";
    a.argumente[6] = L"echo";
    a.argumente[7] = L"SB_KIND_LIEF";
    a.prozesse = 8;
    a.wandzeit_ms = 30000;
    a.warten = SB_WARTEN_JOB;
    sb_ausfuehren(&k, &a, &e);
    ausgabe_zeigen("K9", &e);
    PRUEFE(e.gestartet == 1 && e.alle_beendet == 1);
    PRUEFE(e.ausgabe == NULL || strstr(e.ausgabe, "SB_KIND_LIEF") == NULL);
    PRUEFE(e.prozesse_gesamt == 1);
    sb_ergebnis_frei(&e);

    /* K10: cmd /c set CARGO nennt alle Variablen, die mit CARGO beginnen */
    {
        static const char erwartet[] = "CARGO_MANIFEST_DIR=crates/a\r\nCARGO_PKG_VERSION=0.1.0\r\n";
        int runde;
        for (runde = 0; runde < 2; ++runde) {
            sb_auftrag_grundwerte(&a, k.actemp);
            a.programm = cmd;
            a.argumente[0] = L"/c";
            a.argumente[1] = L"set";
            a.argumente[2] = L"CARGO";
            a.wandzeit_ms = 30000;
            if (runde == 0) {
                a.cargo_pkg_version = L"0.1.0";
                a.cargo_manifest_dir = L"crates/a";
            }
            sb_ausfuehren(&k, &a, &e);
            ausgabe_zeigen(runde == 0 ? "K10a" : "K10b", &e);
            PRUEFE(e.gestartet == 1 && e.ende == SB_ENDE_NORMAL);
            if (runde == 0) {
                PRUEFE(e.exitcode == 0 && e.ausgabe != NULL && strcmp(e.ausgabe, erwartet) == 0);
            } else {
                PRUEFE(e.exitcode != 0 && (e.ausgabe == NULL || strstr(e.ausgabe, "CARGO_") == NULL));
            }
            sb_ergebnis_frei(&e);
        }
        for (runde = 0; runde < 4; ++runde) {
            sb_auftrag_grundwerte(&a, k.actemp);
            a.programm = cmd;
            a.argumente[0] = L"/c";
            a.argumente[1] = L"echo";
            a.argumente[2] = L"SB_LIEF";
            a.wandzeit_ms = 30000;
            a.cargo_pkg_version = runde == 0 ? NULL : L"0.1.0";
            a.cargo_manifest_dir = runde == 1 ? NULL : (runde == 2 ? L"../a" : L"crates/a");
            a.umgebung = runde == 3 ? 1 : 0;   /* Diagnosemodus und Werte zusammen gibt es nicht */
            sb_ausfuehren(&k, &a, &e);
            ausgabe_zeigen("K10c", &e);
            PRUEFE(e.gestartet == 0 && e.startfehler != 0 && e.prozesse_gesamt == 0);
            sb_ergebnis_frei(&e);
        }
    }

    sb_kontext_frei(&k);
    hr = DeleteAppContainerProfile(name);
    PRUEFE(SUCCEEDED(hr));
    printf("sb_kern AppContainer: %d Pruefungen, %d Fehler\n", g_geprueft, g_fehler);
    return g_fehler == 0 ? 0 : 1;
}
