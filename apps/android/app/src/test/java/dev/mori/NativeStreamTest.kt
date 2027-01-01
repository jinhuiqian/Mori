package dev.mori

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NativeStreamTest {
    private val data=ByteArray(151_137){(it*37).toByte()}

    @Test fun boundedPreparationAndVerifiedPrefix(){
        val out=ByteArrayOutputStream()
        val (count,hash)=MoriStream.prepare(data.inputStream(),out,data.size.toLong()){}
        val expected=MessageDigest.getInstance("SHA-256").digest(data).joinToString(""){"%02X".format(it)}
        assertEquals(data.size.toLong(),count)
        assertArrayEquals(data,out.toByteArray())
        assertEquals(expected,hash)
        assertEquals(expected,hashPrefix(data.inputStream(),data.size.toLong()))
        assertEquals("E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855",hashPrefix(data.inputStream(),0))
        out.reset()
        assertThrows(BridgeFailure::class.java){MoriStream.prepare(data.inputStream(),out,123L){}}
        assertEquals(123,out.size())
    }

    @Test fun resumeConsumesOnlyNegotiatedBytes(){
        val flow=TransferFlow(70000L)
        assertTrue(flow.ready(JSONObject().put("ok",true).put("resume",1).put("offset",5000L)
            .put("prefixSha256","prefix")){"prefix"})
        val input=data.inputStream()
        val out=ByteArrayOutputStream()
        val shown=mutableListOf<Int>()
        MoriStream.copy(input,out,flow.remaining,flow=flow,progress={shown.add(it)})
        assertEquals(0L,flow.remaining)
        assertEquals(65000,out.size())
        assertEquals(data.size-65000,input.available())
        assertTrue(shown.isNotEmpty())
        flow.flushed()
        flow.receipt(JSONObject().put("ok",true).put("reason","file_saved").put("size",70000L).put("sha256","digest"),"digest")
    }

    @Test fun mediaProviderWithoutSkipAndCancelledRead(){
        val source=object:ByteArrayInputStream(data){
            override fun skip(n:Long)=0L
        }
        val out=ByteArrayOutputStream()
        MoriStream.copy(source,out,500L,offset=70000L)
        assertArrayEquals(data.copyOfRange(70000,70500),out.toByteArray())
        out.reset()
        var valid=true
        val interrupted=object:ByteArrayInputStream(data){
            override fun read(b:ByteArray,off:Int,len:Int):Int{
                valid=false
                return super.read(b,off,len)
            }
        }
        assertThrows(CancellationException::class.java){
            MoriStream.copy(interrupted,out,70000L){if(!valid)throw CancellationException()}
        }
        assertEquals(0,out.size())
        assertThrows(IOException::class.java){
            MoriStream.copy(object:InputStream(){
                override fun read()=0
                override fun read(b:ByteArray,off:Int,len:Int)=0
            },out,32)
        }
    }
}
