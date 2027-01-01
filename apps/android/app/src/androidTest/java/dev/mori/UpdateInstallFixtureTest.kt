package dev.mori
import android.content.ContentValues
import android.content.Intent
import android.provider.MediaStore
import androidx.core.content.FileProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class UpdateInstallFixtureTest {
 @Test fun prepareCandidateForRealUpdatePage(){val c=InstrumentationRegistry.getInstrumentation().targetContext;val apk=File(c.getExternalFilesDir(null),"update-candidate.apk");val archive=c.packageManager.getPackageArchiveInfo(apk.absolutePath,0)!!;val target=File(c.cacheDir,"updates/latest.apk").apply{parentFile!!.mkdirs()};apk.copyTo(target,overwrite=true);val hash=java.security.MessageDigest.getInstance("SHA-256").digest(apk.readBytes()).joinToString(""){"%02X".format(it)};File(c.cacheDir,"updates/latest.json").writeText(org.json.JSONObject().put("packageName",c.packageName).put("versionCode",archive.longVersionCode).put("versionName",archive.versionName).put("sha256",hash).put("sizeBytes",apk.length()).toString());c.getSharedPreferences("update-regression",0).edit().putString("retained","before-upgrade").commit();c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).commit()}
 @Test fun openSystemInstallerWithActualPackage() {
  val c=InstrumentationRegistry.getInstrumentation().targetContext
  val apk=File(c.getExternalFilesDir(null),"update-candidate.apk")
  assertTrue(apk.length()>100000)
  c.getSharedPreferences("update-regression",0).edit().putString("retained","before-upgrade").commit()
  val mode=InstrumentationRegistry.getArguments().getString("mode","media")
  val uri=if(mode=="media") {
   val values=ContentValues().apply{put(MediaStore.Downloads.DISPLAY_NAME,"Mori-test-repair.apk");put(MediaStore.Downloads.MIME_TYPE,"application/vnd.android.package-archive");put(MediaStore.Downloads.RELATIVE_PATH,"Download/Mori");put(MediaStore.Downloads.IS_PENDING,1)}
   val u=c.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI,values)!!
   c.contentResolver.openOutputStream(u,"w")!!.use{output->apk.inputStream().use{it.copyTo(output)}}
   c.contentResolver.update(u,ContentValues().apply{put(MediaStore.Downloads.IS_PENDING,0)},null,null)
   u
  } else {
   val f=File(c.cacheDir,"updates/installer-probe.apk").apply{parentFile!!.mkdirs()};apk.copyTo(f,overwrite=true)
   FileProvider.getUriForFile(c,c.packageName+".updates",f)
  }
  assertEquals("application/vnd.android.package-archive",c.contentResolver.getType(uri))
  c.contentResolver.openFileDescriptor(uri,"r")!!.use{assertEquals(apk.length(),it.statSize)}
  c.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri,"application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
 }
 @Test fun updatePreservesAppData() {
  val c=InstrumentationRegistry.getInstrumentation().targetContext
  assertEquals("before-upgrade",c.getSharedPreferences("update-regression",0).getString("retained",null))
 }
}
