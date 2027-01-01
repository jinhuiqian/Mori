package dev.mori
import android.Manifest
import android.content.Intent
import android.content.ClipData
import android.os.SystemClock
import androidx.core.content.FileProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import java.io.File
@RunWith(AndroidJUnit4::class)
class FileTransferTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val device get()=UiDevice.getInstance(i)
 @Before fun setup(){BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText().trim());FileTransferService.state.value=FileTransferState();SentFiles.load(c)}
 @After fun cleanup(){c.stopService(Intent(c,FileTransferService::class.java));BackgroundSyncService.stop(c);Bridge.forget(c)}
 private fun shot(name:String){val dir=File(c.getExternalFilesDir(null),"file-transfer-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{b->File(dir,name).outputStream().use{b.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
 private fun share(action:String,count:Int,background:Boolean=false){
  c.startActivity(Intent().setComponent(android.content.ComponentName("dev.mori.test","dev.mori.ShareFixtureActivity")).putExtra("action",action).putExtra("count",count).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
  val started=SystemClock.elapsedRealtime()+8000;while(SystemClock.elapsedRealtime()<started&&FileTransferService.state.value.message=="选择文件后自动发送。")Thread.sleep(50)
  assertFalse(device.hasObject(By.text("发送到电脑").clickable(true)))
  if(background)device.pressHome()
  val end=SystemClock.elapsedRealtime()+90000;while(SystemClock.elapsedRealtime()<end&&!FileTransferService.state.value.message.startsWith("电脑已保存")&&(FileTransferService.state.value.busy||FileTransferService.state.value.message.startsWith("选择文件")))Thread.sleep(100)
  assertTrue(FileTransferService.state.value.message,FileTransferService.state.value.message.startsWith("电脑已保存 $count 个文件"));if(background){c.startActivity(Intent(c,FileTransferActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue(device.wait(Until.hasObject(By.textStartsWith("电脑已保存")),5000))};Thread.sleep(200);shot("received-$count.png")
  File(c.getExternalFilesDir(null),"file-transfer-qa/result-$count.txt").writeText(FileTransferService.state.value.message)
  assertTrue(SentFiles.files.value.take(count).all{it.size==8388608L&&it.name.startsWith("android-share-")})
 }
 @Test fun shareReturnsFromSettingsToFiles(){androidx.test.core.app.ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("settings")};assertTrue(device.wait(Until.hasObject(By.text("后台同步")),5000));share(Intent.ACTION_SEND,1);assertTrue(device.wait(Until.hasObject(By.text("文件")),5000))}}
 @Test fun waitingSelectionSurvivesRecreationAndSendsOnce(){
  val uri=c.contentResolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI,android.content.ContentValues().apply{put("_display_name","waiting-selection.txt");put("mime_type","text/plain");put("relative_path","Download/MoriQA")})!!
  try{c.contentResolver.openOutputStream(uri)!!.use{it.write("selection fixture".toByteArray())};val before=SentFiles.files.value.count{it.name=="waiting-selection.txt"};FileTransferService.state.value=FileTransferState("正在发送上一批",30,true)
   val intent=Intent(c,FileTransferActivity::class.java).setAction(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM,uri).setType("text/plain").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
   androidx.test.core.app.ActivityScenario.launch<FileTransferActivity>(intent).use{scenario->assertTrue(device.wait(Until.hasObject(By.text("等待发送")),5000));scenario.recreate();assertTrue(device.wait(Until.hasObject(By.text("等待发送")),5000));FileTransferService.state.value=FileTransferState();val end=SystemClock.elapsedRealtime()+20000;while(SystemClock.elapsedRealtime()<end&&!FileTransferService.state.value.message.startsWith("电脑已保存"))Thread.sleep(100);assertTrue(FileTransferService.state.value.message.startsWith("电脑已保存"));Thread.sleep(300);assertEquals(before+1,SentFiles.files.value.count{it.name=="waiting-selection.txt"})}
  }finally{c.contentResolver.delete(uri,null,null)}
 }
 @Test fun systemPickerSendsOnDone(){
  val name="picker-direct-${SystemClock.elapsedRealtime()}.txt";val uri=c.contentResolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI,android.content.ContentValues().apply{put("_display_name",name);put("mime_type","text/plain");put("relative_path","Download/MoriQA")})!!
  try{c.contentResolver.openOutputStream(uri)!!.use{it.write("picker fixture".toByteArray())};c.startActivity(Intent(c,FileTransferActivity::class.java).putExtra("pick",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue(device.wait(Until.hasObject(By.pkg(java.util.regex.Pattern.compile(".*documentsui"))),5000))
   var file=device.wait(Until.findObject(By.text(name)),3000)
   if(file==null){val search=device.findObject(By.res(java.util.regex.Pattern.compile(".*:id/option_menu_search")))?:device.findObject(By.desc(java.util.regex.Pattern.compile("Search|搜索")));assertNotNull("picker search",search);search!!.click();val input=device.wait(Until.findObject(By.clazz("android.widget.EditText")),3000);assertNotNull(input);input!!.text=name;device.pressEnter();file=device.wait(Until.findObject(By.text(name)),5000)}
   assertNotNull("selected document",file);file!!.click();val done=device.wait(Until.findObject(By.res(java.util.regex.Pattern.compile(".*:id/action_menu_select"))),1500);done?.click()
   val end=SystemClock.elapsedRealtime()+20000;while(SystemClock.elapsedRealtime()<end&&!FileTransferService.state.value.message.startsWith("电脑已保存"))Thread.sleep(100);assertTrue(FileTransferService.state.value.message,FileTransferService.state.value.message.startsWith("电脑已保存 1 个文件"));assertTrue(SentFiles.files.value.any{it.name==name});assertTrue(device.wait(Until.hasObject(By.text("文件")),5000))
  }finally{c.contentResolver.delete(uri,null,null)}
 }
 @Test fun receiveExternalSingleShare(){share(Intent.ACTION_SEND,1)}
 @Test fun receiveExternalMultipleShare(){share(Intent.ACTION_SEND_MULTIPLE,2,true)}
 @Test fun receiveExternalOpenWith(){share(Intent.ACTION_VIEW,1)}
}
