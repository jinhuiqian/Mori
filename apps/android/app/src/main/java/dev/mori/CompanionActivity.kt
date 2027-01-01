package dev.mori

import android.app.*
import android.content.*
import android.media.projection.*
import android.net.Uri
import android.os.*
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.dp

class CompanionActivity:ComponentActivity(){
 private val quick get()=intent.getBooleanExtra("quick",intent.getBooleanExtra("mirror",false))
 private var permissionTick by mutableIntStateOf(0)
 private var notice by mutableStateOf("")
 private var consent: MirrorConsent? = null
 private var consentResumeSession=""
 private var mirrorStarted=false
 private val foregroundOwner="mirror-consent-${java.util.UUID.randomUUID()}"
 private val phoneRequest get()=intent.getStringExtra("phoneMirrorRequest").orEmpty()
 private val desktopNotice get()=intent.getStringExtra("mirrorNotice").orEmpty()
 override fun onDestroy(){
  if(isFinishing && (phoneRequest.isNotEmpty() || desktopNotice.isNotEmpty())){
   CompanionLink.finishMirrorConsent(MirrorConsent.read(intent).peer,phoneRequest,desktopNotice,mirrorStarted)
  }
  ForegroundConnection.release(foregroundOwner)
  super.onDestroy()
 }
 private val projectionResult = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
  val expected = consent
  val resume = consentResumeSession
  val permission = result.data
  consent = null
  consentResumeSession = ""
  if (result.resultCode != RESULT_OK || permission == null) {
   notice = if (resume.isNotEmpty()) "已取消恢复，投屏仍暂停" else "已取消投屏"
  } else if (expected == null || !canShare(expected) ||
      (resume.isNotEmpty() && (MirrorService.current?.resumeSession != resume || !MirrorService.state.value.needsConsent))) {
   notice = "投屏或连接设备已变化，请重新开始投屏"
  } else try {
   ForegroundConnection.acquire(this,"mirror-service")
   val service = expected.restrict(controlAvailable()).attach(Intent(this,MirrorService::class.java))
       .putExtra("grant",permission)
   if (resume.isNotEmpty()) service.setAction("resume_capture").putExtra("resumeSession",resume)
   androidx.core.content.ContextCompat.startForegroundService(this, service)
   mirrorStarted = true
  } catch (_: Exception) {
   if (resume.isEmpty()) ForegroundConnection.release("mirror-service")
   notice = "未能启动投屏，请保持应用打开重试"
  }
  finishQuick()
 }
 private fun finishQuick() {
  if (!quick) return
  if (notice.isNotEmpty()) android.widget.Toast.makeText(this,notice,android.widget.Toast.LENGTH_SHORT).show()
  finish()
 }
 private fun canShare(target: MirrorConsent): Boolean {
  if ((phoneRequest.isNotEmpty() || desktopNotice.isNotEmpty()) &&
      !CompanionLink.currentMirror(target.peer,phoneRequest,desktopNotice)) return false
  val deadline = intent.getLongExtra("mirrorUntil",Long.MAX_VALUE)
  return target.current(this) && SystemClock.elapsedRealtime() < deadline &&
    !getSystemService(KeyguardManager::class.java).isDeviceLocked
 }
 private fun controlAvailable() = CompanionLink.control(this) && MoriAccessibilityService.current != null
 private val audioPermission=registerForActivityResult(ActivityResultContracts.RequestPermission()){ allowed ->
  permissionTick++
  if (!allowed) notice = "投屏声音未开启"
 }
 private fun allowAudio(){
  getSharedPreferences("companion",0).edit().putBoolean("audioAsked",true).apply()
  audioPermission.launch(android.Manifest.permission.RECORD_AUDIO)
 }
 private val clipboardListener=ClipboardManager.OnPrimaryClipChangedListener{CompanionLink.capture(this,"前台复制")}
 override fun onCreate(savedInstanceState:Bundle?) {
  if(quick)setTheme(R.style.Theme_Mori_ClipboardCapture)
  super.onCreate(savedInstanceState)
  ForegroundConnection.acquire(this,foregroundOwner)
  if (savedInstanceState != null && savedInstanceState.containsKey("consentPeer")) {
   consent = MirrorConsent(savedInstanceState.getString("consentPeer").orEmpty(),
       savedInstanceState.getLong("consentGeneration",-1), savedInstanceState.getBoolean("consentControl",false))
   consentResumeSession = savedInstanceState.getString("consentResumeSession").orEmpty()
  }
  if(!quick){enableEdgeToEdge();setContent{MoriTheme{Content()}}}
  if(savedInstanceState==null&&intent.getBooleanExtra("mirror",false)) window.decorView.post{beginMirror()}
 }
 override fun onSaveInstanceState(outState:Bundle){
  consent?.let {
   outState.putString("consentPeer",it.peer)
   outState.putLong("consentGeneration",it.selection)
   outState.putBoolean("consentControl",it.control)
   outState.putString("consentResumeSession",consentResumeSession)
  }
  super.onSaveInstanceState(outState)
 }
 override fun onResume(){super.onResume();permissionTick++;getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(clipboardListener);if(BackgroundSyncService.wanted(this))CompanionLink.start(this)}
 override fun onPause(){getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(clipboardListener);super.onPause()}
 private fun open(intent:Intent){try{startActivity(intent)}catch(_:Exception){notice="系统无法直达，请从应用信息打开对应权限"}}
 private fun accessibility(){open(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).putExtra(":settings:fragment_args_key",ComponentName(this,MoriAccessibilityService::class.java).flattenToString()))}
 private fun beginMirror() {
  val target = MirrorConsent.read(intent)
  val resume = intent.getStringExtra("resumeSession").orEmpty()
  val status = MirrorService.state.value
  if (!canShare(target)) {
   notice = "投屏邀请已失效，请重新发起"
   finishQuick()
   return
  }
  if (resume.isNotEmpty() && (MirrorService.current?.resumeSession != resume || !status.needsConsent)) {
   notice = "原投屏已结束，请重新开始"
   finishQuick()
   return
  }
  if (status.active && resume.isEmpty()) {
   notice = if (status.needsConsent) "请从当前投屏通知恢复共享" else "投屏已在进行中"
   finishQuick()
   return
  }
  consent = target.restrict(controlAvailable())
  consentResumeSession = resume
  val manager = getSystemService(MediaProjectionManager::class.java)
  try {
   projectionResult.launch(if(Build.VERSION.SDK_INT>=34)
     manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
    else manager.createScreenCaptureIntent())
  } catch (_: Exception) {
   notice = "无法打开系统共享确认，请重试"
   finishQuick()
  }
 }
 @Composable private fun Content(){
  val state by CompanionLink.state.collectAsState();val enabled=remember(permissionTick){CompanionLink.enabled(this)};val control=remember(permissionTick){CompanionLink.control(this)};val access=MoriAccessibilityService.current!=null
  Surface(color=MaterialTheme.colorScheme.background,modifier=Modifier.fillMaxSize().navigationBarsPadding()){Column(Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState()).padding(horizontal=24.dp),verticalArrangement=Arrangement.spacedBy(18.dp)){
   MoriHeader("设备互通",onBack={finish()})
   MoriGroup{Row(Modifier.fillMaxWidth().heightIn(min=58.dp),verticalAlignment=Alignment.CenterVertically){Text("跨设备粘贴",Modifier.weight(1f));MoriSwitch(label="跨设备粘贴",checked=enabled,onCheckedChange={value->CompanionLink.setEnabled(this@CompanionActivity,value);permissionTick++;if(value){try{BackgroundSyncService.start(this@CompanionActivity)}catch(_:Exception){notice="请先开启后台同步"};if(!access)accessibility()}})}}
   MoriGroup{Row(Modifier.fillMaxWidth().heightIn(min=58.dp),verticalAlignment=Alignment.CenterVertically){Text("允许电脑控制",Modifier.weight(1f));MoriSwitch(label="允许电脑控制",checked=control,onCheckedChange={value->CompanionLink.setControl(this@CompanionActivity,value);permissionTick++;if(value&&!access)accessibility()})};MoriLine();MoriRow("声音权限",if(checkSelfPermission(android.Manifest.permission.RECORD_AUDIO)==android.content.pm.PackageManager.PERMISSION_GRANTED)"已允许" else "去允许"){if(checkSelfPermission(android.Manifest.permission.RECORD_AUDIO)!=android.content.pm.PackageManager.PERMISSION_GRANTED)allowAudio()else open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:$packageName")))}}
   if((enabled||control)&&!access)MoriGroup{MoriRow("允许无障碍服务","去开启"){accessibility()}}
   if(enabled&&!Settings.canDrawOverlays(this@CompanionActivity)&&state.capture.contains("阻止"))MoriGroup{MoriRow("剪贴板读取受限","查看授权"){open(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION,Uri.parse("package:$packageName")))}}
   if(notice.isNotEmpty())Text(notice,color=MaterialTheme.colorScheme.primary,style=MaterialTheme.typography.bodyMedium)
   Spacer(Modifier.height(16.dp))
  }}
 }
}
