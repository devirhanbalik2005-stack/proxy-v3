#include "rechnen.h"
#include <stdio.h>

int main(void)
{
    int s = summe(2, 3);
    if (s != 5) {
        printf("summe(2,3) = %d, erwartet 5\n", s);
        return 1;
    }
    return 0;
}
