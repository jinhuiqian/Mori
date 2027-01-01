package dev.mori

import java.io.File
import java.io.IOException
import java.util.UUID

internal fun canRetryOutgoing(phase: String, hasCopy: Boolean, inUse: Boolean): Boolean =
    hasCopy && !inUse && (MoriTransfer.jobFlags(phase, false) and MoriTransfer.RETRYABLE) != 0

internal fun OutgoingJob.canBegin(current: OutgoingJob?): Boolean =
    current == this && (MoriTransfer.jobFlags(phase, false) and MoriTransfer.PENDING) != 0


/** Scoped to one upload, including the one permitted restart after a
 * mismatched prefix. No raw bytes or open file handles survive the attempt. */
internal class VerifiedSend private constructor(
    private val source:File, private val job:OutgoingJob, private val modified:Long
){
    fun requireUnchanged(){
        if(!source.isFile||source.length()!=job.size||source.lastModified()!=modified)
            throw changed()
    }

    fun prefix(bytes:Long,guard:()->Unit):String{
        guard()
        requireUnchanged()
        if(bytes !in 0L..job.size)throw changed()
        val digest=if(bytes==job.size)job.hash else hashFile(source,bytes,guard)
        guard()
        requireUnchanged()
        return digest
    }

    companion object{
        private fun changed()=BridgeFailure("FILE_CHANGED","本机副本已变化，请重新选择文件。")
        fun check(source:File,job:OutgoingJob,guard:()->Unit):VerifiedSend{
            guard()
            val verified=VerifiedSend(source,job,source.lastModified())
            verified.requireUnchanged()
            val digest=try{hashFile(source,job.size,guard)}catch(_:IOException){throw changed()}
            guard()
            verified.requireUnchanged()
            if(digest!=job.hash)throw changed()
            return verified
        }
    }
}

/** Capture the intended recipient and source before the potentially long file read. */
internal class OutgoingRetry(
    val original: SentFile,
    private val file: File,
    private val peer: String,
    private val previous: OutgoingJob?,
) {
    private val length = file.length()
    private val modified = file.lastModified()

    private fun unchanged() = file.isFile && file.length() == length && file.lastModified() == modified

    fun verify(guard: () -> Unit = {}): OutgoingJob {
        guard()
        if (previous != null && previous.peer != peer) {
            throw BridgeFailure("PAIR_CHANGED", "请先切换到这项任务所属的电脑。")
        }
        if (previous != null && (previous.id != original.id ||
                !canRetryOutgoing(previous.phase, true, false))) {
            throw BridgeFailure("FILE_BUSY", "发送状态已变化，请查看最新记录。")
        }
        if (!unchanged() || length != original.size || (previous != null && length != previous.size)) {
            throw changed()
        }
        val hash = try {
            hashFile(file, length, guard)
        } catch (_: IOException) {
            throw changed()
        }
        guard()
        if (!unchanged() || (previous != null && previous.hash != hash)) throw changed()
        // Failure and reconnection resume the existing transfer. Cancellation
        // retired its wire ID, so an explicit retry starts a fresh transfer.
        val wire = if (previous == null || (MoriTransfer.jobFlags(previous.phase, false) and MoriTransfer.NEW_WIRE) != 0) {
            UUID.randomUUID().toString().replace("-", "")
        } else previous.wire
        return OutgoingJob(original.id, wire, peer, previous?.name ?: original.name, length, hash,
            camera = previous?.camera == true)
    }

    fun validateCommit(
        target: String, current: OutgoingJob?, retained: SentFile?, active: Boolean,
    ) {
        if (target != peer) throw BridgeFailure("PAIR_CHANGED", "电脑已切换，请重新选择。")
        if (active || current != previous) {
            throw BridgeFailure("FILE_BUSY", "发送状态已变化，请查看最新记录。")
        }
        if (retained == null || retained.id != original.id || retained.original != original.original ||
            retained.size != original.size || !unchanged()) throw changed()
    }

    private fun changed() = BridgeFailure("FILE_CHANGED", "本机副本已变化，请重新选择文件。")
}
