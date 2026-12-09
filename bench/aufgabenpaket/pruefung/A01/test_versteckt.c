#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(sub_ergebnis_und_grenzen)
{
    size_t out = 1;

    CLIB_EXPECT_EQ_INT(Clib_SubSize(10, 4, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 6);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(0, 0, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 0);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(SIZE_MAX, 0, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(SIZE_MAX, 1, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX - 1);
}

CLIB_TEST(sub_unterlauf_laesst_ausgabe)
{
    size_t out = 77;

    CLIB_EXPECT_EQ_INT(Clib_SubSize(0, 1, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(4, 5, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(1, SIZE_MAX, &out), CLIB_ERR_OVERFLOW);
    CLIB_EXPECT_EQ_UINT(out, 77);
}

CLIB_TEST(sub_null)
{
    CLIB_EXPECT_EQ_INT(Clib_SubSize(2, 1, NULL), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_SubSize(1, 2, NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(sub_ergebnis_und_grenzen),
    CLIB_TEST_ENTRY(sub_unterlauf_laesst_ausgabe),
    CLIB_TEST_ENTRY(sub_null)
)
