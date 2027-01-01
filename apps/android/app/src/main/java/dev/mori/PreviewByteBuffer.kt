package dev.mori

import java.io.OutputStream

/** A single image encoder's scratch buffer. Bytes beyond the wire limit are discarded. */
internal class PreviewByteBuffer(private val limit: Int) : OutputStream() {
    var bytes = ByteArray(minOf(limit, 8192))
        private set
    var length = 0
        private set
    var overflow = false
        private set

    private fun reserve(additional: Int): Boolean {
        if (overflow || additional > limit - length) {
            overflow = true
            return false
        }
        val required = length + additional
        if (required > bytes.size) bytes = bytes.copyOf(minOf(limit, maxOf(required, bytes.size * 2)))
        return true
    }

    override fun write(value: Int) {
        if (reserve(1)) bytes[length++] = value.toByte()
    }

    override fun write(source: ByteArray, offset: Int, count: Int) {
        if (offset < 0 || count < 0 || offset > source.size - count) throw IndexOutOfBoundsException()
        if (!reserve(count)) return
        source.copyInto(bytes, length, offset, offset + count)
        length += count
    }

    fun reset() {
        length = 0
        overflow = false
    }
}
