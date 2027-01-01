package dev.mori

import android.os.Build
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import android.view.KeyEvent
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import java.io.File
import org.junit.Rule
import org.junit.Test
import org.junit.Assert.*
import org.junit.Assume.assumeTrue

class FileTabMotionTest {
    @get:Rule val rule=createAndroidComposeRule<MainActivity>()

    private val received=hasText("已接收") or hasText("收到的文件")
    private val sent=hasText("已发送") or hasText("发送记录")
    private fun openFiles(){
        rule.waitForIdle()
        rule.runOnIdle { rule.activity.testNavigate("files") }
        rule.waitUntil(5000){ rule.onAllNodesWithTag("fileSelectionPlate").fetchSemanticsNodes().size==1 }
        rule.onNode(received).performClick()
        rule.waitForIdle()
    }

    @Test fun oneSelectionPlateMovesAndCanReverse(){
        openFiles()
        fun position()=rule.onNodeWithTag("fileSelectionPlate").fetchSemanticsNode().boundsInRoot.left
        val start=position()
        rule.mainClock.autoAdvance=false
        try{
            rule.onNode(sent).performClick()
            rule.mainClock.advanceTimeBy(96)
            val middle=position()
            assertTrue("plate must move toward sent",middle>start)
            rule.mainClock.advanceTimeBy(240)
            val end=position()
            assertTrue("mid-animation must precede end",middle<end)
            rule.onNode(received).performClick()
            rule.mainClock.advanceTimeBy(96)
            val reverse=position()
            assertTrue("reverse must be in progress",reverse>start&&reverse<end)
            rule.onNode(sent).performClick()
            rule.mainClock.advanceTimeBy(16)
            val restart=position()
            assertTrue("retarget must not jump to either end",restart>start&&restart<end)
            rule.mainClock.advanceTimeBy(350)
            assertEquals(end,position(),.5f)
            rule.mainClock.autoAdvance=true
            // A raw test click leaves Android in touch mode. Enter real
            // keyboard mode before requesting focus from a selectable.
            val input=InstrumentationRegistry.getInstrumentation()
            input.sendKeyDownUpSync(KeyEvent.KEYCODE_TAB)
            rule.waitForIdle()
            rule.onNode(sent).performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
            input.sendKeyDownUpSync(KeyEvent.KEYCODE_DPAD_LEFT)
            rule.waitForIdle()
            rule.onNode(received).assertIsFocused()
            assertEquals(start,position(),.5f)
            rule.onAllNodesWithTag("fileSelectionPlate").assertCountEquals(1)
        }finally{ rule.mainClock.autoAdvance=true }
    }

    @Test fun sentCopyLoadsWithoutLosingItsFirstMenuTap(){
        val c=rule.activity.applicationContext
        // This is a private synthetic workspace, never an installed user's history.
        assumeTrue(Build.HARDWARE=="ranchu" &&
            InstrumentationRegistry.getArguments().getString("mori_file_fixture")=="MoriStrict")
        val samples=JSONArray(c.getSharedPreferences("received_files",0).getString("items","[]"))
        check(samples.length()==9 && (0..8).all { i ->
            (0..8).any { j->samples.getJSONObject(j).optString("id")=="sample-$i" }
        })
        openFiles()
        val source=File.createTempFile("mori-test-",".txt",c.cacheDir)
        val name="核对副本.txt"
        source.outputStream().use{it.write("Mori fixture".toByteArray());it.fd.sync()}
        assertEquals("Mori fixture",source.readText())
        val id=SentFiles.keepOriginal(c,name,source.length(),source)
        try{
            val row=SentFiles.files.value.first{it.id==id}
            rule.onNode(sent).performClick()
            rule.waitUntil(6000){
                rule.onAllNodes(hasText(name,substring=true)).fetchSemanticsNodes().isNotEmpty()
            }
            val item=hasAnyAncestor(hasContentDescription(name,substring=true))
            rule.onNode(hasContentDescription("更多操作") and item).performClick()
            rule.waitUntil(4000){
                rule.onAllNodesWithText("删除副本和记录").fetchSemanticsNodes().isNotEmpty()
            }
            rule.onNodeWithText("删除副本和记录").performClick()
            rule.onNodeWithText("删除副本和记录？").assertIsDisplayed()
            rule.onNodeWithText("保留").performClick()
            rule.waitForIdle()
            assertEquals("Mori fixture",SentFiles.originalFile(c,row)?.readText())
        }finally{
            if(SentFiles.files.value.any{it.id==id})SentFiles.remove(c,id)
            source.delete()
        }
    }
}
