package dev.mori

internal data class SyncNotificationState(
 val online:Boolean,
 val title:String,
 val subtitle:String,
 val badge:String,
 val todoActionLabel:String,
)

internal object SyncNotificationPresentation {
 fun build(
  connected:Boolean,
  peerName:String,
  clipboardEnabled:Boolean,
  todoPending:Int,
  locked:Boolean,
 ):SyncNotificationState {
  val cleanPeer=peerName.trim()
  val title=if(connected&&cleanPeer.isNotEmpty())"已连 $cleanPeer" else "设备同步已开启"
  val badge=if(connected)"在线" else "待命"
  val display = MoriLink.notification(connected, clipboardEnabled, todoPending, locked)
  val visiblePending = (display ushr 32).toInt()
  val subtitle = when (display.toInt()) {
   1 -> "锁屏保护中 · 后台同步就绪"
   2 -> "剪贴板互通 · 今日待办 $visiblePending 项"
   3 -> "剪贴板互通 · 验证码就绪"
   4 -> "验证码与待办同步"
   5 -> "局域网待命 · 今日待办 $visiblePending 项"
   else -> "局域网待命 · 点击打开"
  }
  val todoActionLabel=if(visiblePending>0)"待办 · $visiblePending" else "待办"
  return SyncNotificationState(
   online=connected,
   title=title,
   subtitle=subtitle,
   badge=badge,
   todoActionLabel=todoActionLabel,
  )
 }
}
