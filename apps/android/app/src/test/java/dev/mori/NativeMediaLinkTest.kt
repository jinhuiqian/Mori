package dev.mori

import java.io.ByteArrayInputStream
import java.io.EOFException
import java.io.IOException
import org.junit.Assert.*
import org.junit.Test

class NativeMediaLinkTest {
    @Test fun resizeRetriesAndCompatiblePreview(){
        val first=MoriMedia.preview(8000,1500,900,0,false)
        assertEquals(listOf(640,120,88),listOf(first.width,first.height,first.quality))
        assertEquals(80,MoriMedia.preview(640,120,640,1,false).quality)
        assertEquals(72,MoriMedia.preview(640,120,640,2,false).quality)
        val next=MoriMedia.preview(120,640,640,3,false)
        assertEquals(listOf(96,512,88),listOf(next.width,next.height,next.quality))
        assertEquals(1,MoriMedia.preview(1,8000,320,0,false).width)
        assertEquals(95,MoriMedia.preview(95,83,320,0,false).width)
        assertTrue(runCatching{MoriMedia.preview(160,40,320,3,false)}.isFailure)
        assertEquals(listOf(88,72,52,32),(0..3).map{
            val full=MoriMedia.preview(1024,981,320,it,true)
            assertEquals(1024,full.width)
            full.quality
        })
        assertTrue(runCatching{MoriMedia.preview(1024,981,320,4,true)}.isFailure)
    }

    @Test fun handshakeAndControlsShareReadsAndKeepSplitUnicode(){
        val hello="{\"kind\":\"ready\"}\n"
        val prefix="{\"text\":\""
        val value="x".repeat(8191-hello.length-prefix.length)+"中📷"
        val frames=MoriFrames((hello+prefix+value+"\"}\r\n{\"kind\":\"ack\"}\n").byteInputStream())
        assertEquals("ready",frames.next().getString("kind"))
        assertEquals(value,frames.next().getString("text"))
        assertEquals("ack",frames.next().getString("kind"))
        assertTrue(runCatching{frames.next()}.exceptionOrNull() is EOFException)
    }

    @Test fun packetBudgetIncludesNewlineAndEndsAtFirstDelimiter(){
        val max="{}".padEnd(131071,' ')+"\n"
        val input=ByteArrayInputStream((max+"{}\n").toByteArray())
        val frames=MoriFrames(input)
        assertEquals(0,frames.next().length())
        assertEquals(0,frames.next().length())
        val error=runCatching{MoriFrames((" "+max).byteInputStream()).next()}.exceptionOrNull()
        assertTrue(error is IOException && error.message=="message_limit")
        assertTrue(runCatching{MoriFrames("{}".byteInputStream()).next()}.exceptionOrNull() is EOFException)
    }
}
