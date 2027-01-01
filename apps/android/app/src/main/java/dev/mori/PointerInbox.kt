package dev.mori

import org.json.JSONObject

/** Rust chooses the slots and suppresses stale motion. Android schedules the
 * bounded dispatch batches, retaining the JSON object only until delivery. */
internal class PointerInbox(
    private val schedule: (() -> Unit) -> Unit,
    private val deliver: (JSONObject) -> Unit
) {
    private val state = MoriMirror.storage(MoriMirror.POINTERS)
    private val pending = arrayOfNulls<JSONObject>(64)

    @Volatile var coalesced = 0
        private set

    fun offer(command: JSONObject) {
        val launch = synchronized(this) {
            val move = command.optString("kind") == "pointer" && command.optString("phase") == "move"
            val result = MoriMirror.pushPointer(
                state, move, command.optLong("pointerId"), command.optInt("generation"), command.optLong("sequence")
            )
            if (result == -1) return
            if (result == -2) throw java.io.IOException("control_backlog")
            pending[result and 255] = command
            if (result and 512 != 0) coalesced++
            result and 256 != 0
        }
        if (launch) schedule { drain() }
    }

    private fun drain() {
        repeat(8) {
            val next = synchronized(this) {
                val index = MoriMirror.popPointer(state)
                if (index < 0) return
                checkNotNull(pending[index]).also { pending[index] = null }
            }
            deliver(next)
        }
        schedule { drain() }
    }

    @Synchronized fun close() {
        MoriMirror.closePointers(state)
        pending.fill(null)
    }
}
