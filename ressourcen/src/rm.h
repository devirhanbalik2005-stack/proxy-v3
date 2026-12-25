/*
 * rm.h - Messprogramm der Diagnose (AP 4.L, L-3): CPU, Arbeitsspeicher, Grafikkarten.
 *
 * Aufbau: rm_lauf.c (Ablauf, Zeitplan) und rm_ausgabe.c (JSON) sind fuer alle Systeme gleich. Je
 * System gibt es eine Datei mit den Funktionen rm_system_*: rm_windows.c, rm_linux.c, rm_macos.c.
 * Grafikkarten stehen hinter rm_gpu_*; bisher gibt es eine Quelle, die NVIDIA-Bibliothek NVML
 * (rm_nvml.c). Sie wird erst zur Laufzeit gesucht: Ohne sie misst das Programm alles uebrige.
 *
 * Das Programm liest nur. Es startet keinen Prozess, oeffnet keine Verbindung und braucht keine
 * erhoehten Rechte. Fehlt ein Wert, steht er als null in der Ausgabe und sein Grund im Kopf, nie
 * eine 0 oder eine Schaetzung.
 */
#ifndef RM_H
#define RM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#define RM_MAX_KERNE 1024
#define RM_MAX_GPUS 16
#define RM_MAX_NAMEN 16
#define RM_MAX_PROZESSE 64
#define RM_NAME 128
#define RM_MAX_FEHLT 32

/* Messwert, der fehlen kann. */
typedef struct {
    bool da;
    double wert;
} RmZahl;

typedef struct {
    bool da;
    uint64_t wert;
} RmMenge;

#define RM_ZAHL(w) ((RmZahl){true, (w)})
#define RM_MENGE(w) ((RmMenge){true, (w)})
#define RM_KEINE_ZAHL ((RmZahl){false, 0.0})
#define RM_KEINE_MENGE ((RmMenge){false, 0})

/* Warum ein Wert fehlt. */
typedef struct {
    char wert[64];
    char grund[160];
} RmFehlt;

typedef struct {
    size_t anzahl;
    RmFehlt eintrag[RM_MAX_FEHLT];
} RmFehltListe;

typedef struct {
    uint32_t pid;
    char name[RM_NAME];
    RmMenge ram_bytes;
    RmZahl cpu; /* Prozent eines Kerns */
} RmProzess;

typedef struct {
    RmZahl last;
    RmMenge vram_bytes;
    RmZahl temperatur_c;
    RmZahl leistung_w;
} RmGpuWert;

/* Eine Messung. */
typedef struct {
    RmZahl cpu;
    unsigned kerne;
    RmZahl kern[RM_MAX_KERNE];
    RmMenge ram_belegt, ram_frei;
    unsigned gpus;
    RmGpuWert gpu[RM_MAX_GPUS];
    unsigned prozesse;
    RmProzess prozess[RM_MAX_PROZESSE];
} RmMessung;

/* Zaehlerstand eines Kerns oder Prozesses; nur der Unterschied zweier Staende sagt etwas. */
typedef struct {
    bool da;
    uint64_t arbeit, ganz;
} RmZaehler;

/* Zaehler der vorigen Messung je Prozess. */
typedef struct {
    uint32_t pid;
    uint64_t beginn; /* unterscheidet eine wiederverwendete PID */
    uint64_t cpu_us;
    uint64_t zeit_us;
} RmProzessStand;

typedef struct {
    unsigned anzahl;
    RmProzessStand p[RM_MAX_PROZESSE];
} RmProzessStaende;

/* Namen der Prozesse, die gemessen werden. Andere Prozesse erscheinen nie in der Ausgabe. */
typedef struct {
    unsigned anzahl;
    char name[RM_MAX_NAMEN][RM_NAME];
} RmNamen;

typedef enum { RM_WEITER, RM_ENDE_SIGNAL, RM_ENDE_EINGABE } RmEnde;

/* ---- je System (rm_windows.c, rm_linux.c, rm_macos.c) ---- */

typedef struct RmSystem RmSystem;

const char *rm_system_name(void);
/* NULL bei Fehler. Traegt in `fehlt` ein, was es hier nie gibt. */
RmSystem *rm_system_oeffnen(RmFehltListe *fehlt);
void rm_system_schliessen(RmSystem *s);
unsigned rm_system_kerne(const RmSystem *s);
RmMenge rm_system_ram(const RmSystem *s);
/* Fuellt CPU, Arbeitsspeicher und die Prozesse aus `namen`. */
void rm_system_messen(RmSystem *s, const RmNamen *namen, RmMessung *m);

