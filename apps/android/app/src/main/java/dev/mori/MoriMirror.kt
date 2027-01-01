package dev.mori

import java.nio.ByteBuffer

/**
 * Loaded only by the Android projection service. The OS codecs and TLS stream
 * retain ownership of their byte arrays. Each receiver protects its own direct
 * buffer with a monitor, and JNI never stores a Java pointer or global reference.
 */
internal object MoriMirror {
    init { System.loadLibrary("mori_android") }

    const val QUEUE = 1
    const val TIMINGS = 2
    const val CADENCE = 3
    const val RECOVERY = 4
    const val RATE = 5
    const val POINTERS = 6

    fun storage(type: Int, a: Int = 0, b: Int = 0, c: Long = 0): ByteBuffer =
        ByteBuffer.allocateDirect(storageBytes(type)).also { initialize(it, type, a, b, c) }

    private external fun storageBytes(type: Int): Int
    private external fun initialize(state: ByteBuffer, type: Int, a: Int, b: Int, c: Long)
    external fun offer(state: ByteBuffer, kind: Int, pts: Long, length: Int, replace: Boolean, now: Long): Long
    external fun retired(state: ByteBuffer): Long
    external fun pop(state: ByteBuffer): Int
    external fun hasNewer(state: ByteBuffer, pts: Long): Boolean
    external fun stale(state: ByteBuffer, pts: Long, queued: Long, now: Long): Boolean
    external fun resync(state: ByteBuffer): Long
    external fun suspendCapture(state: ByteBuffer, now: Long): Long
    external fun close(state: ByteBuffer)
    external fun acquire(state: ByteBuffer, size: Int): Long
    external fun release(state: ByteBuffer, generation: Long, size: Int): Int
    external fun add(state: ByteBuffer, ms: Long)
    external fun clear(state: ByteBuffer)
    external fun read(state: ByteBuffer, percentile: Boolean): Long
    external fun frame(state: ByteBuffer, pts: Long, arrival: Long)
    external fun gap(state: ByteBuffer, metric: Int): Long
    external fun resetCadence(state: ByteBuffer)
    external fun resetStreak(state: ByteBuffer)
    external fun observe(state: ByteBuffer, age: Long, now: Long, suspended: Boolean): Boolean
    external fun feedback(state: ByteBuffer, latency: Int, fps: Double): Int
    external fun evaluate(state: ByteBuffer, auto: Boolean, writeMs: Long, dropped: Int, active: Int, nominal: Int): Int
    external fun clockOffset(sent: Long, received: Long, serverReceived: Long, serverSent: Long): Long
    external fun candidate(profile: Int, index: Int, width: Int, height: Int, alignX: Int, alignY: Int): Long
    external fun rate(profile: Int, width: Int, height: Int, captureRate: Int, encoderFps: Double, low: Int, high: Int): Long
    external fun pushPointer(state: ByteBuffer, movement: Boolean, pointerId: Long, generation: Int, sequence: Long): Int
    external fun popPointer(state: ByteBuffer): Int
    external fun closePointers(state: ByteBuffer)
    external fun mapAxis(value: Double, axis: Int, cross: Int, outAxis: Int, outCross: Int): Double
    external fun screenPixel(value: Double, extent: Int): Float
    external fun pcmTime(start: Long, position: Long, nanos: Long, size: Int, hardware: Boolean): Long
    external fun packHeader(header: ByteArray, audio: Boolean, kind: Int, time: Long, length: Int): Boolean
}

internal class VideoRateControl {
    private val state = MoriMirror.storage(MoriMirror.RATE)

    @Synchronized
    fun feedback(latency: Int, fps: Double): Int = MoriMirror.feedback(state, latency, fps)

    @Synchronized
    fun evaluate(auto: Boolean, writeMs: Long, dropped: Int, active: Int, nominal: Int): Int =
        MoriMirror.evaluate(state, auto, writeMs, dropped, active, nominal)
}
