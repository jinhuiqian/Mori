package dev.mori

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** Never forward file names, URI fragments or transport error text to System UI. */
internal data class SendNotice(val caption: String, val progress: Int? = null)

internal fun FileTransferState.sendingNotice(): SendNotice = when {
    awaitingReceipt -> SendNotice("正在等待电脑确认保存")
    step!=null->SendNotice(step.caption)
    transferId.isNotEmpty() -> {
        val value = progress.coerceIn(0, 99)
        val verb = if (message == "正在续传") "正在续传" else "正在发送"
        SendNotice("$verb · $value%", value)
    }
    message.startsWith("等待连接") -> SendNotice("等待连接 · 恢复后自动续传")
    else -> SendNotice("正在准备文件")
}

/** Reuse the foreground notification. StateFlow conflates bursty progress.
 * No timer or worker survives a transfer. */
internal class SendingFileNotification(private val service: Service) {
    private val manager = service.getSystemService(NotificationManager::class.java)
    private val small by lazy { NotificationBrand.small(service) }
    private var watch: Job? = null
    private var open: PendingIntent? = null

    fun start(peer: String) {
        clear()
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "文件传输", NotificationManager.IMPORTANCE_LOW))
        val route = Intent(service, MainActivity::class.java)
            .putExtra("openFiles", true)
            .putExtra("filesPeer", peer).putExtra("openSent", true)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        open = PendingIntent.getActivity(service, ID, route, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        service.startForeground(ID, build(SendNotice("正在准备文件")), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
    }

    fun watch(scope: CoroutineScope, state: StateFlow<FileTransferState>) {
        if (!manager.areNotificationsEnabled()) return
        watch = scope.launch(Dispatchers.Main) {
            var posted = SendNotice("正在准备文件")
            state.collect { value ->
                if (!value.busy) return@collect
                val next = value.sendingNotice()
                if (next == posted) return@collect
                runCatching { manager.notify(ID, build(next)) }
                posted = next
                delay(750)
            }
        }
    }

    private fun build(item: SendNotice): Notification =
        Notification.Builder(service, CHANNEL).setSmallIcon(small)
            .setContentTitle("文件传输").setContentText(item.caption)
            .setOnlyAlertOnce(true).setShowWhen(false).setOngoing(true)
            .setCategory(Notification.CATEGORY_PROGRESS).setVisibility(Notification.VISIBILITY_PRIVATE)
            .setProgress(100, item.progress ?: 0, item.progress == null)
            .setContentIntent(open).build()

    fun clear() {
        watch?.cancel()
        watch = null
        open = null
    }

    companion object {
        const val CHANNEL = "file_transfer"
        private const val ID = 70
    }
}
