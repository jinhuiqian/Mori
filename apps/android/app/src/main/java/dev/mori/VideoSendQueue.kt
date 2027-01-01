package dev.mori

import java.io.IOException
import java.nio.ByteBuffer

internal class VideoWirePacket(
    val kind: Int,
    val pts: Long,
    val bytes: ByteArray,
    val length: Int = bytes.size,
    internal var bufferGeneration: Long = -1,
) {
    val frame get() = kind == 3 || kind == 4
    var enqueuedUs = 0L
}

/**
 * Rust owns ordering, IDR boundaries, pressure limits and reusable slot choice.
 * The adapter keeps JVM arrays alive only while a slot or the writer owns them.
 * The last slot is reserved for lock / capture revocation.
 */
internal class VideoSendQueue(
    private val requestSync: () -> Unit,
    maxFrames: Int = 6,
    maxFrameBytes: Int = 1048576,
    maxWaitUs: Long = 65000,
    private val nowUs: () -> Long = { System.nanoTime() / 1000 },
) {
    private companion object {
        const val FENCE = 64
        const val DROP = 65
        const val CLOSED = 66
        const val BACKLOG = 67
        const val REQUEST_SYNC = 1 shl 8
        const val RETIRED = 1 shl 9
        const val RETIRED_FENCE = 1 shl 10
    }

    private val gate = Object()
    private val state = MoriMirror.storage(MoriMirror.QUEUE, maxFrames, maxFrameBytes, maxWaitUs)
    private val packets = arrayOfNulls<VideoWirePacket>(FENCE + 1)
    private val spares = arrayOfNulls<ByteArray>(4)

    @Volatile var dropped = 0
        private set
    @Volatile var highWater = 0
        private set

    fun copyFrame(kind: Int, pts: Long, source: ByteBuffer, length: Int): VideoWirePacket {
        require((kind == 3 || kind == 4) && length in 1..8 * 1024 * 1024 && length <= source.remaining())
        var array: ByteArray? = null
        val plan = synchronized(gate) {
            val value = MoriMirror.acquire(state, length)
            val slot = (value.toInt() and 7) - 1
            if (slot >= 0) {
                array = spares[slot]
                spares[slot] = null
            }
            value
        }
        val capacity = plan.toInt() ushr 3
        val packet = VideoWirePacket(kind, pts.coerceAtLeast(0), array ?: ByteArray(capacity), length, plan shr 32)
        try {
            source.get(packet.bytes, 0, length)
        } catch (error: Exception) {
            release(packet)
            throw error
        }
        return packet
    }

    fun release(p: VideoWirePacket) {
        if (p.bufferGeneration >= 0) synchronized(gate) { recycle(p) }
    }

    private fun recycle(p: VideoWirePacket) {
        val generation = p.bufferGeneration
        if (generation < 0) return
        p.bufferGeneration = -1
        val plan = MoriMirror.release(state, generation, p.bytes.size)
        if (plan == 0) return
        for (slot in spares.indices) {
            if (plan and (1 shl slot) != 0) spares[slot] = null
        }
        spares[(plan ushr 4) - 1] = p.bytes
    }

    private fun takeSlot(slot: Int): VideoWirePacket =
        checkNotNull(packets[slot]).also { packets[slot] = null }

    // The native decision may retire and then reuse the same slot. Release
    // old owners before publishing a new one. Never recycle an in-flight write.
    private fun apply(result: Long): Int {
        dropped = (result ushr 32).toInt()
        highWater = (result.toInt() ushr 16) and 255
        val flags = result.toInt()
        if (flags and RETIRED != 0) {
            var retired = MoriMirror.retired(state)
            while (retired != 0L) {
                recycle(takeSlot(java.lang.Long.numberOfTrailingZeros(retired)))
                retired = retired and (retired - 1)
            }
        }
        if (flags and RETIRED_FENCE != 0) packets[FENCE] = null
        if (flags and REQUEST_SYNC != 0) requestSync()
        return flags and 255
    }

    // Ownership transfers on entry, including a rejected frame.
    fun offer(p: VideoWirePacket, replace: Boolean = false): Boolean = synchronized(gate) {
        var queued = false
        try {
            val now = nowUs()
            when (val slot = apply(MoriMirror.offer(state, p.kind, p.pts, p.length, replace, now))) {
                DROP -> true
                CLOSED -> false
                BACKLOG -> throw IOException("video_control_backlog")
                else -> {
                    p.enqueuedUs = now
                    packets[slot] = p
                    queued = true
                    gate.notifyAll()
                    true
                }
            }
        } finally {
            if (!queued) recycle(p)
        }
    }

    fun shouldResync(p: VideoWirePacket): Boolean = synchronized(gate) {
        p.frame && MoriMirror.stale(state, p.pts, p.enqueuedUs, nowUs())
    }

    fun hasNewerFrame(pts: Long): Boolean = synchronized(gate) { MoriMirror.hasNewer(state, pts) }

    fun suspendCapture(reason: Int) {
        synchronized(gate) {
            require(reason in 1..2)
            val now = nowUs()
            val slot = apply(MoriMirror.suspendCapture(state, now))
            if (slot == CLOSED) return
            spares.fill(null)
            packets[slot] = VideoWirePacket(8, 0, byteArrayOf(reason.toByte())).also { it.enqueuedUs = now }
            gate.notifyAll()
        }
    }

    fun poll(): VideoWirePacket? = synchronized(gate) {
        val slot = MoriMirror.pop(state)
        if (slot < 0) null else takeSlot(slot)
    }

    fun take(): VideoWirePacket? = synchronized(gate) {
        var slot = MoriMirror.pop(state)
        while (slot == -1) {
            gate.wait()
            slot = MoriMirror.pop(state)
        }
        if (slot < 0) null else takeSlot(slot)
    }

    fun resync() {
        synchronized(gate) { apply(MoriMirror.resync(state)) }
    }

    fun close() {
        synchronized(gate) {
            MoriMirror.close(state)
            packets.fill(null)
            spares.fill(null)
            gate.notifyAll()
        }
    }
}

