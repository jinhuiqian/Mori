package dev.mori

import org.junit.Assert.*
import org.junit.Test

class LibraryBrowseMemoryTest {
    @Test fun albumCountsKeepTheirInitialOrderAndReadEachNameOnce() {
        val index = MediaAlbumIndex()
        var namesRead = 0
        index.add("first") { namesRead++; "最近的相册" }
        index.add("second") { namesRead++; null }
        index.add("first") { namesRead++; "旧名称" }
        for (i in 2..310) index.add("album-$i") { namesRead++; "相册" }
        assertEquals(300, namesRead)
        assertEquals(300, index.snapshot().size)
        assertEquals(MediaAlbum("first", "最近的相册", 2), index.snapshot()[0])
        assertEquals(MediaAlbum("second", "未命名相册", 1), index.snapshot()[1])
    }

    @Test fun cachedAlbumSummariesExpireAndStayScopedToMediaTypeAndRevision() {
        val cache = MediaAlbumCache()
        val albums = listOf(MediaAlbum("one", "照片", 10))
        cache.remember(false, 7, 100, albums)
        assertSame(albums, cache.read(false, 7, 15_099))
        assertNull(cache.read(true, 7, 100))
        assertNull(cache.read(false, 8, 100))
        assertNull(cache.read(false, 7, 15_100))
        cache.clear()
        assertNull(cache.read(false, 7, 100))
    }

    @Test fun oversizedEncodeDoesNotGrowPastTheLimitAndRetryKeepsOnlyItsBytes() {
        val buffer = PreviewByteBuffer(80_000)
        val chunk = ByteArray(20_000) { 7 }
        repeat(4) { buffer.write(chunk) }
        assertFalse(buffer.overflow)
        buffer.write(chunk)
        assertTrue(buffer.overflow)
        assertEquals(80_000, buffer.bytes.size)
        buffer.reset()
        buffer.write(byteArrayOf(9, 1, 2, 9), 1, 2)
        buffer.write(3)
        assertFalse(buffer.overflow)
        assertArrayEquals(byteArrayOf(1, 2, 3), buffer.bytes.copyOf(buffer.length))
    }
}
