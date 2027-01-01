package dev.mori

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

internal object MoriComputers {
    init { System.loadLibrary("mori_android") }
    const val PAIR=0
    const val LOCAL=1
    const val REMOTE=2
    private external fun plan(count:Int,previous:Int,target:Int,mode:Int):Int

    class Change(val rows:List<RememberedComputer>,val selected:RememberedComputer,
                 val switch:Boolean,val pending:Boolean)

    fun prepare(rows:List<RememberedComputer>,prior:RememberedComputer?,
                target:RememberedComputer,mode:Int):Change{
        require(rows.distinctBy{it.id}.size==rows.size)
        val current=when(prior?.id){
            null->-2
            target.id->-3
            else->rows.indexOfFirst{it.id==prior.id}
        }
        val index=rows.indexOfFirst{it.id==target.id}
        val flags=plan(rows.size,current,index,mode)
        if(flags == -2)throw BridgeFailure("DEVICE_MISSING","设备已不在列表中")
        if(flags == -1)throw BridgeFailure("DEVICE_LIMIT","最多记住八台电脑")
        require(flags>=0)
        val next=rows.toMutableList()
        if(flags and 1!=0)next.add(checkNotNull(prior))
        val known=rows.getOrNull(index)
        // An authenticated discovery may have refreshed the address since
        // the user opened the menu. Use the latest bound entry for selection.
        val row=if(mode!=PAIR)checkNotNull(known) else target.copy(
            name=target.name.trim().take(40).ifBlank{known?.name?:"已配对电脑"})
        if(index<0)next.add(row)else next[index]=row
        return Change(next,row,flags and 2!=0,flags and 4!=0)
    }

    // Reconnect the selected computer normally. Only a recent user tap
    // can additionally ask that computer to switch away from another phone.
    data class Takeover(val peer:String,val choice:Long,val tappedAt:Long) {
        fun current(id:String,epoch:Long,now:Long) =
            peer==id && choice==epoch && now>=tappedAt && now-tappedAt<30_000L
    }

    fun stillCurrent(choice:Long,activeChoice:Long,generation:Long,workspace:Long,
                     matchesPeer:Boolean,sessionCurrent:Boolean)=
        MoriLink.canPublish(matchesPeer&&sessionCurrent&&generation==workspace,choice,activeChoice)

    fun encode(items:List<RememberedComputer>):String{
        val a=JSONArray()
        items.forEach{a.put(JSONObject().put("id",it.id).put("name",it.name).put("uri",it.uri))}
        return a.toString()
    }

    // Stage encryption before changing the live workspace. One transaction
    // preserves the original preference keys for existing installations.
    fun stage(editor:SharedPreferences.Editor,change:Change,old:List<RememberedComputer>,
              preservePending:Boolean=false,seal:(String)->String):SharedPreferences.Editor{
        if(change.switch)editor.putString("pair",seal(change.selected.uri))
        if(change.rows!=old)editor.putString("devices",seal(encode(change.rows)))
        if(!preservePending){
            if(change.pending)editor.putString("selectPending",change.selected.id)
            else editor.remove("selectPending")
        }
        return editor
    }
}
