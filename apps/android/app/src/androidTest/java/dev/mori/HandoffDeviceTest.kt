package dev.mori
import android.Manifest
import android.content.ContentValues
import android.net.Uri
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.UiDevice
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.*
import java.io.File
import java.net.Socket
import java.security.MessageDigest
@RunWith(AndroidJUnit4::class)
class HandoffDeviceTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS,Manifest.permission.READ_MEDIA_IMAGES)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(value:JSONObject):JSONObject=Socket("10.0.2.2",32702).use{s->s.soTimeout=40000;s.getOutputStream().write((value.toString()+"\n").toByteArray());val text=s.getInputStream().bufferedReader().readLine();if(text=="ok")JSONObject().put("ok",true)else JSONObject(text)}
 private fun request(value:JSONObject)=rpc(JSONObject().put("cmd","request").put("request",value))
 private fun waitFor(label:String,test:()->Boolean){val deadline=android.os.SystemClock.elapsedRealtime()+15000;while(!test()&&android.os.SystemClock.elapsedRealtime()<deadline)Thread.sleep(100);assertTrue(label,test())}
 private fun hash(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02X".format(it)}
 @Test fun nativeHandoffAndClipboardPreparation(){val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val originals=mutableListOf<Uri>();val bytes=File(c.getExternalFilesDir(null),"coast.png").readBytes();val stamp=System.currentTimeMillis();val name="拖放照片-$stamp.png";val empty="空文件-$stamp.png"
  fun seed(file:String,folder:String,content:ByteArray){val uri=c.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI,ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,file);put(MediaStore.MediaColumns.MIME_TYPE,"image/png");put(MediaStore.MediaColumns.RELATIVE_PATH,"Pictures/MoriHandoff/$folder");put(MediaStore.MediaColumns.IS_PENDING,1)})!!;originals.add(uri);c.contentResolver.openOutputStream(uri)!!.use{it.write(content)};c.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null)}
  seed(name,"a",bytes);seed(name,"b",bytes);seed(empty,"c",byteArrayOf())
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());BackgroundSyncService.start(c)};TestLibraryAccess.enable(c)
  try{waitFor("connected"){CompanionLink.state.value.connected};val rows=request(JSONObject().put("op","list").put("section","images")).getJSONArray("entries");val selected=(0 until rows.length()).map{rows.getJSONObject(it)}.filter{it.getString("name")==name||it.getString("name")==empty};assertEquals(3,selected.size);assertTrue(selected.all{it.getBoolean("sizeKnown")});val ids=JSONArray(selected.map{it.getString("id")});rpc(JSONObject().put("cmd","capture"));Thread.sleep(1200)
   val offer=request(JSONObject().put("op","handoff").put("items",ids));assertTrue(offer.toString(),offer.optBoolean("ok"));val entries=offer.getJSONArray("entries");assertEquals(3,entries.length());assertTrue((0 until entries.length()).all{entries.getJSONObject(it).getString("id")!=entries.getJSONObject(it).getString("source")})
   val dropped=rpc(JSONObject().put("cmd","handoff").put("items",ids));assertTrue(dropped.toString(),dropped.optBoolean("ok"));val received=dropped.getJSONObject("hashes");assertEquals(3,received.length());assertEquals(hash(bytes),received.getString(name));assertEquals(hash(bytes),received.getString(name.removeSuffix(".png")+" (2).png"));assertEquals(hash(byteArrayOf()),received.getString(empty));assertTrue("source retained",originals.all{uri->runCatching{c.contentResolver.openInputStream(uri)!!.use{it.read()};true}.getOrDefault(false)})
   Thread.sleep(300);rpc(JSONObject().put("cmd","handoff_shots"))
   val prepared=rpc(JSONObject().put("cmd","prepare_handoff").put("items",ids));assertTrue(prepared.toString(),prepared.optBoolean("ok"));assertEquals(hash(bytes),prepared.getJSONObject("hashes").getString(name));assertEquals(hash(byteArrayOf()),prepared.getJSONObject("hashes").getString(empty));PhoneLibrary.setEnabled(c,false);assertFalse("revocation prevents new export",request(JSONObject().put("op","handoff").put("items",ids)).optBoolean("ok"))
  }finally{PhoneLibrary.setEnabled(c,false);i.runOnMainSync{BackgroundSyncService.stop(c)};originals.forEach{runCatching{c.contentResolver.delete(it,null,null)}}}
 }
}
