#include <stdint.h>
#include <string.h>

#include "clib/core.h"
#include "clib_test.h"
#include "clib_test_core.h"

CLIB_TEST(clear_behaelt_speicher)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;
    unsigned char *alt;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferAppend(&b, "hallo", 5), CLIB_OK);
    alt = b.data;
    Clib_BufferClear(&b);
    CLIB_EXPECT_EQ_UINT(b.size, 0);
    CLIB_EXPECT_EQ_UINT(b.capacity, 5);
    CLIB_EXPECT_TRUE(b.data == alt);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 5);
    CLIB_ASSERT_EQ_INT(Clib_BufferAppend(&b, "welt", 4), CLIB_OK);
    CLIB_EXPECT_TRUE(b.data == alt);
    CLIB_EXPECT_TRUE(memcmp(b.data, "welt", 4) == 0);
    Clib_BufferClear(NULL);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST(standard_allokator_ohne_leck)
{
    ClibBuffer b;
    size_t vorher = 0;
    size_t nachher = 1;

    CLIB_ASSERT_EQ_INT(Clib_GetDefaultAllocatorOutstanding(&vorher), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, NULL), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferAppend(&b, "abc", 3), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 1000), CLIB_OK);
    Clib_BufferClear(&b);
    Clib_BufferFree(&b);
    CLIB_ASSERT_EQ_INT(Clib_GetDefaultAllocatorOutstanding(&nachher), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(nachher, vorher);
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(clear_behaelt_speicher),
    CLIB_TEST_ENTRY(standard_allokator_ohne_leck)
)
