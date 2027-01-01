package dev.mori
import android.Manifest
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.*
import java.io.File
import java.net.Socket
import java.security.MessageDigest
@RunWith(AndroidJUnit4::class)
class FileReceiveTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val device get()=UiDevice.getInstance(i)
 private fun command(value:String):String=Socket("10.0.2.2",32651).use{it.soTimeout=10000;it.getOutputStream().write((value+"\n").toByteArray());it.getInputStream().bufferedReader().readLine()}
 private fun waitUntil(label:String,condition:()->Boolean){val end=SystemClock.elapsedRealtime()+90000;while(!condition()&&SystemClock.elapsedRealtime()<end)Thread.sleep(150);assertTrue(label+": "+FileReceiveManager.status.value,condition())}
 @Before fun setup(){BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText().trim())}
 @After fun cleanup(){BackgroundSyncService.stop(c);Bridge.forget(c)}
 @Test fun cancellationIsFinal(){ActivityScenario.launch(MainActivity::class.java).use{scenario->
  scenario.onActivity{BackgroundSyncService.start(it)};waitUntil("watch running"){BackgroundSyncService.running.value};val offer=JSONObject(command("queue"));val id=offer.getString("id");waitUntil("receiving"){FileReceiveManager.presentation.value.busy};FileReceiveManager.cancel(c)
  waitUntil("PC cancelled"){JSONArray(command("status")).let{list->(0 until list.length()).any{list.getJSONObject(it).optString("id")==id&&list.getJSONObject(it).optString("status")=="已取消"}}};assertFalse(FileReceiveManager.recent.value.any{it.id==id});Thread.sleep(2500);assertFalse(FileReceiveManager.recent.value.any{it.id==id})
 }}
 @Test fun backgroundReceivePublishAndReceipt(){ActivityScenario.launch(MainActivity::class.java).use{scenario->
  scenario.onActivity{BackgroundSyncService.start(it)};waitUntil("watch running"){BackgroundSyncService.running.value};device.pressHome()
  val offer=JSONObject(command("queue"));val id=offer.getString("id");waitUntil("received in background"){FileReceiveManager.recent.value.any{it.id==id}}
  val saved=FileReceiveManager.recent.value.first{it.id==id};assertEquals(offer.getLong("size"),saved.size);assertTrue(saved.at>0)
  val digest=MessageDigest.getInstance("SHA-256");c.contentResolver.openInputStream(Uri.parse(saved.uri))!!.use{input->val b=ByteArray(65536);while(true){val n=input.read(b);if(n<0)break;digest.update(b,0,n)}};assertEquals(offer.getString("sha256"),digest.digest().joinToString(""){"%02X".format(it)})
  c.contentResolver.query(Uri.parse(saved.uri),arrayOf("is_pending"),null,null,null)!!.use{assertTrue(it.moveToFirst());assertEquals(0,it.getInt(0))}
  waitUntil("PC delivered"){JSONArray(command("status")).let{list->(0 until list.length()).any{list.getJSONObject(it).optString("id")==id&&list.getJSONObject(it).optString("status")=="已送达"}}}
  FileReceiveManager.offer(c,JSONArray().put(offer));Thread.sleep(800);assertEquals(1,FileReceiveManager.recent.value.count{it.id==id})
  c.startActivity(Intent(c,ReceivedFilesActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue(device.wait(Until.hasObject(By.text(saved.name)),6000));device.findObject(By.text(saved.name)).click();assertTrue(device.wait(Until.hasObject(By.text("打开")),5000));assertTrue(device.hasObject(By.text("分享")))
  val dir=File(c.getExternalFilesDir(null),"file-receive-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{b->File(dir,"received.png").outputStream().use{b.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}};File(dir,"result.txt").writeText("PASS background 32MiB receipt, SHA256, pending publication, PC confirmation, duplicate offer, open/share controls\n"+saved.hash)
  FileReceiveManager.stop();FileReceiveManager.deleteLocal(c,id);val before=FileReceiveManager.presentation.value.eventId;FileReceiveManager.offer(c,JSONArray().put(offer));Thread.sleep(1000);assertFalse(FileReceiveManager.recent.value.any{it.id==id});assertTrue(FileReceiveManager.wasReceived(c,id,saved.hash));assertEquals("deleted replay does not emit a saved event",before,FileReceiveManager.presentation.value.eventId);assertFalse(c.contentResolver.query(Uri.parse(saved.uri),arrayOf("_id"),null,null,null)?.use{it.moveToFirst()}?:false)
 }}
}
