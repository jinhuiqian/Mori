package dev.mori

internal object MoriFolders{
    init { System.loadLibrary("mori_android") }

    const val ADD=1
    const val REMOVE=2
    const val MIGRATE=3
    private const val READ=1L
    private const val OWN=2L
    private const val OTHER=4L
    private const val UNASSIGNED=8L
    private const val LEGACY=16L
    private const val SELECTED=32L
    private const val VISIBLE=64L
    private const val TAKE=128L
    private const val RELEASE=256L
    private const val FORGET_STALE=512L
    private const val CLAIM_ALIAS=1024L

    private external fun plan(data:LongArray,used:Int,op:Int,unique:Boolean):Int

    class Change{
        val assigned=linkedSetOf<String>()
        val unassigned=linkedSetOf<String>()
        val aliases=linkedSetOf<String>()
        var take=false
        var release=false
        var forgetStale=false
    }

    fun visible(own:Set<String>,readable:Set<String>):List<String>{
        if(own.isEmpty())return emptyList()
        val data=LongArray(own.size)
        own.forEachIndexed{i,uri->data[i]=if(uri in readable)OWN or READ else OWN}
        check(plan(data,data.size,0,false)==data.size)
        return own.filterIndexed{i,_->data[i] and VISIBLE!=0L}.take(8)
    }

    fun change(op:Int,own:Set<String>,readable:Set<String>,other:Boolean=false,
               unassigned:Set<String> = emptySet(),legacy:Set<String> = emptySet(),
               selected:String?=null,unique:Boolean=false):Change{
        val names=linkedSetOf<String>().apply{
            addAll(own);addAll(unassigned);addAll(legacy)
            if(selected!=null)add(selected)
        }
        val words=LongArray(names.size)
        names.forEachIndexed{i,name->
            var flags=if(name in own)OWN else 0L
            if(name in readable)flags=flags or READ
            if(name in unassigned)flags=flags or UNASSIGNED
            if(name in legacy)flags=flags or LEGACY
            if(name==selected){
                flags=flags or SELECTED
                if(other)flags=flags or OTHER
            }
            words[i]=flags
        }
        val result=plan(words,words.size,op,unique)
        if(result == -2)throw BridgeFailure("FOLDER_LIMIT","最多共享 8 个文件夹。")
        check(result==words.size){"folder_changed"}
        val change=Change()
        names.forEachIndexed{i,name->
            val flags=words[i]
            if(flags and OWN!=0L)change.assigned.add(name)
            if(flags and UNASSIGNED!=0L)change.unassigned.add(name)
            if(flags and CLAIM_ALIAS!=0L)change.aliases.add(name)
            if(name==selected){
                change.take=flags and TAKE!=0L
                change.release=flags and RELEASE!=0L
                change.forgetStale=flags and FORGET_STALE!=0L
            }
        }
        return change
    }
}
