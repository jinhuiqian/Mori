package dev.mori

import java.io.IOException
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.*
import org.junit.Test

class NativeBackgroundTest {
    private fun sample(id:String)=PendingOtp(id,"fixture",id,10000,1000,"test-peer")

    @Test fun serviceRestoreRequiresCurrentOwnerPermissionAndOptIn(){
        fun plan(event:Int,allowed:Boolean=true,wanted:Boolean=true,active:Boolean=true)=
            MoriBackground.start(event,true,wanted,true,allowed,active)
        assertEquals(MoriBackground.RESUME,plan(MoriBackground.STICKY))
        assertEquals(0,plan(MoriBackground.STICKY,allowed=false))
        assertEquals(0,plan(MoriBackground.RESTORE,wanted=false))
        assertEquals(0,plan(MoriBackground.STOP,active=false))
        assertEquals(MoriBackground.DISABLE,plan(MoriBackground.STOP))
        assertEquals(MoriBackground.NOTICE,plan(MoriBackground.REFRESH))
    }

    @Test fun failedAttemptKeepsItsIdAndDoesNotStrandTheNextItem()=runBlocking{
        var now=1000L
        val attempts=mutableListOf<String>()
        val delays=mutableListOf<Long>()
        val worker=DeliveryWorker(this,{now},{true},{true},{item,valid->
            check(valid())
            attempts.add(item.id)
            if(attempts.size==1)throw IOException("interrupted")
            true
        },{}, {delays.add(it);now+=it})
        assertTrue(worker.add(sample("one")))
        assertTrue(worker.add(sample("two")))
        yield()
        assertEquals(listOf("one","one","two"),attempts)
        assertEquals(listOf(3000L),delays)
        assertFalse(worker.add(sample("one")))
    }

    @Test fun clearedOrReplacedWorkNeverRetries()=runBlocking{
        val ids=mutableListOf<String>()
        var peer=true
        val worker=DeliveryWorker(this,{1000L},{true},{peer},{item,valid->
            ids.add(item.id)
            peer=false
            assertFalse(valid())
            false
        },{}, {fail("stale attempt was retried")})
        worker.add(sample("old"))
        worker.clear()
        worker.add(sample("current"))
        yield()
        assertEquals(listOf("current"),ids)
        assertEquals(1L,MoriBackground.retry(60999,1000,true,true,true))
        assertEquals(0L,MoriBackground.retry(61000,1000,true,true,true))
        assertEquals(0L,MoriBackground.retry(1000,1000,false,true,true))
        assertEquals(0L,MoriBackground.retry(1000,1000,true,true,false))
    }
}
