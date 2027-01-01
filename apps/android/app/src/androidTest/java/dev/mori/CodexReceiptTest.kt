package dev.mori
import android.Manifest
import android.app.NotificationManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.JSONObject
import java.security.MessageDigest
@RunWith(AndroidJUnit4::class) class CodexReceiptTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 @Test fun receiptDescribesNotificationOutcome(){val c=InstrumentationRegistry.getInstrumentation().targetContext;val prefs=c.getSharedPreferences("messages",0);val nm=c.getSystemService(NotificationManager::class.java)
  fun awaitNotification(tag:String){val end=android.os.SystemClock.elapsedRealtime()+3000;while(nm.activeNotifications.none{it.tag==tag}&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(25);assertTrue("notification posted to system",nm.activeNotifications.any{it.tag==tag})}
  fun item(name:String)=JSONObject().put("id",MessageDigest.getInstance("SHA-256").digest(name.toByteArray()).joinToString(""){"%02x".format(it)}).put("type","question").put("at",System.currentTimeMillis())
  c.getSharedPreferences("codex-receipts",0).edit().clear().commit();CodexMessages.clear(c)
  try{prefs.edit().putBoolean("codex",false).commit();assertEquals("disabled",CodexMessages.receiveStatus(c,item("disabled")));assertEquals(0,nm.activeNotifications.count{it.id==611})
   prefs.edit().putBoolean("codex",true).putBoolean("sound_question",true).commit();val value=item("shown");assertEquals("shown",CodexMessages.receiveStatus(c,value));assertEquals("duplicate",CodexMessages.receiveStatus(c,value));awaitNotification(value.getString("id"));val active=nm.activeNotifications.filter{it.id==611};assertEquals(1,active.size);assertNotNull(nm.getNotificationChannel(active[0].notification.channelId).sound)
   val windows=item("windows").put("type","windows").put("title","原通知标题").put("body","原通知摘要");assertEquals("shown",CodexMessages.receiveStatus(c,windows));awaitNotification(windows.getString("id"));val forwarded=nm.activeNotifications.single{it.tag==windows.getString("id")};assertEquals("原通知标题",forwarded.notification.extras.getString("android.title"));assertEquals("原通知摘要",forwarded.notification.extras.getCharSequence("android.text").toString());assertNotNull(nm.getNotificationChannel(forwarded.notification.channelId).sound);assertEquals("duplicate",CodexMessages.receiveStatus(c,windows))

  }finally{CodexMessages.clear(c);prefs.edit().clear().commit()}
 }
}
