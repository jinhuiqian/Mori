package dev.mori
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.app.Notification
import android.os.PowerManager
import android.os.SystemClock
import java.util.concurrent.Executors
private val pool=Executors.newSingleThreadExecutor()
private fun deliver(c:Context,text:String,epoch:Long,finish:()->Unit={}){
 val code=Otp.extract(text)
 if(code==null){Diagnostics.record(c,"NOT_OTP");finish();return}
 val source=Otp.source(text,code)
 val created=SystemClock.elapsedRealtime()
 val sentAt=System.currentTimeMillis()
 Diagnostics.record(c,"OTP_MATCHED")
 val wake=c.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Mori:delivery")
 try{wake.acquire(10000)}catch(e:SecurityException){Diagnostics.record(c,"WAKE_PERMISSION_MISSING")}
 // The asynchronous queue never owns the message body. Preserve the original
 // deadline and connection generation even if another task is still finishing.
 pool.execute {
  try {
   ReliableDelivery.enqueue(c.applicationContext,code,source,epoch,created,sentAt)
  } catch (_:Exception) {
   Diagnostics.record(c,"DELIVERY_EXCEPTION")
  } finally {
   if(wake.isHeld)runCatching{wake.release()}
   finish()
  }
 }
}
class SmsReceiver:BroadcastReceiver(){
 override fun onReceive(c:Context,i:Intent){
  if(i.action!=Telephony.Sms.Intents.SMS_RECEIVED_ACTION)return
  val epoch=Bridge.presentationGeneration.get()
  if(!Bridge.paired(c))return
  Diagnostics.record(c,"SMS_RECEIVED")
  val text=try{Telephony.Sms.Intents.getMessagesFromIntent(i).joinToString(""){it.messageBody?:""}}catch(e:Exception){Diagnostics.record(c,"SMS_PARSE_FAILED");return}
  val pending=goAsync();deliver(c,text,epoch){pending.finish()}
 }
}
class OtpNotifications:NotificationListenerService(){
 override fun onNotificationPosted(s:StatusBarNotification){
  val epoch=Bridge.presentationGeneration.get()
  if(s.packageName==packageName || !Bridge.paired(this))return
  val current=runCatching{Telephony.Sms.getDefaultSmsPackage(this)}.getOrNull()
  if(!Otp.fromDefaultApp(s.packageName,current,s.user==android.os.Process.myUserHandle()))return
  Diagnostics.record(this,"NOTIFICATION_RECEIVED")
  val e=s.notification.extras;val text=(e.getCharSequence(Notification.EXTRA_BIG_TEXT)?:e.getCharSequence(Notification.EXTRA_TEXT))?.toString()?:return
  deliver(applicationContext,text,epoch)
 }
}
