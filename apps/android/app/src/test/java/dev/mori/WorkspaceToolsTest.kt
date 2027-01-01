package dev.mori

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.time.LocalDate

class WorkspaceToolsTest {
    @Test fun fileGridAndFooterFollowTheUsableWindowRatherThanTheWholeDisplay(){
        val narrow=WorkspaceSize(312f,false,1.6f)
        assertEquals(1,narrow.fileColumns)
        assertEquals(12,narrow.fileInset)
        val tablet=WorkspaceSize(930f,false,1f)
        assertEquals(3,tablet.fileColumns)
        assertTrue(tablet.showFileFooter(true))
        val keyboard=tablet.copy(compact=true)
        assertEquals(tablet.fileColumns,keyboard.fileColumns)
        assertFalse(keyboard.showFileFooter(true))
        assertTrue(keyboard.showFileFooter(false))
        val split=tablet.copy(width=416f)
        assertEquals(2,split.fileColumns)
        assertFalse(split.showFileFooter(true))
        assertEquals(2,tablet.copy(width=820f,scale=2f).fileColumns)
    }
    @Test fun fileNotificationsFollowIdentityEvenWithSameNamesAndFailureHeaders(){
        val files=(1..7).map{ReceivedFile("r$it","同名合同.pdf","uri$it","",42,it.toLong(),peer="A")}
        val jobs=listOf(OutgoingJob("s","wire","A","同名合同.pdf",42,"sha","sending",updated=3))
        val index=transferIndex("A",files,emptyList(),jobs,"",0,0)
        val target=FileArrival("A","r3",false,3)
        assertEquals(4,target.row(index,2,2))
        assertEquals(5,target.row(index,1,1))
        assertNull(target.copy(at=4).row(index,2,2))
        assertNull(target.copy(peer="B").row(index,2,0))
        assertNull(target.row(index.copy(received=index.received.filterNot{it.id=="r3"}),2,1))
        assertNull(target.row(index.copy(loading=true),2,1))
        assertEquals(0,FileArrival("A","s",true).row(index,2,3))
        assertNull(FileArrival("B","s",true).row(index,2,3))
    }

    @Test fun thumbnailRequestsRespectPhysicalSizeAndStayBounded(){
        val mib=1024*1024
        assertEquals(6*mib,thumbnailBudget(64L*mib))
        assertEquals(16*mib,thumbnailBudget(256L*mib))
        assertEquals(20*mib,thumbnailBudget(512L*mib))
        assertEquals(192,artworkEdge(40f*3,true))
        assertEquals(768,artworkEdge(218f*3,false))
        assertEquals(256,artworkEdge(58f*3,true))
        assertEquals(512,artworkEdge(116f*3,true))
        assertTrue(artworkEdge(204f,false)>=204)
        assertEquals(128,artworkEdge(0f,false))
        assertEquals(1024,artworkEdge(4096f,true))
    }
    @Test fun fileTimesUseTheWorkspaceClockAndLocalCalendarBoundaries(){
        val zone=java.time.ZoneId.of("Asia/Shanghai")
        val today=LocalDate.of(2027,1,2)
        fun stamp(time:String)=fileStamp(java.time.Instant.parse(time).toEpochMilli(),today,zone)
        assertEquals("00:01",stamp("2027-01-01T16:01:00Z"))
        assertEquals("昨天 23:58",stamp("2027-01-01T15:58:00Z"))
        assertEquals("2026/12/31",stamp("2026-12-31T12:00:00Z"))
        assertEquals("",fileStamp(0,today,zone))
        assertEquals("200 KB",fileSize(204800))
        assertEquals("1.5 KB",fileSize(1536))
        assertEquals("1 GB",fileSize(1L shl 30))
        val detail=TransferDetail("等待电脑确认","昨天 23:58","200 KB")
        assertEquals("等待电脑确认 · 昨天 23:58 · 200 KB",detail.visible(35f,false))
        assertEquals("等待电脑确认\n昨 23:58 · 200 KB",detail.visible(10f,true))
        assertEquals("昨天 23:58\n200 KB",detail.copy(status="").visible(6f,true))
    }

