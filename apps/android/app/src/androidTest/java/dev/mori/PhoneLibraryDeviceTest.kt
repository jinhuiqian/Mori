package dev.mori
import android.Manifest
import android.content.ContentValues
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.provider.MediaStore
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
class PhoneLibraryDeviceTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS,Manifest.permission.READ_MEDIA_IMAGES,Manifest.permission.READ_MEDIA_VIDEO)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(value:JSONObject):JSONObject=Socket("10.0.2.2",32702).use{s->s.soTimeout=25000;s.getOutputStream().write((value.toString()+"\n").toByteArray());val text=s.getInputStream().bufferedReader().readLine();if(text=="ok")JSONObject().put("ok",true)else JSONObject(text)}
 private fun request(value:JSONObject)=rpc(JSONObject().put("cmd","request").put("request",value))
 private fun list(section:String="images",offset:Int=0,folder:String="")=request(JSONObject().put("op","list").put("section",section).put("offset",offset).put("folder",folder))
 private fun waitFor(label:String,test:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+25000;while(!test()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(100);assertTrue(label,test())}
 private fun shot(name:String){val target=File(c.getExternalFilesDir(null),"library-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bitmap->File(target,name).outputStream().use{bitmap.compress(Bitmap.CompressFormat.PNG,100,it)}}}
 @Test fun mediaRoundTripAndBoundaries(){
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val created=mutableListOf<Uri>();val stamp=System.currentTimeMillis();val names=mutableMapOf<String,Uri>()
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());BackgroundSyncService.start(c)}
  try{
   waitFor("companion connection"){CompanionLink.state.value.connected};PhoneLibrary.setEnabled(c,false);assertTrue("opt-in enforced",list().optString("error").contains("允许电脑浏览"));TestLibraryAccess.enable(c)
   val coast=File(c.getExternalFilesDir(null),"coast.png")
   for(n in 0..44){val name="MoriQA-$stamp-$n.jpg";val uri=c.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI,ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,name);put(MediaStore.MediaColumns.MIME_TYPE,"image/jpeg");put(MediaStore.MediaColumns.RELATIVE_PATH,"Pictures/MoriQA");put(MediaStore.MediaColumns.IS_PENDING,1)})!!;created.add(uri);names[name]=uri;c.contentResolver.openOutputStream(uri)!!.use{out->if(coast.exists()){val bitmap=android.graphics.BitmapFactory.decodeFile(coast.absolutePath);val small=Bitmap.createScaledBitmap(bitmap,640,400,true);small.compress(Bitmap.CompressFormat.JPEG,92,out);small.recycle();bitmap.recycle()}else{val bitmap=Bitmap.createBitmap(160,100,Bitmap.Config.ARGB_8888);bitmap.eraseColor(Color.rgb(70+n*3,80,170));bitmap.compress(Bitmap.CompressFormat.JPEG,92,out);bitmap.recycle()}};c.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null)}
   val page=list();assertTrue(page.toString(),page.optBoolean("ok"));val rows=page.getJSONArray("entries");assertEquals(40,rows.length());assertTrue(page.getBoolean("more"));val next=list(offset=page.getInt("next")).getJSONArray("entries");assertTrue(next.length()>=5);val ids=(0 until rows.length()).map{rows.getJSONObject(it).getString("id")}.toSet();assertFalse((0 until next.length()).any{next.getJSONObject(it).getString("id") in ids});val names1=(0 until rows.length()).map{rows.getJSONObject(it).getString("name")}.toSet();assertFalse("no repeated files between pages",(0 until next.length()).any{next.getJSONObject(it).getString("name") in names1})
   val first=rows.getJSONObject(0);val id=first.getString("id");val image=request(JSONObject().put("op","thumbnail").put("item",id));assertTrue(image.toString(),image.optBoolean("ok"));val bytes=android.util.Base64.decode(image.getString("image"),0);assertTrue(bytes.size in 100..80000);assertNotNull(android.graphics.BitmapFactory.decodeByteArray(bytes,0,bytes.size));assertFalse(request(JSONObject().put("op","thumbnail").put("item","content://media/external/images/media/1")).optBoolean("ok"))
   val expected=MessageDigest.getInstance("SHA-256").digest(c.contentResolver.openInputStream(names[first.getString("name")]!!)!!.use{it.readBytes()}).joinToString(""){"%02X".format(it)}
   assertTrue(request(JSONObject().put("op","save").put("items",JSONArray().put(id))).optBoolean("ok"));waitFor("saved original reaches desktop"){val status=rpc(JSONObject().put("cmd","status"));status.optJSONObject("hashes")?.optString(first.getString("name"))==expected}
   PhoneLibrary.reset();assertFalse("session token cannot survive reset",request(JSONObject().put("op","thumbnail").put("item",id)).optBoolean("ok"));PhoneLibrary.setEnabled(c,false);assertFalse("revoke prevents listing",list().optBoolean("ok"));TestLibraryAccess.enable(c)
   rpc(JSONObject().put("cmd","settings"));rpc(JSONObject().put("cmd","capture"));Thread.sleep(9000)
   ActivityScenario.launch(PhoneLibraryActivity::class.java).use{Thread.sleep(1200);shot("library-permissions-light.png")}
  }finally{created.forEach{runCatching{c.contentResolver.delete(it,null,null)}};i.runOnMainSync{BackgroundSyncService.stop(c)};PhoneLibrary.setEnabled(c,false)}
 }
 @Test fun selectedFolderAndRevocation(){
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");device.executeShellCommand("mkdir -p /sdcard/Documents/MoriQA/sub");device.executeShellCommand("touch /sdcard/Documents/MoriQA/sub/proof.txt");device.executeShellCommand("mkdir -p /sdcard/Documents/MoriQA/empty")
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());BackgroundSyncService.start(c)};PhoneLibrary.setEnabled(c,true)
  try{waitFor("connected"){CompanionLink.state.value.connected};ActivityScenario.launch(PhoneLibraryActivity::class.java).use{scenario->scenario.onActivity{activity->val field=PhoneLibraryActivity::class.java.getDeclaredField("folder");field.isAccessible=true;@Suppress("UNCHECKED_CAST") val launcher=field.get(activity) as androidx.activity.result.ActivityResultLauncher<Uri?>;launcher.launch(android.provider.DocumentsContract.buildDocumentUri("com.android.externalstorage.documents","primary:Documents/MoriQA"))}
    val use=device.wait(Until.findObject(By.text(java.util.regex.Pattern.compile("(?i)use this folder|使用此文件夹"))),6000);if(use==null){device.dumpWindowHierarchy(File(c.getExternalFilesDir(null),"folder-picker.xml"));fail("folder picker missing confirmation")};use!!.click();val allow=device.wait(Until.findObject(By.text(java.util.regex.Pattern.compile("(?i)allow|允许"))),3000);allow?.click();waitFor("persisted folder authorization"){PhoneLibrary.roots(c).any{it.contains("MoriQA")}}
    val roots=list("folders");assertTrue(roots.toString(),roots.optBoolean("ok"));val row=roots.getJSONArray("entries");val root=(0 until row.length()).map{row.getJSONObject(it)}.first{it.getString("name")=="MoriQA"};val children=list("folders",folder=root.getString("id")).getJSONArray("entries");val sub=(0 until children.length()).map{children.getJSONObject(it)}.first{it.getString("name")=="sub"};assertTrue("subfolder metadata: $sub",sub.getBoolean("directory"));val files=list("folders",folder=sub.getString("id")).getJSONArray("entries");assertTrue("folder contents: $files",(0 until files.length()).any{files.getJSONObject(it).getString("name")=="proof.txt"});assertFalse("path injection rejected",list("folders",folder="../Download").optBoolean("ok"));
    val empty=(0 until children.length()).map{children.getJSONObject(it)}.first{it.getString("name")=="empty"};assertEquals(0,list("folders",folder=empty.getString("id")).getJSONArray("entries").length());rpc(JSONObject().put("cmd","folder_view").put("folder",empty.getString("id")));Thread.sleep(1500);val uri=PhoneLibrary.roots(c).first{it.contains("MoriQA")};PhoneLibrary.removeRoot(c,uri);assertFalse("removed grant invalidates nested token",list("folders",folder=sub.getString("id")).optBoolean("ok"))
   }}finally{PhoneLibrary.roots(c).filter{it.contains("MoriQA")}.forEach{PhoneLibrary.removeRoot(c,it)};i.runOnMainSync{BackgroundSyncService.stop(c)};PhoneLibrary.setEnabled(c,false)}
 }
 @Test fun codexNotificationDelivery(){
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard")
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());c.getSharedPreferences("messages",0).edit().clear().commit();c.getSharedPreferences("codex-receipts",0).edit().clear().commit();CodexMessages.clear(c);BackgroundSyncService.start(c)}
  try{waitFor("connected"){CompanionLink.state.value.connected}
   assertTrue(CodexMessages.sound(c,"question"));assertTrue(CodexMessages.sound(c,"complete"));rpc(JSONObject().put("cmd","question"));rpc(JSONObject().put("cmd","complete"));waitFor("both reminders acknowledged"){CodexMessages.items.value.size==2&&rpc(JSONObject().put("cmd","status")).getInt("pending")==0};val nm=c.getSystemService(android.app.NotificationManager::class.java);assertTrue(nm.activeNotifications.filter{it.id==611}.all{nm.getNotificationChannel(it.notification.channelId).sound!=null});rpc(JSONObject().put("cmd","question"));Thread.sleep(300);assertEquals(2,CodexMessages.items.value.size)
  }finally{i.runOnMainSync{BackgroundSyncService.stop(c)};CodexMessages.clear(c)}
 }
 @Test fun videoOriginalAndThumbnail(){
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val fixture=File(c.getExternalFilesDir(null),"library-video.mp4");assertTrue("video fixture",fixture.length()>1000);val name="MoriVideo-${System.currentTimeMillis()}.mp4";val uri=c.contentResolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI,ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,name);put(MediaStore.MediaColumns.MIME_TYPE,"video/mp4");put(MediaStore.MediaColumns.RELATIVE_PATH,"Movies/MoriQA");put(MediaStore.MediaColumns.IS_PENDING,1)})!!;c.contentResolver.openOutputStream(uri)!!.use{output->fixture.inputStream().use{it.copyTo(output)}};c.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null)
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"library-pair.txt").readText());BackgroundSyncService.start(c)};TestLibraryAccess.enable(c)
  try{waitFor("connected"){CompanionLink.state.value.connected};val rows=list("videos").getJSONArray("entries");val video=(0 until rows.length()).map{rows.getJSONObject(it)}.first{it.getString("name")==name};val thumb=request(JSONObject().put("op","thumbnail").put("item",video.getString("id")));assertTrue(thumb.toString(),thumb.optBoolean("ok"));val bytes=android.util.Base64.decode(thumb.getString("image"),0);assertNotNull(android.graphics.BitmapFactory.decodeByteArray(bytes,0,bytes.size));assertTrue(request(JSONObject().put("op","save").put("items",JSONArray().put(video.getString("id")))).optBoolean("ok"));val hash=MessageDigest.getInstance("SHA-256").digest(fixture.readBytes()).joinToString(""){"%02X".format(it)};waitFor("video original matches"){rpc(JSONObject().put("cmd","status")).optJSONObject("hashes")?.optString(name)==hash}
  }finally{c.contentResolver.delete(uri,null,null);PhoneLibrary.setEnabled(c,false);i.runOnMainSync{BackgroundSyncService.stop(c)}}
 }
}
