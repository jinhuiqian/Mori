package dev.mori

import android.app.*
import android.content.Context
import android.content.Intent
import android.provider.Settings

/** Banners and sound are independent. Never erase a user's system channel choices. */
internal object AlertChannels {
 fun codex(c:Context,type:String,audible:Boolean)=ensure(c,"codex_${type}_${if(audible)"sound"else"silent"}","Codex 提醒"+(if(audible)" · 提示音"else" · 静音"),audible)
 fun mirrorRequests(c:Context)=ensure(c,"mirror_request","投屏邀请",true)
 fun receivedFiles(c:Context)=ensure(c,"files_received","收到文件",true)
 fun librarySetup(c:Context)=ensure(c,"library_setup","相册与文件授权",true)
 internal fun ensure(c:Context,legacy:String,name:String,audible:Boolean):String {
  val manager=c.getSystemService(NotificationManager::class.java);val id=legacy+"_banner_v2"
  if(manager.getNotificationChannel(id)!=null)return id
  val old=manager.getNotificationChannel(legacy)
  val importance=AlertChannelPolicy.importance(old?.importance,old?.hasUserSetImportance()==true,NotificationManager.IMPORTANCE_HIGH)
  val channel=NotificationChannel(id,name,importance)
  channel.description="亮屏时显示顶部横幅，锁屏显示遵循系统设置"
  channel.lockscreenVisibility=Notification.VISIBILITY_PRIVATE
  if(!audible){channel.setSound(null,null);channel.enableVibration(false)}else if(old!=null){channel.setSound(old.sound,old.audioAttributes);channel.enableVibration(old.shouldVibrate());old.vibrationPattern?.let{channel.vibrationPattern=it}}
  manager.createNotificationChannel(channel);return id
 }
 fun activeCodex(c:Context):String {val p=c.getSharedPreferences("messages",0);return codex(c,"windows",p.getBoolean("sound_windows",CodexMessages.sound(c,"question")||CodexMessages.sound(c,"complete")))}
 fun settings(c:Context,channel:String){val intent=Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE,c.packageName).putExtra(Settings.EXTRA_CHANNEL_ID,channel).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
  try{c.startActivity(intent)}catch(_:android.content.ActivityNotFoundException){c.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE,c.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))}
 }
 fun status(c:Context,channel:String):String {val manager=c.getSystemService(NotificationManager::class.java);return when{!manager.areNotificationsEnabled()->"系统通知未允许";(manager.getNotificationChannel(channel)?.importance?:0)<NotificationManager.IMPORTANCE_HIGH->"横幅被系统限制";else->"顶部横幅与锁屏"}}
}
