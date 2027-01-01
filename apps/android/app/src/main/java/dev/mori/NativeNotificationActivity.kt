package dev.mori

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/** Only this non-exported PendingIntent target may restore the notification text. */
class NativeNotificationActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val owner = intent.getStringExtra("noticePeer").orEmpty()
        val valid = synchronized(Bridge) {
            if (owner.isEmpty() || owner != runCatching { transferPeer(this) }.getOrNull()) false
            else {
                CodexMessages.restoreTapped(this, intent)
                true
            }
        }
        if (valid) startActivity(Intent(this, MainActivity::class.java)
            .putExtra("openMessages", true)
            .putExtra("noticePeer", owner)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }
}
