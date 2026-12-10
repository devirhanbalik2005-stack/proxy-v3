#include <stdint.h>

#include "clib/core.h"
#include "clib_test.h"
#include "clib_test_core.h"

CLIB_TEST(init_setzt_leeren_zustand)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    b.data = (unsigned char *)&t;
    b.size = 7;
    b.capacity = 9;
    b.allocator = NULL;
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_EXPECT_TRUE(b.data == NULL);
    CLIB_EXPECT_EQ_UINT(b.size, 0);
    CLIB_EXPECT_EQ_UINT(b.capacity, 0);
    CLIB_EXPECT_TRUE(b.allocator == &a);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 0);
    CLIB_EXPECT_EQ_INT(Clib_BufferInit(NULL, NULL), CLIB_ERR_NULL_ARG);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, NULL), CLIB_OK);
    CLIB_EXPECT_TRUE(b.allocator == NULL);
}

CLIB_TEST(free_ohne_speicher_und_null)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    Clib_BufferFree(&b);
    Clib_BufferFree(&b);
    Clib_BufferFree(NULL);
    CLIB_EXPECT_TRUE(b.data == NULL);
    CLIB_EXPECT_EQ_UINT(b.capacity, 0);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(init_setzt_leeren_zustand),
    CLIB_TEST_ENTRY(free_ohne_speicher_und_null)
)
