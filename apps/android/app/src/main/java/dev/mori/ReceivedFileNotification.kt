package dev.mori

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent

internal object ReceivedFileNotification {
 const val ID=71
 fun build(c:Context,peer:String?=null,id:String?=null,at:Long=0):Notification {
  val channel=AlertChannels.receivedFiles(c)
  val intent=Intent(c,MainActivity::class.java).putExtra("openFiles",true)
   .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
  if(peer!=null)intent.putExtra("filesPeer",peer)
  if(!id.isNullOrBlank()&&at>0)intent.putExtra("receivedId",id).putExtra("receivedAt",at)
  val open=PendingIntent.getActivity(c,ID,intent,PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
  return Notification.Builder(c,channel).setSmallIcon(NotificationBrand.small(c))
   .setContentTitle("文件已收到").setContentText("文件已保存 · 点击查看")
   .setCategory(Notification.CATEGORY_EVENT).setVisibility(Notification.VISIBILITY_PRIVATE)
   .setOnlyAlertOnce(false).setContentIntent(open).setAutoCancel(true).build()
 }
 fun show(c:Context,peer:String?=null,id:String?=null,at:Long=0){
  c.getSystemService(NotificationManager::class.java).notify(ID,build(c,peer,id,at))
 }
}
