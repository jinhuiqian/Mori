package dev.mori

import android.Manifest
import android.app.NotificationManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.provider.Settings
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

open class MainActivity:ComponentActivity(){
 private val home by lazy { HomeState() }
 private val workspace by lazy {androidx.lifecycle.ViewModelProvider(this)[WorkspaceMemory::class.java]}
 private val foregroundOwner=java.util.UUID.randomUUID().toString()
 // No minute polling or new background service. A resumed workspace
 // also catches midnight or a time-zone change while the app was asleep.
 private val dateChange=object:android.content.BroadcastReceiver(){
    override fun onReceive(context:android.content.Context,intent:Intent){
        if(home.visible)workspace.syncCalendar()
    }
 }
 private val clipboardListener=android.content.ClipboardManager.OnPrimaryClipChangedListener{
    if(home.visible&&home.ready&&unlocked())CompanionLink.capture(this,"前台复制")
 }
 private var theme by mutableStateOf("light")
 internal fun testNavigate(value:String){
    if(value=="message-settings"){home.messageSettings();return}
    navigate(when(value) {
        "settings"->HomePage.Settings
        "permissions"->HomePage.Setup
        "storage"->HomePage.Storage
        "files"->HomePage.Files
        else->HomePage.Todo
    })
    if(value=="pair")DeviceMenuCommands.open()
 }
 private var notice by mutableStateOf("")
 private val requestBackgroundNotice=registerForActivityResult(ActivityResultContracts.RequestPermission()){
    permissionVersion++
    requests.backgroundReturned()
 }
 private val requestMirrorAudio=registerForActivityResult(ActivityResultContracts.RequestPermission()){
    permissionVersion++
 }
 private fun changeBackground(owner:HomeScope,on:Boolean){
    if(!on){BackgroundSyncService.stop(this);permissionVersion++;return}
    if(!owner.current()){notice="请先连接电脑。";return}
    requests.enableBackground(owner,notificationRoute()){
        setupPrefs.edit().putBoolean("notificationAsked",true).apply()
        requestBackgroundNotice.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
 }
 internal fun backgroundUnavailable(){notice="无法打开通知设置，请从系统设置中允许通知。"}
 internal fun finishBackgroundRequest(target:WorkspaceTicket){
    if(!home.visible||home.page!=HomePage.Settings||!unlocked()||!target.sameDevice()||
        target.peer.isEmpty()||target.peer!=ComputerAccess.peer(this))return
    if(!facts().notifications){notice="未开启后台连接，请先允许 Mori 发送通知。";return}
    synchronized(Bridge){
        if(target.sameDevice()&&target.peer==ComputerAccess.peer(this)&&unlocked())startBackground()
    }
    permissionVersion++
 }
 private fun notificationRoute():Int{
    val runtime=android.os.Build.VERSION.SDK_INT>=33
    val granted=!runtime||checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED
    return MoriPermissions.destination(runtime,granted,getSystemService(NotificationManager::class.java).areNotificationsEnabled(),
        setupPrefs.getBoolean("notificationAsked",false),runtime&&shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))
 }
 private fun openNotifications(){
    val target=Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE,packageName)
    if(notificationRoute()!=MoriPermissions.PROMPT){openPage(target,appInfo());return}
    try{
        setupPrefs.edit().putBoolean("notificationAsked",true).apply()
        notificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
    }catch(_:Exception){openPage(target,appInfo())}
 }
 private fun openSms(){
    val sms=Manifest.permission.RECEIVE_SMS
    val granted=checkSelfPermission(sms)==PackageManager.PERMISSION_GRANTED
    val route=MoriPermissions.destination(true,granted,granted,setupPrefs.getBoolean("smsAsked",false),
        shouldShowRequestPermissionRationale(sms))
    if(route!=MoriPermissions.PROMPT){openPage(appInfo());return}
    try{
        setupPrefs.edit().putBoolean("smsAsked",true).apply()
        permission.launch(sms)
    }catch(_:Exception){openPage(appInfo())}
 }
 private fun mirrorAudio(){
    val prefs=getSharedPreferences("companion",0)
    val audio=Manifest.permission.RECORD_AUDIO
    val granted=checkSelfPermission(audio)==PackageManager.PERMISSION_GRANTED
    val action=MoriPermissions.destination(true,granted,granted,prefs.getBoolean("audioAsked",false),
        shouldShowRequestPermissionRationale(audio))
    if(action!=MoriPermissions.PROMPT){openPage(appInfo());return}
    try{
        prefs.edit().putBoolean("audioAsked",true).apply()
        requestMirrorAudio.launch(audio)
    }catch(_:Exception){openPage(appInfo())}
 }
 private var permissionVersion by mutableIntStateOf(0)
 private var setupActive by mutableStateOf(false)
 private var setupText by mutableStateOf("已允许的步骤会自动跳过，只需在系统弹窗中确认。")
 private val guide=NativeSetup()
 private var guideOnSettings=false
 private var guideSettingsStep:SetupStep?=null
 private var backgroundJob:kotlinx.coroutines.Job?=null
 private val setupPrefs get()=getSharedPreferences("setup",0)
 private fun facts()=SetupFacts(Bridge.paired(this),checkSelfPermission(Manifest.permission.RECEIVE_SMS)==PackageManager.PERMISSION_GRANTED,
  (android.os.Build.VERSION.SDK_INT<33||checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED)&&getSystemService(NotificationManager::class.java).areNotificationsEnabled(),
  getSystemService(android.os.PowerManager::class.java).isIgnoringBatteryOptimizations(packageName),BackgroundSyncService.running.value)
 private fun pauseSetup(message:String){
    setupActive=false
    backgroundJob?.cancel()
    backgroundJob=null
    guide.pause()
    setupText=message
 }
 private var postedRun=-1L
 private fun continueSetup(){
    if(!setupActive||postedRun==guide.run)return
    val run=guide.run
    postedRun=run
    window.decorView.post{
        if(postedRun==run)postedRun=-1L
        if(run!=guide.run||!setupActive)return@post
        val resumed=lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)
        val requested=guide.waiting
        when(guide.advance(RememberedComputers.active.value,Bridge.presentationGeneration.get(),home.ready,
            home.visible&&resumed,unlocked(),home.page==(if(guideOnSettings)HomePage.Settings else HomePage.Setup)&&home.pending==null,
            home.failure||isFinishing||isDestroyed,::facts)){
            MoriSetup.CONTINUE->advanceSetup()
            MoriSetup.DENIED->pauseSetup(when(requested){
                SetupStep.NOTIFICATIONS->"未允许通知。保持 Mori 在前台仍可同步。"
                SetupStep.BATTERY->"未允许后台运行，锁屏后同步可能暂停。"
                SetupStep.SMS->"未开启短信验证码提醒，其他功能可正常使用。"
                else->"设置已暂停，已授权的项目会保留。"
            })
            MoriSetup.DIFFERENT_DEVICE->pauseSetup("设备已切换，请重新开始设置。")
            MoriSetup.PAUSE->pauseSetup("设置已暂停")
        }
    }
 }
 private fun stepResult(step:SetupStep){
    permissionVersion++
    guide.delivered(step)
    continueSetup()
 }
 private val permission=registerForActivityResult(ActivityResultContracts.RequestPermission()){stepResult(SetupStep.SMS)}
 private val notificationPermission=registerForActivityResult(ActivityResultContracts.RequestPermission()){stepResult(SetupStep.NOTIFICATIONS)}
 private val settingsPage=registerForActivityResult(ActivityResultContracts.StartActivityForResult()){
    val pending=guideSettingsStep
    guideSettingsStep=null
    if(pending!=null)stepResult(pending)else permissionVersion++
 }
 private fun openPage(intent:Intent,fallback:Intent?=null,step:SetupStep?=null){
    if(step==null&&setupActive)pauseSetup("引导已暂停，已有授权保留。")
    guideSettingsStep=step
    try{
        try{settingsPage.launch(intent)}
        catch(e:Exception){settingsPage.launch(fallback?:throw e)}
    }catch(_:Exception){
        guideSettingsStep=null
        val message="系统不支持直达此页面，请打开本应用信息检查权限。"
        if(step!=null){guide.delivered(step);pauseSetup(message)}else notice=message
    }
 }
 private fun appInfo()=Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,android.net.Uri.parse("package:$packageName"))
 private fun batterySettings(step:SetupStep?=null)=openPage(
    Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,android.net.Uri.parse("package:$packageName")),
    appInfo(),step)
 private fun notificationDetails(){val fallback=Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS);if(android.os.Build.VERSION.SDK_INT>=30)openPage(Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS).putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME,ComponentName(this,OtpNotifications::class.java).flattenToString()),fallback)else openPage(fallback)}
 private fun startBackground():Boolean=try{
    BackgroundSyncService.start(this)
    true
 }catch(_:Exception){
    val text="后台同步未启动，请保持应用打开后重试。"
    if(setupActive)pauseSetup(text)else notice=text
    false
 }
 private fun beginSetup(connectionOnly:Boolean){
    if(!guide.begin(RememberedComputers.active.value,Bridge.presentationGeneration.get(),connectionOnly,requests.busy)){
        if(!setupActive)notice="请先完成当前授权。"
        return
    }
    guideOnSettings=home.page==HomePage.Settings
    setupActive=true
    setupText="正在检查已有授权…"
    continueSetup()
 }
 private fun advanceSetup(){
    if(!setupActive||guide.waiting!=null)return
    val step=SetupPolicy.next(facts(),includeSms=!guide.connectionOnly)
    if(step==SetupStep.PAIR){pauseSetup("请先连接电脑。");return}
    if(step==SetupStep.READY){
        setupPrefs.edit().putBoolean("completed",true).apply()
        val inline=guideOnSettings
        pauseSetup("后台连接已开启。")
        if(inline)guideOnSettings=false
        permissionVersion++
        return
    }
    guide.await(step)
    try{
        when(step){
            SetupStep.SMS->{
                setupText="允许接收短信，用于识别并同步验证码。"
                val sms=Manifest.permission.RECEIVE_SMS
                val route=MoriPermissions.destination(true,false,true,setupPrefs.getBoolean("smsAsked",false),
                    shouldShowRequestPermissionRationale(sms))
                if(route==MoriPermissions.SETTINGS)openPage(appInfo(),step=step)
                else{setupPrefs.edit().putBoolean("smsAsked",true).apply();permission.launch(sms)}
            }
            SetupStep.NOTIFICATIONS->{
                setupText="允许通知，用于显示后台运行状态。"
                when(notificationRoute()){
                    MoriPermissions.PROMPT->{
                        setupPrefs.edit().putBoolean("notificationAsked",true).apply()
                        notificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
                    }
                    MoriPermissions.READY->stepResult(step)
                    else->openPage(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(Settings.EXTRA_APP_PACKAGE,packageName),appInfo(),step)
                }
            }
            SetupStep.BATTERY->{setupText="请在系统中允许后台运行。";batterySettings(step)}
            SetupStep.BACKGROUND->{
                setupText="正在启动后台连接…"
                val run=guide.run
                synchronized(Bridge){
                    if(guide.peer!=ComputerAccess.peer(this)||guide.generation!=Bridge.presentationGeneration.get()){
                        pauseSetup("设备已切换，请重新开始设置。")
                        return
                    }
                    if(!startBackground())return
                }
                backgroundJob=lifecycleScope.launch{
                    val started=kotlinx.coroutines.withTimeoutOrNull(5000){BackgroundSyncService.running.first{it}}
                    if(!guide.backgroundFinished(run))return@launch
                    if(started==true)continueSetup()else pauseSetup("后台服务尚未启动，请点击继续设置重试。")
                }
            }
            else->Unit
        }
    }catch(_:Exception){
        guide.delivered(step)
        pauseSetup("系统页面未能打开，请检查应用权限后重试。")
    }
 }
 private val requests by lazy{WorkspaceRequests(this,home)}
 private fun navigate(page:HomePage){home.select(page)}
 private fun setMode(mode:String){
    getSharedPreferences("appearance",0).edit().putString("themeMode",mode).apply()
    theme=mode
    applyFlySystemBars(window)
 }
 override fun onSaveInstanceState(outState:Bundle){
    outState.putInt("workspaceLocation",home.location)
    requests.save(outState)
    outState.putBoolean("setupActive",setupActive)
    outState.putString("setupWaiting",guide.waiting?.name)
    outState.putBoolean("setupOnSettings",guideOnSettings)
    outState.putString("setupPeer",guide.peer)
    outState.putLong("setupGeneration",guide.generation)
    outState.putBoolean("setupConnectionOnly",guide.connectionOnly)
    outState.putString("setupSettingsStep",guideSettingsStep?.name)
    outState.putString("setupText",setupText)
    super.onSaveInstanceState(outState)
 }
 override fun onNewIntent(intent:Intent){
    super.onNewIntent(intent)
    setIntent(intent)
    home.enqueue(intent)
 }
 private fun unlocked()=!getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked
 override fun onWindowFocusChanged(hasFocus:Boolean){
    super.onWindowFocusChanged(hasFocus)
    if(hasFocus){
        applyFlySystemBars(window)
        if(lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED))home.visible=unlocked()
    }
 }
 override fun onResume(){
    super.onResume()
    workspace.syncCalendar()
    val dates=android.content.IntentFilter().apply{
        addAction(Intent.ACTION_DATE_CHANGED)
        addAction(Intent.ACTION_TIME_CHANGED)
        addAction(Intent.ACTION_TIMEZONE_CHANGED)
    }
    if(android.os.Build.VERSION.SDK_INT>=33)registerReceiver(dateChange,dates,android.content.Context.RECEIVER_NOT_EXPORTED)
    else registerReceiver(dateChange,dates)
    home.visible=unlocked()
    TodoReminders.foreground=java.lang.ref.WeakReference(this)
    getSystemService(android.content.ClipboardManager::class.java).addPrimaryClipChangedListener(clipboardListener)
    continueSetup()
    permissionVersion++
    Diagnostics.record(this,"APP_OPENED")
 }
 override fun onPostResume(){
    super.onPostResume()
    if(unlocked()){
        home.visible=true
        requests.consume()
        continueSetup()
    }
 }
 override fun onPause(){
    home.visible=false
    unregisterReceiver(dateChange)
    workspace.hide()
    getSystemService(android.content.ClipboardManager::class.java).removePrimaryClipChangedListener(clipboardListener)
    if(TodoReminders.foreground?.get()===this)TodoReminders.foreground=null
    super.onPause()
 }
 override fun onStop(){
    if(setupActive&&!isChangingConfigurations&&guide.waiting==null)pauseSetup("设置已暂停")
    ForegroundConnection.release(foregroundOwner)
    if(!isChangingConfigurations)FileThumbnails.background()
    super.onStop()
 }
 @Suppress("DEPRECATION","OVERRIDE_DEPRECATION")
 override fun onTrimMemory(level:Int){
    super.onTrimMemory(level)
    if(level>=android.content.ComponentCallbacks2.TRIM_MEMORY_BACKGROUND ||
       level in android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW..android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL){
        FileThumbnails.pressure()
    }
 }
 override fun onCreate(savedInstanceState:Bundle?){
    super.onCreate(savedInstanceState)
    @Suppress("DEPRECATION")
    setTaskDescription(android.app.ActivityManager.TaskDescription("Mori",android.graphics.BitmapFactory.decodeResource(resources,R.drawable.mori_app_icon)))
    enableEdgeToEdge()
    theme=getSharedPreferences("appearance",0).getString("themeMode","light")?.takeIf{it=="dark"||it=="system"}?:"light"
    guideOnSettings=savedInstanceState?.getBoolean("setupOnSettings")==true
    if(savedInstanceState?.getBoolean("setupActive")==true){
        fun step(key:String)=SetupStep.entries.firstOrNull{it.name==savedInstanceState.getString(key)}
        guide.restore(savedInstanceState.getString("setupPeer").orEmpty(),savedInstanceState.getLong("setupGeneration"),
            savedInstanceState.getBoolean("setupConnectionOnly"),step("setupWaiting"))
        setupActive=guide.active
        guideSettingsStep=step("setupSettingsStep")
    }
    setupText=savedInstanceState?.getString("setupText")?:setupText
    requests.restore(savedInstanceState)
    if(savedInstanceState?.containsKey("workspaceLocation")!=true)home.enqueue(intent)
    else home.restore(savedInstanceState.getInt("workspaceLocation"))
    setContent{
        val epoch by Bridge.workspaceEpoch.collectAsState()
        val active by RememberedComputers.active.collectAsState()
        val version=theme
        val dark=when(version){
            "dark"->true
            "system"->androidx.compose.foundation.isSystemInDarkTheme()
            else->false
        }
        MoriTheme(darkOverride=dark){
            WorkspaceLifetimes(active,epoch)
            val maintenanceState=key(active,epoch){rememberSaveableStateHolder()}
            NativeWorkspace(home,workspace,{navigate(HomePage.Setup);beginSetup(true)},::navigate){page,owner->
                maintenanceState.SaveableStateProvider(page.name){Maintenance(page,owner)}
            }
        }
    }
    lifecycleScope.launch{
        try{
            withContext(Dispatchers.IO){
                Bridge.restore(this@MainActivity)
                FileReceiveManager.load(this@MainActivity)
                SentFiles.load(this@MainActivity)
            }
        }catch(e:kotlinx.coroutines.CancellationException){throw e}
        catch(_:Exception){home.failure=true}
        home.ready=true
        withContext(Dispatchers.IO){UpdateManager.cleanupInstalled(this@MainActivity)}
    }
 }

 @Composable private fun WorkspaceLifetimes(active:String,epoch:Long){
     LaunchedEffect(home.ready,home.visible){
         if(home.ready&&home.visible&&!home.failure){
             ForegroundConnection.acquire(this@MainActivity,foregroundOwner)
             TodoReminders.changed(this@MainActivity)
             BackgroundSyncService.restoreOnOpen(this@MainActivity)
             FileTransferService.resumePending(this@MainActivity)
             Diagnostics.refresh(this@MainActivity)
         }
     }
     // Ordinary tab changes must not restart permission and intent jobs.
     // Keep the page/serial guard while a system result can still arrive.
     if(requests.busy||setupActive){
         LaunchedEffect(home.ready,home.visible,home.failure,home.page,home.serial,epoch,active){
             requests.consume()
             continueSetup()
         }
     }
     var previous by remember{mutableLongStateOf(epoch)}
     LaunchedEffect(epoch,active,home.ready,home.visible,home.failure,home.pending){
         if(epoch!=previous){
             if(!setupActive)guideOnSettings=false
             home.clearPrivate()
             previous=epoch
             if(home.visible&&home.ready)ForegroundConnection.refresh(this@MainActivity)
         }
         if(home.pending!=null&&home.ready&&!home.failure&&home.visible){
             consumeRoute(active,epoch)
         }
     }
 }

 private suspend fun consumeRoute(active:String,epoch:Long){
    val request=home.pending?:return
    val serial=home.serial
    val page=home.destination(request)
    val peer=withContext(Dispatchers.IO){runCatching{transferPeer(this@MainActivity)}.getOrDefault("")}
    if(home.serial!=serial||!home.visible||Bridge.presentationGeneration.get()!=epoch||!unlocked())return
    if(request.getBooleanExtra("selfCheckPair",false)){
        home.arrive(HomePage.Todo)
        DeviceMenuCommands.open()
        return
    }
    if(page==HomePage.Files&&!PendingFilesRoute(request.getStringExtra("filesPeer")).ready(active,peer,true,false)){
        android.widget.Toast.makeText(this,"请切换到原电脑查看传输记录",android.widget.Toast.LENGTH_SHORT).show()
        home.pending=null
        return
    }
    val messageSettings=page==HomePage.Settings&&request.getBooleanExtra("openMessageSettings",false)
    if((page==HomePage.Messages||messageSettings)&&request.getStringExtra("noticePeer")?.let{it!=peer||it!=active}==true){
        home.pending=null
        return
    }
    if(page==HomePage.Library&&request.hasExtra("libraryPeer")&&
        (request.getStringExtra("libraryPeer")!=peer||active!=peer||request.getLongExtra("libraryGeneration",-1L)!=epoch)){
        home.pending=null
        android.widget.Toast.makeText(this,"设备已切换，请在当前电脑重新发起。",android.widget.Toast.LENGTH_SHORT).show()
        return
    }
    if(page==HomePage.Todo&&request.hasExtra("missedPeer")){
        if(peer.isEmpty()||peer!=active||request.getStringExtra("missedPeer")!=peer){
            home.pending=null
            return
        }
        home.arrive(HomePage.Todo)
        home.reminderInbox=epoch
        return
    }
    val target=if(page==HomePage.Todo&&active==peer&&peer.isNotEmpty()){
        withContext(Dispatchers.IO){
            val alarm=TodoReminders.ringing.value?.event?.takeIf{it.matches(request)&&it.peer==peer&&it.generation==epoch}
            TodoDestination.from(alarm?.target(this@MainActivity)?:TodoWidget.navigationTarget(this@MainActivity,request))
        }
    }else null
    if(home.serial==serial&&home.visible&&unlocked()&&Bridge.presentationGeneration.get()==epoch&&RememberedComputers.active.value==active){
        if(page==HomePage.Files&&request.getBooleanExtra("openFiles",false)&&
            active.isNotEmpty()&&request.getStringExtra("filesPeer")==active){
            val memory=workspace.bind(active,epoch)
            if(request.getBooleanExtra("openSent",false)){
                val item=FileTransferService.state.value.takeIf{it.busy&&FileTransferService.outgoingBatch.peer==active}
                memory.openSent(active,item?.transferId.orEmpty())
            }else{
                val id=request.getStringExtra("receivedId").orEmpty()
                val at=request.getLongExtra("receivedAt",0)
                memory.openReceived(active,id,at)
            }
        }
        if(messageSettings)home.messageSettings() else home.arrive(page,target)
    }
 }

 @Composable private fun Maintenance(page:HomePage,owner:HomeScope){
  val state by Bridge.state.collectAsState()
  val background by BackgroundSyncService.running.collectAsState()
  val exempt=remember(permissionVersion){getSystemService(android.os.PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)}
  val sms=remember(permissionVersion){checkSelfPermission(Manifest.permission.RECEIVE_SMS)==PackageManager.PERMISSION_GRANTED}
  val notifications=remember(permissionVersion){(android.os.Build.VERSION.SDK_INT<33||checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED)&&getSystemService(NotificationManager::class.java).areNotificationsEnabled()}
  LaunchedEffect(notice){
    if(notice.isNotEmpty()){
        android.widget.Toast.makeText(this@MainActivity,notice,android.widget.Toast.LENGTH_SHORT).show()
        notice=""
    }
  }
  val settings=page==HomePage.Settings
  val colors=MaterialTheme.colorScheme
  val panelColors=if(settings)colors.copy(surfaceContainer=colors.surface)else colors
  val inset=if(androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp>=820)36.dp else 20.dp
  MaterialTheme(colorScheme=panelColors,typography=MaterialTheme.typography,shapes=MaterialTheme.shapes){
  Box(Modifier.fillMaxSize().background(if(settings)colors.background else colors.surface),
      contentAlignment=androidx.compose.ui.Alignment.TopCenter){
  Column(Modifier.widthIn(max=960.dp).fillMaxSize()
      .verticalScroll(rememberScrollState()).padding(start=inset,
            end=with(androidx.compose.ui.platform.LocalDensity.current){slot(inset,inset)},top=14.dp,bottom=if(settings)32.dp else 14.dp),
            verticalArrangement=Arrangement.spacedBy(if(settings)0.dp else 14.dp)){
    when(page){
        HomePage.Settings->{
            val names by RememberedComputers.rows.collectAsState()
            val computer=names.firstOrNull{it.id==owner.peer}?.name.orEmpty()
            val wanted=remember(background,permissionVersion){BackgroundSyncService.wanted(this@MainActivity)}
            val listener=remember(permissionVersion){
                getSystemService(NotificationManager::class.java).isNotificationListenerAccessGranted(
                    ComponentName(this@MainActivity,OtpNotifications::class.java))
            }
            val current=SetupFacts(owner.peer.isNotEmpty(),sms,notifications,exempt,background)
            val plan=MoriPermissions.settingsPlan(current,wanted,setupActive,guide.waiting!=null,listener)
            val blocked=state.busy||requests.busy||setupActive
            val pair:()->Unit={navigate(HomePage.Todo);DeviceMenuCommands.open()}
            if(plan and 4!=0){
                SettingsHeading("互联",first=true)
                MoriGroup{MoriRow("连接电脑",onClick=pair)}
                val audio=checkSelfPermission(Manifest.permission.RECORD_AUDIO)==PackageManager.PERMISSION_GRANTED
                if(notifications||exempt||sms||listener||audio){
                    SettingsHeading("已授权")
                    MoriGroup{
                        if(notifications)PermissionRow("通知",true,!blocked,::openNotifications)
                        if(exempt)PermissionRow("后台运行",true,!blocked){batterySettings()}
                        if(sms)PermissionRow("短信接收",true,!blocked,::openSms)
                        if(listener)PermissionRow("通知访问",true,!blocked,::notificationDetails)
                        if(audio)PermissionRow("投屏声音",true,!blocked,::mirrorAudio)
                    }
                }
            }else{
                BackgroundPermissions(plan,current,wanted,blocked,setupActive,
                    if(guideOnSettings&&(setupActive||plan and 8==0))setupText else "",
                    pair,{beginSetup(true)},{pauseSetup("设置已暂停")},::openNotifications,
                    {batterySettings()},{changeBackground(owner,it)})
                SettingsHeading(if(computer.isNotEmpty())"互联 · $computer" else "互联")
                LinkPermissions(owner,permissionVersion,blocked,changed={permissionVersion++},
                    accessibility={openPage(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
                        .putExtra(":settings:fragment_args_key",ComponentName(this@MainActivity,MoriAccessibilityService::class.java).flattenToString()),appInfo())},
                    permissionAudio=::mirrorAudio,
                    overlay={openPage(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION,android.net.Uri.parse("package:"+packageName)),appInfo())},
                    library={navigate(HomePage.Library)},messageDetails=home.content==HomePage.Messages,
                    verification={VerificationPermissions(owner.peer,plan,sms,listener,!blocked,::openSms,::notificationDetails)})
            }
            SettingsHeading("外观")
            MoriGroup(inset=false){
                ThemeChoices(theme,::setMode)
            }
            SettingsHeading("更多")
            val currentVersion=remember{UpdateManager.version(this@MainActivity)}
            MoriGroup{
                MoriRow("存储与清理"){navigate(HomePage.Storage)}
                MoriLine()
                MoriRow("连接自检"){navigate(HomePage.Diagnostics)}
                MoriLine()
                MoriRow("软件更新","v$currentVersion"){navigate(HomePage.Updates)}
            }
        }
        HomePage.Library->LibraryPermissions(owner,requests,permissionVersion)
        HomePage.Storage->StoragePanel(owner)
        HomePage.Diagnostics->DiagnosticsPanel(owner){
            navigate(HomePage.Todo)
            DeviceMenuCommands.open()
        }
        HomePage.Updates->UpdatesPanel(owner,requests)
        HomePage.Setup->{
            val enabled=!setupActive&&!state.busy&&!requests.busy
            val step=SetupPolicy.connectionStep(SetupFacts(owner.peer.isNotEmpty(),sms,notifications,exempt,background))
            if(step==SetupStep.PAIR){
                Button(onClick={navigate(HomePage.Todo);DeviceMenuCommands.open()},enabled=enabled,
                    modifier=Modifier.fillMaxWidth().heightIn(min=48.dp)){Text("连接电脑")}
            } else {
                SettingsHeading("后台连接",first=true)
                MoriGroup{
                    GuideRow("显示通知","显示连接状态与收到的提醒",notifications,
                        setupActive&&guide.waiting==SetupStep.NOTIFICATIONS,enabled,::openNotifications)
                    MoriLine()
                    GuideRow("后台运行","允许锁屏后继续维持连接",exempt,
                        setupActive&&guide.waiting==SetupStep.BATTERY,enabled){batterySettings()}
                    // Keep Stop reachable when a grant is revoked while running.
                    if(background){
                        MoriLine()
                        LinkSwitch("后台连接",true,"",enabled){on->
                            if(!on){
                                changeBackground(owner,false)
                                setupText="后台连接已关闭。"
                            }
                        }
                    }
                }
                if(!background){
                    Button(onClick={beginSetup(true)},enabled=enabled,modifier=Modifier.fillMaxWidth().heightIn(min=48.dp)){
                        Text(if(setupActive)"正在设置…" else if(step==SetupStep.BACKGROUND)"开启后台连接" else "继续设置后台连接")
                    }
                }
                if(setupActive||setupText!="已允许的步骤会自动跳过，只需在系统弹窗中确认。"){
                    Text(setupText,style=MaterialTheme.typography.bodySmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if(setupActive)TextButton(onClick={pauseSetup("设置已暂停")}){Text("暂停")}
                if(!exempt && (android.os.Build.MANUFACTURER.equals("vivo",true)||android.os.Build.BRAND.equals("iqoo",true))){
                    Text("锁屏收不到时，请在系统中允许后台高耗电。",style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
                }
                SettingsHeading("验证码提醒 · 可选")
                MoriGroup{
                    GuideRow("接收短信","仅用于识别新收到的验证码，不读取短信历史",sms,
                        setupActive&&guide.waiting==SetupStep.SMS,enabled,::openSms)
                    MoriLine()
                    MoriRow("通知备用通道"){notificationDetails()}
                }
                MoriGroup{MoriRow("系统应用设置"){openPage(appInfo())}}
            }
        }
        else->Unit
    }
  }
  }
  }
 }
}
