#include <stdint.h>

#include "clib/core/checked.h"
#include "clib_test.h"

CLIB_TEST(min_und_max)
{
    CLIB_EXPECT_EQ_UINT(Clib_MinSize(3, 7), 3);
    CLIB_EXPECT_EQ_UINT(Clib_MinSize(7, 3), 3);
    CLIB_EXPECT_EQ_UINT(Clib_MinSize(0, SIZE_MAX), 0);
    CLIB_EXPECT_EQ_UINT(Clib_MinSize(SIZE_MAX, SIZE_MAX), SIZE_MAX);
    CLIB_EXPECT_EQ_UINT(Clib_MaxSize(3, 7), 7);
    CLIB_EXPECT_EQ_UINT(Clib_MaxSize(7, 3), 7);
    CLIB_EXPECT_EQ_UINT(Clib_MaxSize(0, SIZE_MAX), SIZE_MAX);
    CLIB_EXPECT_EQ_UINT(Clib_MaxSize(0, 0), 0);
}

CLIB_TEST(begrenzen)
{
    size_t out = 99;

    CLIB_EXPECT_EQ_INT(Clib_ClampSize(5, 1, 10, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 5);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(0, 1, 10, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 1);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(SIZE_MAX, 1, 10, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 10);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(4, 4, 4, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, 4);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(SIZE_MAX, 0, SIZE_MAX, &out), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(out, SIZE_MAX);
    out = 77;
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(5, 10, 1, &out), CLIB_ERR_INVALID_ARG);
    CLIB_EXPECT_EQ_UINT(out, 77);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(5, 10, 1, NULL), CLIB_ERR_NULL_ARG);
    CLIB_EXPECT_EQ_INT(Clib_ClampSize(5, 1, 10, NULL), CLIB_ERR_NULL_ARG);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(min_und_max),
    CLIB_TEST_ENTRY(begrenzen)
)
