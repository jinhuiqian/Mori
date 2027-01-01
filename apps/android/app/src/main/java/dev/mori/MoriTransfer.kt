package dev.mori

import java.io.IOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import org.json.JSONObject

/** The JNI boundary uses scalar decisions and public protocol tags. The
 * Android owner retains all pairing, URI, job, file and digest identities. */
internal object MoriTransfer {
    init { System.loadLibrary("mori_android") }

    const val PENDING = 1
    const val RETRYABLE = 2
    const val NEW_WIRE = 4
    const val RETRY_JOB = 1
    const val RETRY_LINK = 2
    const val CANCELLED = 3

    const val READY = 0
    const val PREFIX = 1
    const val RESTART = 2
    const val RESET_PART = 3
    const val WAIT = 4
    const val HASH_MISMATCH = -2
    const val OTHER_COMPUTER = -4
    const val QUIET = -5

    external fun step(state: LongArray, command: Int, first: Long, second: Long, flags: Int): Int
    external fun jobFlags(phase: String, awaiting: Boolean): Int
    external fun mayMark(current: String, next: String, sameOwner: Boolean, sameWire: Boolean, retiredPair: Boolean): Boolean
    external fun knownReceipt(peerKnown: Boolean, samePeer: Boolean, sameHash: Boolean): Int
    external fun batchFlags(visible: Boolean, current: Boolean, busy: Boolean, empty: Boolean): Int
    external fun backoff(attempts: Int): Long
    external fun select(jobs: LongArray, count: Int, networkAfter: Long, now: Long): Long
    external fun incomingTransient(code: String, networkIo: Boolean, diskFull: Boolean): Boolean
    private external fun outgoingFailure(code: String, io: Boolean, connection: Boolean): Int

    fun failure(error: Exception): Int = outgoingFailure(
        (error as? BridgeFailure)?.code.orEmpty(), error is IOException,
        error is ConnectException || error is NoRouteToHostException
    )
}

// Older desktops replied "file_saved" even for an unknown cancellation.
// Correct the local status only for an exact saved-file receipt.
internal fun OutgoingJob.savedBeforeCancellation(reply:JSONObject):Boolean = runCatching{
    TransferFlow(size).receipt(reply,hash)
}.isSuccess

/** One authenticated upload or download. Rust holds the protocol phase and
 * byte watermark. JNI copies only the six control words, never the payload. */
internal class TransferFlow(total: Long) {
    private val words = longArrayOf(total, 0, 0, 0, 0, 0)
    internal val control:LongArray get()=words
    init { require(total in 0..FileTransferService.MAX_SIZE) }

    val restart get() = words[5] and 1L != 0L
    val offset get() = words[2]
    val remaining get() = words[0] - words[3]

    private fun step(event: Int, first: Long = 0, second: Long = 0, yes: Boolean = false, matches: Boolean = false) =
        MoriTransfer.step(words, event, first, second, (if (yes) 1 else 0) or (if (matches) 2 else 0))

    /** Returning false requests exactly one new offer with restart=true. */
    fun ready(reply: JSONObject, digest: (Long) -> String): Boolean {
        val resume = reply.optInt("resume") == 1
        val start = if (resume) reply.optLong("offset", -1) else 0
        return when (step(1, start, yes = resume)) {
            MoriTransfer.READY -> true
            MoriTransfer.PREFIX -> when (step(2, yes = digest(offset) == reply.optString("prefixSha256"))) {
                MoriTransfer.READY -> true
                MoriTransfer.RESTART -> false
                else -> throw BridgeFailure("FILE_HASH", "续传数据校验失败，请重试。")
            }
            else -> throw BridgeFailure("FILE_FAILED", "任务记录不匹配，请重新发送")
        }
    }

    fun record(bytes: Int, nowMs: Long): Int? = when (val value = step(3, bytes.toLong(), nowMs)) {
        MoriTransfer.QUIET -> null
        in 0..100 -> value
        else -> throw BridgeFailure("FILE_CHANGED", "本机副本已变化，请重新选择文件。")
    }

    fun flushed() {
        if (step(4) != MoriTransfer.READY) throw BridgeFailure("FILE_CHANGED", "本机副本已变化，请重新选择文件。")
    }

    /** A receipt is valid either before the payload (idempotent duplicate)
     * or after the entire payload has been flushed. Never infer it at 100%. */
    fun receipt(reply: JSONObject, expectedHash: String) {
        val success = reply.optBoolean("ok") && reply.optString("reason") == "file_saved"
        val exact = reply.optString("sha256") == expectedHash
        if (step(5, reply.optLong("size", -1), yes = success, matches = exact) != MoriTransfer.READY) {
            throw BridgeFailure("FILE_RECEIPT", "电脑确认信息不匹配，请重试。")
        }
    }

    fun ambiguousLegacyFailure(error: Exception): Boolean =
        (error is IOException || (error as? BridgeFailure)?.code == "PC_CLOSED") && step(6) == 1

    /** A legacy sender or a stale local length requires clearing only the
     * known, unpublished MediaStore staging row before requesting data. */
    fun fetch(resumable: Boolean, length: Long): Boolean = when (step(7, length, yes = resumable)) {
        MoriTransfer.RESET_PART -> true
        MoriTransfer.READY -> false
        else -> throw BridgeFailure("FILE_STATE", "任务记录不匹配，请重新发送")
    }

