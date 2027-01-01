package dev.mori

/** Native policy consumes scalar state only. The Android connection owner
 * retains its authenticated socket, keys, permission checks and UI strings. */
internal object MoriLink {
    init { System.loadLibrary("mori_android") }

    const val CHECK = 0
    const val TRACK = 1
    const val RELEASE = 2
    const val STOP = 3
    const val STALE = -1L
    const val STOPPED = -2L

    const val NO_CHANGE = 0
    const val PATH_LOST = 1
    const val PATH_REPLACED = 2
    const val OTHER_INTERFACE = 3

    external fun presence(bits:Int,ticket:Long,generation:Long):Int
    external fun service(event:Int,bits:Int,watchEpoch:Long,selectedEpoch:Long):Int
    external fun transition(state: Long, ticket: Long, event: Int): Long
    external fun canPublish(sameOwner: Boolean, expected: Long, current: Long): Boolean
    external fun nextDelay(current: Long): Long
    external fun manualRetry(paired: Boolean, active: Boolean, available: Boolean, last: Long, now: Long): Int
    external fun route(active: Boolean, paired: Boolean, changed: Boolean, newPath: Boolean, available: Boolean): Int
    external fun health(facts: Int, watchEpoch: Long, selectedEpoch: Long, error: Int): Int
    external fun notification(online: Boolean, clipboard: Boolean, pending: Int, locked: Boolean): Long
    external fun syncStatus(connected: Boolean, version: Int, blocked: Boolean): Int
}

internal fun PeerLink.canRequestPhone(selected:String,epoch:Long)=
    selected.isNotEmpty()&&peer==selected&&generation==epoch&&!connected&&error=="DEVICE_INACTIVE"

internal object LinkPresentation {
    fun selectedStatus(phase:String?):String=when(phase){
        "ready"->"已连接"
        "partial"->"正在恢复部分连接"
        "network"->"等待网络"
        "inactive"->"电脑未选中本机，点此切回"
        "attention"->"连接需要处理"
        "reconnecting"->"正在自动重连"
        else->"未连接"
    }

    private val phases = arrayOf("unpaired", "ready", "partial", "network", "inactive", "attention", "reconnecting")
    private val details = arrayOf(
        "选择电脑，完成首次连接。",
        "请让两端连接同一 Wi-Fi，或让电脑连接手机热点。",
        "电脑当前未选中本机。",
        "文件连接正常，剪贴板和投屏连接正在恢复。",
        "设备互通已连接，文件连接正在恢复。",
        "配对信息不匹配，请重新连接设备。",
        "配对信息暂时无法读取，请重新连接设备。",
        "请确认手机与电脑的系统时间正确。",
        "请更新电脑端 Mori 后重试。",
        "连接正常。",
        "当前已连接。开启后台连接后，离开 Mori 也能保持同步。",
        "正在寻找电脑，请保持两端在同一局域网。"
    )
    private val clipboardLabels = arrayOf("本机已关闭", "本机已开启", "等待恢复")
    private val noticeLabels = arrayOf("本机已关闭", "需要通知权限", "接收已就绪", "等待恢复")

    fun snapshot(
        peer: String, generation: Long, paired: Boolean, network: Boolean, watch: PeerLink,
        sync: Boolean, background: Boolean, clipboard: Boolean, notices: Boolean, permission: Boolean,
    ): Map<String, Any> {
        var facts = 0
        if (paired) facts = facts or 1
        if (network) facts = facts or 2
        if (peer == watch.peer) facts = facts or 4
        if (watch.connected) facts = facts or 8
        if (sync) facts = facts or 16
        if (background) facts = facts or 32
        if (clipboard) facts = facts or 64
        if (notices) facts = facts or 128
        if (permission) facts = facts or 256
        val error = when (watch.error) {
            "DEVICE_INACTIVE" -> 1
            "AUTH_REJECTED" -> 2
            "PAIR_READ" -> 3
            "CLOCK_SKEW" -> 4
            "VERSION_MISMATCH" -> 5
            else -> 0
        }
        val result = MoriLink.health(facts, watch.generation, generation, error)
        fun row(id: String, title: String, value: String) = mapOf("id" to id, "title" to title, "value" to value)
        return mapOf(
            "phase" to phases[result and 15],
            "detail" to details[(result ushr 4) and 15],
            "canRetry" to (result and 256 != 0),
            "services" to listOf(
                row("files", "文件收发", if (result and 512 != 0) "已连接" else "等待恢复"),
                row("clipboard", "剪贴板", clipboardLabels[(result ushr 10) and 3]),
                row("notices", "Codex 提醒", noticeLabels[(result ushr 12) and 3])
            )
        )
    }
}
