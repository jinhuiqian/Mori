package dev.mori
import android.app.*
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.widget.RemoteViews
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
class BackgroundSyncService:Service(){
 companion object {
  const val NOTIFICATION_ID=112
  private val LEGACY_NOTIFICATION_IDS=intArrayOf(10,110,111)
  private const val ENABLE="enable_background_sync"
  private const val RESTORE="restore_background_sync"
  private const val REFRESH_NOTICE="refresh_background_notice"
  private const val RECOVERY_INTERVAL=30000L
  private val mutable=MutableStateFlow(false);val running=mutable.asStateFlow()
  @Volatile private var activeInstance:BackgroundSyncService?=null
  fun wanted(c:Context)=c.getSharedPreferences("background",0).getBoolean("enabled",false)
  private fun permitted(c:Context)=
   (android.os.Build.VERSION.SDK_INT<33||c.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)==android.content.pm.PackageManager.PERMISSION_GRANTED)&&
    c.getSystemService(NotificationManager::class.java).areNotificationsEnabled()
  private fun canRestore(c:Context,alreadyRunning:Boolean=false)=
   LinkService.restore(wanted(c),Bridge.paired(c),permitted(c),alreadyRunning)
  fun restoreOnOpen(c:Context)=restore(c)
  internal fun restore(c:Context){
   if(!canRestore(c,running.value))return
   try{start(c,RESTORE)}catch(_:Exception){Diagnostics.record(c,"SERVICE_RESTORE_BLOCKED")}
  }
  fun start(c:Context)=start(c,ENABLE)
  internal fun refreshNotification(c:Context){
   if(!running.value)return
   activeInstance?.scheduleNotificationRefresh()
  }
  private fun start(c:Context,action:String){
   ContextCompat.startForegroundService(c,Intent(c,BackgroundSyncService::class.java).setAction(action))
  }
  fun stop(c:Context){
   c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).apply()
   ReliableDelivery.clear()
   c.stopService(Intent(c,BackgroundSyncService::class.java))
  }
 }
 private val handler=Handler(Looper.getMainLooper())
 private val serviceScope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private var noticeObserver:Job?=null
 private val noticeRevision=java.util.concurrent.atomic.AtomicLong()
 @Volatile private var lastNotice:SyncNotificationState?=null
 private val noticeRefreshRunnable=Runnable{
  if(activeInstance!==this||!running.value)return@Runnable
  val ticket=noticeRevision.get()
  val workspace=Bridge.presentationGeneration.get()
  serviceScope.launch{runCatching{updateNotification(ticket,workspace)}}
 }
 private val recoveryCheck=object:Runnable{
  override fun run(){
   if(activeInstance!==this@BackgroundSyncService||!running.value||!wanted(this@BackgroundSyncService))return
   recover()
   handler.postDelayed(this,RECOVERY_INTERVAL)
  }
 }
 private val wakeReceiver=object:BroadcastReceiver(){
  override fun onReceive(context:Context,intent:Intent){
   if(intent.action==Intent.ACTION_SCREEN_OFF){
    scheduleNotificationRefresh(immediate=true)
    return
   }
   if(intent.action==PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED&&
      getSystemService(PowerManager::class.java).isDeviceIdleMode)return
   scheduleNotificationRefresh()
   recover(woke=true)
  }
 }
 override fun onCreate(){
  super.onCreate()
  activeInstance=this
  val manager=getSystemService(NotificationManager::class.java)
  manager.createNotificationChannel(NotificationChannel("background_sync","后台验证码同步",NotificationManager.IMPORTANCE_LOW))
  val filter=IntentFilter().apply{
   addAction(Intent.ACTION_SCREEN_ON)
   addAction(Intent.ACTION_SCREEN_OFF)
   addAction(Intent.ACTION_USER_PRESENT)
   addAction(PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED)
  }
  ContextCompat.registerReceiver(this,wakeReceiver,filter,ContextCompat.RECEIVER_NOT_EXPORTED)
  noticeObserver=serviceScope.launch{
   combine(CompanionLink.state, UpdateManager.watchStatus, RememberedComputers.rows,
       RememberedComputers.active, Bridge.workspaceEpoch){link,watch,rows,active,epoch->
       val name=rows.firstOrNull{it.id==active}?.name.orEmpty()
       Triple(link.connected,watch.connected&&watch.peer==active&&watch.generation==epoch,name)
   }.distinctUntilChanged().collect{
       if(running.value)scheduleNotificationRefresh()
   }
  }
 }
 private fun scheduleNotificationRefresh(immediate:Boolean=false){
  noticeRevision.incrementAndGet()
  handler.removeCallbacks(noticeRefreshRunnable)
  handler.postDelayed(noticeRefreshRunnable,if(immediate)0L else 180L)
 }
 private fun currentPendingTodos(locked:Boolean):Int{
  if(locked||!Bridge.paired(this))return 0
  return runCatching{
   val peer=Bridge.config(this).identity
   if(peer.isEmpty())0 else{
    val store=Todos.get(this,peer)
    val projection=store.todaySummary(TodayTodo.today())
    (projection.total-projection.completed).coerceAtLeast(0)
   }
  }.getOrDefault(0)
 }
 private fun locked()=!getSystemService(PowerManager::class.java).isInteractive||
  getSystemService(KeyguardManager::class.java).isDeviceLocked
 private fun computeNotificationState(locked:Boolean,includeTodos:Boolean=true):SyncNotificationState{
  val activeId=RememberedComputers.active.value
  val watch=UpdateManager.connection
  val connected=activeId.isNotEmpty()&&(CompanionLink.connectedTo(this)||
      watch.connected&&watch.peer==activeId&&watch.generation==Bridge.presentationGeneration.get())
  val peerName=RememberedComputers.rows.value.firstOrNull{it.id==activeId}?.name.orEmpty()
  val pendingTodos=if(includeTodos)currentPendingTodos(locked)else 0
  return SyncNotificationPresentation.build(
   connected=connected,
   peerName=peerName,
   clipboardEnabled=CompanionLink.enabled(this),
   todoPending=pendingTodos,
   locked=locked,
  )
 }
 private fun applyHeader(views:RemoteViews,state:SyncNotificationState){
  views.setTextViewText(R.id.sync_notif_title,state.title)
  views.setTextViewText(R.id.sync_notif_subtitle,state.subtitle)
  views.setTextViewText(R.id.sync_notif_badge_text,state.badge)
  views.setInt(R.id.sync_notif_badge,"setBackgroundResource",if(state.online)R.drawable.sync_notif_badge_online else R.drawable.sync_notif_badge_standby)
  views.setImageViewResource(R.id.sync_notif_dot,if(state.online)R.drawable.sync_notif_dot_online else R.drawable.sync_notif_dot_standby)
  val badgeColor=ContextCompat.getColor(this,if(state.online)R.color.sync_notif_online_fg else R.color.sync_notif_standby_fg)
  views.setTextColor(R.id.sync_notif_badge_text,badgeColor)
 }
 private fun buildNotification(state:SyncNotificationState,redacted:Boolean=false):Notification{
  val open=PendingIntent.getActivity(this,0,Intent(this,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val openTodos=PendingIntent.getActivity(this,2,Intent(this,MainActivity::class.java).putExtra("openTodos",true).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val openClipboard=PendingIntent.getActivity(this,3,Intent(this,MainActivity::class.java).putExtra("openClipboard",true).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val stop=PendingIntent.getService(this,1,Intent(this,BackgroundSyncService::class.java).setAction("STOP"),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val compact=RemoteViews(packageName,R.layout.notification_sync_compact).also{applyHeader(it,state)}
  val expanded=RemoteViews(packageName,R.layout.notification_sync_expanded).also{views->
   applyHeader(views,state)
   views.setTextViewText(R.id.sync_notif_action_todo,state.todoActionLabel)
   views.setOnClickPendingIntent(R.id.sync_notif_action_todo,openTodos)
   views.setOnClickPendingIntent(R.id.sync_notif_action_clipboard,openClipboard)
   views.setOnClickPendingIntent(R.id.sync_notif_action_stop,stop)
  }
  return Notification.Builder(this,"background_sync")
   .setSmallIcon(NotificationBrand.small(this))
   .setColor(if(state.online)0xFF149E68.toInt()else 0xFF2D68DF.toInt())
   .setContentTitle(state.title)
   .setContentText(state.subtitle)
   .setContentIntent(open)
   .setStyle(Notification.DecoratedCustomViewStyle())
   .setCustomContentView(compact)
   .setCustomBigContentView(expanded)
   .setOngoing(true)
   .setOnlyAlertOnce(true)
   .apply{
    if(redacted)setVisibility(Notification.VISIBILITY_PUBLIC)
    else{
     setVisibility(Notification.VISIBILITY_PRIVATE)
     val safe=SyncNotificationPresentation.build(state.online,"",false,0,true)
     setPublicVersion(buildNotification(safe,true))
    }
   }
   .build()
 }
 private fun updateNotification(ticket:Long,workspace:Long){
  val privateMode=locked()
  val state=computeNotificationState(privateMode)
  if(state==lastNotice||ticket!=noticeRevision.get())return
  val notification=buildNotification(state)
  handler.post{
   if(!MoriLink.canPublish(activeInstance===this&&running.value&&wanted(this),
       ticket,noticeRevision.get()))return@post
   if(workspace!=Bridge.presentationGeneration.get()||privateMode!=locked()){
    scheduleNotificationRefresh(immediate=true)
    return@post
   }
   if(state==lastNotice)return@post
   try{
    getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID,notification)
    lastNotice=state
   }catch(_:SecurityException){Diagnostics.record(this,"SERVICE_NOTICE_BLOCKED")}
  }
 }
 private fun recover(woke:Boolean=false){
  if(!running.value||!wanted(this)||!Bridge.paired(this))return
  try{LinkService.refresh(this,background=true,wake=woke)}
  catch(_:Exception){Diagnostics.record(this,"CONNECTION_RECOVERY_RETRY")}
 }
 override fun onStartCommand(intent:Intent?,flags:Int,startId:Int):Int{
  val event=when(intent?.action){
   "STOP"->MoriBackground.STOP
   ENABLE->MoriBackground.ENABLE
   REFRESH_NOTICE->MoriBackground.REFRESH
   null->MoriBackground.STICKY
   else->MoriBackground.RESTORE
  }
  val action=MoriBackground.start(event,running.value,wanted(this),Bridge.paired(this),
   permitted(this),activeInstance===this)
  when(action){
   MoriBackground.DISABLE->{stop(this);return START_NOT_STICKY}
   MoriBackground.NOTICE->{scheduleNotificationRefresh();return START_STICKY}
   MoriBackground.START,MoriBackground.RESUME->Unit
   else->{stopSelf(startId);return START_NOT_STICKY}
  }
  val enabling=action==MoriBackground.START
  TodoReminders.changed(this)
  val wasRunning=mutable.value
  // Never deserialize a full task store on the main service startup path.
  val initialState=computeNotificationState(locked(),includeTodos=false)
  lastNotice=initialState
  startForeground(NOTIFICATION_ID,buildNotification(initialState),ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
  // Keep channel settings, but retire the old notification record after the new foreground notice exists.
  LEGACY_NOTIFICATION_IDS.forEach{getSystemService(NotificationManager::class.java).cancel(it)}
  if(enabling)getSharedPreferences("background",0).edit().putBoolean("enabled",true).apply()
  mutable.value=true
  scheduleNotificationRefresh(immediate=true)
  recover(woke=true)
  handler.removeCallbacks(recoveryCheck)
  handler.postDelayed(recoveryCheck,RECOVERY_INTERVAL)
  Diagnostics.record(this,when{wasRunning->"SERVICE_REFRESHED";enabling->"SERVICE_STARTED";else->"SERVICE_RESTORED"})
  return START_STICKY
 }
 override fun onDestroy(){
  val owner=activeInstance===this
  if(owner)activeInstance=null
  noticeRevision.incrementAndGet()
  noticeObserver?.cancel()
  handler.removeCallbacks(noticeRefreshRunnable)
  handler.removeCallbacks(recoveryCheck)
  serviceScope.cancel()
  unregisterReceiver(wakeReceiver)
  if(owner){
   mutable.value=false
   stopService(Intent(this,MirrorService::class.java))
   ReliableDelivery.clear()
   ForegroundConnection.releaseIfIdle()
   Diagnostics.record(this,"SERVICE_STOPPED")
  }
  super.onDestroy()
 }
 override fun onBind(intent:Intent?):IBinder?=null
}
