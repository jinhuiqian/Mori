package dev.mori

import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/** Android owns the stream handles and cancellation policy. Rust drives
 * bounded reads and writes without allocating one callback per chunk. */
@androidx.annotation.Keep
internal class MoriStream private constructor(
    private val input:InputStream,
    private val output:OutputStream?,
    private val guard:()->Unit,
    private val reading:()->Unit,
    private val writing:()->Unit,
    private val progress:(Int)->Unit,
){
    private val buffer=ByteArray(65536)
    private external fun pump(mode:Int,offset:Long,limit:Long,bytes:ByteArray,
                              state:LongArray?,digest:ByteArray?):Long

    // Called synchronously on this coroutine's thread by Rust. A blocked
    // read may outlive a device switch, so guard again before every write.
    private fun exchange(op:Int,n:Long):Long {
        guard()
        return when(op){
            0 -> {reading();input.read(buffer,0,n.toInt()).toLong()}
            1 -> {writing();checkNotNull(output).write(buffer,0,n.toInt());0L}
            2 -> input.skip(n)
            3 -> {progress(n.toInt());0L}
            else -> error("invalid stream operation")
        }
    }
    private fun run(mode:Int,offset:Long,size:Long,flow:TransferFlow?,hash:ByteArray?):Long {
        guard()
        val result=pump(mode,offset,size,buffer,flow?.control,hash)
        guard()
        when(result){
            -2L->throw EOFException("stream ended before the declared length")
            -3L->throw BridgeFailure("FILE_LARGE","单个文件最大 1 GB。")
            -4L->throw IOException("stream made no progress")
        }
        if(result<0)throw IOException("invalid stream state")
        return result
    }
    companion object {
        init { System.loadLibrary("mori_android") }
        private fun hex(data:ByteArray,upper:Boolean):String {
            val table=if(upper)"0123456789ABCDEF" else "0123456789abcdef"
            return buildString(64){
                for(b in data){append(table[(b.toInt() ushr 4) and 15]);append(table[b.toInt() and 15])}
            }
        }
        fun hash(input:InputStream,size:Long,upper:Boolean=true,guard:()->Unit={}):String {
            val result=ByteArray(32)
            MoriStream(input,null,guard,{},{},{}).run(1,0,size,null,result)
            return hex(result,upper)
        }
        fun prepare(input:InputStream,output:OutputStream,limit:Long,guard:()->Unit):Pair<Long,String> {
            val digest=ByteArray(32)
            val actual=MoriStream(input,output,guard,{},{},{}).run(2,0,limit,null,digest)
            return actual to hex(digest,true)
        }
        fun download(input:InputStream,output:OutputStream,size:Long,guard:()->Unit,progress:(Int)->Unit){
            MoriStream(input,output,guard,{},{},progress).run(3,0,size,null,null)
            output.flush()
        }
        fun copy(input:InputStream,output:OutputStream,size:Long,offset:Long=0,flow:TransferFlow?=null,
                 reading:()->Unit={},writing:()->Unit={},progress:(Int)->Unit={},guard:()->Unit={}){
            MoriStream(input,output,guard,reading,writing,progress).run(0,offset,size,flow,null)
            output.flush()
        }
    }
}
