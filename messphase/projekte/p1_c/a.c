/* Messphase: C-Projekt mit mehreren Uebersetzungseinheiten (kein Produktionscode). */
#include <stdio.h>
#include <stdlib.h>
#include "p1.h"

static int vergleich(const void *x, const void *y)
{
    double a = *(const double *)x, b = *(const double *)y;
    return (a > b) - (a < b);
}

int main(void)
{
    double werte[64];
    int i;
    for (i = 0; i < 64; ++i) {
        werte[i] = p1_wert(i);
    }
    qsort(werte, 64, sizeof werte[0], vergleich);
    printf("summe %.6f\n", p1_summe(werte, 64));
    printf("min %.6f max %.6f\n", werte[0], werte[63]);
    printf("text %s\n", p1_text(7));
    return 0;
}
