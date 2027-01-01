package dev.mori

import org.junit.Assert.*
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors

class PairConfigCacheTest {
    private fun pair(token: String) = PairConfig("192.168.2.1",32641,"A".repeat(64),token.repeat(64))
    @Test fun unchangedRecordDecryptsOnceEvenAcrossThreads() {
        val cache=PairConfigCache(); val pool=Executors.newFixedThreadPool(4)
        try {
            val results=(1..100).map { pool.submit<PairConfig>{cache.read("sealed-A"){pair("B")}} }.map{it.get()}
            assertEquals(1L,cache.decryptions)
            results.forEach{assertSame(results.first(),it)}
        } finally { pool.shutdownNow() }
    }
    @Test fun replacementAndCorruptionNeverReturnTheOldIdentity() {
        val cache=PairConfigCache()
        val old=cache.read("A"){pair("B")}
        val next=cache.read("C"){pair("D")}
        assertNotEquals(old.identity,next.identity)
        try { cache.read("corrupt"){throw IllegalArgumentException("bad ciphertext")};fail() } catch(_:IllegalArgumentException){}
        val count=cache.decryptions
        cache.read("C"){pair("D")}
        assertEquals(count+1,cache.decryptions)
    }
    @Test fun forgetDiscardsCachedMaterialAndIdentityIgnoresEndpoint() {
        val cache=PairConfigCache();val original=cache.read("A"){pair("B")}
        assertEquals(original.identity,original.copy(host="192.168.2.2").identity)
        cache.clear();val after=cache.read("A"){pair("B")}
        assertNotSame(original,after);assertEquals(2L,cache.decryptions)
    }
}
