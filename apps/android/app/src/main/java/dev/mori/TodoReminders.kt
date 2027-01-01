package dev.mori

import android.app.*
import android.content.*
import android.os.Build
import android.os.Handler
import android.os.Looper
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

internal object TodoReminders {
 const val ALARM_CHANNEL="todo_alarm"
 const val ALARM_ID=8701
 private const val MISSED_ID=8702
 private val main=Handler(Looper.getMainLooper())
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private var refresh:Runnable?=null
 var foreground:java.lang.ref.WeakReference<Activity>?=null
 private val deliveries = Mutex()
 val changes = MutableStateFlow(0L)
 val ringing = MutableStateFlow<TodoAlarmDisplay?>(null)
 // Main thread only. The service receipt can trail an unrelated sync refresh.
 private data class Starting(val display: TodoAlarmDisplay, val revision: Long)
 private var starting: Starting? = null
 private var missedNotice: Triple<Long, Int, String>? = null
 fun received(event: TodoAlarmEvent): TodoAlarmDisplay? {
  val pending = starting?.takeIf { it.display.event == event } ?: return null
  starting = null
  // Reuse the receiver's validated projection on the main thread only when
  // nothing has changed between scheduling the service and its receipt.
  return pending.display.takeIf {
   changes.value == pending.revision && event.generation == Bridge.presentationGeneration.get()
  }
 }
 private fun awaitService(c: Context, prepared: Starting) {
  starting = prepared
  val app = c.applicationContext
  val token = prepared.display.event.token
  main.postDelayed({
   // If the OS accepted the request but never delivered it, keep a visible
   // missed notification. The occurrence is already in seen, so no re-ring.
   if (starting?.display?.event?.token == token) {
    starting = null
    changed(app)
   }
  }, 8_000)
 }
 fun key(row: JSONObject) = TodoAlarmDisplay.key(row)
 fun changed(context: Context) {
  val c = context.applicationContext
  changes.update { it + 1 }
  TodoWidget.changed(c)
  main.post {
   refresh?.let { main.removeCallbacks(it) }
   refresh = Runnable { scope.launch { refresh(c, false) } }.also { main.postDelayed(it, 120) }
  }
 }
 fun pending(c:Context,peer:String):List<JSONObject> = synchronized(Bridge){if(!Bridge.paired(c)||transferPeer(c)!=peer)emptyList()else Todos.get(c,peer).activeReminders(System.currentTimeMillis())}
 fun active(c:Context,peer:String,key:String)=runCatching{pending(c,peer).firstOrNull{key(it)==key}}.getOrNull()
 private fun alarmIntent(c:Context,peer:String)=PendingIntent.getBroadcast(c,ALARM_ID,Intent(c,TodoAlarmReceiver::class.java).setAction("alarm").putExtra("peer",peer),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
 fun open(c:Context)=PendingIntent.getActivity(c,MISSED_ID,Intent(c,MainActivity::class.java).putExtra("openTodos",true).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
 fun channel(c:Context){val manager=c.getSystemService(NotificationManager::class.java);manager.createNotificationChannel(NotificationChannel(ALARM_CHANNEL,"待办闹钟",NotificationManager.IMPORTANCE_HIGH).apply{description="按设定时间提醒，响铃直到手动处理";setSound(null,null);enableVibration(false);lockscreenVisibility=Notification.VISIBILITY_PRIVATE});manager.createNotificationChannel(NotificationChannel("todo_missed","待办补提醒",NotificationManager.IMPORTANCE_DEFAULT).apply{description="集中显示错过的提醒"})}
 private fun allowed(c:Context)=c.getSystemService(NotificationManager::class.java).let{it.areNotificationsEnabled()&&(it.getNotificationChannel(ALARM_CHANNEL)?.importance?:0)>0}
 suspend fun refresh(c: Context, ring: Boolean, expectedPeer: String? = null) = deliveries.withLock {
  try {
   val (peer, generation) = synchronized(Bridge) {
    (if (Bridge.paired(c)) transferPeer(c) else "") to Bridge.presentationGeneration.get()
   }
   val store = peer.takeIf { it.isNotEmpty() }?.let { Todos.get(c, it) }
   val actualAlarm = ring && (expectedPeer == null || expectedPeer == peer)
   if (ring) changes.update { it + 1 }
   // A remote edit can arrive while calculating the next recurring occurrence.
   // Retry the projection for metadata only, never for attachment progress.
   while (true) {
    val version = changes.value
    val revision = store?.metadataRevision
    val now = System.currentTimeMillis()
    val (pending, next) = store?.reminderSchedule(now) ?: (emptyList<JSONObject>() to null)
    val handled = withContext(Dispatchers.Main) {
     synchronized(Bridge) {
      if (generation != Bridge.presentationGeneration.get()) return@synchronized true
      if (revision != store?.metadataRevision) return@synchronized false
      deliver(c, peer, generation, pending, next, now, actualAlarm, version)
      true
     }
    }
    if (handled) break
   }
  } catch (cancelled: CancellationException) { throw cancelled }
  catch (_: Exception) { Diagnostics.record(c, "TODO_REMINDER_REFRESH_FAILED") }
 }

 private fun deliver(c: Context, peer: String, generation: Long, pending: List<JSONObject>,
                     next: Long?, now: Long, ring: Boolean, version: Long) {
  channel(c)
  val prefs = c.getSharedPreferences("todo-reminders", 0)
  val armed = prefs.getLong("armed-$peer", 0)
  val seen = prefs.getStringSet("seen-$peer", emptySet()).orEmpty()
  val live = ringing.value?.event
  val playing = listOfNotNull(live, starting?.display?.event).firstOrNull { event ->
   event.generation == generation && event.peer == peer && pending.any { key(it) == event.key }
  }
  val plan = ReminderDelivery(pending.map { key(it) to it.getLong("at") },
   seen, now, armed, ring, playing?.key)
  if (live != null && playing == null) c.stopService(Intent(c, TodoAlarmService::class.java))
  if (starting?.display?.event != playing) starting = null
  val alarm = c.getSystemService(AlarmManager::class.java)
  val operation = alarmIntent(c, peer)
  val scheduled = if (plan.awaitingAlarm) now + 150 else next
  if (scheduled == null) alarm.cancel(operation) else try {
   // Setting the same operation replaces it. Do not cancel the old clock
   // before replacement, especially while exact-alarm access is changing.
   val exact = try {
    if (Build.VERSION.SDK_INT < 31 || alarm.canScheduleExactAlarms()) {
     alarm.setAlarmClock(AlarmManager.AlarmClockInfo(scheduled, open(c)), operation)
     true
    } else false
   } catch (_: SecurityException) { false }
   if (!exact) alarm.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, scheduled, operation)
  } catch (_: RuntimeException) {
   // A scheduling error for the next occurrence must not silence this one.
   Diagnostics.record(c, "TODO_NEXT_REMINDER_FAILED")
  }
  val started = plan.launch?.takeIf { allowed(c) }?.let { key ->
   val event = TodoAlarmEvent(peer, key, generation)
   val display = TodoAlarmDisplay.read(event, pending) ?: return@let false
   val request = Intent(c, TodoAlarmService::class.java)
    .putExtra("peer", peer).putExtra("key", key)
    .putExtra("generation", generation).putExtra("token", event.token)
   val accepted = runCatching {
    c.startForegroundService(request) != null
   }.getOrDefault(false)
   if (accepted) awaitService(c, Starting(display, version))
   accepted
  } == true
  val missed = plan.missed(started)
  showMissed(c, peer, generation, pending.filter { key(it) in missed })
  prefs.edit().putLong("armed-$peer", if (plan.awaitingAlarm) armed else next ?: 0)
   .putStringSet("seen-$peer", plan.seenAfter).apply()
 }

 private fun showMissed(c: Context, peer: String, generation: Long, rows: List<JSONObject>) {
  val manager = c.getSystemService(NotificationManager::class.java)
  if (rows.isEmpty()) {
   manager.cancel(MISSED_ID)
   missedNotice = null
   return
  }
  val title = "${rows.size} 条待处理提醒"
  val lines = missedLines(rows,System.currentTimeMillis())
  val text = lines.joinToString("\n")
  val identity = Triple(generation, rows.map { key(it) }.hashCode(), text)
  if (identity == missedNotice) return
  if (!manager.areNotificationsEnabled() || manager.getNotificationChannel("todo_missed")?.importance == 0) {
   missedNotice = null
   return
  }
  // Different identity to the alarm-clock indicator's generic "open app".
  val inbox = PendingIntent.getActivity(c, MISSED_ID,
   Intent(c, MainActivity::class.java).setAction("dev.mori.MISSED_REMINDERS")
    .setIdentifier(peer).putExtra("openTodos", true).putExtra("missedPeer", peer)
    .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
   PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val notice = Notification.Builder(c, "todo_missed").setSmallIcon(NotificationBrand.small(c))
   .setContentTitle(title).setContentText(lines.first()).setContentIntent(inbox).setOnlyAlertOnce(true)
   .setStyle(Notification.BigTextStyle().bigText(text))
   .setAutoCancel(true).setVisibility(Notification.VISIBILITY_PRIVATE).build()
  runCatching { manager.notify(MISSED_ID, notice) }.onSuccess { missedNotice = identity }
 }

 fun action(c: Context, peer: String, key: String, action: String, event: TodoAlarmEvent? = null): Boolean {
  val ok = runCatching {
   synchronized(Bridge) {
    if (!Bridge.paired(c) || transferPeer(c) != peer) return@synchronized false
    if (event != null && (event != ringing.value?.event || event.key != key || event.peer != peer ||
        event.generation != Bridge.presentationGeneration.get())) return@synchronized false
    if (action == "complete" && c.getSystemService(KeyguardManager::class.java).isDeviceLocked)
     return@synchronized false
    val store = Todos.get(c, peer)
    synchronized(store) resolve@{
     val now = System.currentTimeMillis()
     val row = store.activeReminders(now).firstOrNull { key(it) == key } ?: return@resolve false
     if (action == "complete" && row.optBoolean("checklist")) return@resolve false
     TodoActions.resolve(store, row.getString("id"), row.getString("scheduleKey"),
      row.getLong("due"), action, if (action == "snooze") now + 600_000 else 0)
     true
    }
   }
  }.getOrDefault(false)
  // A successful commit already signals our observers.
  if (!ok) changed(c)
  return ok
 }
}

class TodoAlarmReceiver : BroadcastReceiver() {
 override fun onReceive(c: Context, intent: Intent) {
  val finish = goAsync()
  CoroutineScope(Dispatchers.IO).launch {
   try {
    when (val action = intent.action) {
     "alarm" -> TodoReminders.refresh(c, true, intent.getStringExtra("peer"))
     "complete", "snooze", "dismiss" -> {
      val event = TodoReminders.ringing.value?.event ?: return@launch
      if (event.token != intent.identifier || event.generation != Bridge.presentationGeneration.get() ||
       event.peer != intent.getStringExtra("peer") || event.key != intent.getStringExtra("key")) return@launch
      if (action == "complete" && c.getSystemService(KeyguardManager::class.java).isDeviceLocked) return@launch
      TodoReminders.action(c, event.peer, event.key, action, event)
     }
    }
   } finally { finish.finish() }
  }
 }
}
class TodoRestoreReceiver:BroadcastReceiver(){override fun onReceive(c:Context,intent:Intent){if(intent.action !in setOf(Intent.ACTION_BOOT_COMPLETED,Intent.ACTION_TIME_CHANGED,Intent.ACTION_TIMEZONE_CHANGED,AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED))return;val finish=goAsync();CoroutineScope(Dispatchers.IO).launch{try{TodoReminders.refresh(c,false)}finally{finish.finish()}}}}
