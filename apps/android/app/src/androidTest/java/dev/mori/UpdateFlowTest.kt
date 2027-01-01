package dev.mori
import android.Manifest
import android.app.NotificationManager
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.rule.GrantPermissionRule
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.runBlocking
import java.io.File
import java.security.MessageDigest
import org.junit.*
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class UpdateFlowTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 @get:Rule val compose=createAndroidComposeRule<MainActivity>()
 @Test fun pushDownloadAndVerify(){
  val c=compose.activity;val uri=InstrumentationRegistry.getInstrumentation().context.assets.open("interop-pair.txt").bufferedReader().use{it.readText()};val pair=PairConfig.parse(uri)
  compose.runOnUiThread{Bridge.save(c,uri.replace("host=${pair.host}","host=10.0.2.2"));Bridge.failure(BridgeFailure("TEST_RESTORE","test"));Bridge.restore(c);BackgroundSyncService.start(c)}
  compose.waitUntil(10000){UpdateManager.state.value.status=="电脑暂未提供更新包"}
  File(c.getExternalFilesDir(null),"watch-ready").writeText("ready")
  compose.waitUntil(60000){UpdateManager.state.value.available?.versionCode==6L}
  Assert.assertTrue(c.getSystemService(NotificationManager::class.java).activeNotifications.any{it.id==40})
  Assert.assertTrue(runBlocking{UpdateManager.download(c)})
  val m=UpdateManager.state.value.available!!;Assert.assertTrue(UpdateManager.state.value.ready)
  Assert.assertNotNull(UpdateManager.restoreReady(c))
  try{UpdateManager.verify(c,UpdateManager.file(c),m.copy(sha256="00".repeat(32)));Assert.fail("bad hash accepted")}catch(e:BridgeFailure){Assert.assertEquals("UPDATE_HASH",e.code)}
  try{UpdateManager.verify(c,UpdateManager.file(c),m.copy(versionCode=7));Assert.fail("wrong version accepted")}catch(e:BridgeFailure){Assert.assertEquals("UPDATE_VERSION",e.code)}
  val bad=File(c.getExternalFilesDir(null),"bad-update.apk")
  val hash=MessageDigest.getInstance("SHA-256").digest(bad.readBytes()).joinToString(""){"%02X".format(it)}
  try{UpdateManager.verify(c,bad,m.copy(sha256=hash,sizeBytes=bad.length()));Assert.fail("wrong signer accepted")}catch(e:BridgeFailure){Assert.assertEquals("UPDATE_SIGNER",e.code)}
 }
}
