package dev.mori

import java.io.File
import java.io.IOException

internal object MoriOriginals {
    init { System.loadLibrary("mori_android") }
    private external fun files(base:String,op:Int,payload:String):String?

    fun retain(base:File,cache:File,source:File,id:String,name:String,size:Long){
        require('\u0000' !in name && '\u0000' !in id)
        val data=listOf(cache.absolutePath,source.absolutePath,id,name,size.toString()).joinToString("\u0000")
        if(files(base.absolutePath,1,data)!="ok")throw IOException("Cannot preserve original")
    }

    fun lookup(base:File,id:String,name:String):File?{
        if(name.isBlank()||'\u0000' in name||'\u0000' in id)return null
        if(files(base.absolutePath,2,"$id\u0000$name")!="ok")return null
        return File(File(File(base,"sent-originals"),id),name)
    }

    fun measure(base:File,rows:List<SentFile>,totals:StorageTotals,allowed:()->Boolean){
        val block=StringBuilder()
        var clearable=0L
        fun flush(){
            if(block.isEmpty())return
            check(allowed())
            val info=files(base.absolutePath,3,block.toString())?.split('\u0000')
                ?:throw IOException("Cannot measure originals")
            totals.add(0,info[0].toLong())
            clearable=Math.addExact(clearable,info[1].toLong())
            block.setLength(0)
        }
        for(row in rows){
            if(row.original.isBlank()||row.size<0)continue
            require('\u0000' !in row.id && '\u0000' !in row.original)
            if(block.length>=32*1024)flush()
            if(block.isNotEmpty())block.append('\u0000')
            block.append(row.id).append('\u0000').append(row.original).append('\u0000')
                .append(row.size).append('\u0000').append(if(row.preview==row.id+".jpg")'1' else '0')
        }
        flush()
        check(allowed())
        val total=files(base.absolutePath,5,"total")?.toLong()?:throw IOException("Cannot measure previews")
        check(clearable<=total)
        totals.add(2,total-clearable)
        totals.add(3,clearable)
    }

    fun clearPreview(base:File,row:SentFile):SentFile{
        if(row.preview!=row.id+".jpg"||row.original.isBlank()||row.size<=0)return row
        require('\u0000' !in row.id && '\u0000' !in row.original)
        val data=listOf(row.id,row.original,row.size.toString()).joinToString("\u0000")
        return when(files(base.absolutePath,4,data)){
            "cleared"->row.copy(preview="")
            "keep"->row
            else->throw IOException("Cannot clear preview")
        }
    }

    fun recover(base:File,rows:MutableList<SentFile>){
        val ids=rows.joinToString("\u0000",prefix="\u0000"){it.id}
        val data=files(base.absolutePath,0,ids)?:throw IOException("Cannot scan originals")
        if(data=="ok")return
        val fields=data.split('\u0000')
        check(fields[0]=="ok"&&(fields.size-1)%4==0)
        for(i in 1 until fields.size step 4){
            val name=fields[i+1]
            rows.add(SentFile(fields[i],name,fields[i+2].toLong(),fields[i+3].toLong(),
                original=name,phase="发送状态待确认"))
        }
    }
}
