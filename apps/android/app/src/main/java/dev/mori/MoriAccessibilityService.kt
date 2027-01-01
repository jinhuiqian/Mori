package dev.mori

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.*
import android.content.*
import android.graphics.Path
import android.os.*
import android.view.*
import android.view.accessibility.AccessibilityEvent
import org.json.JSONObject

class MoriAccessibilityService:AccessibilityService(){
 companion object{@Volatile var current:MoriAccessibilityService?=null;private set}
 private val pointer=RemotePointer(this)
 internal fun cancelPointer()=pointer.cancel()
 internal var remoteInput:RemoteInput?=null;private set
 @android.annotation.TargetApi(33) override fun onCreateInputMethod():android.accessibilityservice.InputMethod=RemoteInput(this).also{remoteInput=it}
 internal fun inputState():RemoteInputState=if(Build.VERSION.SDK_INT>=33)remoteInput?.state?:RemoteInputState(reason="unavailable")else RemoteInputState(reason="unavailable")
 internal fun refreshInput(){if(Build.VERSION.SDK_INT>=33)remoteInput?.refresh()}
 internal fun revokeInputLease(){if(Build.VERSION.SDK_INT>=33)remoteInput?.revokeLease()}
 internal fun resetInputLease(){if(Build.VERSION.SDK_INT>=33)remoteInput?.resetLease()}
 internal fun applyInput(command: JSONObject): String {
  if (Build.VERSION.SDK_INT < 33 || current !== this ||
      MirrorService.current?.pointerAllowed(command.optInt("generation",-1)) != true) return "not_available"
  return remoteInput?.execute(command) ?: "unavailable"
 }
 internal fun pointerIdle()=pointer.isIdle
 private var lastCapture=0L
 override fun onServiceConnected(){current=this}
 override fun onDestroy(){pointer.cancel();if(current===this)current=null;super.onDestroy()}
 override fun onInterrupt(){pointer.cancel()}
 override fun onAccessibilityEvent(event:AccessibilityEvent?){
  if(event==null||event.packageName==packageName||!CompanionLink.canCapture(this))return
  if(!getSystemService(PowerManager::class.java).isInteractive)return
  val label=(event.text?.joinToString(" ").orEmpty()+" "+event.contentDescription?.toString().orEmpty()).trim()
  val copy=when(event.eventType){
   AccessibilityEvent.TYPE_VIEW_CLICKED->label.length<100&&Regex("(^|\\s)(复制|拷贝|剪切|copy|cut)(\\s|$)",RegexOption.IGNORE_CASE).containsMatchIn(label)
   AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED->label.length<100&&(label.contains("已复制")||label.contains("复制成功")||label.contains("copied",true))
   else->false
  }
  if(!copy||SystemClock.elapsedRealtime()-lastCapture<500)return;lastCapture=SystemClock.elapsedRealtime();CompanionLink.detected()
  val capturePeer=runCatching{transferPeer(this)}.getOrNull()?:return;val captureEpoch=Bridge.presentationGeneration.get()
  Handler(Looper.getMainLooper()).postDelayed({if(CompanionLink.canCapture(this)&&Bridge.presentationGeneration.get()==captureEpoch&&runCatching{transferPeer(this)==capturePeer}.getOrDefault(false))try{startActivity(Intent(this,ClipboardCaptureActivity::class.java).putExtra("historyPeer",capturePeer).putExtra("historyEpoch",captureEpoch).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION))}catch(_:Exception){CompanionLink.state.value=CompanionLink.state.value.copy(capture="系统阻止后台读取，请打开互通页面检查授权")}},100)
 }
 fun execute(data:JSONObject):Boolean{
  if(!MirrorService.state.value.active||!CompanionLink.control(this)||getSystemService(KeyguardManager::class.java).isKeyguardLocked)return false
  return try{when(data.optString("kind")){
   "pointer"->pointer.accept(data)
   "action"->performGlobalAction(when(data.optString("action")){"back"->GLOBAL_ACTION_BACK;"home"->GLOBAL_ACTION_HOME;"recent"->GLOBAL_ACTION_RECENTS;else->return false})
   "text"->{val text=data.optString("text");if(text.length>4096)return false;val node=rootInActiveWindow?.findFocus(android.view.accessibility.AccessibilityNodeInfo.FOCUS_INPUT)?:return false;if(!node.isEditable||node.isPassword)return false;node.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_SET_TEXT,Bundle().apply{putCharSequence(android.view.accessibility.AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,text)})}
   "gesture"->{val x=data.optDouble("x",Double.NaN);val y=data.optDouble("y",Double.NaN);val ex=data.optDouble("endX",Double.NaN);val ey=data.optDouble("endY",Double.NaN);if(listOf(x,y,ex,ey).any{!it.isFinite()||it !in 0.0..1.0})return false;val bounds=if(Build.VERSION.SDK_INT>=30)getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds else android.graphics.Rect(0,0,resources.displayMetrics.widthPixels,resources.displayMetrics.heightPixels);val path=Path().apply{moveTo(screenPixel(x,bounds.width()),screenPixel(y,bounds.height()));if(kotlin.math.abs(ex-x)+kotlin.math.abs(ey-y)>.005)lineTo(screenPixel(ex,bounds.width()),screenPixel(ey,bounds.height()))};dispatchGesture(GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(path,0,data.optLong("duration",120).coerceIn(60,1200))).build(),null,null)}
   else->false
  }}catch(_:Exception){false}
 }
}

class ClipboardCaptureActivity:Activity(){
 private val handler=Handler(Looper.getMainLooper());private var taken=false
 private fun currentPair()=intent.getLongExtra("historyEpoch",-1)==Bridge.presentationGeneration.get()&&runCatching{intent.getStringExtra("historyPeer")==transferPeer(this)}.getOrDefault(false)
 override fun onCreate(state:Bundle?){super.onCreate(state);if(!currentPair()||!CompanionLink.canCapture(this)){finish();return};window.setLayout(1,1);window.setGravity(Gravity.TOP or Gravity.START);window.addFlags(WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL);window.attributes=window.attributes.apply{dimAmount=0f};setContentView(View(this));handler.postDelayed({finish()},400)}
 override fun onWindowFocusChanged(focus:Boolean){super.onWindowFocusChanged(focus);if(focus&&!taken){taken=true;handler.postDelayed({if(currentPair())CompanionLink.capture(this,"自动捕获");finish()},50)}}
 override fun onDestroy(){handler.removeCallbacksAndMessages(null);super.onDestroy()}
 override fun finish(){super.finish();@Suppress("DEPRECATION") overridePendingTransition(0,0)}
}
