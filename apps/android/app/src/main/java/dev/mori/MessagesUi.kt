package dev.mori
import android.app.*
import android.content.*
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import java.security.MessageDigest

data class CodexMessage(val id:String,val type:String,val at:Long,val title:String="",val body:String="",val peer:String="")
object CodexMessages {
 val items=MutableStateFlow<List<CodexMessage>>(emptyList())
 fun enabled(c:Context)=c.getSharedPreferences("messages",0).getBoolean("codex",true)
 fun sound(c:Context,type:String)=c.getSharedPreferences("messages",0).getBoolean("sound_$type",true)
 fun title(type:String)=if(type=="question")"Codex 需要你回答"else"Codex 本轮已完成"
 fun receive(c:Context,item:JSONObject):Boolean=receiveStatus(c,item) !in setOf("blocked","channel_blocked")
 @Synchronized fun receiveStatus(c:Context,item:JSONObject,expectedPeer:String?=null):String{
  val peer=runCatching{transferPeer(c)}.getOrDefault("")
  if(expectedPeer!=null&&expectedPeer!=peer)return "ignored"
  val id=item.optString("id");val type=item.optString("type");val at=item.optLong("at")
  val prefs=c.getSharedPreferences("codex-receipts",0)
  val prior=prefs.getString("ordered-v2",null)?:prefs.getStringSet("ids",emptySet()).orEmpty()
    .asSequence().filter{it.length==64}.take(128).joinToString("\n")
  val receipts=MoriNotices.receive(id,type,at,System.currentTimeMillis(),peer,enabled(c),prior)?:return "ignored"
  if(receipts=="disabled"||receipts=="duplicate")return receipts
  val manager=c.getSystemService(NotificationManager::class.java)
  if((Build.VERSION.SDK_INT>=33&&c.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED)||!manager.areNotificationsEnabled())return "blocked"
  val audible=if(type=="windows")c.getSharedPreferences("messages",0).getBoolean("sound_windows",sound(c,"question")||sound(c,"complete"))else sound(c,type);val channel=AlertChannels.codex(c,type,audible)
  if(manager.getNotificationChannel(channel)?.importance==NotificationManager.IMPORTANCE_NONE)return "channel_blocked"
  val heading=if(type=="windows")item.optString("title").take(160).ifBlank{"Codex"}else title(type)
  val body=if(type=="windows")item.optString("body").take(800)else if(type=="question")"有一个问题等待你确认，请回到电脑查看。"else"本轮工作已结束，请回到电脑查看结果。"
  val intent=Intent(c,NativeNotificationActivity::class.java)
  intent.putExtra("openMessages",true).setData(android.net.Uri.parse("mori://notification/$id"))
    .putExtra("noticeId",id).putExtra("noticeType",type).putExtra("noticeAt",at).putExtra("noticeTitle",heading).putExtra("noticeBody",body).putExtra("noticePeer",peer)
    .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
  val pending=PendingIntent.getActivity(c,611,intent,PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val notification=Notification.Builder(c,channel).setSmallIcon(NotificationBrand.small(c)).setContentTitle(heading).setContentText(body).setStyle(Notification.BigTextStyle().bigText(body)).setContentIntent(pending).setCategory(Notification.CATEGORY_MESSAGE).setAutoCancel(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(Notification.Builder(c,channel).setSmallIcon(NotificationBrand.small(c)).setContentTitle("Mori · Codex 提醒").setContentText("解锁查看").build()).build()
  try{manager.notify(id,611,notification)}catch(_:SecurityException){return "blocked"}
  prefs.edit().putString("ordered-v2",receipts).putStringSet("ids",MoriNotices.legacyIds(receipts)).apply()
  items.value=(listOf(CodexMessage(id,type,at,heading,body,peer))+items.value).take(50)
  return "shown"
 }
 @Synchronized fun clear(c:Context){val manager=c.getSystemService(NotificationManager::class.java);manager.activeNotifications.filter{it.id==611&&it.tag?.matches(Regex("[A-Fa-f0-9]{64}"))==true}.forEach{manager.cancel(it.tag,611)};items.value=emptyList()}
 @Synchronized fun clearPeer(c:Context,peer:String){
  if(peer.isEmpty())return
  val (shown,other)=items.value.partition{it.peer==peer}
  val manager=c.getSystemService(NotificationManager::class.java)
  shown.forEach{manager.cancel(it.id,611)}
  items.value=other
 }
 @Synchronized fun remove(c:Context,id:String):Boolean{if(items.value.none{it.id==id})return false;c.getSystemService(NotificationManager::class.java).cancel(id,611);items.value=items.value.filterNot{it.id==id};return true}
 // Only the non-exported notification entry activity calls this. No public
 // launcher extras are trusted as message content; no new history store exists.
 @Synchronized internal fun restoreTapped(c:Context,intent:Intent){
  if(!enabled(c))return
  val id=intent.getStringExtra("noticeId").orEmpty();val type=intent.getStringExtra("noticeType").orEmpty()
  val peer=intent.getStringExtra("noticePeer").orEmpty();val at=intent.getLongExtra("noticeAt",0)
  if(peer!=runCatching{transferPeer(c)}.getOrDefault("")||!MoriNotices.restore(id,type,at,System.currentTimeMillis(),peer))return
  val title=intent.getStringExtra("noticeTitle").orEmpty().take(160);val body=intent.getStringExtra("noticeBody").orEmpty().take(800)
  items.value=(listOf(CodexMessage(id,type,at,title,body,peer))+items.value.filterNot{it.id==id}).take(50)
 }
}
@Composable internal fun MessagePreferences(details:Boolean,available:Boolean){
    val c=androidx.compose.ui.platform.LocalContext.current
    val prefs=remember(c){c.getSharedPreferences("messages",0)}
    var tick by remember{mutableIntStateOf(0)}
    DisposableEffect(c){
        val owner=c as? androidx.lifecycle.LifecycleOwner
        val observer=androidx.lifecycle.LifecycleEventObserver{_,event->
            if(event==androidx.lifecycle.Lifecycle.Event.ON_RESUME)tick++
        }
        owner?.lifecycle?.addObserver(observer)
        onDispose{owner?.lifecycle?.removeObserver(observer)}
    }
    val enabled=remember(c,tick){CodexMessages.enabled(c)}
    LinkSwitch("Codex 提醒",enabled,"",available){on->
        prefs.edit().putBoolean("codex",on).apply()
        if(!on)CodexMessages.clear(c)
        tick++
    }
    if(details) androidx.compose.animation.AnimatedVisibility(enabled){
        Column(Modifier.padding(start=10.dp)){
            MoriLine()
            val sound=remember(tick){
                prefs.getBoolean("sound_windows",CodexMessages.sound(c,"question")||CodexMessages.sound(c,"complete"))
            }
            LinkSwitch("提示音",sound,"",available){on->
                prefs.edit().putBoolean("sound_windows",on).apply()
                tick++
            }
            MoriLine()
            val channel=remember(tick){AlertChannels.activeCodex(c)}
            MoriRow("通知显示方式",AlertChannels.status(c,channel)){AlertChannels.settings(c,channel)}
        }
    }
}
