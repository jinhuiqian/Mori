package dev.mori

import android.app.*
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.Ringtone
import android.media.RingtoneManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.graphics.drawable.IconCompat
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import java.util.UUID

class TodoAlarmService : Service() {
    private val connectionOwner = "todo-alarm-" + UUID.randomUUID()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var monitor: Job? = null
    private var event: TodoAlarmEvent? = null
    private var ringtone: Ringtone? = null
    private var wake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val next = TodoAlarmEvent(
            intent?.getStringExtra("peer").orEmpty(),
            intent?.getStringExtra("key").orEmpty(),
            intent?.getLongExtra("generation", -1) ?: -1,
            intent?.getStringExtra("token").orEmpty()
        )
        TodoReminders.channel(this)
        var observed = TodoReminders.changes.value
        val display = TodoReminders.received(next) ?: read(next)
        if (display == null) {
            TodoReminders.changed(this)
            // A remote completion can arrive between the receiver and this service.
            // Don't replace a live alarm with an expired delivery.
            if (event == null) {
                runCatching { foreground(baseNotice().setSilent(true).build()) }
                stopSelfResult(startId)
            }
            return START_NOT_STICKY
        }
        if (event?.let { it.peer == next.peer && it.key == next.key && it.generation == next.generation } == true)
            return START_NOT_STICKY

        monitor?.cancel()
        event = next
        TodoReminders.ringing.value = display
        val screen = Intent(this, TodoAlarmActivity::class.java)
            .setIdentifier(next.token)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val direct = showInApp(screen)
        try {
            foreground(notification(display, screen, direct))
        } catch (_: RuntimeException) {
            // Android can revoke foreground-service access after accepting the request.
            TodoReminders.ringing.value = null
            stopSelfResult(startId)
            TodoReminders.changed(this)
            return START_NOT_STICKY
        }
        ForegroundConnection.acquire(this, connectionOwner)
        startSound()
        monitor = scope.launch {
            var current: TodoAlarmDisplay = display
            while (isActive) {
                wake?.acquire(120_000)
                // Wake on a commit or workspace change. The slow safety check also
                // renews the non-reference-counted lock on an untouched device.
                withTimeoutOrNull(60_000) {
                    combine(TodoReminders.changes, Bridge.workspaceEpoch) { changes, generation ->
                        changes != observed || generation != next.generation
                    }.first { it }
                }
                observed = TodoReminders.changes.value
                val refreshed = withContext(Dispatchers.IO) { read(next) }
                if (event != next) break
                if (refreshed == null || next.generation != Bridge.presentationGeneration.get()) {
                    stopSelf()
                    break
                }
                if (refreshed != current) {
                    TodoReminders.ringing.value = refreshed
                    if (refreshed.title != current.title || refreshed.checklist != current.checklist) {
                        if (runCatching { foreground(notification(refreshed, screen, true)) }.isFailure) {
                            stopSelf()
                            break
                        }
                    }
                    current = refreshed
                }
            }
        }
        return START_NOT_STICKY
    }

    private fun read(event: TodoAlarmEvent) = runCatching {
        if (event.generation != Bridge.presentationGeneration.get()) return@runCatching null
        TodoAlarmDisplay.read(event, TodoReminders.pending(this, event.peer))
    }.getOrNull()

    private fun showInApp(screen: Intent): Boolean {
        val activity = TodoReminders.foreground?.get() ?: return false
        if (activity.isFinishing || activity.isDestroyed || !activity.hasWindowFocus() ||
            !getSystemService(PowerManager::class.java).isInteractive ||
            getSystemService(KeyguardManager::class.java).isKeyguardLocked) return false
        return runCatching { activity.startActivity(screen) }.isSuccess
    }

    private fun baseNotice() = NotificationCompat.Builder(this, TodoReminders.ALARM_CHANNEL)
        .setSmallIcon(IconCompat.createFromIcon(this, NotificationBrand.small(this))
            ?: IconCompat.createWithResource(this, R.drawable.mori_notification_small))
        .setCategory(NotificationCompat.CATEGORY_ALARM)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .setContentTitle("待办提醒")
        .setOngoing(true)

    private fun notification(display: TodoAlarmDisplay, screen: Intent, direct: Boolean): Notification {
        val event = display.event
        val immutable = PendingIntent.FLAG_IMMUTABLE
        val open = PendingIntent.getActivity(this, TodoReminders.ALARM_ID, screen, immutable)
        fun action(name: String, code: Int) = PendingIntent.getBroadcast(
            this, code, Intent(this, TodoAlarmReceiver::class.java)
                .setIdentifier(event.token)
                .setAction(name)
                .putExtra("peer", event.peer)
                .putExtra("key", event.key), immutable
        )
        val notice = baseNotice()
            .setContentTitle(display.title)
            .setContentIntent(open)
            .setPublicVersion(baseNotice().setContentIntent(open).build())
            .setOnlyAlertOnce(true)
        // Keep a notification for the ongoing alarm, but don't cover the active
        // alarm page with another full-screen prompt. The ringtone is independent.
        if (direct) notice.setSilent(true) else notice.setFullScreenIntent(open, true)
        if (display.checklist) {
            notice.addAction(0, "打开清单", PendingIntent.getActivity(this, 8711, event.workspace(this).setIdentifier(event.token), immutable))
        } else {
            notice.addAction(NotificationCompat.Action.Builder(0, "完成", action("complete", 8711))
                .setAuthenticationRequired(true).build())
        }
        return notice.addAction(0, "10 分钟后", action("snooze", 8712))
            .addAction(0, "停止本次", action("dismiss", 8713)).build()
    }

    private fun foreground(notice: Notification) {
        if (Build.VERSION.SDK_INT >= 34)
            startForeground(TodoReminders.ALARM_ID, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        else startForeground(TodoReminders.ALARM_ID, notice)
    }

    private fun startSound() {
        if (ringtone == null) runCatching {
            val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM)
                ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION)
            ringtone = RingtoneManager.getRingtone(this, uri)?.apply {
                audioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
                isLooping = true
                play()
            }
        }
        if (wake == null) wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Mori:TodoAlarm")
            .apply { setReferenceCounted(false) }
    }

    override fun onDestroy() {
        scope.cancel()
        ForegroundConnection.release(connectionOwner)
        ringtone?.stop()
        wake?.let { if (it.isHeld) it.release() }
        if (event != null && TodoReminders.ringing.value?.event == event) {
            TodoReminders.ringing.value = null
            // If Android ended the service, a still-pending reminder remains actionable.
            TodoReminders.changed(this)
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }
}
