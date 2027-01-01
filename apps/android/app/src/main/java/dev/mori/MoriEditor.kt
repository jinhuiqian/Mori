package dev.mori

import android.net.Uri
import java.io.File
import java.io.InputStream
import java.io.OutputStream

internal object MoriEditor {
    init { System.loadLibrary("mori_android") }
    const val IDLE=0
    const val PERMISSION=1
    const val READY=2
    const val CAMERA=3
    const val DOCUMENTS=4
    const val INSPECT=5
    const val PICK_FILES=1
    const val TAKE_PHOTO=2
    const val GRANTED=3
    const val RESUME=4
    const val PHOTO_RESULT=5
    const val FILE_RESULT=6
    const val LIMIT_MESSAGE="单个附件最多 16 MiB，合计最多 64 MiB。"
    const val OBSOLETE=-1
    const val WAIT=0
    const val CHANGE_DAY=1
    const val MISSING=2
    const val LOCATE=3
    const val EDIT=4
    const val ROUTINE=5
    external fun markup(text:String):IntArray?
    external fun fileName(text:String,graphemes:Int):IntArray?
    external fun previewTable(text:String):String?
    const val REMOVE_TASK=0
    const val REMOVE_WITH_FILES=1
    const val REMOVE_ATTACHMENT=2
    const val REMOVE_CLIPS=3
    const val CLEAR_CLIPS=4
    const val REMOVE_OCCURRENCE=5
    external fun deletion(peer:String,status:Int,kind:Int):String
    external fun schedule(text:String,selected:Int,today:Int,minute:Int,prior:String,dismiss:Int):String?
    external fun order(count:Int,from:Int,to:Int,visible:IntArray?=null):IntArray?
    private external fun destination(bits:Int):Int
    fun action(current:Boolean,editing:Boolean,day:Boolean,loaded:Boolean,exists:Boolean,widget:Boolean,routine:Boolean)=
        destination((if(current)1 else 0) or (if(editing)2 else 0) or (if(day)4 else 0) or
            (if(loaded)8 else 0) or (if(exists)16 else 0) or (if(widget)32 else 0) or (if(routine)64 else 0))
    private external fun next(stage:Int,event:Int,flags:Int):Int
    external fun room(count:Int,total:Long,available:Long):Long
    external fun page(shown:Int,matched:Int,changed:Int):Int
    fun transition(stage:Int,event:Int,current:Boolean,visible:Boolean,ok:Boolean)=
        next(stage,event,(if(current)1 else 0) or (if(visible)2 else 0) or (if(ok)4 else 0))

    fun stage(input:InputStream,output:OutputStream,count:Int,total:Long,available:Long,
              guard:()->Unit):Pair<Long,String>{
        val remaining=room(count,total,available)
        require(remaining>=0){LIMIT_MESSAGE}
        val result=try{
            MoriStream.prepare(input,output,remaining,guard)
        }catch(e:BridgeFailure){
            if(e.code=="FILE_LARGE")error(LIMIT_MESSAGE)
            throw e
        }
        return result.first to result.second.lowercase()
    }
}

internal class PendingAttachment(
    val stage:Int,
    val photo:File?=null,
    val uris:List<Uri> = emptyList()
)
