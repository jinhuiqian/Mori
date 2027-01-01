package dev.mori

import android.content.Context
import android.content.Intent

/** Use the paired computer's credential fingerprint. Addresses and display
 * names can change, and neither is authority to inherit another PC's access. */
internal object ComputerAccess {
    const val CONTROL = "control"
    const val CLIPBOARD = "clipboard"
    const val LIBRARY = "library"
    const val MEDIA = "media"

    fun rootsKey(id: String) = "roots:$id"
    fun aliasKey(id: String, root: String) = "name:$id:$root"
    fun stillUsed(root: String, stores: Map<String, *>): Boolean =
        stores.any { (key, items) ->
            (key == "roots" || key.startsWith("roots:")) && items is Set<*> && root in items
        }
    fun legacyOwner(current: String, known: List<String>): String? =
        current.takeIf { fingerprint.matches(it) && known.singleOrNull() == it }

    private val fingerprint = Regex("[A-F0-9]{64}")
    private fun prefs(c: Context) = c.getSharedPreferences("computer_access", Context.MODE_PRIVATE)
    fun peer(c: Context): String = runCatching { transferPeer(c) }.getOrDefault("")

    fun granted(id: String, grants: Set<String>): Boolean =
        id.isNotEmpty() && id in grants && fingerprint.matches(id)

    fun allowed(c: Context, feature: String, id: String = peer(c)): Boolean =
        granted(id, prefs(c).getStringSet(feature, emptySet()).orEmpty())

    fun set(c: Context, feature: String, enabled: Boolean, id: String = peer(c)): Boolean =
        synchronized(Bridge) {
            if (!fingerprint.matches(id) || peer(c) != id) return@synchronized false
            val prefs = prefs(c)
            val current = prefs.getStringSet(feature, emptySet()).orEmpty()
            val next = if (enabled) current + id else current - id
            prefs.edit().putStringSet(feature, next).commit()
        }

    fun forgetAll(c: Context) {
        prefs(c).edit().clear().apply()
    }
}

/** A switch to a different computer, including switching away and back,
 * invalidates any outstanding consent or resume request. */
internal data class MirrorConsent(val peer: String, val selection: Long, val control: Boolean) {
    fun matches(current: String, generation: Long) =
        peer.isNotEmpty() && peer == current && selection > 0 && selection == generation

    fun current(c: Context) = matches(ComputerAccess.peer(c), Bridge.presentationGeneration.get())

    fun permitsInput(enabled: Boolean, service: Boolean, fullDisplay: Boolean, available: Boolean) =
        control && enabled && service && fullDisplay && available

    fun restrict(enabled: Boolean) = copy(control = control && enabled)

    fun attach(intent: Intent): Intent = intent
        .putExtra("mirrorPeer", peer)
        .putExtra("mirrorSelection", selection)
        .putExtra("mirrorControl", control)

    companion object {
        fun read(intent: Intent) = MirrorConsent(
            intent.getStringExtra("mirrorPeer").orEmpty(),
            intent.getLongExtra("mirrorSelection", -1),
            intent.getBooleanExtra("mirrorControl", false),
        )
    }
}
