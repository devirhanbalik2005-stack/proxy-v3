/*
 * psb_win.h - Windows-Teil des Sandbox-Brokers (AP 3, Paket 3): Allowlist-Pruefung, Zustandsordner,
 * Journal-Datei, SHA-256, Backend fuer psb_broker (Start ueber sb_kern), Named Pipe und Pruefung
 * des Gegenuebers.
 *
 * Es aendert keine ACLs und keine AppContainer-Einstellungen (PE-5): Sicherheitsbeschreibungen
 * werden nur gelesen. Der einzige neue Systemzugriff mit Wirkung ist das Anlegen von
 * <zustand_basis>\jobs.log und von <arbeit_basis>\lauf_<job_id> (vererbte Rechte).
 */
#ifndef PSB_WIN_H
#define PSB_WIN_H

#include "psb.h"
#include "sb_konfig.h"

#ifdef __cplusplus
extern "C" {
#endif

#define PSB_JOURNAL_NAME     L"jobs.log"
#define PSB_JOURNAL_NEU      L"jobs.log.neu"     /* Genesis wird hier geschrieben, dann umbenannt */
#define PSB_SPERRE_NAME      L"broker.lock"
#define PSB_LAUF_PRAEFIX     L"lauf_"
#define PSB_KETTE_PRAEFIX    L"kette_"           /* AP 4: Arbeitsordner einer Kette */
#define PSB_KOPIE_PRAEFIX    L"kopie_"           /* ADR-048: Arbeitskopie in shell.kopie_basis */
#define PSB_SKRIPT_NAME      L"proxy.cmd"        /* ADR-048: Skript des Auftrags im Laufordner */
#define PSB_PIPE_PRAEFIX     L"\\\\.\\pipe\\proxy-psb-"

/* Rechte, die ein AppContainer an einem Programm oder dessen Ordner NICHT haben darf. */
#define PSB_SCHREIBRECHTE                                                                              \
    (FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES | FILE_DELETE_CHILD |  \
     DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL)

/* SHA-256 ueber BCrypt. 1 = berechnet. */
int psb_win_sha256(const void *d, size_t n, unsigned char aus[32]);

/* Durchsucht eine DACL nach erlaubenden Eintraegen fuer AppContainer-SIDs (S-1-15-*), die fuer das
 * Objekt selbst gelten (ohne INHERIT_ONLY) und Rechte aus maske enthalten. maske 0 = jedes Recht.
 * Rueckgabe: 1 = kein solcher Eintrag, 0 = Eintrag gefunden oder DACL fehlt (NULL-DACL = alles
 * erlaubt). */
int psb_win_dacl_ohne_appcontainer(PACL dacl, int dacl_vorhanden, ACCESS_MASK maske);

/* ADR-048: Kennung einer Arbeitskopie, S-1-15-3-1024-<8 Werte>. Die Werte sind SHA-256 von "proxy-psb-kopie-v1:<kopie_id>"
 * als acht 32-Bit-Zahlen, niedrigstes Byte zuerst. Wer die Arbeitskopie anlegt, gibt genau dieser SID Rechte; ein Lauf
 * bekommt sie als einzige Faehigkeit und erreicht damit keine andere Arbeitskopie. 1 = berechnet. */
typedef struct {
    DWORD wert[(SECURITY_MAX_SID_SIZE + sizeof(DWORD) - 1) / sizeof(DWORD)];
} psb_kopie_sid;
int psb_win_kopie_sid(const char *kopie_id, psb_kopie_sid *aus);
/* DACL einer Arbeitskopie: unter allen AppContainer-SIDs hat nur sid Rechte, auch bei vererbten Eintraegen, und sid hat
 * welche. 1 = ja. */
int psb_win_dacl_nur_kopie(PACL dacl, int dacl_vorhanden, PSID sid);

/* Zustandsordner (PE-5): existiert, ist ein Ordner, kein Reparse Point, kanonischer Pfad gleich dem
 * konfigurierten, DACL ohne jeden Eintrag fuer AppContainer. 1 = in Ordnung. */
int psb_win_zustand_pruefen(const wchar_t *zustand_basis, char *fehler, size_t fehler_n);

/* Arbeitsordner: existiert, Ordner, kein Reparse Point, kanonischer Pfad gleich, Platz fuer
 * \lauf_<job_id>. 1 = in Ordnung. */
int psb_win_arbeit_pruefen(const wchar_t *arbeit_basis, char *fehler, size_t fehler_n);

/* ADR-048: Ordner des Profils shell. kopie_basis besteht, ist kein Link, gibt AppContainern keine Schreibrechte und liegt
 * nicht im Paketordner des Containers (den der Broker leert); arbeit_basis liegt dort hoechstens in <AC>\Temp; jeder Ordner aus shell.pfade besteht, ist kein Link und gibt AppContainern keine Schreibrechte.
 * 1 = in Ordnung. */
int psb_win_shell_pruefen(const sb_konfig *k, const sb_kontext *kx, char *fehler, size_t fehler_n);

/* ADR-048, Punkt 8: laeuft cmd.exe im Container mit den Grenzen des Profils shell, und geht dort NUL zum Lesen und
 * Schreiben auf? Aendert keine Rechte. Nur aufrufen, wenn kein Lauf aktiv ist. 1 = ja. */
int psb_win_shell_probe(const sb_konfig *k, const sb_kontext *kx, char *fehler, size_t fehler_n);

/* SB-7/SB-4: Reste frueherer Laeufe entfernen (<AC>\Temp, arbeit_basis), ohne Reparse Points zu folgen.
 * behalten (darf NULL sein): Eintrag in arbeit_basis, der bleibt (Ordner der offenen Kette, AP 4); andere
 * lauf_* und kette_* werden entfernt. 1 = nichts uebrig. Nur aufrufen, wenn kein Lauf aktiv ist. */
int psb_win_aufraeumen(const sb_konfig *k, const sb_kontext *kx, const wchar_t *behalten, char *fehler,
                       size_t fehler_n);

/* ADR-048: dasselbe fuer das Profil shell. Entfernt zusaetzlich alles im Paketordner des Containers (Packages\<Name>), was
 * nicht zum Geruest von Windows gehoert, leert die Ordner des Geruests und stellt <AC>\Temp wieder her, wenn ein Skript
 * den Ordner geloescht oder durch einen Link ersetzt hat. nach_lauf = 1: arbeit_basis ganz leeren. */
int psb_win_shell_aufraeumen(const sb_konfig *k, const sb_kontext *kx, int nach_lauf, char *fehler, size_t fehler_n);

/* Programm der Allowlist (PE-6) pruefen und offen halten: normale Datei, kein Reparse Point, kanonischer
 * Pfad gleich dem konfigurierten (keine Links, Junctions, 8.3-Namen, SUBST im Pfad), nicht im
 * AppContainer-Profil, keine Schreibrechte fuer AppContainer an Datei und Ordner. Der Handle teilt
 * nur Lesen: solange er offen ist, kann niemand die Datei aendern, ersetzen oder umbenennen.
 * 1 = in Ordnung, *h gesetzt (CloseHandle durch den Aufrufer). */
int psb_win_programm_oeffnen(const wchar_t *pfad, const wchar_t *acordner, HANDLE *h, char *fehler,
                             size_t fehler_n);

/* Journal (PE-5) oeffnen (nie anlegen, psb/2) und ganz lesen. Nur Anhaengen (FILE_APPEND_DATA ohne
 * FILE_WRITE_DATA), andere duerfen nur lesen. Abgelehnt: Reparse Point, harte Links, ueber 16 MiB.
 * 1 = in Ordnung: *vorhanden = 0 (Datei fehlt, *h ungueltig) oder 1 (*text (malloc, NULL bei leerer
 * Datei), *n und *h gesetzt). */
int psb_win_journal_oeffnen(const wchar_t *zustand_basis, HANDLE *h, char **text, size_t *n, int *vorhanden,
                            char *fehler, size_t fehler_n);
/* Genesis (psb/2): schreibt zeile + '\n' in <zustand_basis>\jobs.log.neu (CREATE_NEW, Flush) und benennt sie
 * in jobs.log um (ohne Ersetzen). archivieren = 1: vorher *journal schliessen und jobs.log in
 * jobs.archiv.<Zeit>.log umbenennen (nie loeschen). Danach ist *journal das neue Journal (zum Anhaengen).
 * 1 = angelegt. */
int psb_win_journal_anlegen(const wchar_t *zustand_basis, HANDLE *journal, int archivieren, const char *zeile,
                            size_t n, char *fehler, size_t fehler_n);
/* Broker-Sperre <zustand_basis>\broker.lock (ohne Freigabe, beim Schliessen geloescht). Ungueltiger Handle:
 * ein anderer Broker haelt sie. */
HANDLE psb_win_sperre(const wchar_t *zustand_basis, char *fehler, size_t fehler_n);
/* Kennung des Zustandsordners: "vol:<16 Hex>:id:<32 Hex>" (Volume-Seriennummer, Datei-ID). 1 = ermittelt. */
int psb_win_ort(const wchar_t *zustand_basis, char aus[PSB_ORT_ZEICHEN + 1]);
/* Haengt zeile + '\n' in einem Schreibvorgang an und bringt sie auf die Platte. 1 = geschrieben. */
int psb_win_journal_anhaengen(HANDLE h, const char *zeile, size_t n);

/* Backend */
typedef struct psb_win psb_win;
psb_win *psb_win_neu(const sb_konfig *k, const sb_kontext *kx, HANDLE journal, HANDLE eltern);
void psb_win_frei(psb_win *w);
psb_backend psb_win_backend(psb_win *w);
void psb_win_broker_setzen(psb_win *w, psb_broker *br);
/* Ereignis (manuell zurueckgesetzt), das beim Ende des Auftrags gesetzt wird. */
HANDLE psb_win_job_ereignis(const psb_win *w);
/* Uebernimmt ein beendetes Ergebnis (falls vorhanden) und meldet es dem Broker. 1 = uebernommen. */
int psb_win_job_pruefen(psb_win *w);

/* P-1 (Abschlusspruefung AP 3): Kettenordner vor einem Schritt pruefen, ohne Links zu folgen. Erlaubt sind
 * nur Ordner und Dateien mit psb_endung_kette (Quellen, Header, .s, .o); jeder Reparse Point, jede andere
 * Datei (.dll, .exe, .local, .manifest ...) und Namen ausserhalb von ASCII sind ein Fehler. cc1 sucht DLLs
 * im aktuellen Verzeichnis vor PATH. 1 = sauber; ohne offene Kette 0. */
int psb_win_kette_pruefen(psb_win *w, char *fehler, size_t fehler_n);
/* T-1b (ADR-046): dieselbe Pruefung mit den Dateiarten der angegebenen Kette (Rust: nur .rs und .rmeta). */
int psb_win_kette_pruefen_art(psb_win *w, psb_kettenart art, char *fehler, size_t fehler_n);

/* Named Pipe: DACL nur fuer den eigenen Benutzer und SYSTEM, FILE_FLAG_FIRST_PIPE_INSTANCE, eine
 * Instanz, PIPE_REJECT_REMOTE_CLIENTS, ueberlappend. name muss PSB_PIPE_PRAEFIX + 32 Hex sein. */
HANDLE psb_win_pipe_anlegen(const wchar_t *name, char *fehler, size_t fehler_n);
int psb_win_pipe_name_gueltig(const wchar_t *name);

/* Gegenueber: Elternprozess (pid) ist wirklich der Elternprozess, wurde vor uns gestartet, laeuft als
 * derselbe Benutzer und nicht im AppContainer. Liefert einen Handle (SYNCHRONIZE |
 * PROCESS_QUERY_LIMITED_INFORMATION), solange der offen ist, wird die PID nicht neu vergeben. */
HANDLE psb_win_eltern_pruefen(DWORD pid, char *fehler, size_t fehler_n);

#ifdef __cplusplus
}
#endif

#endif /* PSB_WIN_H */
