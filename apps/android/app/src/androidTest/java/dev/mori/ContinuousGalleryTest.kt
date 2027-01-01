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
@RunWith(AndroidJUnit4::class) class ContinuousGalleryTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS,Manifest.permission.READ_MEDIA_IMAGES)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(cmd:String,fields:JSONObject=JSONObject()):JSONObject=Socket("10.0.2.2",32702).use{s->s.soTimeout=45000;s.getOutputStream().write((fields.put("cmd",cmd).toString()+"\n").toByteArray());val text=s.getInputStream().bufferedReader().readLine();if(text=="ok")JSONObject().put("ok",true)else JSONObject(text)}
 private fun state()=rpc("perf_state")
 private fun action(name:String,index:Int=0)=rpc("perf_action",JSONObject().put("action",name).put("index",index))
 private fun rows()=state().getJSONArray("items")
 private fun waitFor(label:String,check:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+45000;while(!check()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(100);assertTrue(label+" "+state(),check())}
 @Test fun continuousPreviewAndContentChanges(){val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val created=mutableMapOf<String,Uri>();val stamp=System.currentTimeMillis();val output=java.io.ByteArrayOutputStream();Bitmap.createBitmap(160,100,Bitmap.Config.ARGB_8888).apply{eraseColor(0xff8970bb.toInt());compress(Bitmap.CompressFormat.PNG,100,output);recycle()};val bytes=output.toByteArray()
  fun seed(name:String):Uri{val uri=c.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI,ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,name);put(MediaStore.MediaColumns.MIME_TYPE,"image/png");put(MediaStore.MediaColumns.RELATIVE_PATH,"Pictures/MoriContinuous_$stamp");put(MediaStore.MediaColumns.IS_PENDING,1)})!!;created[name]=uri;c.contentResolver.openOutputStream(uri)!!.use{it.write(bytes)};c.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null);return uri}
  try{for(n in 0..124)seed("continuous-$stamp-$n.png");i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());TestLibraryAccess.enable(c);BackgroundSyncService.start(c)}
   ActivityScenario.launch(MainActivity::class.java).use{waitFor("connected"){CompanionLink.state.value.connected};val album=c.contentResolver.query(created.values.first(),arrayOf("bucket_id"),null,null,null)!!.use{it.moveToFirst();it.getString(0)};rpc("perf_start",JSONObject().put("album",album));waitFor("initial page"){rows().length()==40&&!state().getBoolean("loading")};val firstId=rows().getJSONObject(0).getString("id");val originalRevision=state().getLong("revision");val listAgain=rpc("request",JSONObject().put("request",JSONObject().put("op","list").put("section","images").put("album",album)));assertEquals("stable identity across listing",firstId,listAgain.getJSONArray("entries").getJSONObject(0).getString("id"));val tampered=firstId.dropLast(1)+(if(firstId.last()=='A')"B" else "A");assertFalse("tampered capability rejected",rpc("request",JSONObject().put("request",JSONObject().put("op","info").put("item",tampered))).optBoolean("ok"))
    action("preview_at",39);waitFor("preview ready"){rpc("preview_state").optBoolean("image")};rpc("preview_action",JSONObject().put("action","next"));waitFor("preview crosses unloaded page"){val p=rpc("preview_state");p.optInt("index")==40&&p.optBoolean("image")};assertEquals(80,rows().length());rpc("preview_action",JSONObject().put("action","close"));action("bottom");waitFor("scroll auto loads page three"){rows().length()>=120};assertTrue("only nearby cards realized",state().getInt("realized")<=40);action("select_at",rows().length()-1);val selected=state().getJSONArray("selected").getString(0);val offset=state().getDouble("offset");val added="continuous-$stamp-new.png";seed(added)
    waitFor("new photo inserted automatically"){val s=state();s.getLong("revision")>originalRevision&&!s.getBoolean("loading")&&s.getJSONArray("items").getJSONObject(0).getString("name")==added};assertEquals("selection retained",selected,state().getJSONArray("selected").getString(0));assertTrue("scroll remains near anchor",kotlin.math.abs(state().getDouble("offset")-offset)<200)
    val beforeDelete=rows();val removed=(0 until beforeDelete.length()).map{beforeDelete.getJSONObject(it)}.first{it.getString("id")==selected}.getString("name");c.contentResolver.delete(created.remove(removed)!!,null,null);waitFor("deleted item removed automatically"){val a=rows();(0 until a.length()).none{a.getJSONObject(it).getString("name")==removed}};assertFalse("deleted selection removed",state().getJSONArray("selected").toString().contains(selected))
    action("top");waitFor("top rendered"){state().getDouble("offset")==0.0};rpc("perf_capture");action("preview_at",0);waitFor("preview open before switch"){rpc("preview_state").optBoolean("image")};action("videos");waitFor("source switch closes preview"){!rpc("preview_state").optBoolean("open")};action("images");waitFor("images restored"){rows().length()>0&&!state().getBoolean("loading")};action("leave");val hidden="continuous-$stamp-hidden.png";seed(hidden);Thread.sleep(900);action("return");waitFor("hidden changes refreshed on return"){rows().getJSONObject(0).getString("name")==hidden&&!state().getBoolean("loading")};val evidence=state();File(c.getExternalFilesDir(null),"continuous-result.json").writeText(evidence.toString());PhoneLibrary.setEnabled(c,false);waitFor("permission revocation clears list"){rows().length()==0};assertFalse("old signed capability invalid after revoke",rpc("request",JSONObject().put("request",JSONObject().put("op","info").put("item",firstId))).optBoolean("ok"))
   }
  }finally{runCatching{rpc("preview_action",JSONObject().put("action","close"))};PhoneLibrary.setEnabled(c,false);i.runOnMainSync{BackgroundSyncService.stop(c)};created.values.forEach{runCatching{c.contentResolver.delete(it,null,null)}}}
 }
}