    fun checkSpace(available: Long) {
        if (step(8, available) != 1) throw BridgeFailure("file_space", "手机空间不足，清理后重试")
    }

    /** Returning false means the peer rejected the prefix. Wait for its
     * next offer instead of mixing unrelated bytes into the local copy. */
    fun download(reply: JSONObject, expectedHash: String): Boolean {
        val reason = reply.optString("reason")
        val reset = reason == "file_prefix" || reason == "file_offset"
        if (!reset && !reply.optBoolean("ok")) {
            throw BridgeFailure(if (reason == "file_busy") "FILE_BUSY" else reason, reason)
        }
        val exact = reason == "file_download" && reply.optLong("size", -1) == words[0] &&
            reply.optString("sha256") == expectedHash
        return when (step(9, reply.optLong("offset", -1), yes = reset, matches = exact)) {
            MoriTransfer.READY -> true
            MoriTransfer.WAIT -> false
            else -> throw BridgeFailure("FILE_STATE", "任务记录不匹配，请重新发送")
        }
    }

    fun verified(matchingDigest: Boolean, currentPeer: Boolean): Boolean = when (
        step(10, yes = matchingDigest, matches = currentPeer)
    ) {
        MoriTransfer.READY -> true
        MoriTransfer.HASH_MISMATCH -> false
        MoriTransfer.OTHER_COMPUTER -> throw BridgeFailure("PAIR_CHANGED", "配对已变化")
        else -> throw BridgeFailure("FILE_STATE", "任务记录不匹配，请重新发送")
    }

    fun initialProgress(): Int = step(11).also { check(it in 0..100) }
}

/** Preserve old owner-less receipts, including deleted local copies. A
 * receipt known to belong to a different computer is not an acknowledgement. */
internal fun List<ReceivedFile>.receiptStatus(id: String, hash: String, peer: String): Int {
    val prior = firstOrNull { it.id == id } ?: return 0
    return MoriTransfer.knownReceipt(prior.peer.isNotEmpty(), prior.peer == peer, prior.hash == hash)
}

/** A committed receive wins a delayed cancel. A published journal entry
 * without a durable receipt still needs recovery before we can answer. */
internal enum class ReceiveCancel { CANCEL, SAVED, DEFER }

internal fun List<ReceivedFile>.resolveCancel(
    id:String, peer:String, digest:String?, pending:IncomingJob?, activeHash:String?, failedHash:String?
):ReceiveCancel {
    val saved=firstOrNull{it.id==id}
    if(saved!=null){
        if(digest!=null && saved.hash!=digest || saved.peer.isNotEmpty() && saved.peer!=peer)
            return ReceiveCancel.DEFER
        return ReceiveCancel.SAVED
    }
    if(pending!=null && (pending.published || pending.peer!=peer || pending.id!=id))
        return ReceiveCancel.DEFER
    val expected=digest?:activeHash?:pending?.hash?:failedHash
    if(pending!=null && pending.hash!=expected || activeHash!=null && activeHash!=expected ||
        failedHash!=null && failedHash!=expected)return ReceiveCancel.DEFER
    return ReceiveCancel.CANCEL
}

/** A watch can repeat the same cancellation before its receipt arrives.
 * Coalesce only identical attempts. Failures become eligible on the next
 * message and old PCs that echo success cannot trigger a tight TLS loop. */
internal class CancellationReceipts {
    private val sending = mutableSetOf<Pair<String,String>>()
    private val delivered = linkedMapOf<Pair<String,String>,Long>()
    @Synchronized fun begin(peer:String,id:String,now:Long):Boolean {
        val key=peer to id
        if(delivered[key]?.let { now-it in 0L until 60_000L } == true) return false
        return sending.add(key)
    }
    @Synchronized fun finish(peer:String,id:String,now:Long,success:Boolean) {
        val key=peer to id
        sending.remove(key)
        if(success) {
            delivered.remove(key)
            delivered[key]=now
            while(delivered.size>64)delivered.remove(delivered.keys.first())
        }
    }
}

internal fun acceptWaitingOffer(sameAttempt:Boolean, mayRepeat:Boolean, runningEpoch:Long,
                                 queuedEpoch:Long, currentEpoch:Long):Boolean =
    queuedEpoch == currentEpoch && (!sameAttempt || mayRepeat || runningEpoch != queuedEpoch)

/** The existing ID set remains intact for older builds. Only new cancellations
 * add an optional device scope in the same SharedPreferences transaction. */
internal class CancelledReceives {
    private val owners = mutableMapOf<String, Set<String>>()

    @Synchronized
    fun load(ids: Set<String>, lookup: (String) -> Set<String>?) {
        for (id in ids) owners.getOrPut(id) { lookup(id).orEmpty().toSet() }
    }

    @Synchronized
    fun add(id: String, peer: String): Set<String> {
        val old = owners[id]
        if (old != null && old.isEmpty()) return old // historical, unscoped
        val peers = old.orEmpty() + peer
        owners[id] = peers
        return peers
    }

    @Synchronized
    fun contains(id: String, peer: String): Boolean =
        owners[id]?.let { it.isEmpty() || peer in it } == true
}
