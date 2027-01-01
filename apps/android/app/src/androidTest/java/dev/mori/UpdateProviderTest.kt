package dev.mori

import android.net.Uri
import androidx.core.content.FileProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class UpdateProviderTest {
 @Test fun updateAndOriginalAuthoritiesServeTheirOwnFiles() {
  val c=InstrumentationRegistry.getInstrumentation().targetContext
  val apk=File(c.cacheDir,"updates/provider-probe.apk").apply{parentFile!!.mkdirs()}
  val original=File(c.filesDir,"sent-originals/provider-probe.txt").apply{parentFile!!.mkdirs()}
  try {
   File(c.applicationInfo.sourceDir).copyTo(apk,overwrite=true)
   original.writeText("independent original provider")
   val apkUri=FileProvider.getUriForFile(c,c.packageName+".updates",apk)
   val originalUri=FileProvider.getUriForFile(c,c.packageName+".files",original)
   assertEquals("application/vnd.android.package-archive",c.contentResolver.getType(apkUri))
   c.contentResolver.openFileDescriptor(apkUri,"r")!!.use{assertEquals(apk.length(),it.statSize)}
   c.contentResolver.openInputStream(apkUri)!!.use{assertEquals('P'.code,it.read());assertEquals('K'.code,it.read())}
   assertEquals(original.readText(),c.contentResolver.openInputStream(originalUri)!!.bufferedReader().use{it.readText()})
   for(uri in listOf(Uri.parse("content://${c.packageName}.updates/sent/provider-probe.txt"),Uri.parse("content://${c.packageName}.files/updates/provider-probe.apk"))){
    var denied=false
    try{c.contentResolver.openFileDescriptor(uri,"r")?.close()}catch(_:IllegalArgumentException){denied=true}catch(_:java.io.FileNotFoundException){denied=true}
    assertTrue("Separate roots must not leak: $uri",denied)
   }
  } finally {apk.delete();original.delete()}
 }
}
