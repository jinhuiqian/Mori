package dev.mori

import java.io.BufferedOutputStream
import java.io.OutputStream

/** A complete 10 ms PCM packet is flushed together. Rust validates and packs
 * its wire header. A short AudioRecord read does not allocate a partial copy. */
internal class AudioPacketWriter(output: OutputStream) {
    private val out = BufferedOutputStream(output, 8192)
    private val header = ByteArray(16)
    fun write(kind: Int, time: Long, data: ByteArray, length: Int = data.size) {
        require(length in 1..data.size && MoriMirror.packHeader(header, true, kind, time, length))
        out.write(header)
        out.write(data, 0, length)
        out.flush()
    }
}
