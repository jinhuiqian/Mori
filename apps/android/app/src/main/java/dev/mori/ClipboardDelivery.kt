package dev.mori

import java.util.UUID
import org.json.JSONObject

/** A permission update belongs to this authenticated session only.
 * The phone permits the feature; the desktop must still explicitly start it. */
internal data class LivePaste(
    val allowed:Boolean, val epoch:Long, val revision:Long=0, val active:Boolean=false
){
    fun accepts(value:Long)=allowed && active && epoch>0 && value==epoch
    fun change(value:Boolean)=copy(allowed=value,revision=revision+1,active=false)
    fun message():JSONObject=JSONObject().put("kind","paste_permission")
        .put("enabled",allowed).put("revision",revision)
    fun observe(frame:JSONObject):LivePaste{
        val next=frame.optLong("pasteEpoch",-1)
        if(frame.optLong("revision",-1)!=revision || next<=epoch)return this
        return copy(epoch=next,active=allowed&&frame.opt("active")==true)
    }
    companion object {
        fun negotiated(hello:JSONObject,allowed:Boolean):LivePaste?{
            if(hello.optInt("clipboardVersion")<2||hello.optInt("pasteControl")!=1)return null
            val epoch=hello.optLong("pasteEpoch",0)
            return LivePaste(allowed,epoch,active=allowed&&epoch>0&&hello.opt("pasteActive")==true)
        }
    }
}

/**
 * One receiver per authenticated channel. Android retains packet IDs and text.
 * The two replicas share the Rust clock, arbitration, retry and expiry rules.
 */
internal class ClipboardDelivery(localRank: Int) {
    data class Packet(val id: String, val text: String, val seq: Long, val at: Long, val born: Long,val epoch:Long=0)

    private companion object {
        const val LOCAL = 1
        const val LOCAL_CHANGED = 2
        const val RECEIVE = 3
        const val CURRENT = 4
        const val MARK_APPLIED = 5
        const val POLL = 6
        const val ACK = 7
        const val CLEAR = 8
        const val NEXT_DUE = 7 // Rust delivery state, elapsedRealtime milliseconds
        val idle: Pair<Packet?,String> = null to ""
    }

    private val state = LongArray(9).also {
        require(localRank in 0..1)
        it[0] = localRank.toLong()
    }
    private var id = ""
    private var pending: Packet? = null

    private fun event(kind: Int, argument: Long = 0, flags: Int = 0) =
        MoriSync.clipboardDelivery(state, kind, argument, flags).also { check(it >= 0) }

    private fun matches(incoming: String) = if (incoming == id) 1 else 0

    @Synchronized
    fun local(text: String, now: Long, wall: Long,epoch:Long=0): Packet {
        val packetId = UUID.randomUUID().toString()
        event(LOCAL, now)
        val packet = Packet(packetId, text, state[1], wall, now,epoch)
        id = packet.id
        pending = packet
        return packet
    }

    @Synchronized
    fun localChanged() {
        event(LOCAL_CHANGED)
        id = ""
        pending = null
    }

    @Synchronized
    fun receive(incoming: String, seq: Long): String = when (event(RECEIVE, seq, matches(incoming))) {
        1 -> "superseded"
        2 -> "applied"
        3 -> {
            id = incoming
            pending = null
            "apply"
        }
        else -> "invalid"
    }

    @Synchronized fun legacySequence() = state[1] + 1

    @Synchronized
    fun retryDelayMs(now: Long): Long? =
        if (pending == null) null else (state[NEXT_DUE] - now).coerceAtLeast(0L)

    @Synchronized fun current(incoming: String, seq: Long): Boolean =
        event(CURRENT, seq, matches(incoming)) == 1

    @Synchronized fun applied(incoming: String, seq: Long): Boolean =
        event(MARK_APPLIED, seq, matches(incoming)) == 1

    @Synchronized
    fun due(now: Long): Pair<Packet?, String> {
        val packet = pending ?: return idle
        return when (event(POLL, now)) {
            1 -> packet to ""
            2 -> {
                pending = null
                null to packet.text
            }
            else -> idle
        }
    }

    @Synchronized
    fun acknowledge(incoming: String, status: String): Boolean {
        val same = if (pending?.id == incoming) 1 else 0
        val reply = when (status) { "busy" -> 2; "applied" -> 4; else -> 0 }
        val accepted = event(ACK, flags=same or reply) == 1
        if (state[5] == 0L) pending = null
        return accepted
    }

    @Synchronized fun hasPending() = pending != null

    // Both peers start fresh clocks only after changing the permission
    // generation. An ordinary focus change still uses clear() below.
    @Synchronized fun resetScope(){
        state.fill(0L,1)
        pending=null
        id=""
    }
    @Synchronized fun clear() {
        event(CLEAR)
        pending = null
        id = ""
    }
}
