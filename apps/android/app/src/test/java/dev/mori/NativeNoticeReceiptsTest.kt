package dev.mori

import org.junit.Assert.*
import org.junit.Test

class NativeNoticeReceiptsTest {
    private val a="A".repeat(64)
    private val b="B".repeat(64)
    private val key="01".repeat(32)
    private fun next(peer:String,prior:String)=MoriNotices.receive(key,"windows",1000,1000,peer,true,prior)

    @Test fun receiptIsScopedAndLegacySuppressionStillApplies(){
        val first=checkNotNull(next(a,""))
        assertFalse(first.contains(a))
        assertEquals("duplicate",next(a,first))
        val second=checkNotNull(next(b,first))
        assertEquals(2,second.lines().size)
        assertEquals(setOf(key),MoriNotices.legacyIds(second))
        assertEquals("duplicate",next(b,second))
        assertEquals("duplicate",next(a,key))
    }

    @Test fun oldestReceiptIsEvictedWithoutLosingTheNewest(){
        val old=(0 until 128).joinToString("\n"){it.toString(16).padStart(64,'0')}
        val result=checkNotNull(next(a,old))
        val ids=MoriNotices.legacyIds(result)
        assertEquals(128,ids.size)
        assertFalse("0".repeat(64) in ids)
        assertTrue(key in ids)
        assertEquals("duplicate",next(a,result))
    }

    @Test fun invalidMessagesAndTapsDoNotBecomeReceipts(){
        assertNull(MoriNotices.receive(key,"other",1,1,a,true,""))
        assertNull(MoriNotices.receive(key,"question",1,300002,a,true,""))
        assertEquals("disabled",MoriNotices.receive(key,"complete",1,1,a,false,""))
        assertFalse(MoriNotices.restore(key,"complete",16001,1000,a))
        assertFalse(MoriNotices.restore(key,"complete",1000,1000,""))
        assertTrue(MoriNotices.restore(key,"windows",1000,500000,a))
    }
}
