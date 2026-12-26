#include "pruefen.h"

#include "beispiel.h"

int main(void)
{
    PRUEFE(addieren(2, 3) == 5);
    PRUEFE(addieren(-1, 1) == 0);
    return 0;
}
