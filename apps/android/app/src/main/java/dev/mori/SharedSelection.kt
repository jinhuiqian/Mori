package dev.mori

import android.content.ClipData
import android.content.Intent
import android.net.Uri
import androidx.core.content.IntentCompat

internal const val SHARE_LIMIT = 50
internal const val SHARE_CHANGED = "接收电脑已切换，请重新选择文件"
internal const val SHARE_INVALID = "无法读取这次分享，请从来源应用重新选择文件"
internal const val SHARE_MISSING = "没有收到附件，请从来源应用分享文件"
internal const val SHARE_FULL = "一次最多发送 50 个文件"

internal data class SharedSelection(
    val items: List<Uri> = emptyList(),
    val issue: String = "",
    val review: Boolean = false
) {
    fun append(next: SharedSelection): SharedSelection {
        if (items.isEmpty()) return next
        if (next.issue.isNotEmpty()) return next
        return checked(items + next.items, review || next.review)
    }

    fun omit(uri:Uri): SharedSelection {
        if (!review || items.size <= 1 || uri !in items) return this
        return copy(items = items.filterNot { it == uri })
    }

    fun grant(): ClipData = ClipData.newRawUri("files", items.first()).apply {
        for (i in 1 until items.size) addItem(ClipData.Item(items[i]))
    }

    companion object {
        fun checked(input: List<Uri>, review: Boolean = false): SharedSelection {
            val items = LinkedHashSet<Uri>()
            var bytes = 0L
            for (uri in input) {
                if (uri.scheme != "content" || uri.authority.isNullOrBlank()) return SharedSelection(issue = SHARE_INVALID)
                if (items.add(uri)) {
                    if (items.size > SHARE_LIMIT) return SharedSelection(issue = SHARE_FULL)
                    // These same URIs are sent as extras and as temporary grants.
                    bytes += uri.toString().length * 2L
                    if (bytes > 128 * 1024) return SharedSelection(issue = SHARE_INVALID)
                }
            }
            if (items.isEmpty()) return SharedSelection(issue = SHARE_MISSING)
            return SharedSelection(items.toList(), review = review)
        }

        fun receive(intent: Intent): SharedSelection {
            return try {
                val declared = when (intent.action) {
                    Intent.ACTION_SEND -> listOfNotNull(
                        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                    )
                    Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(
                        intent, Intent.EXTRA_STREAM, Uri::class.java
                    ).orEmpty()
                    Intent.ACTION_VIEW -> listOfNotNull(intent.data)
                    else -> return SharedSelection()
                }
                // The explicit list wins. Some apps repeat it in ClipData to
                // carry grants, while others send only ClipData. Ignore text,
                // nested intents and any undeclared ancillary streams.
                val selection = if (declared.isNotEmpty() || intent.action == Intent.ACTION_VIEW) declared
                    else intent.clipData?.let { data ->
                        if (data.itemCount > 512) return SharedSelection(issue = SHARE_FULL)
                        (0 until data.itemCount).mapNotNull { data.getItemAt(it).uri }
                    }.orEmpty()
                val review = intent.action == Intent.ACTION_VIEW ||
                    intent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION == 0 ||
                    (intent.action == Intent.ACTION_SEND && selection.distinct().size > 1)
                checked(selection, review)
            } catch (_: Exception) {
                SharedSelection(issue = SHARE_INVALID)
            }
        }
    }
}

internal data class ShareTarget(val peer: String, val generation: Long) {
    fun current(active: String, now: Long): Boolean =
        peer.isNotBlank() && active == peer && generation == now
}

// Contains no file names or URIs. Android transports the temporary read
// grants in the explicit service intent, never in this handoff.
internal data class ShareTicket(
    val id: String,
    val target: ShareTarget,
    val count: Int,
    val previous: String,
)
internal class ShareHandoff {
    private val slot = kotlinx.coroutines.flow.MutableStateFlow<ShareTicket?>(null)
    val waiting: kotlinx.coroutines.flow.StateFlow<ShareTicket?> get() = slot

    fun reserve(target: ShareTarget, count: Int, active: OutgoingBatch, busy: Boolean): ShareTicket? {
        if (count !in 1..SHARE_LIMIT || target.peer.isEmpty() || slot.value != null) return null
        if (busy && (active.id.isEmpty() || target.peer != active.peer)) return null
        val ticket = ShareTicket(java.util.UUID.randomUUID().toString(), target, count, if (busy) active.id else "")
        return ticket.takeIf { slot.compareAndSet(null, ticket) }
    }
    fun current(id: String?, target: ShareTarget): Boolean =
        slot.value?.let { it.id == id && it.target == target } == true
    fun release(id: String?): Boolean {
        val ticket = slot.value?.takeIf { it.id == id } ?: return false
        return slot.compareAndSet(ticket, null)
    }
    fun cancelAfter(batch: String) {
        if (batch.isNotEmpty()) slot.value?.takeIf { it.previous == batch }?.let { release(it.id) }
    }
}
