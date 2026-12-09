#include <stdbool.h>

#include "meta.h"
#include "clib_test.h"

CLIB_TEST(fuehrende_nullen)
{
    CLIB_EXPECT_FALSE(meta_is_semver("01.2.3"));
    CLIB_EXPECT_FALSE(meta_is_semver("1.02.3"));
    CLIB_EXPECT_FALSE(meta_is_semver("1.2.03"));
    CLIB_EXPECT_FALSE(meta_is_semver("00.1.0"));
    CLIB_EXPECT_TRUE(meta_is_semver("0.0.0"));
    CLIB_EXPECT_TRUE(meta_is_semver("10.0.1"));
    CLIB_EXPECT_TRUE(meta_is_semver("1.20.300"));
    CLIB_EXPECT_FALSE(meta_is_semver("1.2"));
    CLIB_EXPECT_FALSE(meta_is_semver("1.2.x"));
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(fuehrende_nullen))