    @Test fun fileSearchOrdersAndPeerIsolation(){
        val files=listOf(
            ReceivedFile("1","项目 Budget.PDF","unused","",42,10),
            ReceivedFile("2","项目 📸.jpg","unused","",300,11),
            ReceivedFile("3","旧资料.txt","unused","",1000,8,deleted=true)
        )
        val jobs=listOf(
            OutgoingJob("a","wire","pc","office.txt",33,"sha","sent",updated=4),
            OutgoingJob("b","wire","other","private.txt",22,"sha","queued",updated=8),
            OutgoingJob("c","wire","pc","removed.txt",22,"sha","removed",updated=9)
        )
        val sent=listOf("a","b","c","d").map{SentFile(it,it+".txt",80,1)}
        fun index(term:String="",kind:Int=0,order:Int=0)=transferIndex("pc",files,sent,jobs,term,kind,order)
        assertEquals(listOf("a","d"),index().sent.map{it.id})
        assertEquals(listOf("1"),index("budget   项目",3).received.map{it.id})
        assertEquals(listOf("2"),index("📸",1).received.map{it.id})
        assertEquals(listOf("1","2"),index(order=1).received.map{it.id})
        assertEquals(listOf("2","1"),index(order=3).received.map{it.id})
        assertEquals(listOf("1","2"),index(order=2).received.map{it.id})
        assertTrue(index("missing").received.isEmpty())
        val base=index()
        assertSame(base,base.visible("",0,0))
        val filtered=base.visible("budget",3,0)
        assertSame(base.jobs,filtered.jobs)
        assertEquals(listOf("1"),filtered.received.map{it.id})
        assertEquals(listOf("2"),base.visible("",1,0).received.map{it.id})
        assertEquals(listOf("a","d"),base.sent.map{it.id})
        assertTrue(base.visible("private",0,0).sent.isEmpty())
    }

    @Test fun incomingRowsAndAsyncFileFiltersStayWithTheirComputerAndDirection(){
        val a=ReceivedFile("a","资料 A.pdf","content://media/1","A",32,30,peer="A")
        val b=a.copy(id="b",peer="B",name="资料 B.pdf",at=20)
        val old=b.copy(id="legacy",peer="",at=10)
        fun files(peer:String)=transferIndex(peer,listOf(a,b,old,b.copy(id="deleted",deleted=true)),
            listOf(SentFile("out","资料 C.pdf",44)),emptyList(),"",0,0)
        assertEquals(listOf(a,old),files("A").received)
        assertEquals(listOf(b,old),files("B").received)
        assertEquals(listOf(a,b,old),files("").received)
        assertTrue(files("A").visible("资料",0,0,true).received.isEmpty())
        assertTrue(files("B").visible("资料",0,0,false).sent.isEmpty())
        assertTrue(a.sameFile(a.copy(confirmed=false)))
        assertFalse(a.sameFile(a.copy(peer="B")))
        assertFalse(a.sameFile(a.copy(uri="content://media/2")))
        assertFalse(a.sameFile(a.copy(deleted=true)))
    }

    @Test fun fileModeSwitchKeepsTheSameFileBelowFailures(){
        val anchor=FileRowAnchor()
        // Two full-width failures, then item 5. It falls in the second grid row.
        assertEquals(3,anchor.move(7,2,1,3,18))
        assertEquals(7,anchor.move(3,2,3,1,18))
        assertEquals(5,anchor.move(13,2,1,3,18))
        assertEquals(14,anchor.move(6,2,3,1,18))
        assertEquals(1,anchor.move(1,2,1,3,18))
        assertEquals(0,anchor.move(0,0,3,1,0))
    }

