#include <math.h>
#include "p1.h"

double p1_wert(int i)
{
    return sin((double)i * 0.37) * 100.0 + sqrt((double)i);
}

double p1_summe(const double *w, int n)
{
    double s = 0.0;
    int i;
    for (i = 0; i < n; ++i) {
        s += w[i];
    }
    return s;
}
