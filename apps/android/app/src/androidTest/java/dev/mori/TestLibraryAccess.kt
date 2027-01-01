package dev.mori

import android.content.Context

/** Only called by instrumented tests with their paired gallery fixture. */
internal object TestLibraryAccess {
    fun enable(c: Context) {
        PhoneLibrary.setEnabled(c, true)
        if (PhoneLibrary.mediaStatus(c) != "未授权") PhoneLibrary.setMediaShared(c, true)
    }

    fun restore(c: Context, owner: String, enabled: Boolean, shared: Boolean) {
        if (owner.isEmpty() || owner != ComputerAccess.peer(c)) return
        check(ComputerAccess.set(c, ComputerAccess.MEDIA, shared, owner))
        check(ComputerAccess.set(c, ComputerAccess.LIBRARY, enabled, owner))
        PhoneLibrary.invalidate()
    }
}
