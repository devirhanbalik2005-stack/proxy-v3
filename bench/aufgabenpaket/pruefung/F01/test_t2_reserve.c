#include <stdint.h>

#include "clib/core.h"
#include "clib_test.h"
#include "clib_test_core.h"

CLIB_TEST(reserve_wachstum)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;
    unsigned char *alt;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, 0), CLIB_OK);
    CLIB_EXPECT_TRUE(b.data == NULL);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 0);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 10), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(b.capacity, 10);
    CLIB_EXPECT_EQ_UINT(b.size, 0);
    CLIB_EXPECT_TRUE(b.data != NULL);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 10);
    alt = b.data;
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, 10), CLIB_OK);
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, 3), CLIB_OK);
    CLIB_EXPECT_TRUE(b.data == alt);
    CLIB_EXPECT_EQ_UINT(b.capacity, 10);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 11), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(b.capacity, 20);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 100), CLIB_OK);
    CLIB_EXPECT_EQ_UINT(b.capacity, 100);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 100);
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(NULL, 5), CLIB_ERR_NULL_ARG);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST(reserve_fehler_laesst_puffer)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;
    unsigned char *alt;

    clib_test_allocator_init_failing(&t, 1);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 8), CLIB_OK);
    alt = b.data;
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, 9), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(b.data == alt);
    CLIB_EXPECT_EQ_UINT(b.capacity, 8);
    CLIB_EXPECT_EQ_UINT(t.live_bytes, 8);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));

    clib_test_allocator_init_failing(&t, 0);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, 4), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_TRUE(b.data == NULL);
    CLIB_EXPECT_EQ_UINT(b.capacity, 0);
}

CLIB_TEST(reserve_ohne_ueberlauf_beim_verdoppeln)
{
    ClibTestAllocator t;
    ClibAllocator a;
    ClibBuffer b;

    clib_test_allocator_init(&t);
    a = clib_test_as_allocator(&t);
    CLIB_ASSERT_EQ_INT(Clib_BufferInit(&b, &a), CLIB_OK);
    CLIB_ASSERT_EQ_INT(Clib_BufferReserve(&b, 4), CLIB_OK);
    CLIB_EXPECT_EQ_INT(Clib_BufferReserve(&b, SIZE_MAX), CLIB_ERR_NO_MEMORY);
    CLIB_EXPECT_EQ_UINT(b.capacity, 4);
    Clib_BufferFree(&b);
    CLIB_EXPECT_TRUE(clib_test_allocator_is_clean(&t));
}

CLIB_TEST_MAIN(
    CLIB_TEST_ENTRY(reserve_wachstum),
    CLIB_TEST_ENTRY(reserve_fehler_laesst_puffer),
    CLIB_TEST_ENTRY(reserve_ohne_ueberlauf_beim_verdoppeln)
)
