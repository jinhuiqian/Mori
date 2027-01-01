package dev.mori
import android.media.*
import android.net.Uri
import android.os.SystemClock
import android.os.CancellationSignal
import android.content.Intent
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import java.io.File
import kotlinx.coroutines.runBlocking
class MediaPreviewTest {
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val device get()=UiDevice.getInstance(i)
 private fun video(file:File){val codec=MediaCodec.createEncoderByType("video/avc");val muxer=MediaMuxer(file.path,MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);var started=false
  try{val format=MediaFormat.createVideoFormat("video/avc",160,96).apply{setInteger(MediaFormat.KEY_COLOR_FORMAT,MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible);setInteger(MediaFormat.KEY_BIT_RATE,128000);setInteger(MediaFormat.KEY_FRAME_RATE,10);setInteger(MediaFormat.KEY_I_FRAME_INTERVAL,1)};codec.configure(format,null,null,MediaCodec.CONFIGURE_FLAG_ENCODE);codec.start();val info=MediaCodec.BufferInfo();var frame=0;var track=-1;var done=false;val end=SystemClock.elapsedRealtime()+15000
   while(!done&&SystemClock.elapsedRealtime()<end){if(frame<=8){val index=codec.dequeueInputBuffer(10000);if(index>=0){val buffer=codec.getInputBuffer(index)!!;buffer.clear();if(frame==8)codec.queueInputBuffer(index,0,0,800000,MediaCodec.BUFFER_FLAG_END_OF_STREAM)else{val bytes=ByteArray(160*96*3/2){n->if(n<160*96)(70+((n%160)/20)*15).toByte()else if(n<160*96*5/4)150.toByte()else 105.toByte()};buffer.put(bytes);codec.queueInputBuffer(index,0,bytes.size,frame*100000L,0)};frame++}}
    val index=codec.dequeueOutputBuffer(info,10000);if(index==MediaCodec.INFO_OUTPUT_FORMAT_CHANGED){track=muxer.addTrack(codec.outputFormat);muxer.start();started=true}else if(index>=0){val buffer=codec.getOutputBuffer(index)!!;if(info.size>0&&info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG==0){buffer.position(info.offset);buffer.limit(info.offset+info.size);muxer.writeSampleData(track,buffer,info)};done=info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM!=0;codec.releaseOutputBuffer(index,false)}
   };assertTrue("fixture video encoded",done)
  }finally{runCatching{codec.stop()};codec.release();if(started)muxer.stop();muxer.release()}
 }
 @Test fun canceledPreviewKeepsDeliveredRecord(){val name="preview-cancel-${SystemClock.elapsedRealtime()}.png";SentFiles.load(c);val before=SentFiles.files.value.count{it.name==name};try{runBlocking{SentFiles.recordDelivered(c,name,123){throw kotlinx.coroutines.CancellationException("after delivery receipt")}};fail("preview should cancel")}catch(_:kotlinx.coroutines.CancellationException){};SentFiles.load(c);assertEquals(before+1,SentFiles.files.value.count{it.name==name});val record=SentFiles.files.value.first{it.name==name};assertTrue(record.preview.isEmpty());SentFiles.remove(c,record.id)}
 @Test fun successfulTransferStoresBothPreviews(){val dir=File(c.cacheDir,"media-send-test").apply{mkdirs()};val photo=File(dir,"实传照片.png");val clip=File(dir,"实传视频.mp4");val uris=mutableListOf<Uri>()
  try{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText().trim());i.context.assets.open("coast.png").use{input->photo.outputStream().use{input.copyTo(it)}};video(clip)
   for(source in listOf(photo,clip)){val uri=c.contentResolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI,android.content.ContentValues().apply{put("_display_name",source.name);put("mime_type",if(source==photo)"image/png"else"video/mp4");put("relative_path","Download/MoriQA")})!!;source.inputStream().use{input->c.contentResolver.openOutputStream(uri)!!.use{input.copyTo(it)}};uris.add(uri)}
   FileTransferService.state.value=FileTransferState();val intent=Intent(c,FileTransferActivity::class.java).setAction(Intent.ACTION_SEND_MULTIPLE).setType("*/*").putParcelableArrayListExtra(Intent.EXTRA_STREAM,ArrayList(uris)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);c.startActivity(intent)
   val end=SystemClock.elapsedRealtime()+25000;while(SystemClock.elapsedRealtime()<end&&!FileTransferService.state.value.message.startsWith("电脑已保存"))Thread.sleep(100);assertTrue(FileTransferService.state.value.message,FileTransferService.state.value.message.startsWith("电脑已保存 2 个文件"));SentFiles.load(c);assertTrue(SentFiles.files.value.take(2).all{it.preview.isNotEmpty()&&SentFiles.previewUri(c,it)!=null})
  }finally{uris.forEach{c.contentResolver.delete(it,null,null)};photo.delete();clip.delete();BackgroundSyncService.stop(c);Bridge.forget(c)}
 }
 @Test fun pictureAndVideoSurviveSourceRemoval(){val prefs=c.getSharedPreferences("sent_files",0);val old=prefs.getString("items",null);val dir=File(c.cacheDir,"media-preview-test").apply{mkdirs()};val photo=File(dir,"海边照片.png");val clip=File(dir,"预览验证视频.mp4")
  try{i.context.assets.open("coast.png").use{input->photo.outputStream().use{input.copyTo(it)}};video(clip)
   runBlocking{for(source in listOf(photo,clip)){val preview=FileThumbnails.load(c,Uri.fromFile(source),source.name,source.length(),CancellationSignal());assertNotNull("${source.name} preview",preview);assertTrue(preview!!.width<=512&&preview.height<=512);SentFiles.add(c,source.name,source.length(),preview)}}
   photo.delete();clip.delete();SentFiles.load(c);val rows=SentFiles.files.value.take(2);assertTrue(rows.all{it.preview.isNotEmpty()});runBlocking{for(row in rows){val uri=SentFiles.previewUri(c,row);assertNotNull(uri);assertNotNull(FileThumbnails.load(c,Uri.parse(uri),"preview.jpg",row.size,CancellationSignal()))}}
   ActivityScenario.launch(MainActivity::class.java).use{assertTrue(device.wait(Until.hasObject(By.text("已发送")),6000));device.findObject(By.text("已发送")).click();assertTrue(device.wait(Until.hasObject(By.text("海边照片.png")),5000));Thread.sleep(500);val output=File(c.getExternalFilesDir(null),"media-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{b->File(output,"sent-media.png").outputStream().use{b.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
   val uri=SentFiles.previewUri(c,rows.first())!!;SentFiles.remove(c,rows.first().id);assertFalse(File(Uri.parse(uri).path!!).exists())
  }finally{photo.delete();clip.delete();prefs.edit().apply{if(old==null)remove("items")else putString("items",old)}.commit();SentFiles.load(c)}
 }
}