    @Test fun clipboardSelectionIsOrderedAndNeverIncludesPrivateText(){
        fun row(id:String,value:String,secret:Boolean=false)=ClipboardHistoryRow(id,value,longArrayOf(1,0),123L,0,secret)
        val rows=listOf(row("first","one"),row("secret","private",true),row("link","https://example.org/test"),row("second","two"))
        val (total,first)=MoriLists.historyIndices(rows,"",0,2)
        assertEquals(4,total)
        assertArrayEquals(intArrayOf(0,1),first)
        assertArrayEquals(intArrayOf(2),MoriLists.historyIndices(rows,"EXAMPLE",4,30).second)
        assertTrue(MoriLists.historyIndices(rows,"private",0,30).second.isEmpty())
        val masked=ClipItem.from(rows[1])
        assertFalse(masked.preview.contains("private"))
        assertFalse(masked.same(rows[1].copy(dots=longArrayOf(2,0))))
        assertEquals("two\none",mergedHistoryText(rows,listOf("second","first"),"\n"))
        assertTrue(runCatching{mergedHistoryText(rows,listOf("secret")," ")}.isFailure)
    }

    @Test fun multiClipUndoHidesOnlyExactRevisionsAndStoresNoPreview(){
        val m=HomeMemory()
        val row=ClipItem("a","内容",120,false,2,3,1,true,0xff00ffL)
        val b=row.copy(id="b",secret=true)
        val rows=listOf(row,b)
        assertSame(rows,rows.withoutPending(emptyList()))
        assertTrue(m.stageClips(rows,500))
        assertTrue(m.stageClips(listOf(row),640))
        assertEquals(2,m.queuedClips.size)
        assertTrue(m.queuedClips.all{it.preview.isEmpty()&&it.swatch<0})
        assertTrue(rows.withoutPending(m.queuedClips).isEmpty())
        val next=row.copy(first=4)
        assertEquals(listOf(next),listOf(next,b).withoutPending(m.queuedClips))
        m.removingClips=true
        assertFalse(m.stageClips(listOf(next),750))
        assertEquals(640L,m.clipRemovalAt)
        assertFalse(m.undoClips(m.queuedClips))
        m.removingClips=false
        val old=m.queuedClips
        assertTrue(m.stageClips(listOf(next),800))
        assertFalse(m.undoClips(old))
        assertTrue(m.undoClips(m.queuedClips))
        assertSame(rows,rows.withoutPending(m.queuedClips))
        assertEquals("前缀",ClipSearch.empty.preview("前缀😀",3))
    }

    @Test fun deleteDescribesTheStoredTaskNotItsUnsavedReplacement(){
        val m=HomeMemory()
        val original=TaskDraft("one","v1","原待办",java.time.LocalDate.of(2026,12,28),
            assets=listOf(TaskAsset("a","附件.png","sha",12)))
        m.editor=original
        m.editor=original.copy(text="未保存",assets=emptyList())
        assertEquals(original,m.deletionTarget)
        m.editor=null
        assertNull(m.deletionTarget)
    }
    @Test fun searchTrimsAnOversizePasteWithoutDroppingTheSuffixOrHalfAnEmoji(){
        val query=TextFieldValue("名称.pdf",TextRange(0,2))
        val paste=TextFieldValue("文".repeat(155)+"🎨"+"更多".repeat(30)+".pdf")
        val value=searchEdit(query,paste)
        assertEquals("文".repeat(155)+".pdf",value.text)
        assertEquals(TextRange(155),value.selection)
        val composing=paste.copy(composition=TextRange(152,155))
        assertSame(composing,searchEdit(query,composing))
        assertEquals(160,searchEdit(TextFieldValue(),TextFieldValue("A".repeat(600))).text.length)
    }

