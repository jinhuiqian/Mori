package dev.mori

import java.io.Closeable
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withTimeoutOrNull

internal object LinkTiming {
 const val FirstReplyMs=8000
 const val WatchIdleMs=35000
 const val CompanionIdleMs=20000
 const val HeartbeatMs=4000L
}

internal class ReconnectSession : Closeable {
    private var state = 0L
    private var connection: Closeable? = null

    private fun invalid(result: Long): Nothing {
        if (result == MoriLink.STOPPED) throw CancellationException("connection_replaced")
        throw java.io.IOException("network_changed")
    }

    @Synchronized fun ticket(): Long {
        check()
        return state
    }

    @Synchronized fun current(ticket: Long): Boolean =
        MoriLink.transition(state, ticket, MoriLink.CHECK) >= 0

    @Synchronized fun check(ticket: Long = -1L) {
        val result = MoriLink.transition(state, ticket, MoriLink.CHECK)
        if (result < 0) invalid(result)
    }

    @Synchronized fun <T : Closeable> track(value: T, ticket: Long = -1L): T {
        val next = MoriLink.transition(state, ticket, MoriLink.TRACK)
        if (next < 0) {
            runCatching { value.close() }
            invalid(next)
        }
        state = next
        connection = value
        return value
    }

    // A late finally belonging to an earlier route cannot close the replacement.
    @Synchronized fun release(ticket: Long = -1L) = retire(ticket, MoriLink.RELEASE)
    @Synchronized override fun close() = retire(-1L, MoriLink.STOP)

    private fun retire(ticket: Long, event: Int) {
        val next = MoriLink.transition(state, ticket, event)
        if (next < 0) return
        state = next
        val old = connection
        connection = null
        runCatching { old?.close() }
    }
}
internal class ReconnectBackoff {
    private var next = 1000L
    fun reset() { next = 1000 }
    fun take(): Long = next.also { next = MoriLink.nextDelay(next) }
}
// Authenticated arrival on one channel wakes the others without tearing down healthy channels.
internal object ReconnectWake {
 private val revision=MutableStateFlow(0L)
 fun snapshot()=revision.value
 fun signal(){revision.update{it+1}}
 suspend fun await(previous:Long,timeout:Long){withTimeoutOrNull(timeout){revision.first{it!=previous}}}
}
