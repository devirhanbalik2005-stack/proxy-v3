#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(grenzen_der_multiplikation)
{
    size_t out = 5;
    size_t a;

    for (a = 2; a < 70; a++)
    {
        size_t grenze = SIZE_MAX / a;
        CLIB_EXPECT_EQ_INT(Clib_MulSize(a, grenze, &out), CLIB_OK);
        CLIB_EXPECT_EQ_UINT(out, a * grenze);
        CLIB_EXPECT_EQ_INT(Clib_MulSize(a, grenze + 1, &out), CLIB_ERR_OVERFLOW);
        CLIB_EXPECT_EQ_INT(Clib_MulSize(grenze + 1, a, &out), CLIB_ERR_OVERFLOW);
    }
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(grenzen_der_multiplikation))
