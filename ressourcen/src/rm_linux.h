/* rm_linux.h - Lesen der Texte aus /proc; getrennt, damit Tests feste Texte geben koennen. */
#ifndef RM_LINUX_H
#define RM_LINUX_H

#include "rm.h"

/* Zaehler aus /proc/stat: `gesamt` und je Kern nach seiner Nummer. Rueckgabe: hoechste Nummer + 1. */
unsigned rm_linux_stat(const char *text, RmZaehler *gesamt, RmZaehler *kern, unsigned max);
/* Ein Feld aus /proc/meminfo in Bytes. */
RmMenge rm_linux_meminfo(const char *text, const char *feld);
/* CPU-Ticks und Startzeit aus /proc/<pid>/stat; der Name darf Klammern und Leerzeichen enthalten. */
bool rm_linux_prozess(const char *text, uint64_t *ticks, uint64_t *beginn);

#endif
