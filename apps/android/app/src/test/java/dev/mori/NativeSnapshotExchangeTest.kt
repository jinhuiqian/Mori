package dev.mori

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NativeSnapshotExchangeTest {
    private class Session(history:Boolean,alive:()->Boolean={true}):
        SnapshotExchange<MutableList<JSONObject>>(history,alive){
        public override var failed=false
        var revision=1L
        var acked=0
        public override var coordinated=false
        override fun commitReply(state:MutableList<JSONObject>,expected:Long):Long? {
            if(expected!=revision)return null
            commit(state)
            return ++revision
        }
        var committed=0
        var failCommit=false
        val rows=mutableListOf<JSONObject>()
        val sent=mutableListOf<JSONObject>()
        override fun pending(since:Long)=if(since==revision)null else rows.toMutableList() to revision
        override fun header(state:MutableList<JSONObject>)=JSONObject().put("version",3)
        override fun open(header:JSONObject)=mutableListOf<JSONObject>()
        override fun count(state:MutableList<JSONObject>)=state.size
        override fun row(state:MutableList<JSONObject>,index:Int)=state[index]
        override fun append(state:MutableList<JSONObject>,item:JSONObject):Long{
            state.add(item)
            return item.optLong("charge",1)
        }
        override fun commit(state:MutableList<JSONObject>){
            check(!failCommit)
            committed++
        }
        override fun acknowledged(state:MutableList<JSONObject>){acked++}
        fun pumpNow()=pump{sent.add(it)}
        fun post(kind:String,id:String,index:Int=0,charge:Long=1){
            receive(JSONObject().put("kind",kind).put("id",id).put("index",index).put("count",index)
                .put("version",3).put("row",JSONObject().put("charge",charge))){sent.add(it)}
        }
        fun last()=sent.last().getString("kind")
    }

    @Test fun aPhoneEditDuringDesktopDownloadCannotBeOverwrittenOrFalselyConfirmed(){
        val s=Session(false)
        s.coordinated=true
        fun offer():String{
            s.pumpNow()
            val key=s.sent.last().getString("id")
            s.post("todo_next",key,0)
            s.post("todo_done",key)
            return key
        }
        fun reply(id:String,offer:String){
            s.receive(JSONObject().put("kind","todo_begin").put("id",id).put("count",0)
                .put("version",1).put("accepted",offer)){s.sent.add(it)}
        }
        val first=offer()
        reply("old",first)
        s.revision++
        s.post("todo_end","old")
        assertFalse(s.sent.last().getBoolean("applied"))
        assertEquals(0,s.committed)
        val second=offer()
        reply("stale",first)
        s.post("todo_end","stale")
        assertFalse(s.sent.last().getBoolean("applied"))
        reply("current",second)
        s.post("todo_end","current")
        assertTrue(s.sent.last().getBoolean("applied"))
        assertEquals(1,s.committed)
        val sent=s.sent.size
        s.pumpNow()
        assertEquals(sent,s.sent.size)
    }

    @Test fun bothDirectionsCanProgressWithoutLosingEditsDuringSend(){
        val s=Session(false)
        s.rows.add(JSONObject().put("name","旧快照"))
        s.pumpNow()
        val id=s.sent.last().getString("id")
        s.post("todo_begin","peer",1)
        s.post("todo_next",id,0)
        assertEquals("todo_row",s.last())
        s.post("todo_row","peer",0)
        s.post("todo_next",id,1)
        assertEquals("todo_end",s.last())
        s.post("todo_done","stale")
        assertEquals(0,s.acked)
        s.post("todo_end","peer")
        assertEquals("todo_done",s.last())
        assertEquals(1,s.committed)
        s.revision++
        s.post("todo_done",id)
        assertEquals(1,s.acked)
        s.pumpNow()
        assertEquals("todo_begin",s.last())
        assertNotEquals(id,s.sent.last().getString("id"))
    }

    @Test fun failedStreamUpdatesOnlyItsOwnStatusAndIgnoresRetiredReplies(){
        var status=CompanionStatus().ready(SNAPSHOT_VERSION,SNAPSHOT_VERSION)
        val todos=Session(false)
        var notices=0
        todos.onPaused={status=status.paused(false);notices++}
        todos.pumpNow()
        val id=todos.sent.last().getString("id")
        todos.post("todo_error","old")
        assertEquals(3,status.todoSync)
        todos.post("todo_error",id)
        todos.post("todo_error",id)
        assertEquals(1,notices)
        assertEquals(2,status.todoSync)
        assertTrue(status.connected)
        assertEquals(3,status.historySync)
        val fresh=status.ready(1,SNAPSHOT_VERSION)
        assertEquals(1,fresh.historySync)
        assertEquals(1,fresh.todoSync)
        assertTrue(fresh.connected)
        val broken=Session(true)
        broken.failed=true
        broken.onPaused={notices++}
        broken.pumpNow()
        broken.pumpNow()
        assertEquals(2,notices)
        assertEquals("history_error",broken.sent.single().getString("kind"))
        assertEquals("store",broken.sent.single().getString("id"))
        val peer=Session(false)
        peer.post("todo_error","store")
        assertTrue(peer.blocked)
    }
    @Test fun emptyHistoryRequiresEndAndNeverAcknowledgesEarly(){
        val s=Session(true)
        s.pumpNow()
        val id=s.sent.last().getString("id")
        s.post("history_done",id)
        assertTrue(s.blocked)
        assertEquals("history_error",s.last())
        assertEquals(0,s.acked)
        val retry=Session(true)
        retry.pumpNow()
        val key=retry.sent.last().getString("id")
        retry.post("history_next",key,0)
        assertEquals("history_end",retry.last())
        retry.post("history_done",key)
        retry.pumpNow()
        assertEquals(1,retry.acked)
        assertEquals(2,retry.sent.size)
    }

    @Test fun badOrderOrExcessiveCostNeverPublishesPartialData(){
        for(scenario in listOf("short","order","budget","disk","count")){
            val s=Session(true)
            s.post("history_begin","peer",if(scenario=="count")1001 else 1)
            if(scenario!="short")s.post("history_row","peer",if(scenario=="order")1 else 0,
                if(scenario=="budget")ClipboardHistoryState.BYTE_LIMIT+1 else 10)
            s.failCommit=scenario=="disk"
            s.post("history_end","peer")
            assertEquals(scenario,0,s.committed)
            assertEquals(scenario,"history_error",s.last())
        }
    }

    @Test fun oldConnectionCannotCommitOrAcknowledgeAfterSwitch(){
        var connected=true
        val s=Session(false){connected}
        s.post("todo_begin","peer",0)
        connected=false
        s.post("todo_end","peer")
        s.pumpNow()
        assertEquals(0,s.committed)
        assertEquals(1,s.sent.size)
        assertEquals("todo_next",s.last())
    }
}
