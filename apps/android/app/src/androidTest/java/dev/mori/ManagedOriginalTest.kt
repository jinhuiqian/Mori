package dev.mori
import android.net.Uri
import android.os.CancellationSignal
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import java.io.File
import kotlinx.coroutines.runBlocking
class ManagedOriginalTest {
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val device get()=UiDevice.getInstance(i)
 @Test fun originalSurvivesMoveReloadAndCacheCleanup(){val source=File(c.cacheDir,"source-${System.nanoTime()}.png");val moved=File(source.path+".moved");val stage=File(c.cacheDir,"stage-${System.nanoTime()}");var id:String?=null
  try{
   // The stand-alone build omits the legacy device fixtures, including
   // their pairing material. Still exercise real decoding and downsampling.
   val sample=try{i.context.assets.open("coast.png")}catch(_:java.io.FileNotFoundException){null}
   if(sample!=null)sample.use{input->source.outputStream().use{input.copyTo(it)}}
   else {
    val image=android.graphics.Bitmap.createBitmap(1536,1024,android.graphics.Bitmap.Config.ARGB_8888)
    try{
     image.eraseColor(0xff2868ca.toInt())
     source.outputStream().use{stream->
      check(image.compress(android.graphics.Bitmap.CompressFormat.PNG,100,stream))
      stream.fd.sync()
     }
    }finally{image.recycle()}
   }
   source.copyTo(stage);id=SentFiles.keepOriginal(c,"独立原件.png",source.length(),stage);assertFalse(stage.exists());source.renameTo(moved);SentFiles.files.value=emptyList();SentFiles.load(c);var record=SentFiles.files.value.first{it.id==id};val original=SentFiles.originalFile(c,record)!!;assertArrayEquals(moved.readBytes(),original.readBytes())
   runBlocking{val preview=FileThumbnails.load(c,Uri.fromFile(original),record.name,record.size,CancellationSignal(),1024);assertNotNull(preview);assertEquals(1024,maxOf(preview!!.width,preview.height));SentFiles.attachPreview(c,id!!,preview)}
   val uri=androidx.core.content.FileProvider.getUriForFile(c,c.packageName+".files",original);assertArrayEquals(moved.readBytes(),c.contentResolver.openInputStream(uri)!!.use{it.readBytes()});SentFiles.clearPreviews(c);assertTrue(original.exists());assertArrayEquals(moved.readBytes(),original.readBytes());SentFiles.remove(c,id!!);assertFalse(original.exists());assertTrue(moved.exists())
  }finally{id?.let{SentFiles.remove(c,it)};source.delete();moved.delete();stage.delete()}
 }
 @Test fun metadataLossRecoversAndActiveCopyCannotBeDeleted(){val stage=File(c.cacheDir,"recovery-${System.nanoTime()}");stage.writeText("recoverable complete bytes");val id=SentFiles.keepOriginal(c,"恢复测试.txt",stage.length(),stage);val prefs=c.getSharedPreferences("sent_files",0);val old=prefs.getString("items",null)
  try{prefs.edit().putString("items","[]").commit();SentFiles.files.value=emptyList();SentFiles.load(c);val row=SentFiles.files.value.first{it.id==id};assertEquals("recoverable complete bytes",SentFiles.originalFile(c,row)!!.readText());assertEquals("发送状态待确认",row.phase);SentFiles.inUse.add(id);try{SentFiles.remove(c,id);fail("active original must be protected")}catch(_:IllegalStateException){};assertNotNull(SentFiles.originalFile(c,row))
  }finally{SentFiles.inUse.remove(id);prefs.edit().apply{if(old==null)remove("items")else putString("items",old)}.commit();SentFiles.load(c);SentFiles.remove(c,id);stage.delete()}
 }
 @Test fun storagePageShowsUsageAndRetainsFiles(){ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("storage")};assertTrue(device.wait(Until.hasObject(By.text("发送副本")),5000));assertTrue(device.hasObject(By.text("收到的文件")));assertTrue(device.hasObject(By.text("清理预览缓存")));device.findObject(By.text("清理预览缓存")).click();assertTrue(device.wait(Until.hasObject(By.text("可重建的预览缓存已清理，原件保留。")),5000));val dir=File(c.getExternalFilesDir(null),"originals-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{b->File(dir,"storage.png").outputStream().use{b.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}}
}
