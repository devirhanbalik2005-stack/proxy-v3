#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(aufrunden)
{
    size_t out = 0;

    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(0, 16, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 0);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(1, 16, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 16);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(17, 16, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 32);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(7, 1, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 7);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(SIZE_MAX, 1, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(SIZE_MAX - 7, 8, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX - 7);
}

CLIB_TEST(fehler_lassen_ausgabe)
{
    size_t out = 99;

    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(5, 0, &out), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(5, 6, &out), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(5, SIZE_MAX, &out), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(SIZE_MAX - 6, 8, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(SIZE_MAX, 2, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_UINT(out, 99);
    CLIB_EXPECT_EQ_INT(Clib_AlignUpSize(1, 2, NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(aufrunden),
    CLIB_TEST_ENTRY(fehler_lassen_ausgabe)
)
