package dev.mori
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test
import org.junit.Assert.*
class FileMetadataTest {
 @Test fun legacyDatesStayUnknown(){val c=InstrumentationRegistry.getInstrumentation().targetContext;val prefs=c.getSharedPreferences("received_files",0);val old=prefs.getString("items",null);try{prefs.edit().putString("items","""[{"id":"legacy","name":"old.pdf","uri":"content://media/external/downloads/0","hash":"00","size":16}]""").commit();FileReceiveManager.load(c);assertEquals(0L,FileReceiveManager.recent.value.single().at);assertEquals("较早的文件",fileDate(0));assertEquals("今天",fileDate(System.currentTimeMillis()));assertEquals("昨天",fileDate(System.currentTimeMillis()-86400000))}finally{prefs.edit().apply{if(old==null)remove("items")else putString("items",old)}.commit();FileReceiveManager.load(c)}}
}
