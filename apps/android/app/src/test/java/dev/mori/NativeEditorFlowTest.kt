package dev.mori

import java.io.ByteArrayOutputStream
import java.time.LocalDate
import java.util.concurrent.CancellationException
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NativeEditorFlowTest {
    @Test fun independentEditsKeepRemoteTimeAndFilesAndRespectDeletion(){
        val day=LocalDate.of(2026,12,25)
        val state=TodoState()
        val seed=TaskDraft.fresh(day,"核对合同").copy(minute=510,labels="项目",person="小林")
        seed.applyTo(state,emptyList())
        val here=TaskDraft.load(state,seed.id)
        val latest=here.copy(minute=740).withLabels(listOf("出差"))
        latest.applyTo(state,emptyList())
        val file=taskId()
        state.patch(file,"attachment",org.json.JSONObject().put("name","照片.jpg")
            .put("parent",seed.id).put("size",47).put("sha","ab".repeat(32)).put("created",9000),1)
        val time=state.find(seed.id)!!.scheduleKey
        here.copy(text="核对合同和附件",person="小蓝").saveEditor(state,emptyList())
        val merged=TaskDraft.load(state,seed.id)
        assertEquals("核对合同和附件",merged.text)
        assertEquals("小蓝",merged.person)
        assertEquals("出差",merged.labels)
        assertEquals(time,state.find(seed.id)!!.scheduleKey)
        assertEquals(file,merged.assets.single().id)
        val before=state.clock
        val changed=assertThrows(TaskEditConflict::class.java){here.copy(text="另一个版本").saveEditor(state,emptyList())}
        assertEquals(listOf(TaskDifference("文字","另一个版本","核对合同和附件")),changed.differences)
        val timeConflict=assertThrows(TaskEditConflict::class.java){here.copy(minute=750).saveEditor(state,emptyList())}
        assertEquals(listOf(TaskDifference("时间","12:30","12:20")),timeConflict.differences)
        val mine=here.copy(text="改标题",person="小王").withLabels(listOf("我的标签"))
        val many=assertThrows(TaskEditConflict::class.java){mine.saveEditor(state,emptyList())}
        assertEquals(listOf("文字","关联人","标签"),many.differences.map{it.field})
        assertEquals(mine.labelValues(),mine.separateCopy().labelValues())
        assertEquals(mine.person,mine.separateCopy().person)
        assertThrows(IllegalStateException::class.java){here.deleteFrom(state)}
        assertEquals(before,state.clock)
        state.delete(seed.id)
        val local=merged.copy(text="原文已删除",card=true,assets=emptyList())
        assertTrue(assertThrows(TaskEditConflict::class.java){local.saveEditor(state,emptyList())}.removed)
        val copy=local.separateCopy()
        copy.saveEditor(state,emptyList())
        assertNull(state.find(seed.id))
        assertNull(state.find(file))
        assertEquals("原文已删除",state.find(copy.id)?.content)
        assertEquals(740,TaskDraft.load(state,copy.id).minute)
    }
    @Test fun differenceShowsTheChangedWordsEvenAfterALongSharedPrefix(){
        val same="很长的共同开头".repeat(30)
        val shown=textDifference("文字",same+"📕合同",same+"📙发票")
        assertTrue(shown.local.endsWith("📕合同")&&shown.synced.endsWith("📙发票"))
        assertTrue(shown.local.startsWith("…")&&shown.synced.startsWith("…"))
    }

    @Test fun editorDoesNotDeleteAReplacementOrRestoreDiscardedRemotePhotos(){
        val state=TodoState()
        val task=TaskDraft.fresh(LocalDate.of(2026,12,25),"图文")
        task.applyTo(state,emptyList())
        val file=taskId()
        state.patch(file,"attachment",org.json.JSONObject().put("name","合同.pdf")
            .put("parent",task.id).put("size",47).put("sha","ab".repeat(32)).put("created",9000),0)
        val original=TaskDraft.load(state,task.id)
        state.patch(file,"attachment",org.json.JSONObject().put("sha","bd".repeat(32)),1)
        val conflict=assertThrows(TaskEditConflict::class.java){original.copy(assets=emptyList()).saveEditor(state,emptyList())}
        assertEquals("附件",conflict.differences.single().field)
        assertEquals("bd".repeat(32),state.find(file)?.text("sha"))
        state.delete(file)
        original.copy(text="已收到").saveEditor(state,emptyList())
        assertNull(state.find(file))
        val m=HomeMemory()
        m.editor=original
        assertFalse(m.edited())
        m.editor=original.copy(text="一半")
        assertTrue(m.edited())
        m.editor=original
        assertFalse(m.edited())
        m.dispose()
        assertFalse(m.edited())
    }

    @Test fun collapsingFinishedChecksKeepsTheSameReorderParents(){
        val parent=TodayTodo.Entry("routine:a","routine","a","检查",true,false,checksTotal=1,checksDone=1)
        val child=TodayTodo.Entry("check:a:one","check","a","逐项",true,true,depth=1)
        val task=TodayTodo.Entry("item:b","item","b","普通",false,true)
        val all=listOf(parent,child,task)
        assertEquals(listOf(parent,task),TaskGroups(all).rows)
        val open=TaskGroups(all,expanded=mapOf("a" to true))
        assertEquals(all,open.rows)
        assertEquals(0,open.group(1))
        assertEquals(listOf("b","a"),open.move(0,1))
        assertEquals(listOf(task),TaskGroups(all,true,mapOf("a" to true)).rows)
    }

    @Test fun dateDropRequiresAnOpenMenuAndADayInTheVisibleViewport(){
        val drop=TaskDateDrop()
        val here=LocalDate.of(2026,12,27)
        val target=TaskDateDrop.Target(TaskDateDrop.Zone.Date,here)
        val header=TaskDateDrop.Target(TaskDateDrop.Zone.Trigger)
        val panel=TaskDateDrop.Target(TaskDateDrop.Zone.Panel)
        drop.listOrigin=androidx.compose.ui.geometry.Offset(20f,80f)
        drop.register(header,androidx.compose.ui.geometry.Rect(20f,10f,100f,48f))
        drop.register(target,androidx.compose.ui.geometry.Rect(40f,60f,110f,110f))
        drop.start()
        drop.move(androidx.compose.ui.geometry.Offset(32f,15f))
        drop.open()
        assertFalse(drop.opened)
        drop.move(androidx.compose.ui.geometry.Offset(34f,-55f))
        drop.open()
        drop.register(panel,androidx.compose.ui.geometry.Rect(0f,48f,120f,100f))
        drop.move(androidx.compose.ui.geometry.Offset(32f,15f))
        assertEquals(here,drop.hover?.date)
        drop.move(androidx.compose.ui.geometry.Offset(32f,26f))
        assertNull(drop.hover)
        drop.reset()
        assertFalse(drop.opened||drop.active)
    }

    @Test fun dateDropUsesTodayWithoutOpeningAndBlocksTheButtonBehindTheCalendar(){
        val today=LocalDate.of(2026,12,27)
        val drop=TaskDateDrop()
        val quick=TaskDateDrop.Target(TaskDateDrop.Zone.QuickToday,today)
        val trigger=TaskDateDrop.Target(TaskDateDrop.Zone.Trigger)
        val panel=TaskDateDrop.Target(TaskDateDrop.Zone.Panel)
        fun point(x:Float,y:Float)=drop.move(androidx.compose.ui.geometry.Offset(x,y))
        drop.register(quick,androidx.compose.ui.geometry.Rect(110f,30f,155f,65f))
        drop.register(trigger,androidx.compose.ui.geometry.Rect(0f,30f,108f,65f))
        drop.start()
        point(132f,50f)
        assertEquals(today,drop.destination)
        drop.open()
        assertFalse(drop.opened)
        point(28f,50f)
        drop.open()
        drop.register(panel,androidx.compose.ui.geometry.Rect(10f,40f,200f,240f))
        point(132f,50f)
        assertNull(drop.destination)
        assertEquals(-1,drop.scrollEdge)
        point(66f,234f)
        assertEquals(1,drop.scrollEdge)
        val date=TaskDateDrop.Target(TaskDateDrop.Zone.Date,today.plusDays(3))
        drop.register(date,androidx.compose.ui.geometry.Rect(45f,190f,90f,236f))
        assertEquals(today.plusDays(3),drop.destination)
        point(204f,234f)
        assertNull(drop.destination)
        assertEquals(0,drop.scrollEdge)
        drop.reset()
        assertNull(drop.destination)
    }

    @Test fun dayRolloverFollowsTodayOnlyWithAnIdleComposer(){
        val m=HomeMemory()
        val actual=m.today
        val tomorrow=actual.plusDays(1)
        val zone=m.calendarZone
        val pages=m.visiblePages
        m.hideCompleted.value=true
        m.syncCalendar(zone,actual)
        assertSame(pages,m.visiblePages)
        assertTrue(m.hideCompleted.value)
        m.syncCalendar(zone,tomorrow)
        assertFalse(m.hideCompleted.value)
        assertEquals(tomorrow,m.day)
        assertNotSame(pages,m.visiblePages)
        m.day=actual.minusDays(2)
        m.syncCalendar(zone,tomorrow.plusDays(1))
        assertEquals(actual.minusDays(2),m.day)
        m.day=m.today
        val manual=m.detailsDraft().copy(person="小杨")
        m.takeDetails(manual)
        assertTrue(m.hasPendingTask())
        m.syncCalendar(zone,tomorrow.plusDays(2))
        assertEquals(tomorrow.plusDays(1),m.day)
        assertEquals("小杨",m.draftPerson)
        m.clearComposer()
        m.day=m.today
        m.draft="交接清单"
        val chosen=m.day
        m.syncCalendar(zone,chosen.plusDays(1))
        assertEquals(chosen,m.day)
        assertEquals("交接清单",m.draft)
        m.clearComposer()
        assertFalse(m.hasPendingTask())
        m.day=m.today
        val zoned=m.visiblePages
        val other=if(zone.id=="Asia/Tokyo")"UTC" else "Asia/Tokyo"
        m.syncCalendar(java.time.ZoneId.of(other),m.today)
        assertNotSame(zoned,m.visiblePages)
        assertEquals(other,m.calendarZone.id)
    }

    @Test fun editorAndAttachmentOnlyDraftKeepTheirDayAtMidnight(){
        val m=HomeMemory()
        val old=m.today
        val open=TaskDraft.fresh(old,"未保存")
        m.editor=open
        m.syncCalendar(m.calendarZone,old.plusDays(1))
        assertSame(open,m.editor)
        assertEquals(old,m.day)
        m.editor=null
        m.day=m.today
        val file=TaskAsset("doc","合同.docx")
        m.takeFiles(m.detailsDraft().copy(assets=listOf(file)))
        assertTrue(m.hasPendingTask())
        m.syncCalendar(m.calendarZone,old.plusDays(2))
        assertEquals(old.plusDays(1),m.day)
        assertEquals(listOf(file),m.draftFiles)
        m.clearComposer()
        assertFalse(m.hasPendingTask())
    }

    @Test fun composerToolsKeepManualDetailsAndPendingFilesSeparateFromEditing(){
        val memory=HomeMemory()
        memory.draft="明天下午 3 点 发送周报 #月底 @小周"
        memory.editor=memory.detailsDraft()
        val manual=checkNotNull(memory.editor).withLabels(listOf("工作")).copy(person="小陈")
        memory.takeDetails(manual)
        memory.editor=null
        val combined=memory.quickTask()
        assertEquals(listOf("工作","月底"),combined.labelValues())
        assertEquals("小陈",combined.person)
        assertEquals("发送周报 @小周",combined.text)
        assertEquals(15*60,combined.minute)
        val file=java.io.File.createTempFile("mori-composer-",".jpg")
        try{
            val photo=TaskAsset(taskId(),"待办照片.jpg",camera=file)
            memory.editor=combined.copy(assets=listOf(photo))
            memory.takeFiles(checkNotNull(memory.editor))
            memory.editor=null
            assertTrue(file.exists())
            memory.editor=memory.quickTask()
            memory.taskTool=RowTool.Attach
            memory.editor=null
            assertNull(memory.taskTool)
            assertTrue(file.exists())
            assertEquals(listOf(photo),memory.quickTask().assets)
            memory.clearComposer()
            assertFalse(file.exists())
            assertTrue(memory.draft.isEmpty()&&memory.draftLabels.isEmpty()&&memory.draftFiles.isEmpty())
            assertTrue(memory.draftPerson.isEmpty())
        }finally{file.delete()}
    }

    @Test fun fileNamesUseTheSharedRevisionAndPhotoSuffixes(){
        fun short(name:String,w:Int)=fittedFileName(name,(0..name.length).toList()){it.length<=w}
        assertEquals("…193218_115.jpg",short("Mori_20261224_193218_115.jpg",15))
        assertEquals("客户交付…-v3.12.docx",short("客户交付汇总审核记录-v3.12.docx",16))
        assertTrue(short("project-test-document.tar.gz",14).endsWith(".tar.gz"))
        assertEquals(".gitignore",short(".gitignore",5))
    }

    @Test fun deletionScopeUsesCurrentPeerAndChannel(){
        assertEquals("从手机和「工作电脑」删除这条待办。",MoriEditor.deletion("工作电脑",3,MoriEditor.REMOVE_TASK))
        assertEquals("先从手机删除附件副本，重连后「工作电脑」也会删除。待办和原始文件保留。",
            MoriEditor.deletion("工作电脑",0,MoriEditor.REMOVE_ATTACHMENT))
        for(status in listOf(1,2)){
            val message=MoriEditor.deletion("办公室",status,MoriEditor.CLEAR_CLIPS)
            assertTrue(message.contains("恢复同步后「办公室」也会删除"))
            assertTrue(message.contains("无法撤销"))
        }
    }

    @Test fun attachmentExportsKeepChineseAndRejectInvalidUnicode(){
        val file=java.io.File.createTempFile("mori-sheet-",".csv")
        try{
            val text="合同,负责人\r\n延期,周明"
            for(codec in listOf("UTF-8","UTF-16LE","UTF-16BE","GB18030")){
                val source=(if(codec.startsWith("UTF-16"))"\uFEFF" else "")+text
                val bytes=source.toByteArray(java.nio.charset.Charset.forName(codec))
                file.writeBytes(bytes)
                assertEquals("周明",attachmentDocument(file,"报价单.CSV").rows!![1][1])
                assertArrayEquals(bytes,file.readBytes())
            }
            file.writeBytes(byteArrayOf(0xef.toByte(),0xbb.toByte(),0xbf.toByte(),0xfe.toByte()))
            assertThrows(java.nio.charset.CharacterCodingException::class.java){attachmentDocument(file,"invalid.txt")}
        }finally{file.delete()}
    }
    @Test fun attachmentCsvIsBoundedAndKeepsQuotedText(){
        val valid=attachmentText("\uFEFF名称,数量,备注\r\n\"合同,附件\",2,\"第一行\n第二行\"\r\n图纸,3,".reader(),true)
        assertEquals(listOf("合同,附件","2","第一行\n第二行"),valid.rows!![1])
        assertEquals("",valid.rows[2][2])
        assertFalse(valid.truncated)
        val bad="标题,描述\n错误,\"缺少引号"
        assertEquals(AttachmentText(bad,false,null),attachmentText(bad.reader(),true))
        val prefix="a,"+"x".repeat(16381)
        val clipped=attachmentText((prefix+"📂").reader(),true)
        assertTrue(clipped.truncated)
        assertEquals(prefix,clipped.text)
        assertNull(clipped.rows)
        assertThrows(IllegalArgumentException::class.java){attachmentText("a\u0000b".reader(),false)}
    }

    @Test fun attachmentDayAndPlacementFollowTheVisibleOccurrence(){
        fun row(kind:String,id:String,depth:Int=0)=TodayTodo.Entry(id,kind,id,"本周整理",false,true,depth)
        val view=TodayTodo.Projection("2026-12-24",1,listOf(row("item","a"),row("routine","b"),row("check","c",1)))
        assertEquals(mapOf("a" to "a","b_day_20261224" to "b"),view.attachmentOwners())
        assertFalse(view.copy(day="2026-12-25").attachmentOwners().containsKey("b_day_20261224"))
        val image=TaskAsset("i","截图.png")
        val file=TaskAsset("f","表格.csv")
        val preview=image.copy(available=true)
        assertTrue(imageTask(listOf(preview),"图片"))
        assertTrue(imageTask(listOf(preview),"截图.png"))
        assertTrue(imageTask(listOf(preview),"截图待办"))
        assertTrue(imageTask(listOf(preview.copy(name="粘贴图片.png")),"粘贴图片.png"))
        assertFalse(imageTask(listOf(preview),"请审批报价单"))
        assertFalse(imageTask(listOf(preview.copy(name="发票.png")),"发票.png"))
        assertFalse(imageTask(listOf(image),"图片"))
        assertFalse(imageTask(listOf(preview,file),"2 个附件"))
        assertTrue(inlineAssets(listOf(image),"事项",360f))
        assertFalse(inlineAssets(listOf(image,image),"事项",360f))
        assertTrue(inlineAssets(listOf(image,image),"事项",411f))
        assertFalse(inlineAssets(listOf(file),"事项",411f))
        assertTrue(inlineAssets(listOf(file),"事项",500f))
        assertFalse(inlineAssets(listOf(file),"事项\n说明",500f))
    }

    @Test fun attachmentRemovalOnlyDeletesTheUnchangedAttachment(){
        val state=TodoState()
        val task=TaskDraft.fresh(LocalDate.of(2026,12,24),"核对合同")
        task.applyTo(state,emptyList())
        val file=TaskAsset("file_1","合同.csv","ab".repeat(32),6)
        state.patch(file.id,"attachment",org.json.JSONObject().put("parent",task.id)
            .put("name",file.name).put("size",file.size).put("sha",file.sha).put("created",System.currentTimeMillis()),0)
        for(changed in listOf(file.copy(sha="cd".repeat(32)),file.copy(name="新合同.csv"),file.copy(size=5))){
            assertThrows(IllegalStateException::class.java){state.removeCheckedAttachment(changed)}
        }
        assertTrue(state.live(state.find(file.id)!!))
        state.removeCheckedAttachment(file)
        assertNull(state.find(file.id))
        assertTrue(state.rows.single{it.id==file.id}.deleted)
        assertThrows(IllegalStateException::class.java){state.removeCheckedAttachment(file)}
        assertEquals("核对合同",TaskDraft.load(state,task.id).text)
    }

    @Test fun labelPickerPreservesNamesAndDoesNotDeleteTheirTasks(){
        val day=LocalDate.of(2026,12,24)
        val state=TodoState()
        TodoDetails.createLabel(state,"客户，华东")
        TodoDetails.createLabel(state,"Review")
        assertThrows(IllegalArgumentException::class.java){TodoDetails.createLabel(state," review ")}
        val first=TaskDraft.fresh(day,"整理合同").copy(labelInput="客户，华东").acceptLabelInput(state.labelCatalog.toList())
        val second=TaskDraft.fresh(day,"安排回访").copy(labelInput="review, 工作,review").acceptLabelInput(state.labelCatalog.toList())
        first.applyTo(state,emptyList())
        second.applyTo(state,emptyList())
        val loaded=TaskDraft.load(state,first.id)
        assertEquals(listOf("客户，华东"),loaded.labelValues())
        assertFalse(loaded.copy(person="小陈").buildPatch(state.find(first.id)).has("labels"))
        assertEquals(listOf("Review","工作"),TaskDraft.load(state,second.id).labelValues())
        assertThrows(IllegalArgumentException::class.java){
            first.copy(labelInput="1，2，3，4，5，6").acceptLabelInput(emptyList())
        }
        val edited=loaded.withLabels(loaded.labelValues()+"Review")
        edited.applyTo(state,emptyList())
        val before=state.clock
        assertEquals(2,TodoDetails.deleteLabel(state,"Review"))
        assertEquals(before+2,state.clock)
        assertEquals("整理合同",state.find(first.id)!!.content)
        assertEquals(listOf("客户，华东"),TodoDetails.labels(state.find(first.id)!!))
        assertEquals("安排回访",state.find(second.id)!!.content)
        assertThrows(IllegalStateException::class.java){edited.applyTo(state,emptyList())}
    }

    @Test fun quickInputSharesTheDesktopGrammarAndRoundTripsMetadata(){
        val input=QuickTodoInput()
        val today=LocalDate.of(2026,12,31)
        val now=today.atTime(23,55)
        val selected=today.minusDays(3)
        val source="明天下午 3 点 整理周报 #工作 @小林"
        val result=checkNotNull(input.update(source,selected,now=now))
        assertEquals(today.plusDays(1),result.date)
        assertEquals(900,result.minute)
        val task=result.apply(TaskDraft.fresh(selected,source))
        val state=TodoState()
        task.applyTo(state,emptyList())
        val loaded=TaskDraft.load(state,task.id)
        assertEquals("整理周报",loaded.text)
        assertEquals("工作",loaded.labels)
        assertEquals("小林",loaded.person)
        assertEquals(result.minute,loaded.minute)
        val off=checkNotNull(input.update(source,selected,dismiss=true,now=now))
        assertEquals(selected,off.date)
        assertEquals("明天下午 3 点 整理周报",off.body)
        assertTrue(input.update(source+" #日报",selected,now=now)!!.badge.isEmpty())
        val later=input.update("15分钟后 收尾",selected,now=now)!!
        assertEquals(10,later.minute)
        assertEquals(later.minute,input.update("15分钟后 收尾记录",selected,now=now.plusMinutes(3))!!.minute)
        assertEquals(selected,input.update("09:15 对账",selected,now=now)!!.date)
        assertNull(input.update("https://example.org:8080/a",selected,now=now))
        assertNull(input.update("打开 2026-12-28.xlsx",selected,now=now))
        val wide=checkNotNull(input.update("提醒我明天下午３点半交付　＃项目　＠小姚",selected,now=now))
        assertEquals(today.plusDays(1),wide.date)
        assertEquals(930,wide.minute)
        val saved=wide.apply(TaskDraft.fresh(selected,"交付"))
        assertEquals("交付",saved.text)
        assertEquals("项目",saved.labels)
        assertEquals("小姚",saved.person)
    }

    @Test fun clipboardSwipeKeepsShortPansAndUsesDifferentReleaseThresholds(){
        assertEquals(ClipSwipe.None,clipDragAction(-299f,1000))
        assertEquals(ClipSwipe.None,clipDragAction(259f,1000))
        assertEquals(ClipSwipe.Remove,clipDragAction(-300f,1000))
        assertEquals(ClipSwipe.Copy,clipDragAction(260f,1000))
        assertEquals(ClipSwipe.None,clipDragAction(-40f,0))
        // Re-touching a returning row cannot inherit a successful distance
        // or perform an action before the new side is visibly exposed.
        assertEquals(ClipSwipe.None,clipDragAction(-35f,1000,-350f))
        assertEquals(ClipSwipe.None,clipDragAction(320f,1000,210f))
        assertEquals(ClipSwipe.None,clipDragAction(-330f,1000,20f))
        assertEquals(ClipSwipe.Remove,clipDragAction(-340f,1000,-300f))
    }
    @Test fun collapsingCompletedPreservesParentSlotsAndAllChildren(){
        fun row(id:String,depth:Int=0,done:Boolean=false)=TodayTodo.Entry(id+depth,"item",id,id,done,true,depth)
        val original=listOf(row("A"),row("A",1,true),row("B",done=true),row("B",1,true),row("C"))
        val visible=TaskGroups(original,true)
        assertEquals(listOf("A","A","C"),visible.rows.map{it.id})
        assertEquals(listOf("C","B","A"),visible.move(1,0))
        assertEquals(listOf("C","B","A"),visible.move(0,1))
        val expanded=mapOf("B" to true)
        val full=TaskGroups(original,false,expanded)
        val hidden=TaskGroups(original,true,expanded)
        assertEquals(1 to 14,full.anchorAfterFilter(1,14))
        assertEquals(2 to 0,full.anchorAfterFilter(3,9))
        assertEquals(2 to 12,full.anchorAfterFilter(4,12))
        assertEquals(4 to 12,hidden.anchorAfterFilter(2,12))
        assertEquals(0 to 0,full.anchorAfterFilter(0,0))
        assertNull(MoriEditor.order(3,0,1,intArrayOf(1,0)))
        assertNull(MoriEditor.order(3,0,1,intArrayOf(1,2,1)))
        assertEquals(original,TaskGroups(original).rows)
    }
    @Test fun calendarUsesTheSameCountsAsTheSelectedDay(){
        val state=TodoState()
        val day=LocalDate.of(2028,2,28)
        val once=TaskDraft.fresh(day,"报告")
        once.applyTo(state,emptyList())
        state.patch(once.id,"item",org.json.JSONObject().put("done",true),0)
        TaskDraft.fresh(day,"每天").copy(minute=540,repeat=1,zone="Asia/Shanghai").applyTo(state,emptyList())
        // UTC midnight on March 1 is still February 29 in Los Angeles.
        val atBoundary=TaskDraft.fresh(day.plusDays(2),"跨月").copy(minute=0,zone="UTC")
        atBoundary.applyTo(state,emptyList())
        val west=java.time.ZoneId.of("America/Los_Angeles")
        val february=java.time.YearMonth.from(day)
        val local=MoriToday.month(state,february,42,west).last()
        assertEquals(TodayTodo.project(state,"2028-02-29",42,west).total,local.total)
        assertTrue(TodayTodo.project(state,"2028-02-29",42,west).entries.any{it.id==atBoundary.id})
        val zone=java.time.ZoneId.of("Asia/Shanghai")
        val summaries=MoriToday.month(state,java.time.YearMonth.from(day),42,zone)
        assertEquals(29,summaries.size)
        for(i in summaries.indices){
            val cell=summaries[i]
            val actual=TodayTodo.project(state,cell.day,42,zone)
            assertEquals(actual.total,cell.total)
            assertEquals(actual.completed,cell.completed)
        }
        assertEquals(2,summaries[27].total)
        assertEquals(1,summaries[27].completed)
        assertEquals(1,summaries[28].total)
        var steps=0
        assertThrows(CancellationException::class.java){
            MoriToday.month(state,java.time.YearMonth.from(day),42,zone){if(++steps==3)throw CancellationException()}
        }
        assertEquals(3,steps)
    }
    @Test fun taskEdgeScrollStartsGentlyAndStopsAtTheListBoundary(){
        fun speed(at:Float)=taskEdgeSpeed(at,300f,24f,true,true)
        assertEquals(0f,speed(-1f),0f)
        assertEquals(0f,speed(300f),0f)
        assertEquals(0f,speed(24f),0f)
        assertEquals(-336f,speed(0f),0f)
        assertEquals(-84f,speed(12f),0f)
        assertEquals(84f,speed(288f),0f)
        assertEquals(0f,taskEdgeSpeed(4f,300f,24f,false,true),0f)
        assertEquals(0f,taskEdgeSpeed(298f,300f,24f,true,false),0f)
        assertEquals(0f,taskEdgeSpeed(15f,30f,24f,true,true),0f)
    }

    @Test fun taskOrderMovesTheParentOnceWithoutSeparatingItsChecklist(){
        fun row(id:String,depth:Int=0)=TodayTodo.Entry(id+depth,if(depth==0)"item" else "check",id,"待办",false,true,depth)
        val groups=TaskGroups(listOf(row("A"),row("A",1),row("B"),row("C"),row("C",1)))
        assertEquals(2,groups.group(4))
        assertEquals(-1,groups.dropGroup(null,false,4,true))
        assertEquals(-1,groups.dropGroup(null,true,3,true))
        assertEquals(2,groups.dropGroup(null,true,4,true))
        assertEquals(0,groups.dropGroup(1,true,4,false))
        assertEquals(listOf("B","C","A"),groups.move(0,groups.group(4)))
        assertEquals(listOf("C","A","B"),groups.move(2,0))
        assertNull(groups.move(groups.group(0),groups.group(1)))
        assertNull(groups.move(1,groups.group(99)))
        assertNull(MoriEditor.order(1001,0,1))
    }
    @Test fun editorKeepsSelectionThroughAttachmentsAndDiscardsStaleCallbacks(){
        val m=HomeMemory()
        val body="项目😀资料"
        m.typeDraft(androidx.compose.ui.text.input.TextFieldValue(body,androidx.compose.ui.text.TextRange(4)))
        val task=TaskDraft.fresh(LocalDate.now(),body,body)
        m.editor=task
        assertEquals(4,m.bodyField.selection.start)
        val edited=m.bodyField.copy(text=body+"!",selection=androidx.compose.ui.text.TextRange(4,6))
        m.typeBody(task.id,edited)
        m.editor=m.editor!!.copy(minute=31)
        assertEquals(edited,m.bodyField)
        m.editor=TaskDraft.fresh(LocalDate.now(),"另一条")
        m.typeBody(task.id,edited)
        assertEquals("另一条",m.bodyField.text)
        m.dispose()
        assertEquals("",m.bodyField.text)
        assertEquals("",m.draftField.text)
    }
    @get:Rule val temp=TemporaryFolder()

    @Test fun largeFileFilterRetainsOnlyPaintedRowsUntilNewSelectionIsReady(){
        val old=TransferIndex(sent=listOf(SentFile("a","合同.pdf",34)))
        val frame=FileFilterFrame()
        assertTrue(frame.pending().loading)
        frame.painted(old)
        val waiting=frame.pending()
        assertTrue(waiting.filtering)
        assertSame(old.sent,waiting.sent)
        assertFalse(waiting.loading)
        frame.painted(waiting)
        assertEquals(old.sent,frame.pending().sent)
        frame.painted(TransferIndex(error=true))
        assertTrue(frame.pending().loading)
        assertTrue(FileFilterFrame().pending().sent.isEmpty())
    }

    @Test fun recentProjectionsExpireOnRevisionOrPauseAndNeverCrossOwners(){
        val workspace=WorkspaceMemory()
        val memory=workspace.bind("office",18)
        val cache=memory.visiblePages
        val received=ArrayList<ReceivedFile>()
        val sent=ArrayList<SentFile>()
        val index=TransferIndex()
        cache.retain(VisibleWorkspacePages.Files(received,sent,2L,index))
        assertSame(index,cache.transfers(received,sent,2L))
        assertNull(cache.transfers(received,sent,3L))
        assertNull(cache.transfers(ArrayList(),sent,2L))
        workspace.hide()
        cache.retain(VisibleWorkspacePages.Files(received,sent,2L,index))
        assertNull(memory.visiblePages.transfers(received,sent,2L))
        assertNotSame(memory.visiblePages,workspace.bind("mobile",19).visiblePages)
        workspace.retire()
    }

    @Test fun aDesktopRequestCannotDiscardAnUnsavedPhoneTaskPhotoOrPendingSave(){
        val model=WorkspaceMemory()
        val owner=model.bind("draft-pc",55)
        fun canSwitch()=WorkspaceMemory.canLeaveForRemote("draft-pc",55)
        assertTrue(canSwitch())
        owner.draft="还没写完"
        assertFalse(canSwitch())
        owner.day=owner.day.plusDays(1)
        assertFalse(canSwitch())
        assertTrue(WorkspaceMemory.canLeaveForRemote("other",55))
        assertTrue(WorkspaceMemory.canLeaveForRemote("draft-pc",56))
        owner.day=owner.day.minusDays(1)
        owner.clearComposer()
        val camera=temp.newFile("unsaved.jpg")
        owner.attachment=PendingAttachment(MoriEditor.CAMERA,camera)
        assertFalse(canSwitch())
        assertTrue(camera.exists())
        owner.discardAttachment()
        owner.writingTask.value=true
        assertFalse(canSwitch())
        owner.writingTask.value=false
        assertTrue(canSwitch())
        owner.draft="local"
        model.retire()
        assertTrue(canSwitch())
    }

    @Test fun retainedWorkspaceSurvivesRecreationButNeverSwitchesOwners(){
        val model=WorkspaceMemory()
        val first=model.bind("pc",17)
        val preview=temp.newFile("photo.jpg")
        val camera=temp.newFile("pending.jpg")
        val item=TaskDraft.fresh(LocalDate.of(2026,12,25),"草稿").copy(
            assets=listOf(TaskAsset("image","preview.jpg",camera=preview)))
        first.editor=item
        first.attachment=PendingAttachment(MoriEditor.CAMERA,camera)
        first.draft="另一行"
        first.sentTab=true
        first.filePane.fileQuery="合同"
        assertTrue(first.filePane.fileFilterChanged())
        first.showMore(100)
        val rotated=model.bind("pc",17)
        assertSame(first,rotated)
        assertFalse(rotated.filePane.fileFilterChanged())
        assertTrue(rotated.sentTab)
        assertEquals(60,rotated.clipLimit)
        assertSame(item,rotated.editor)
        assertTrue(camera.exists()&&preview.exists())
        val other=model.bind("work",18)
        assertNotSame(first,other)
        assertNull(first.editor)
        assertFalse(camera.exists()||preview.exists())
        assertEquals("",other.draft)
        assertEquals("",other.filePane.fileQuery)
        assertEquals(30,other.clipLimit)
        assertFalse(other.sentTab)
        assertNotSame(other,model.bind("work",19))
        model.retire()
    }

    @Test fun pickerWaitsForForegroundAndRejectsLateOrWrongResults(){
        fun next(stage:Int,event:Int,ok:Boolean=true,current:Boolean=true,visible:Boolean=true)=
            MoriEditor.transition(stage,event,current,visible,ok)
        with(MoriEditor){
            assertEquals(PERMISSION,next(IDLE,TAKE_PHOTO,false))
            assertEquals(IDLE,next(PERMISSION,GRANTED,false))
            assertEquals(READY,next(PERMISSION,GRANTED,visible=false))
            assertEquals(-1,next(READY,RESUME,visible=false))
            assertEquals(CAMERA,next(READY,RESUME))
            assertEquals(-1,next(CAMERA,FILE_RESULT))
            assertEquals(INSPECT,next(CAMERA,PHOTO_RESULT,visible=false))
            assertEquals(-1,next(CAMERA,PHOTO_RESULT,current=false))
            assertEquals(DOCUMENTS,next(IDLE,PICK_FILES))
            assertEquals(IDLE,next(DOCUMENTS,FILE_RESULT,false))
            assertEquals(-1,next(INSPECT,FILE_RESULT))
        }
    }

    @Test fun streamAndProviderLimitsUseTheSameRemainingBudget(){
        val mib=1024L*1024
        assertEquals(16*mib,MoriEditor.room(0,0,Long.MAX_VALUE))
        assertEquals(1L,MoriEditor.room(7,64*mib-1,Long.MAX_VALUE))
        assertEquals(-1L,MoriEditor.room(8,0,Long.MAX_VALUE))
        assertEquals(-1L,MoriEditor.room(1,5,4))
        val payload="abc".toByteArray()
        val bytes=ByteArrayOutputStream()
        val staged=MoriEditor.stage(payload.inputStream(),bytes,0,0,3){}
        assertEquals(3L,staged.first)
        assertEquals("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",staged.second)
        assertArrayEquals(payload,bytes.toByteArray())
        bytes.reset()
        assertThrows(IllegalStateException::class.java){
            MoriEditor.stage(payload.inputStream(),bytes,4,64*mib-2,Long.MAX_VALUE){}
        }
        assertTrue(bytes.size()<=2)
        assertThrows(CancellationException::class.java){
            MoriEditor.stage(payload.inputStream(),bytes,0,0,3){throw CancellationException()}
        }
    }

    @Test fun reminderAndBacklogJumpsNeverRetargetAnUnsentDraft(){
        val m=HomeMemory()
        val current=TodoDestination("task",m.day.toString())
        val yesterday=current.copy(day=m.day.minusDays(1).toString())
        assertTrue(m.canFollowTask(yesterday))
        val day=m.day
        val text=androidx.compose.ui.text.input.TextFieldValue("出门前记得带上",androidx.compose.ui.text.TextRange(1,4))
        m.typeDraft(text)
        m.takeDetails(m.detailsDraft().copy(person="小陈"))
        assertTrue(m.canFollowTask(current))
        assertTrue(m.canFollowTask(yesterday))
        m.day=day.minusDays(1)
        assertEquals("",m.draft)
        assertEquals("",m.draftPerson)
        assertTrue(m.hasDraftOn(day)&&m.hasPendingTask())
        val photo=temp.newFile("分日待办.jpg")
        m.takeFiles(m.quickTask().copy(assets=listOf(TaskAsset("photo","分日待办.jpg",camera=photo))))
        m.day=day
        assertEquals(text,m.draftField)
        assertEquals("小陈",m.draftPerson)
        assertTrue(m.draftFiles.isEmpty())
        m.clearComposer()
        assertTrue(m.hasPendingTask()&&photo.exists())
        m.day=day.minusDays(1)
        assertEquals(photo,m.draftFiles.single().camera)
        m.day=day
        m.dispose()
        assertFalse(m.hasPendingTask()||photo.exists())
        m.inlineTask=m.detailsDraft()
        assertFalse(m.canFollowTask(current))
        assertFalse(m.canFollowTask(yesterday))
    }

    @Test fun remindersLocateOccurrencesAndWidgetActionsWaitForTheRightList(){
        val target=mapOf("day" to "2026-12-22","id" to "task","kind" to "item")
        assertNull(TodoDestination.from(target+("day" to "2026-02-31")))
        val alarm=checkNotNull(TodoDestination.from(target+("original" to true)))
        val widget=checkNotNull(TodoDestination.from(target))
        val routine=checkNotNull(TodoDestination.from(target+("kind" to "routine")))
        fun action(t:TodoDestination,live:Boolean=true,busy:Boolean=false,today:Boolean=true,
                   loaded:Boolean=true,found:Boolean=true)=MoriEditor.action(live,busy,today,loaded,found,t.widget,t.routine)
        assertEquals(MoriEditor.LOCATE,action(alarm))
        assertEquals(MoriEditor.EDIT,action(widget))
        assertEquals(MoriEditor.ROUTINE,action(routine))
        assertEquals(MoriEditor.WAIT,action(widget,busy=true))
        assertEquals(MoriEditor.CHANGE_DAY,action(alarm,today=false))
        assertEquals(MoriEditor.WAIT,action(alarm,loaded=false))
        assertEquals(MoriEditor.MISSING,action(widget,found=false))
        assertEquals(MoriEditor.OBSOLETE,action(widget,live=false))
    }

    @Test fun fileSearchRestoresTheVisibleItemWhenTheInboxChanges(){
        val pane=FilePaneMemory()
        pane.layout(1,1,19)
        pane.scroll.requestScrollToItem(4,17)
        pane.changeQuery("文件"){"files:invoice"}
        pane.layout(1,1,0)
        pane.changeQuery("文件名"){error("do not replace bookmark")}
        pane.layout(1,1,1)
        pane.changeQuery(""){null}
        pane.layout(1,2,21){if(it=="invoice")5 else -1}
        assertEquals(7,pane.scroll.firstVisibleItemIndex)
        assertEquals(17,pane.scroll.firstVisibleItemScrollOffset)
        pane.changeQuery("合同"){"files:invoice"}
        pane.layout(1,2,1)
        pane.resetFileSearch(close=true)
        pane.layout(3,2,21){5}
        assertEquals(3,pane.scroll.firstVisibleItemIndex)
        assertEquals(0,pane.scroll.firstVisibleItemScrollOffset)
        pane.changeQuery("附件"){"files:invoice"}
        pane.layout(3,2,1)
        pane.fileKind=2
        pane.changeQuery(""){null}
        pane.layout(3,2,5){error("old scope must stay discarded")}
        assertEquals(0,pane.scroll.firstVisibleItemIndex)
    }

    @Test fun fileDirectionsRetainTheirOwnFiltersAndGridAnchors(){
        val memory=HomeMemory()
        val received=memory.filePane
        received.fileQuery="合同"
        received.searchFiles=true
        received.fileKind=3
        received.layout(1,2,15)
        received.scroll.requestScrollToItem(7)
        memory.sentTab=true
        val sent=memory.filePane
        assertFalse(sent.searchFiles)
        sent.fileOrder=3
        sent.layout(1,0,30)
        sent.scroll.requestScrollToItem(12)
        sent.layout(3,0,30)
        assertEquals(4,sent.scroll.firstVisibleItemIndex)
        memory.sentTab=false
        assertSame(received,memory.filePane)
        received.layout(3,2,15)
        assertEquals(3,received.scroll.firstVisibleItemIndex)
        received.layout(1,2,15)
        assertEquals(7,received.scroll.firstVisibleItemIndex)
        received.fileQuery="另一份合同"
        received.layout(1,2,5)
        assertEquals(0,received.scroll.firstVisibleItemIndex)
        assertEquals(4,sent.scroll.firstVisibleItemIndex)
        memory.dispose()
        assertEquals("",received.fileQuery)
        assertEquals(0,sent.fileOrder)
    }

    @Test fun sendingNoticeDoesNotResetTheOtherDirectionOrReplayAnOldArrival(){
        val memory=HomeMemory()
        memory.openReceived("A","r1",42)
        val old=memory.fileArrival!!
        memory.filePane.fileQuery="昨天的截图"
        memory.filePane.fileKind=2
        memory.openSent("A","s2")
        assertTrue(memory.sentTab)
        assertEquals("",memory.filePane.fileQuery)
        memory.consumeFileArrival(old)
        assertEquals("s2",memory.fileArrival?.id)
        memory.consumeFileArrival(memory.fileArrival!!)
        assertNull(memory.fileArrival)
        memory.sentTab=false
        assertEquals("昨天的截图",memory.filePane.fileQuery)
        assertEquals(2,memory.filePane.fileKind)
    }
    @Test fun receivedNoticeShowsNewestFileWithoutResettingOtherPages(){
        val memory=HomeMemory()
        memory.sentTab=true
        memory.filePane.fileQuery="旧文件"
        memory.filePane.searchFiles=true
        memory.filePane.fileKind=4
        memory.filePane.fileOrder=3
        memory.filterClips("待复制",2)
        memory.draft="待办草稿"
        memory.openReceived()
        assertEquals(1L,memory.transferOpens)
        assertFalse(memory.sentTab||memory.filePane.searchFiles)
        assertEquals("",memory.filePane.fileQuery)
        assertEquals(0,memory.filePane.fileKind)
        assertEquals(0,memory.filePane.fileOrder)
        assertEquals("待复制",memory.query)
        assertEquals("待办草稿",memory.draft)
        memory.sentTab=true
        assertTrue(memory.filePane.searchFiles)
        assertEquals("旧文件",memory.filePane.fileQuery)
        assertEquals(4,memory.filePane.fileKind)
        assertEquals(3,memory.filePane.fileOrder)
    }

    @Test fun widgetEditsOnlyTextAndPreservesAttachmentsAndReminder(){
        val state=TodoState()
        val draft=TaskDraft.fresh(LocalDate.of(2026,12,23),"原内容").copy(
            minute=480,repeat=1,labels="办公",person="小李")
        draft.applyTo(state,emptyList())
        val file=taskId()
        state.patch(file,"attachment",org.json.JSONObject().put("name","图片.jpg")
            .put("parent",draft.id).put("size",47).put("sha","ab".repeat(32)).put("created",9000),0)
        val row=checkNotNull(state.find(draft.id))
        val schedule=row.scheduleKey
        val attachment=state.find(file)!!.json().toString()
        val card=TaskDraft.load(state,draft.id).copy(card=true,text="新内容",assets=emptyList(),
            day=null,minute=-1,labels="",person="")
        card.applyTo(state,emptyList())
        assertEquals("新内容",state.find(draft.id)!!.content)
        assertEquals(schedule,state.find(draft.id)!!.scheduleKey)
        assertEquals(attachment,state.find(file)!!.json().toString())
        val edited=TaskDraft.load(state,draft.id)
        assertEquals("办公",edited.labels)
        assertEquals("小李",edited.person)
        assertEquals(480,edited.minute)
        assertEquals(1,edited.repeat)
        assertThrows(IllegalStateException::class.java){card.applyTo(state,emptyList())}
    }

    @Test fun filtersResetOnlyOnChangeAndCloseReleasesOwnedPhotos(){
        val memory=HomeMemory()
        memory.showMore(95)
        assertFalse(memory.filterClips())
        assertEquals(60,memory.clipLimit)
        assertTrue(memory.filterClips("合同"))
        assertEquals(30,memory.clipLimit)
        repeat(40){memory.showMore(1000)}
        assertEquals(1000,memory.clipLimit)
        assertTrue(memory.filterClips(kind=2))
        assertEquals(30,memory.clipLimit)
        val picture=temp.newFile("capture.jpg")
        memory.editor=TaskDraft.fresh(LocalDate.now(),"记录").copy(
            assets=listOf(TaskAsset("id","capture.jpg",camera=picture)))
        memory.editor=memory.editor!!.copy(text="修改")
        assertTrue(picture.exists())
        memory.editor=null
        assertFalse(picture.exists())
    }
}
