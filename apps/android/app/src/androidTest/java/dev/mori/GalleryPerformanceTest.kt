package dev.mori
import android.Manifest
import android.content.ContentValues
import android.graphics.Bitmap
import android.net.Uri
import android.provider.MediaStore
import androidx.test.core.app.ActivityScenario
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
@RunWith(AndroidJUnit4::class) class GalleryPerformanceTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS,Manifest.permission.READ_MEDIA_IMAGES)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(command:String,fields:JSONObject=JSONObject()):JSONObject=Socket("10.0.2.2",32702).use{s->s.soTimeout=40000;s.getOutputStream().write((fields.put("cmd",command).toString()+"\n").toByteArray());val text=s.getInputStream().bufferedReader().readLine();if(text=="ok")JSONObject().put("ok",true)else JSONObject(text)}
 private fun state()=rpc("perf_state")
 private fun waitFor(name:String,test:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+30000;while(!test()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(100);assertTrue(name+" "+state(),test())}
 private fun hash(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02X".format(it)}
 @Test fun viewportCacheReuseAndLightMessages(){val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val original=File(c.getExternalFilesDir(null),"coast.png").readBytes();val output=java.io.ByteArrayOutputStream();Bitmap.createBitmap(160,160,Bitmap.Config.ARGB_8888).apply{eraseColor(0xff8060c0.toInt());compress(Bitmap.CompressFormat.PNG,100,output);recycle()};val small=output.toByteArray();val created=mutableListOf<Uri>();val stamp=System.currentTimeMillis();val bigName="perf-$stamp-original.png"
  fun seed(name:String,bytes:ByteArray){val uri=c.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI,ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,name);put(MediaStore.MediaColumns.MIME_TYPE,"image/png");put(MediaStore.MediaColumns.RELATIVE_PATH,"Pictures/MoriPerformance");put(MediaStore.MediaColumns.IS_PENDING,1)})!!;created.add(uri);c.contentResolver.openOutputStream(uri)!!.use{it.write(bytes)};c.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null)}
  for(n in 0..46)seed("perf-$stamp-$n.png",small);seed(bigName,original)
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());check(ComputerAccess.set(c,ComputerAccess.CLIPBOARD,true));TestLibraryAccess.enable(c);BackgroundSyncService.start(c)}
  ActivityScenario.launch(MainActivity::class.java).use{try{waitFor("connected"){CompanionLink.state.value.connected};rpc("perf_start");waitFor("first page"){state().optJSONArray("items")?.length()==40&&!state().optBoolean("loading")};val initialRows=state().getJSONArray("items");val big=(0 until initialRows.length()).map{initialRows.getJSONObject(it)}.first{it.getString("name")==bigName};val little=(0 until initialRows.length()).map{initialRows.getJSONObject(it)}.first{it.getString("name")!=bigName}
   val before=CompanionLink.state.value.received;val began=android.os.SystemClock.elapsedRealtime();rpc("clipboard_probe");waitFor("clipboard processed while gallery active"){CompanionLink.state.value.received>before};val clipboardMs=android.os.SystemClock.elapsedRealtime()-began;assertTrue("clipboard latency=$clipboardMs",clipboardMs<2500)
   waitFor("visible thumbnail requests finished"){state().optInt("thumbRequests")>0&&state().optInt("active")==0};val first=state();assertTrue("not every offscreen thumbnail requested",first.getInt("thumbRequests")<40);rpc("perf_capture");rpc("perf_action",JSONObject().put("action","bottom"));waitFor("scrolled thumbnails finished"){state().optDouble("offset")>100&&state().optInt("active")==0};val bottom=state();rpc("perf_action",JSONObject().put("action","leave"));rpc("perf_action",JSONObject().put("action","return"));waitFor("return restores page and position"){state().optInt("pageHits")>0&&state().optDouble("offset")>100&&state().optInt("active")==0};assertEquals("restored page does not reload thumbnails",bottom.getInt("thumbRequests"),state().getInt("thumbRequests"))
   fun preview(row:JSONObject){rpc("preview",JSONObject().put("item",row.getString("id")).put("name",row.getString("name")).put("mime","image/png").put("size",row.getLong("size")));waitFor("original image preview"){rpc("preview_state").optBoolean("image")};rpc("preview_action",JSONObject().put("action","close"))}
   preview(big);val reads=state().getInt("originalNetworkReads");val prepared=rpc("prepare_handoff",JSONObject().put("items",JSONArray().put(big.getString("id"))));assertTrue(prepared.toString(),prepared.optBoolean("ok"));assertEquals(hash(original),prepared.getJSONObject("hashes").getString(bigName));assertEquals("preview original reused by drag preparation",reads,state().getInt("originalNetworkReads"));assertTrue(state().getInt("originalCacheHits")>0)
   val smallPrepared=rpc("prepare_handoff",JSONObject().put("items",JSONArray().put(little.getString("id"))));assertEquals(hash(small),smallPrepared.getJSONObject("hashes").getString(little.getString("name")));val readsAfter=state().getInt("originalNetworkReads");preview(little);assertEquals("drag original reused by preview",readsAfter,state().getInt("originalNetworkReads"));val evidence=state().put("clipboardMs",clipboardMs).put("firstViewportRequests",first.getInt("thumbRequests"));File(c.getExternalFilesDir(null),"gallery-performance-result.json").writeText(evidence.toString())
   PhoneLibrary.setEnabled(c,false);waitFor("permission change clears all session caches"){val s=state();s.optInt("thumbEntries")==0&&s.optInt("originalEntries")==0&&s.optJSONArray("items")?.length()==0};assertTrue("light connection remains alive",CompanionLink.state.value.connected)
  }finally{runCatching{rpc("preview_action",JSONObject().put("action","close"))};PhoneLibrary.setEnabled(c,false);i.runOnMainSync{BackgroundSyncService.stop(c);check(ComputerAccess.set(c,ComputerAccess.CLIPBOARD,false))};created.forEach{runCatching{c.contentResolver.delete(it,null,null)}}}}
 }
}
