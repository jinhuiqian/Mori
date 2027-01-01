package dev.mori

/** One short, single-finger gesture. Moving back inside the original
 * target does not turn an interrupted pan into a tap. */
internal class CameraTap(slop:Int) {
    private val radius = slop.coerceAtLeast(1).toFloat()
    private var held=false
    private var startX=0f
    private var startY=0f
    fun begin(x:Float,y:Float){startX=x; startY=y; held=true}
    fun cancel(){held=false}
    fun move(x:Float,y:Float) {
        val dx=x-startX
        val dy=y-startY
        if(dx*dx + dy*dy > radius*radius) cancel()
    }
    fun end(x:Float,y:Float):Boolean{
        move(x,y)
        return held.also {cancel()}
    }
}

/** Typed events only. The image, the peer ID and all permissions stay with
 * CameraX and the transfer service. The Native UI receives no private data. */
internal enum class CameraEvent(val id: Int) {
    NoPeer(1), Denied(2), Granted(3), PeerChanged(4), Starting(5), Unavailable(6),
    StorageFull(7), Shutter(8), Enqueued(9), Retained(10), RetryRequired(11),
    Switched(12), SaveFailed(13), CaptureFailed(14), NotReady(15),
    Delivered(16), Paused(17), Failed(18), Cancelled(19), Sending(20), Waiting(21), Removed(22), Unknown(23), OriginalGone(24);

    companion object {
        fun transfer(phase: String?) = when (phase) {
            "sent" -> Delivered
            "paused" -> Paused
            "failed" -> Failed
            "cancelled" -> Cancelled
            "sending" -> Sending
            "queued" -> Waiting
            "removed" -> Removed
            else -> Unknown
        }
    }
}

// Each shutter (or explicit retry) has its own observation lifetime. An old
// failed attempt must not retry a newer transfer or select another computer.
internal class CameraDelivery(
    val id: String,
    val peer: String,
    val generation: Long,
    val started: Boolean,
) {
    fun accepts(item: OutgoingJob?, selected: String, epoch: Long): Boolean =
        item != null && item.camera && item.peer == peer && item.id == id &&
            peer.isNotBlank() && peer == selected && generation == epoch

    fun event(item: OutgoingJob?): CameraEvent = when {
        !accepts(item, peer, generation) -> CameraEvent.Unknown
        !started && item?.phase == "queued" -> CameraEvent.Retained
        else -> CameraEvent.transfer(item?.phase)
    }

    fun canRetry(expected: OutgoingJob, current: OutgoingJob?, selected: String, epoch: Long): Boolean =
        accepts(current, selected, epoch) && current == expected &&
            (expected.phase == "failed" || !started && expected.phase == "queued")
}

internal fun PeerLink.cameraHint(target: String, revision: Long): String = when {
    target.isEmpty() || peer != target || generation != revision || connected || error.isBlank() -> ""
    error == "DEVICE_INACTIVE" -> "电脑未选中本机，照片将暂存"
    error == "WIFI_REQUIRED" -> "等待 Wi-Fi，照片将暂存"
    else -> "连接未就绪，照片将暂存"
}

internal object MoriCamera {
    init { System.loadLibrary("mori_android") }

    const val OPEN_APP = 1
    const val OPEN_PERMISSIONS = 2
    const val RETRY = 3

    external fun advance(state: Int, event: Int): Int
    external fun controls(state: Int, cameraReady: Boolean, currentPeer: Boolean): Int
    external fun label(state: Int, role: Int): String

    external fun layout(
        result: IntArray, width: Int, height: Int, headerHeight: Int,
        captionWidth: Int, captionHeight: Int, shutterWidth: Int, shutterHeight: Int, footerHeight: Int
    ): Boolean
}

@JvmInline
internal value class CameraPanel(val state: Int = 0) {
    fun apply(event: CameraEvent) = CameraPanel(MoriCamera.advance(state, event.id))
    fun buttons(cameraReady: Boolean, currentPeer: Boolean) =
        CameraButtons(MoriCamera.controls(state, cameraReady, currentPeer))

    val working get() = buttons(false, false).working
    val permissionDenied get() = buttons(false, false).permissionDenied
    val error get() = MoriCamera.label(state, 0)
    fun receipt(buttons: CameraButtons, destination: String): String {
        val message = MoriCamera.label(state, 1)
        return if (buttons.delivered) message + destination else message
    }
    fun retryTitle(buttons: CameraButtons): String =
        MoriCamera.label(state, 2 + buttons.action)
}

@JvmInline
internal value class CameraButtons(private val flags: Int) {
    val working get() = flags and 1 != 0
    val ready get() = flags and 2 != 0
    val delivered get() = flags and 4 != 0
    val permissionDenied get() = flags and 8 != 0
    val action get() = flags ushr 8
}
