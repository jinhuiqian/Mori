package dev.mori

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import org.json.JSONObject
import java.net.URI
import java.util.UUID

/** Web links from a paired computer’s shelf open only after a tap. */
internal object PhoneContentAction {
    fun valid(kind: String, value: String): Boolean {
        if (kind != "web" || value.length !in 1..4096 || '\\' in value || value.any(Char::isISOControl)) return false
        return runCatching {
            val url = URI(value)
            url.scheme?.lowercase() in setOf("https", "http") &&
                !url.host.isNullOrBlank() && url.rawUserInfo == null
        }.getOrDefault(false)
    }

    fun show(c: Context, payload: JSONObject): String {
        val kind = payload.optString("action")
        val value = payload.optString("value")
        val now = System.currentTimeMillis()
        if (payload.optLong("at") !in now-15000..now+15000 || !valid(kind,value)) return "invalid"
        return try {
            val manager = c.getSystemService(NotificationManager::class.java)
            val channel = AlertChannels.receivedFiles(c)
            if (!manager.areNotificationsEnabled() ||
                manager.getNotificationChannel(channel)?.importance == NotificationManager.IMPORTANCE_NONE) return "disabled"
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(value)).addCategory(Intent.CATEGORY_BROWSABLE)
            val action = PendingIntent.getActivity(c, UUID.randomUUID().hashCode(), intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT)
            val note = Notification.Builder(c,channel)
                .setSmallIcon(NotificationBrand.small(c))
                .setContentTitle("电脑发来链接 · 点击打开")
                .setContentText(URI(value).host)
                .setVisibility(Notification.VISIBILITY_SECRET)
                .setContentIntent(action)
                .setTimeoutAfter(180_000)
                .setAutoCancel(true)
                .build()
            manager.notify("mori.content", 73, note)
            "shown"
        } catch (_: Exception) { "disabled" }
    }
}
