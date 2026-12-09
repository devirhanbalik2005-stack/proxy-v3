#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(ausgabe_bleibt_bei_ueberlauf)
{
    size_t out = 1234;

    CLIB_EXPECT_EQ_INT(Clib_AddSize(SIZE_MAX, 1, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_UINT(out, 1234);
    CLIB_EXPECT_EQ_INT(Clib_AddSize(SIZE_MAX - 3, 4, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_UINT(out, 1234);
    CLIB_EXPECT_EQ_INT(Clib_AddSize(SIZE_MAX - 3, 3, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(ausgabe_bleibt_bei_ueberlauf))
