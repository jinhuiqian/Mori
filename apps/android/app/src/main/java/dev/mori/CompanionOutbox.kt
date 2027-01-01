package dev.mori

import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import org.json.JSONObject

/** The shared Rust queue owns order, byte budgets, coalescing and fairness.
 * Android retains each payload and computes matching IDs for cancellation. */
internal class CompanionOutbox(private val overflow: () -> Unit) {
    // Freeze exactly the UTF-8 bytes charged to the Rust queue. A sender
    // needs only these bytes plus the metadata checked at dispatch time.
    internal class Frame(
        private val bytes:ByteArray,
        val requestId:String?,
        val clipboard:Boolean,
        val pasteEpoch:Long?
    ){
        fun writeTo(output:java.io.OutputStream){
            output.write(bytes)
            output.flush()
        }
    }
    private val packets = arrayOfNulls<Frame>(69)
    private val state = LongArray(73)
    private val wake = Semaphore(0)

    private fun kind(value: String): Int = when (value) {
        "clipboard_ack", "paste_permission", "codex_ack", "library_invalidated" -> 1
        "library_request" -> 2
        "library_cancel" -> 3
        "codex_notice" -> 4
        "clipboard" -> 5
        "library_changed" -> 6
        "ping" -> 7
        "pong" -> 8
        "library_watch" -> 9
        else -> 0
    }

    private fun cancellationMask(id: String): Long {
        var mask = 0L
        for (i in 0 until 64) {
            val queued = packets[i] ?: continue
            if (queued.requestId == id) {
                mask = mask or (1L shl i)
            }
        }
        return mask
    }

    fun offer(value: JSONObject): Boolean {
        val kind = kind(value.optString("kind"))
        val id=if(kind==2 || kind==3)value.optString("id") else null
        val epoch=if(kind==5 && value.has("pasteEpoch"))value.optLong("pasteEpoch",-1) else null
        val encoded=(checkNotNull(value.toString())+"\n").toByteArray(Charsets.UTF_8)
        val size=encoded.size-1 // the wire delimiter is outside the payload budget
        synchronized(this) {
            if (state[0] < 0) return false
            var mask = if (kind == 3) cancellationMask(checkNotNull(id)) else 0L
            when (val slot = MoriSync.companionOutbox(state, 1, kind, size, mask)) {
                in packets.indices -> {
                    packets[slot] = Frame(encoded,if(kind==2)id else null,kind==5,epoch)
                    if (wake.availablePermits() == 0) wake.release()
                    return true
                }
                69 -> {
                    while (mask != 0L) {
                        packets[java.lang.Long.numberOfTrailingZeros(mask)] = null
                        mask = mask and (mask - 1L)
                    }
                    return true
                }
                -3 -> return false
            }
        }
        // The callback may tear down the channel. Do not hold the queue lock.
        overflow()
        return false
    }

    @Synchronized fun removeClipboard() {
        if (MoriSync.companionOutbox(state, 3, 0, 0, 0) == 64) packets[64] = null
    }

    @Synchronized private fun take(): Frame? {
        if (state[0] <= 0) return null
        val slot = MoriSync.companionOutbox(state, 2, 0, 0, 0)
        check(slot in packets.indices)
        return checkNotNull(packets[slot]).also { packets[slot] = null }
    }

    fun pollFrame(timeoutMs: Long): Frame? {
        take()?.let { return it }
        if (!wake.tryAcquire(timeoutMs, TimeUnit.MILLISECONDS)) return null
        return take()
    }

    @Synchronized fun close() {
        if (MoriSync.companionOutbox(state, 5, 0, 0, 0) == 0) {
            packets.fill(null)
            wake.release()
        }
    }

    @Synchronized fun size() = state[0].toInt().coerceAtLeast(0)
}
