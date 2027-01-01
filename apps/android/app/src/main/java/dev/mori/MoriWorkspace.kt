package dev.mori

/** Routes host operations by their documented ASCII names. The Android
 * handlers continue to validate device ownership and every OS permission. */
internal object MoriWorkspace {
    init { System.loadLibrary("mori_android") }
    const val UNSUPPORTED = 0
    const val PAIR_OPEN = 1
    const val PAIR_CLOSE = 2
    const val PAIR_RETRY = 3
    const val PAIR_CANCEL = 4
    const val PAIR_CHOOSE = 5
    const val PAIR_PROBE = 6
    const val PAIR_CONFIRM = 7
    const val PAIR_UNKNOWN = 8
    const val SETUP_CLOSE = 9
    const val DIAGNOSTICS_CLOSE = 10
    const val TODO = 11
    const val CONNECTION_RETRY = 12
    const val MIRROR_START = 13
    const val MIRROR_STOP = 14
    const val LIBRARY_REQUEST = 15
    const val LIBRARY = 16
    const val SETUP = 17
    const val UPDATES = 18
    const val DIAGNOSTICS = 19
    const val STORAGE_REFRESH = 20
    const val STORAGE_CLEAR = 21
    const val SHARE_DISMISS = 22
    const val BATCH_CANCEL = 23
    const val FILE_PREVIEW = 24
    const val TRANSFER_PREVIEW = 25
    const val SETTINGS = 26
    const val PERMISSIONS = 27
    const val CAMERA = 28
    const val PICK = 29
    const val HISTORY_QUERY = 30
    const val HISTORY_GET = 31
    const val HISTORY_COPY = 32
    const val HISTORY_DELETE = 33
    const val HISTORY_CLEAR = 34
    const val HISTORY_SETTINGS = 35
    const val HISTORY_OPEN_URL = 36
    const val HISTORY_UNKNOWN = 37
    const val MESSAGES_CLEAR = 38
    const val MESSAGES_REMOVE = 39
    const val MESSAGES_COPY = 40
    const val SELECT = 41
    const val INCOMING_CANCEL = 42
    const val INCOMING_RETRY = 43
    const val FILE_DELETE = 44
    const val FILE_SHARE = 45
    const val TRANSFER_OPEN = 46
    const val TRANSFER_SHARE = 47
    const val TRANSFER_REMOVE = 48
    const val TRANSFER_RETRY = 49
    const val FILE_OPEN = 50

    private val pages = arrayOf("todo", "clipboard", "library", "setup", "updates", "diagnostics", "messages", "settings", "files")

    external fun route(method: String, versionOne: Boolean, idLength: Int): Int
    external fun event(state: LongArray, action: Int, first: Long, second: Long, flag: Boolean): Long
    external fun current(sameDevice: Boolean, expected: Long, active: Long): Boolean
    external fun sameRequest(sequence: Long, route: Long, current: Long, currentRoute: Long): Boolean
    external fun routeState(flags: Int, expected: Long, active: Long): Int
    external fun snapshot(flags: Int, visibility: Long, active: Long): Int
    external fun fileRoute(flags: Int): Int
    external fun homeRoute(location: Int, op: Int, target: Int): Int
    external fun homeFrame(location: Int, flags: Int, width: Double, height: Double, label: Double): Long
    external fun homeMotion(from: Int, to: Int, restricted: Boolean): Int
    external fun homeEase(spring: Boolean, value: Double): Double
    external fun homeCurrent(flags: Int, expected: Long, actual: Long): Boolean
    external fun page(flags: Int): Int

    fun pageName(flags: Int): String = pages[page(flags)]
}

/**
 * Notification scope only restricts a destination. It never switches devices
 * or supplies an identifier to a file command. Older intents have no owner.
 */
internal class PendingFilesRoute(private val peer: String?) {
    private var discarded = false

    @Synchronized
    fun ready(selected: String, current: String, restored: Boolean, locked: Boolean): Boolean {
        val matches = peer == null || (peer.isNotEmpty() && peer == selected && peer == current)
        var flags = if (restored) 1 else 0
        if (!locked) flags = flags or 2
        if (matches) flags = flags or 4
        if (discarded) flags = flags or 8
        val state = MoriWorkspace.fileRoute(flags)
        if (state == 2) discarded = true
        return state == 1
    }
}

/** One event stream per activity. Old listeners, prior visibility lifetimes
 * and stale device snapshots cannot consume a new stream's next event. */
internal class WorkspaceEvents {
    private val state = LongArray(5)
    val navigation get() = synchronized(this) { state[1] }
    val visibility get() = synchronized(this) { state[2] }
    val foreground get() = synchronized(this) { state[3] and 1L != 0L }
    val listener get() = synchronized(this) { state[4] }

    @Synchronized
    private fun update(action: Int, first: Long = 0L, second: Long = 0L, flag: Boolean = false): Long =
        MoriWorkspace.event(state,action,first,second,flag).also { check(it >= 0) }

    fun restore(sequence: Long) { update(1,sequence) }
    fun navigate(): Long = update(2)
    fun resume() { update(3) }
    fun stop(emitPrivacy: Boolean): Long = update(4,flag=emitPrivacy)
    fun changeListener() { update(5) }
    fun refresh() { update(6) }
    fun publish(epoch: Long, target: Long, changed: Boolean): Long = update(7,epoch,target,changed)
}
