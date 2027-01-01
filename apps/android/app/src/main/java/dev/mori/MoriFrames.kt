package dev.mori

import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import org.json.JSONObject

/** One reader for the lifetime of a control socket, including its handshake.
 * Never used for sockets that also carry binary data after a JSON header. */
internal class MoriFrames(private val input:InputStream,private val short:Boolean=false) {
    companion object { init { System.loadLibrary("mori_android") } }

    private val buffer=ByteArray(8192)
    private var start=0
    private var end=0
    private external fun boundary(buffer:ByteArray,start:Int,end:Int,partial:Int,short:Boolean):Int

    fun next():JSONObject {
        var split:ByteArrayOutputStream?=null
        while(true){
            if(start==end){
                val read=input.read(buffer)
                if(read<0)throw EOFException()
                if(read !in 1..buffer.size)throw IOException("message_read")
                start=0
                end=read
            }
            val count=boundary(buffer,start,end,split?.size()?:0,short)
            if(count<0)throw IOException("message_limit")
            if(count==0){
                val chunks=split?:ByteArrayOutputStream(end-start).also{split=it}
                chunks.write(buffer,start,end-start)
                start=end
                continue
            }
            val offset=start
            start+=count
            val line=split?.let{
                it.write(buffer,offset,count-1)
                it.toString("UTF-8")
            }?:String(buffer,offset,count-1,Charsets.UTF_8)
            return JSONObject(line)
        }
    }
}
