package dev.mori

import java.io.IOException
import org.junit.Assert.*
import org.junit.Test

class NativePresenceTest {
    private val request="ab".repeat(16)
    private val retry="cd".repeat(16)

    @Test fun onlyTheCurrentAttemptCanChangeStatusOrConsumeRetry(){
        val watch=MoriPresence()
        fun poll(owner:Boolean=true,generation:Long=8)=watch.reply(owner,8,generation,false,true,true,
            retry,request,null,false,false)
        assertEquals(0,poll(owner=false))
        assertEquals(0,poll(generation=9))
        assertTrue(poll() and MoriPresence.WAKE!=0)
        assertEquals(0,poll() and MoriPresence.WAKE)
        val another=MoriPresence()
        val actions=another.reply(true,8,8,false,true,true,retry,request,null,false,false)
        assertTrue(actions and MoriPresence.SELECT!=0 && actions and MoriPresence.WAKE!=0)
    }

    @Test fun addressAndSelectionMustBelongToTheCorrectPeer(){
        val watch=MoriPresence()
        val inactive=watch.reply(true,1,1,true,true,false,"",request,null,false,false)
        assertTrue(inactive and MoriPresence.INACTIVE!=0)
        assertEquals(0,inactive and (MoriPresence.SAVE or MoriPresence.SELECT))
        val other=watch.reply(true,1,1,true,false,true,retry,request,null,false,true)
        assertEquals(MoriPresence.ONLINE or MoriPresence.SELECT or MoriPresence.SAVE,other)
        assertEquals(MoriPresence.ONLINE,watch.reply(true,1,1,false,false,true,retry,request,request,false,true))
        assertEquals(MoriPresence.ONLINE,watch.reply(true,1,1,false,true,true,"wrong","wrong",null,false,false))
        assertTrue(watch.reply(true,1,1,false,true,true,"","",null,true,false) and MoriPresence.SAVE!=0)
    }

    @Test fun controlReaderKeepsTheShortFrameLimitAcrossChunks(){
        val max="{}".padEnd(8191,' ')+"\n"
        val frames=MoriFrames(("{}\n"+max+" "+max).byteInputStream(),short=true)
        assertEquals(0,frames.next().length())
        assertEquals(0,frames.next().length())
        assertThrows(IOException::class.java){frames.next()}
    }
}
