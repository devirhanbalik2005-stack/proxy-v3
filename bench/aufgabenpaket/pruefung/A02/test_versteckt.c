#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(muladd_ergebnis)
{
    size_t out = 0;

    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(3, 4, 5, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 17);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(0, SIZE_MAX, 9, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 9);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(SIZE_MAX, 1, 0, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(SIZE_MAX - 10, 1, 10, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
}

CLIB_TEST(muladd_ueberlauf_laesst_ausgabe)
{
    size_t out = 55;

    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(SIZE_MAX / 2 + 1, 2, 0, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(SIZE_MAX - 10, 1, 11, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(SIZE_MAX / 3, 3, SIZE_MAX, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_UINT(out, 55);
    CLIB_EXPECT_EQ_INT(Clib_MulAddSize(1, 2, 3, NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(muladd_ergebnis),
    CLIB_TEST_ENTRY(muladd_ueberlauf_laesst_ausgabe)
)