    @Test fun clipboardSearchPreservesTwoDistantHitsAndDeduplicatesHighlights(){
        val text="spring 交付 "+"其他内容😀".repeat(150)+"\r\n周五前复核。"
        val q=ClipSearch("复核 Spring SPRING")
        val preview=q.preview(text,240)
        assertTrue(preview.contains("spring") && preview.contains("复核") && preview.contains(" … "))
        assertEquals(listOf("spring","复核"),q.highlights(preview).map{preview.substring(it)})
        assertEquals(listOf(0..2), ClipSearch("计 计划 划表").highlights("计划表"))
        assertEquals(listOf(0..1), ClipSearch("a").highlights("a\u0301"))
        assertEquals(text,ClipSearch.empty.preview(text,text.length))
        val model="XR-production-firmware-2027.03-build.475"
        val long=ClipSearch("$model 交付")
        val sample=long.preview("前言 $model "+"段落".repeat(250)+" 交付",236)
        assertTrue(sample.contains(model)&&sample.contains("交付")&&sample.length<=236)
    }

    @Test fun clipboardHitPreviewsKeepLongMatchesAndSelectionOrder(){
        val text = "资料\r\n" + "😀".repeat(171) + " Projects 复核 2026\n" + "😀".repeat(151)
        fun row(id:String,secret:Boolean=false) = ClipboardHistoryRow(id,text,longArrayOf(9,0),123L,0,secret)
        val rows=listOf(row("a"),row("private",true),row("b"))
        val search=ClipSearch("复核   PROJECTS")
        assertArrayEquals(intArrayOf(0,2),MoriLists.historyIndices(rows,search,0,30).second)
        val display=rows.map{ClipItem.from(it,search)}
        val preview=display[0].preview
        assertTrue(preview.contains("复核") && preview.contains("Projects"))
        assertTrue(preview.startsWith("…") && preview.endsWith("…") && !preview.contains('\n'))
        assertTrue(display[0].truncated && display[0].same(rows[0]))
        assertEquals(preview,String(preview.toByteArray(Charsets.UTF_8),Charsets.UTF_8))
        assertFalse(display[1].preview.contains("复核"))
        val picked=mutableListOf(display[2])
        picked.selectRemaining(display)
        assertEquals(listOf("b","a"),picked.map{it.id})
        assertEquals(text+"\n"+text,mergedHistoryText(rows,picked.map{it.id},"\n"))
        assertTrue(MoriLists.historyIndices(rows,"复核 完成",0,30).second.isEmpty())
        assertArrayEquals(intArrayOf(0,2),MoriLists.historyIndices(rows," ",0,30).second)
    }

    @Test fun editingKeepsReminderAndRejectsStaleWrites(){
        val state=TodoState()
        val day=LocalDate.of(2026,12,22)
        val original=TaskDraft.fresh(day,"计划").copy(minute=540,repeat=2,labels="开发，会议,开发",person="小白")
        original.applyTo(state,emptyList())
        val task=TaskDraft.load(state,original.id)
        assertEquals("开发，会议",task.labels)
        assertEquals("小白",task.person)
        val key=state.find(task.id)!!.scheduleKey
        task.copy(text="修改后的计划").applyTo(state,emptyList())
        assertEquals(key,state.find(task.id)!!.scheduleKey)
        assertTrue(runCatching{task.deleteFrom(state)}.isFailure)
        assertTrue(runCatching{task.applyTo(state,emptyList())}.isFailure)
        val current=TaskDraft.load(state,task.id)
        assertEquals(2,current.repeat)
        assertTrue(runCatching{current.copy(minute=-1).buildPatch(state.find(task.id))}.isFailure)
        current.copy(minute=-1,repeat=0,day=day.plusDays(1)).applyTo(state,emptyList())
        val moved=TaskDraft.load(state,task.id)
        assertEquals(day.plusDays(1),moved.day)
        assertEquals(-1,moved.minute)
        state.patch(task.id,"item",JSONObject().put("done",true),1)
        assertTrue(runCatching{moved.deleteFrom(state)}.isFailure)
        state.validate()
    }
}
