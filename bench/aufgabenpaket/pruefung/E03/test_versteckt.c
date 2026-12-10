#include <stdint.h>

#include "clib/core/allocator.h"
#include "clib_test.h"
#include "clib_test_core.h"

CLIB_TEST(ueberlauf_bei_realloc_array)
{
    ClibTestAllocator t;
    ClibAllocator a;
    void *block = NULL;
    void *vorher;
    size_t n;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_AllocateArray(&a, 4, 8, &block), CLIB_OK);
    vorher = block;
    for (n = 2; n <= 64; n *= 2)
    {
        CLIB_EXPECT_EQ_INT(Clib_ReallocateArray(&a, &block, SIZE_MAX / n + 1, n), CLIB_ERR_OVERFLOW);
        CLIB_EXPECT_EQ_INT(Clib_ReallocateArray(&a, &block, n, SIZE_MAX / n + 1), CLIB_ERR_OVERFLOW);
        CLIB_EXPECT_EQ_INT(Clib_ReallocateArray(&a, &block, SIZE_MAX / n + 2, n), CLIB_ERR_OVERFLOW);
    }
    CLIB_EXPECT_TRUE(block == vorher);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 32);
    CLIB_ASSERT_EQ_INT(Clib_ReallocateArray(&a, &block, 8, 8), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 64);
    Clib_Deallocate(&a, block);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST_MAIN(CLIB_TEST_ENTRY(ueberlauf_bei_realloc_array))
