package dev.mori

import java.io.File
import java.io.IOException

/** The private files directory is always supplied by Android. No absolute
 * item path or external key is trusted as a journal destination. */
internal object MoriJournal {
    init { System.loadLibrary("mori_android") }

    private external fun exchange(base:String,incoming:Boolean,operation:Int,fields:String):String?
    private fun encode(vararg values:Any):String{
        require(values.none{it is String && '\u0000' in it})
        return values.joinToString("\u0000")
    }
    fun readOutgoing(base:File,id:String):OutgoingJob?{
        val row=exchange(base.absolutePath,false,0,id)?.split('\u0000')?:return null
        check(row.size==10)
        return OutgoingJob(row[0],row[1],row[2],row[3],row[4].toLong(),row[5],row[6],row[7],
            row[8].toLong(),row[9].toBooleanStrict())
    }
    fun write(base:File,row:OutgoingJob) {
        val fields=encode(row.id,row.wire,row.peer,row.name,row.size,row.hash,row.phase,row.error,row.updated,row.camera)
        if(exchange(base.absolutePath,false,1,fields)!="ok")throw IOException("Cannot commit outgoing transfer")
    }
    fun readIncoming(base:File,key:String):IncomingJob?{
        val row=exchange(base.absolutePath,true,0,key)?.split('\u0000')?:return null
        check(row.size==8)
        return IncomingJob(row[0],row[1],row[2],row[3].toLong(),row[4],row[5],row[6].toBooleanStrict(),row[7].toLong())
    }
    private fun IncomingJob.encodeRow()=encode(id,peer,name,size,hash,uri,published,at)
    fun write(base:File,row:IncomingJob){
        if(exchange(base.absolutePath,true,1,row.encodeRow())!="ok")throw IOException("Cannot commit incoming transfer")
    }
    fun retire(base:File,row:IncomingJob):Boolean=
        exchange(base.absolutePath,true,2,row.encodeRow())=="ok"
}