internal class VideoTimings(size: Int = 120) {
    private val state = MoriMirror.storage(MoriMirror.TIMINGS, size)
    @Synchronized fun add(ms: Long) = MoriMirror.add(state, ms)
    @Synchronized fun clear() = MoriMirror.clear(state)
    @Synchronized fun max(): Long = MoriMirror.read(state, false)
    @Synchronized fun p95(): Long = MoriMirror.read(state, true)
}

internal object VideoClock {
    fun offset(clientSent: Long, clientReceived: Long, serverReceived: Long, serverSent: Long): Long =
        MoriMirror.clockOffset(clientSent, clientReceived, serverReceived, serverSent)
}

internal class VideoCadence {
    private val state = MoriMirror.storage(MoriMirror.CADENCE)
    inner class Gap(private val metric: Int) {
        fun p95(): Long = synchronized(this@VideoCadence) { MoriMirror.gap(state, metric) }
    }
    val source = Gap(0)
    val output = Gap(1)
    val idleGaps get() = synchronized(this) { MoriMirror.gap(state, 2).toInt() }
    @Synchronized fun frame(ptsUs: Long, arrivalUs: Long) = MoriMirror.frame(state, ptsUs, arrivalUs)
    @Synchronized fun reset() = MoriMirror.resetCadence(state)
}

/** One flush per packet: avoid turning a 16-byte header into several TLS records. */
internal class VideoPacketWriter(output: java.io.OutputStream) {
 private val out = java.io.BufferedOutputStream(output, 65536)
 private val header = ByteArray(16)
 fun write(p: VideoWirePacket) {
  require(p.length in 0..p.bytes.size && MoriMirror.packHeader(header, false, p.kind, p.pts, p.length))
  out.write(header)
  out.write(p.bytes,0,p.length); out.flush()
 }
}

internal class EncoderBacklogRecovery {
    private val state = MoriMirror.storage(MoriMirror.RECOVERY)
    @Synchronized fun resetStreak() = MoriMirror.resetStreak(state)
    @Synchronized
    fun observe(ageMs: Long, nowMs: Long, suspended: Boolean): Boolean =
        MoriMirror.observe(state, ageMs, nowMs, suspended)
}
