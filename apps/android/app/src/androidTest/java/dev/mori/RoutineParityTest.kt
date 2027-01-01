package dev.mori

import android.graphics.Bitmap
import androidx.compose.runtime.*
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.time.LocalDate

/** A disposable in-memory document. No pairing, system clock or personal profile. */
@RunWith(AndroidJUnit4::class)
class RoutineParityTest {
    @get:Rule val ui=createComposeRule()

    private fun capture(label:String,tag:String){
        if(InstrumentationRegistry.getArguments().getString("mori_capture")!="routine")return
        ui.waitForIdle()
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val dir=File(context.getExternalFilesDir(null),"routine-qa").apply{mkdirs()}
        ui.onNodeWithText(label).assertIsDisplayed()
        // A Compose Dialog has its own window. PixelCopy on the host's
        // test root can silently capture only the background on API 36.
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        instrumentation.waitForIdleSync()
        val bitmap=checkNotNull(instrumentation.uiAutomation.takeScreenshot())
        try {
            File(dir,"$tag.png").outputStream().use{assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG,100,it))}
        } finally {bitmap.recycle()}
    }

    @Test fun expandAndEditOnlyTheChosenRevision(){
        val day=LocalDate.of(2026,12,21)
        val document=TodoState()
        val start=RoutineDraft(null,day,"工作日收尾",setOf(1,2,3,4,5),515,zone="Asia/Shanghai")
        TodoRoutines.applyRule(document,start.id,start.request())
        for(i in 1..8){
            val prior=MoriRoutines.rows(document,day).single()
            val edit=RoutineDraft.edit(prior).copy(day=day.plusDays(i.toLong()),text="后续清单 $i")
            TodoRoutines.applyRule(document,edit.id,edit.request())
        }
        val rows=MoriRoutines.rows(document,day)
        var draft by mutableStateOf<RoutineDraft?>(null)
        var saved by mutableStateOf<RoutineDraft?>(null)
        ui.setContent {
            MoriTheme(darkOverride=false){
                val active=draft
                if(active==null){
                    RoutineDialog(rows,false,"",{}){draft=it}
                }else{
                    RoutineEditor(active,false,"",{draft=it.copy(change=taskId())},{saved=active},{draft=null})
                }
            }
        }
        ui.onNodeWithText("后续调整（8）").performClick()
        ui.onNodeWithText("后续清单 1").assertIsDisplayed()
        capture("固定待办","routine-list")
        ui.onNode(hasScrollToIndexAction() and hasAnyDescendant(hasText("后续清单 1")) and hasAnyAncestor(hasScrollToIndexAction()))
            .performScrollToIndex(7)
        ui.onNodeWithText("后续清单 8").performClick()
        ui.runOnIdle{
            assertEquals(day.plusDays(8),draft?.day)
            assertEquals("后续清单 8",draft?.text)
        }
        ui.onNodeWithText("08:35").performScrollTo().performClick()
        ui.onNodeWithText("选择提醒时间").assertExists()
        ui.onNode(hasText("取消") and hasAnyAncestor(hasAnyDescendant(hasText("选择提醒时间")))).performClick()
        ui.runOnIdle{ assertEquals(515,draft?.minute);assertNull(saved) }
        ui.onNodeWithText("取消").performClick()
        ui.onNodeWithText("工作日收尾").performClick()
        ui.onNodeWithText("查看将被覆盖的 8 项调整").performScrollTo().performClick()
        ui.onNodeWithText("后续清单 1").performScrollTo().assertIsDisplayed()
        ui.onNodeWithText("将覆盖 8 项已安排的后续调整。",substring=true).assertIsDisplayed()
        ui.onNodeWithText("保存").assertIsDisplayed()
        capture("编辑固定待办","routine-impact")
        ui.onNodeWithText("周末").performScrollTo().performClick()
        ui.onNodeWithText("保存").performClick()
        ui.runOnIdle{
            assertEquals(setOf(6,7),saved?.weekdays)
            assertEquals(day,saved?.day)
            assertEquals("工作日收尾",saved?.text)
            assertEquals(8,MoriRoutines.rows(document,day).single().future.size)
        }
    }
}