int64_t rm_utc_us(void);
uint64_t rm_monoton_us(void);
/* Faengt Strg+C und das Ende durch das System ab. */
void rm_signale_abfangen(void);
/* Wartet bis `bis_us` (monoton). `eingabe`: auch bis die Standardeingabe geschlossen wird. */
RmEnde rm_warten(uint64_t bis_us, bool eingabe);
/* Legt eine neue Datei an; eine vorhandene bleibt unveraendert (NULL). Pfad in UTF-8. */
FILE *rm_datei_neu(const char *pfad);
void rm_eigenverbrauch(RmMenge *cpu_us, RmMenge *ram_bytes);
#ifndef _WIN32
/* Hoechster eigener RAM; getrusage zaehlt den Speicher des startenden Programms mit. */
RmMenge rm_eigene_ram_spitze(void);
#endif
/* Bibliothek laden; `pfad` NULL: die uebliche Stelle der NVIDIA-Bibliothek. */
void *rm_bibliothek_oeffnen(const char *pfad);
/* Schreibt die Adresse nach `ziel` (Zeiger auf einen Funktionszeiger). */
bool rm_bibliothek_funktion(void *b, const char *name, void *ziel, size_t groesse);
void rm_bibliothek_schliessen(void *b);

/* ---- Grafikkarten (rm_nvml.c) ---- */

typedef struct {
    char name[RM_NAME];
    RmMenge vram_bytes;
} RmKarte;

typedef struct RmGpu RmGpu;

/* NULL, wenn es keine Quelle gibt; der Grund steht dann in `fehlt`. `pfad` nur fuer Tests. */
RmGpu *rm_gpu_oeffnen(const char *pfad, RmFehltListe *fehlt);
void rm_gpu_schliessen(RmGpu *g);
unsigned rm_gpu_anzahl(const RmGpu *g);
const RmKarte *rm_gpu_karte(const RmGpu *g, unsigned nr);
void rm_gpu_messen(RmGpu *g, RmMessung *m);

/* ---- fuer alle Systeme gleich (rm_ausgabe.c, rm_lauf.c) ---- */

void rm_fehlt(RmFehltListe *l, const char *wert, const char *grund);
/* Anteil in Prozent zwischen zwei Staenden; fehlt, wenn ein Zaehler rueckwaerts lief. */
RmZahl rm_anteil(RmZaehler vorher, RmZaehler jetzt);
/* Traegt einen Prozess ein und rechnet seine CPU-Zeit seit der vorigen Messung um. */
void rm_prozess_dazu(RmMessung *m, const RmProzessStaende *alt, RmProzessStaende *neu,
                     const RmProzess *p, uint64_t beginn, RmMenge cpu_us, uint64_t zeit_us);
/* `name` steht in der Liste (ohne Gross/klein); `laenge`: so viele Zeichen kennt das System. */
bool rm_name_passt(const RmNamen *namen, const char *name, size_t laenge);

/* Naechster Zeitpunkt im festen Raster nach `jetzt`. */
uint64_t rm_naechster(uint64_t start, uint64_t abstand, uint64_t jetzt);

void rm_json_text(FILE *d, const char *text);
void rm_json_zahl(FILE *d, RmZahl z);
void rm_json_menge(FILE *d, RmMenge m);
void rm_json_messung(FILE *d, uint64_t t_us, const RmMessung *m);

typedef struct {
    const char *aus;
    uint32_t abstand_ms;
    uint32_t dauer_s; /* 0: bis zum Ende durch Signal oder Eingabe */
    bool ende_mit_eingabe;
    bool ohne_gpu;
    RmNamen namen;
} RmOptionen;

/* false: Meldung steht in `fehler`. */
bool rm_optionen(int argc, char *const *argv, RmOptionen *o, char *fehler, size_t n);
/* Ganzer Ablauf; `gpu_pfad` nur fuer Tests. Rueckgabe: Exit-Code. */
int rm_lauf(const RmOptionen *o, const char *gpu_pfad);
int rm_programm(int argc, char *const *argv);

#endif
