package dev.mori

/** Live status only. These captions are safe for lock-screen notifications
 * and never carry a provider filename, device address, or a raw exception. */
enum class SendingStep(val caption:String,val rowLabel:String){
    Cancelling("正在取消发送…","正在取消"),
    Checking("正在校验本机文件","正在校验"),
    Connecting("正在连接电脑","正在连接"),
    Resuming("正在核对续传位置","核对续传位置"),
    Disconnected("等待连接 · 恢复后自动续传","等待连接"),
    ComputerBusy("电脑正忙 · 稍后自动重试","电脑正忙"),
    Inactive("等待电脑切换到这台手机","等待电脑切换"),
    Retry("传输中断 · 稍后自动重试","等待重试")
}

internal fun retryStep(code:String?,network:Boolean)=when(code){
    "FILE_BUSY"->SendingStep.ComputerBusy
    "DEVICE_INACTIVE"->SendingStep.Inactive
    "FILE_NETWORK","PC_CLOSED"->SendingStep.Disconnected
    else->if(network)SendingStep.Disconnected else SendingStep.Retry
}

private val presentationNames = arrayOf(
    "unconfirmed", "queued", "transferring", "awaitingReceipt",
    "saved", "interrupted", "cancelled", "failed"
)

/** A full progress bar is not a save receipt, and live progress belongs to one task. */
internal fun outgoingPresentationState(phase: String, id: String, active: FileTransferState): String {
    val value = MoriTransfer.jobFlags(phase, active.waitingForReceipt(id))
    return presentationNames[value ushr 8]
}

/** Percent and sample time are footer-only changes. Keep identity, terminal
 * events and the awaiting-receipt transition visible to the list. */
internal fun FileTransferState.listState():FileTransferState =
    if (busy) copy(progress=0, eventId=0) else this

/** The active batch belongs to the computer selected when it started. */
internal data class OutgoingBatch(val peer: String = "", val id: String = "") {
    fun acceptsPhoto(selected: String, busy: Boolean): Boolean =
        selected.isNotEmpty() && (!busy || (peer == selected && id.isNotEmpty()))

    fun canCancel(selected: String, expected: String, busy: Boolean): Boolean =
        (MoriTransfer.batchFlags(peer.isNotEmpty() && selected == peer, id.isNotEmpty() && expected == id, busy, false) and 4) != 0

    fun presentation(selected: String, state: FileTransferState): Map<String, Any> {
        val flags = if (peer.isEmpty() && !state.busy) 0 else MoriTransfer.batchFlags(
            peer.isNotEmpty() && selected == peer, false, state.busy,
            state == FileTransferState(eventId = state.eventId)
        )
        val visible = flags and 1 != 0
        val active = flags and 2 != 0
        val message = when {
            flags and 8 != 0 -> state.message
            flags and 16 != 0 -> "正在准备传输…"
            else -> ""
        }
        return mapOf(
            "busy" to state.busy,
            "batchId" to if (active) id else "",
            "transferId" to if (active) state.transferId else "",
            "fileName" to if (visible) state.fileName else "",
            "message" to message,
            "progress" to if (visible) state.progress.coerceIn(0, 100) else 0,
        )
    }
}
