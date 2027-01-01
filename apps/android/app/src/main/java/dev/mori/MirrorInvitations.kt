package dev.mori

/** Android confirmation can outlive the socket or the invitation behind it.
 * Caller holds the companion lock. Only the currently displayed offer lives here. */
internal class MirrorInvitations {
    internal data class Offer(val peer: String, val request: String, val notice: String, val until: Long) {
        fun matches(owner: String, nonce: String, desktop: String) =
            peer == owner && request == nonce && notice == desktop
    }

    private var current: Offer? = null

    fun open(peer: String, request: String, notice: String, now: Long): Boolean {
        if (peer.isEmpty() || request.isEmpty() == notice.isEmpty()) return false
        val id = request.ifEmpty { notice }
        if (id.length != 32 || !id.all { it in '0'..'9' || it in 'a'..'f' }) return false
        if (valid(peer,request,notice,now)) return false
        current = Offer(peer,request,notice,now+60_000L)
        return true
    }

    fun valid(peer: String, request: String, notice: String, now: Long) =
        current?.let { now < it.until && it.matches(peer,request,notice) } == true

    fun close(peer: String, request: String, notice: String): Boolean {
        if (current?.matches(peer,request,notice) != true) return false
        current = null
        return true
    }

    fun clear(): Offer? = current.also { current = null }

    companion object {
        fun declined(reason: String) = when (reason) {
            "declined" -> BridgeFailure("mirror_declined","电脑已拒绝本次投屏。")
            "expired" -> BridgeFailure("mirror_expired","投屏请求已过期，请重新发起。")
            else -> BridgeFailure("mirror_cancelled","电脑已取消本次投屏。")
        }
    }
}
