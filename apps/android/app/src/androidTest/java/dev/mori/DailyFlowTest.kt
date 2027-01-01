package dev.mori

import android.graphics.Bitmap
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import java.io.File

/** Standalone Compose controls. No camera, network, account or user files. */
class DailyFlowTest {
    @get:Rule val ui = createComposeRule()

    @Test fun photoAndCancelHaveSeparateTouchTargetsEvenAtLargeType() {
        var shots = 0
        var cancels = 0
        var sending by mutableStateOf(true)
        val fixture = "季度项目报告 - 已审阅版 03.pdf"
        ui.setContent {
            MoriTheme(darkOverride=false) {
                val native = LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(native.density,1.45f)) {
                    Column(Modifier.width(304.dp).testTag("transferSample")
                        .background(MaterialTheme.colorScheme.background).padding(8.dp)) {
                        val state = if(sending) FileTransferState("正在准备 1/2 · $fixture",0,true,fixture)
                            else FileTransferState("等待连接 · 恢复后自动续传",0,true)
                        SendingFooter(state,photo={shots++},cancel={cancels++})
                    }
                }
            }
        }
        val photo=ui.onNodeWithContentDescription("拍照到电脑")
        val cancel=ui.onNodeWithContentDescription("取消本次发送")
        ui.onNodeWithText("正在准备 1/2").assertIsDisplayed()
        val a=photo.assertIsDisplayed().assertIsEnabled().fetchSemanticsNode().boundsInRoot
        val b=cancel.assertIsDisplayed().assertIsEnabled().fetchSemanticsNode().boundsInRoot
        assertTrue(a.left>b.right)
        val registry=InstrumentationRegistry.getInstrumentation()
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val dir=registry.targetContext.getExternalFilesDir(null)!!
            val screen=ui.onNodeWithTag("transferSample").captureToImage().asAndroidBitmap()
            File(dir,"transfer-only.png").outputStream().use{screen.compress(Bitmap.CompressFormat.PNG,100,it)}
        }
        photo.performTouchInput { click() }
        ui.runOnIdle { assertEquals(1,shots);assertEquals(0,cancels);sending=false }
        ui.onNodeWithText("等待连接 · 恢复后自动续传").assertIsDisplayed()
        cancel.performTouchInput { click() }
        ui.runOnIdle { assertEquals(1,shots);assertEquals(1,cancels) }
    }

    @Test fun workspaceSwitchWarnsOnlyWhenALocalDraftWouldBeLost(){
        val oldList=RememberedComputers.rows.value
        val oldPeer=RememberedComputers.active.value
        val fixtures=listOf(RememberedComputer("office","办公室",""), RememberedComputer("backup","备用电脑",""))
        var visible by mutableStateOf(true)
        try{
            RememberedComputers.rows.value=fixtures
            RememberedComputers.active.value="office"
            ui.setContent {
                MoriTheme(darkOverride=false){
                    if(visible)DevicePanel(false,mapOf("phase" to "ready"),{},true){visible=false}
                }
            }
            ui.onNodeWithText("备用电脑").performClick()
            ui.onNodeWithText("放弃并切换").assertIsDisplayed()
            ui.onNodeWithText("取消").performClick()
            ui.onNodeWithText("放弃并切换").assertDoesNotExist()
            ui.onNodeWithText("办公室").performClick()
            ui.runOnIdle{assertFalse(visible);assertEquals("office",RememberedComputers.active.value)}
        }finally{
            visible=false
            RememberedComputers.active.value=oldPeer
            RememberedComputers.rows.value=oldList
        }
    }
    @Test fun attachmentPreviewKeepsTheTopOfATallScreenshotAndNeverReusesAReplacedFile(){
        val c=InstrumentationRegistry.getInstrumentation().targetContext
        val file=File.createTempFile("mori-thumb-",".png",c.cacheDir)
        val uri=android.net.Uri.fromFile(file)
        try{
            fun fixture(color:Int){
                val raw=Bitmap.createBitmap(240,950,Bitmap.Config.ARGB_8888)
                raw.eraseColor(android.graphics.Color.BLUE)
                android.graphics.Canvas(raw).drawRect(0f,0f,240f,240f,android.graphics.Paint().apply{this.color=color})
                file.outputStream().use{raw.compress(Bitmap.CompressFormat.PNG,100,it)}
                raw.recycle()
            }
            fun load(revision:String,signal:android.os.CancellationSignal=android.os.CancellationSignal())=
                kotlinx.coroutines.runBlocking{FileThumbnails.load(c,uri,"截图.png",100,signal,640,revision)}
            fixture(android.graphics.Color.RED)
            val first=checkNotNull(load("first"))
            assertTrue(first.height<=640 && first.width>0)
            assertNull(load("first",android.os.CancellationSignal().apply{cancel()}))
            fixture(android.graphics.Color.GREEN)
            val image=checkNotNull(load("new"))
            assertNotSame(first,image)
            ui.setContent {
                Box(Modifier.width(208.dp).height(108.dp).testTag("attachment-test")){
                    TaskPicture(image,true)
                }
            }
            val pixels=ui.onNodeWithTag("attachment-test").assertIsDisplayed().captureToImage().asAndroidBitmap()
            assertEquals(android.graphics.Color.GREEN,pixels.getPixel(pixels.width/2,pixels.height/2))
            FileThumbnails.clear()
            assertNull(FileThumbnails.peek(uri.toString(),100,640,"new"))
        }finally{file.delete();FileThumbnails.clear()}
    }
    @Test fun sharedAttachmentsKeepTheChosenFilesAndReviewExplicitOpenRequests(){
        fun file(n:Int)=android.net.Uri.parse("content://dev.mori.test.files/fixture/$n")
        val data=android.content.ClipData.newRawUri("files",file(1)).apply{
            addItem(android.content.ClipData.Item(file(1)))
            addItem(android.content.ClipData.Item(file(2)))
            addItem(android.content.ClipData.Item("text only"))
        }
        val multiple=android.content.Intent(android.content.Intent.ACTION_SEND_MULTIPLE).apply{
            clipData=data
            addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val selection=SharedSelection.receive(multiple)
        assertEquals(listOf(file(1),file(2)),selection.items)
        assertFalse(selection.review)
        assertEquals(2,selection.grant().itemCount)
        multiple.putParcelableArrayListExtra(android.content.Intent.EXTRA_STREAM,arrayListOf(file(2),file(3)))
        val declared=SharedSelection.receive(multiple)
        assertEquals(listOf(file(2),file(3)),declared.items)
        assertEquals(listOf(file(1),file(2),file(3)),selection.append(declared).items)
        assertEquals(SHARE_FULL,SharedSelection.checked((1..51).map(::file)).issue)
        assertEquals(SHARE_INVALID,SharedSelection.checked(listOf(file(1),android.net.Uri.parse("file:///ignored"))).issue)
        assertEquals(SHARE_MISSING,SharedSelection.receive(android.content.Intent(android.content.Intent.ACTION_SEND)).issue)
        val single=android.content.Intent(android.content.Intent.ACTION_SEND)
           .putExtra(android.content.Intent.EXTRA_STREAM,file(1))
        assertTrue(SharedSelection.receive(single).review)
        val opened=SharedSelection.receive(android.content.Intent(android.content.Intent.ACTION_VIEW,file(1))
            .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION))
        assertTrue(opened.review)
        val shown=selection.append(opened)
        assertTrue(shown.review)
        var waiting by mutableStateOf(false)
        var taps=0
        ui.setContent {
            MoriTheme(darkOverride=false) {
                Box(Modifier.width(344.dp).height(480.dp).testTag("sharedFilePanel")){
                    SharedFilesView(if(waiting)selection else shown, FileTransferState("上一批正在发送",45,true),
                        "办公室电脑",true,listOf("核对项目交付范围与本周清单 02.pdf","现场照片.jpg"),{},
                        {taps++;waiting=true})
                }
            }
        }
        ui.onNodeWithText("办公室电脑").assertIsDisplayed()
        ui.onNodeWithText("加入发送队列").performClick()
        ui.runOnIdle {assertEquals(1,taps)}
        ui.onNodeWithText("上一批结束后自动发送 2 个文件").assertIsDisplayed()
        ui.onNodeWithText("加入发送队列").assertDoesNotExist()
        ui.onNodeWithText("取消发送").assertDoesNotExist()
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val dir=InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
            val sample=ui.onNodeWithTag("sharedFilePanel").captureToImage().asAndroidBitmap()
            File(dir,"share-wait.png").outputStream().use{sample.compress(Bitmap.CompressFormat.PNG,100,it)}
        }
    }

    @Test fun fileMarksStaySharpAtGridAndListSizesInBothThemes(){
        val names=listOf("项目.docx","记录.xlsx","演示.pptx","说明.pdf","资料.zip","日程.md","app.kt")
        assertEquals(listOf("W","X","P","PDF","ZIP","MD","</>"),names.map{DocumentMark.forName(it).label})
        var night by mutableStateOf(false)
        ui.setContent {
            MoriTheme(darkOverride=night){
                Column(Modifier.width(352.dp).testTag("file-marks").background(MaterialTheme.colorScheme.background).padding(10.dp)){
                    for(edge in listOf(44,24)){
                        Row(Modifier.fillMaxWidth().height(54.dp),horizontalArrangement=Arrangement.SpaceBetween,
                            verticalAlignment=androidx.compose.ui.Alignment.CenterVertically){
                            names.forEach{FileMark(it,Modifier.size(edge.dp))}
                        }
                    }
                }
            }
        }
        for (dark in listOf(false,true)){
            ui.runOnIdle{night=dark}
            ui.mainClock.advanceTimeBy(350)
            val sample=ui.onNodeWithTag("file-marks").assertIsDisplayed().captureToImage().asAndroidBitmap()
            val background=sample.getPixel(3,3)
            val red=android.graphics.Color.red(background)
            assertTrue(if(dark)red<40 else red>220)
            assertTrue(sample.width>2*sample.height)
            for(row in 0..1){
                val line=sample.height*(1+2*row)/4
                assertTrue((0 until sample.width).count{sample.getPixel(it,line)!=background}>sample.width/5)
            }
            if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
                val dir=InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
                val variant=if(dark)"dark"else"light"
                File(dir,"file-marks-$variant.png").outputStream().use{sample.compress(Bitmap.CompressFormat.PNG,100,it)}
            }
        }
    }

    @Test fun receiptGridPreservesRevisionAndDoesNotOpenTheFileWhenPressingMore(){
        val taps=mutableListOf<FileOp>()
        val file="华东交付计划与交接记录 终版 03.docx"
        ui.setContent{
            MoriTheme(darkOverride=false){
                val px=with(LocalDensity.current){160.dp.roundToPx()}
                Column(Modifier.width(350.dp).testTag("file-times").background(MaterialTheme.colorScheme.background).padding(10.dp),
                    verticalArrangement=Arrangement.spacedBy(10.dp)){
                    Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(10.dp)){
                        Box(Modifier.weight(1f)){
                            FileTile(true,px,file,TransferDetail("","15:32","288 KB"),null,294912,
                                highlighted=true){taps.add(it)}
                        }
                        Box(Modifier.weight(1f)){
                            FileTile(true,px,file.replace("03","02"),TransferDetail("","昨天 11:20","268 KB"),null,274432){taps.add(it)}
                        }
                    }
                    FileTile(false,px*2,"到货记录.xlsx",TransferDetail("等待电脑确认","12/23 15:32","1.2 MB"),
                        null,1234567,FileActions(sent=true)){taps.add(it)}
                }
            }
        }
        val target=ui.onNodeWithContentDescription("$file · 15:32 · 288 KB")
        target.assertIsDisplayed()
        ui.onNodeWithText("15:32 · 288 KB",useUnmergedTree=true).assertIsDisplayed()
        val dir=InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val sample=ui.onNodeWithTag("file-times").captureToImage().asAndroidBitmap()
            File(dir,"transfer-grid.png").outputStream().use{sample.compress(Bitmap.CompressFormat.PNG,100,it)}
        }
        ui.onAllNodesWithContentDescription("更多操作")[0].performTouchInput{click()}
        ui.onNodeWithText("分享").assertIsDisplayed()
        ui.runOnIdle{assertTrue(taps.isEmpty())}
    }

    @Test fun fileSwitchCannotInheritAPressedCancel(){
        var state by mutableStateOf(ReceivePresentation("报告 (1).pdf",32,"正在接收",true,id="first"))
        val taps=mutableListOf<String>()
        var retrying by mutableStateOf(false)
        ui.setContent {
            MoriTheme(darkOverride=false){
                val screen=LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(screen.density,1.45f)) {
                    Column(Modifier.width(306.dp).testTag("receiveSample").background(MaterialTheme.colorScheme.background).padding(6.dp)){
                        ReceivingProgress(state){taps.add(it)}
                        ReceiveIssue("季度总结 - 业务数据备份 04.pdf","手机空间不足，清理后重试","only",retrying,
                            {retrying=true},{taps.add("failure")})
                    }
                }
            }
        }
        val cancel=ui.onNodeWithContentDescription("取消接收")
        cancel.assertIsDisplayed().performTouchInput{down(center)}
        ui.runOnIdle{state=ReceivePresentation("报告 (2).pdf",4,"正在接收",true,id="next")}
        ui.waitForIdle()
        cancel.performTouchInput{up()}
        ui.runOnIdle{assertTrue(taps.isEmpty())}
        cancel.performTouchInput{click()}
        ui.runOnIdle{assertEquals(listOf("next"),taps)}
        val registry=InstrumentationRegistry.getInstrumentation()
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val screen=ui.onNodeWithTag("receiveSample").captureToImage().asAndroidBitmap()
            File(registry.targetContext.getExternalFilesDir(null),"receive-sample.png").outputStream().use{
                screen.compress(Bitmap.CompressFormat.PNG,100,it)
            }
        }
        ui.onNodeWithText("重试").assertIsDisplayed().performClick()
        ui.onNodeWithText("重试").assertDoesNotExist()
        ui.onNodeWithText("等待重新接收").assertIsDisplayed()
    }

    @Test fun pendingDownloadReusesOnlyItsOwnBytesAndFindsThePublishedName(){
        org.junit.Assume.assumeTrue(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated" &&
            android.os.Build.HARDWARE=="ranchu")
        val c=InstrumentationRegistry.getInstrumentation().targetContext
        val resolver=c.contentResolver
        val peer="B".repeat(64)
        val id=java.util.UUID.randomUUID().toString().replace("-","")
        val next=java.util.UUID.randomUUID().toString().replace("-","")
        val name="mori-"+id+".txt"
        val hash="A".repeat(64)
        val values=android.content.ContentValues().apply{
            put(android.provider.MediaStore.Downloads.DISPLAY_NAME,name)
            put(android.provider.MediaStore.Downloads.MIME_TYPE,"text/plain")
            put(android.provider.MediaStore.Downloads.IS_PENDING,1)
        }
        val target=android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI
        val uris=mutableListOf<android.net.Uri>()
        fun stage()=checkNotNull(resolver.insert(target,values)).also{uris.add(it)}
        try{
            val ready=android.content.ContentValues().apply{put(android.provider.MediaStore.Downloads.IS_PENDING,0)}
            val original=stage()
            resolver.openOutputStream(original)!!.use{it.write("original".toByteArray())}
            assertEquals(1,resolver.update(original,ready,null,null))
            val duplicate=stage()
            resolver.openOutputStream(duplicate)!!.use{it.write("prefix".toByteArray())}
            val old=IncomingJob(id,peer,name,18,hash,duplicate.toString())
            IncomingJobs.save(c,old)
            assertTrue(IncomingJobs.adoptRetry(c.filesDir,id,next,peer,name,18,hash))
            val fresh=checkNotNull(IncomingJobs.get(c,next,peer))
            IncomingJobs.discard(c,old)
            assertEquals(6L,IncomingJobs.resumeLength(c,fresh))
            assertEquals(1,resolver.update(duplicate,ready,null,null))
            val displayed=IncomingJobs.publishedName(c,fresh)
            assertNotEquals(name,displayed)
            assertTrue(displayed.startsWith("mori-"+id)&&displayed.endsWith(".txt"))
            assertEquals("original",resolver.openInputStream(original)!!.bufferedReader().use{it.readText()})
            assertEquals("prefix",resolver.openInputStream(duplicate)!!.bufferedReader().use{it.readText()})
        }finally{
            for(key in listOf(id,next))IncomingJobs.get(c,key,peer)?.let{IncomingJobs.remove(c,it)}
            uris.forEach{resolver.delete(it,null,null)}
        }
    }

    @Test fun moreOnlyContainsSecondaryActions(){
        var expanded by mutableStateOf(false)
        var invoked:FileOp?=null
        ui.setContent {
            MoriTheme {
                FileTileMenu(FileActions(),expanded,{expanded=it},{invoked=it})
            }
        }
        ui.onNodeWithContentDescription("更多操作").performClick()
        ui.onNodeWithText("打开文件").assertDoesNotExist()
        ui.onNodeWithText("删除文件").assertIsDisplayed()
        ui.onNodeWithText("分享").performClick()
        ui.runOnIdle {assertEquals(FileOp.Share,invoked);assertFalse(expanded)}
    }

    @Test fun clipboardActionsFitLargeTypeAndKeepTheirOwnTargets(){
        var count by mutableIntStateOf(3)
        var presses=0
        var copied:String?="unchanged"
        ui.setContent{
            MoriTheme(darkOverride=false){
                val density=LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(density.density,1.4f)){
                    Column(Modifier.width(310.dp).testTag("batchSample").background(MaterialTheme.colorScheme.background)){
                        ClipboardBatchBar(count,false,true,{count=4},{copied=it},{presses+=1},{presses+=10})
                    }
                }
            }
        }
        val manage=ui.onNodeWithContentDescription("删除所选记录")
        val remove=manage.assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        val close=ui.onNodeWithContentDescription("退出多选").assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        assertTrue(remove.right<=close.left)
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val dir=InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
            val sample=ui.onNodeWithTag("batchSample").captureToImage().asAndroidBitmap()
            File(dir,"clipboard-large.png").outputStream().use{sample.compress(Bitmap.CompressFormat.PNG,100,it)}
        }
        ui.onNodeWithText("换行复制").performClick()
        ui.runOnIdle{assertEquals("\n",copied);assertEquals(0,presses)}
        ui.onNodeWithText("空格拼接").performClick()
        ui.runOnIdle{assertEquals(" ",copied);count=1}
        ui.onNodeWithText("空格拼接").assertDoesNotExist()
        ui.onNodeWithText("复制").performClick()
        ui.runOnIdle{assertNull(copied)}
        manage.performTouchInput{click()}
        ui.runOnIdle{assertEquals(1,presses)}
    }

    @Test fun longLibraryScopeReflowsWithinItsActualWidthAndFoldersKeepDistinctActions(){
        var action=""
        ui.setContent{
            MoriTheme(darkOverride=false){
                val density=LocalDensity.current
                CompositionLocalProvider(LocalDensity provides Density(density.density,1.4f)){
                    Column(Modifier.width(320.dp).testTag("scopeSample")
                        .background(MaterialTheme.colorScheme.background).padding(10.dp)){
                        MoriGroup{
                            SettingsLink("电脑浏览手机文件","部分照片或视频 · 2 个文件夹",true,true){action="scope"}
                            MoriLine()
                            SettingsLink("投屏声音","已允许",true,true){action="sound"}
                        }
                        Spacer(Modifier.height(12.dp))
                        MoriGroup{
                            SharedFolderLine(FolderRow("A","资料","合同 / 收件"),true,{action="A"}){}
                            MoriLine()
                            SharedFolderLine(FolderRow("B","资料","会议 / 收件"),true,{action="B"}){}
                        }
                    }
                }
            }
        }
        fun bounds(value:String)=ui.onNodeWithText(value,useUnmergedTree=true).assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        assertTrue(bounds("电脑浏览手机文件").bottom<=bounds("部分照片或视频 · 2 个文件夹").top)
        assertTrue(bounds("投屏声音").right < bounds("已允许").left)
        if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
            val dir=InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
            val sample=ui.onNodeWithTag("scopeSample").captureToImage().asAndroidBitmap()
            File(dir,"phone-scope.png").outputStream().use{sample.compress(Bitmap.CompressFormat.PNG,100,it)}
        }
        ui.onNodeWithText("会议 / 收件").performClick()
        ui.runOnIdle{assertEquals("B",action)}
        ui.onNodeWithText("部分照片或视频 · 2 个文件夹").performClick()
        ui.runOnIdle{assertEquals("scope",action)}
    }

    @Test fun attachmentPdfCanTurnPagesOnlyAfterResettingZoom(){
        val c=InstrumentationRegistry.getInstrumentation().targetContext
        val file=File.createTempFile("mori-pager-",".pdf",c.cacheDir)
        try{
            val document=android.graphics.pdf.PdfDocument()
            try{
                val paint=android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
                for(number in 1..3){
                    val page=document.startPage(android.graphics.pdf.PdfDocument.PageInfo.Builder(400,560,number).create())
                    val canvas=page.canvas
                    canvas.drawColor(0xfffdfdff.toInt())
                    paint.color=0xff2a61ce.toInt()
                    paint.textSize=13f
                    canvas.drawText("MORI    /    0$number",26f,37f,paint)
                    paint.color=0xff162643.toInt()
                    paint.textSize=22f
                    paint.isFakeBoldText=true
                    canvas.drawText(listOf("交付计划","本周工作安排","待确认事项")[number-1],26f,92f,paint)
                    paint.isFakeBoldText=false
                    paint.textSize=14f
                    listOf("确认方案和截止日期","核对相关附件","汇总意见，发送给负责人").forEachIndexed{i,text->
                        paint.color=0xffcdd8ea.toInt()
                        val y=140f+i*55f
                        canvas.drawLine(26f,y,374f,y,paint)
                        paint.color=0xff43516c.toInt()
                        canvas.drawText("0${i+1}     $text",26f,y+33f,paint)
                    }
                    document.finishPage(page)
                }
                file.outputStream().use(document::writeTo)
            }finally{document.close()}
            var saved=0
            ui.setContent {
                MoriTheme {
                    Box(Modifier.fillMaxSize().testTag("documentSample")){
                        AttachmentStage("项目协作与交付说明.pdf","已保存在手机",false,{},{},{saved++},{},{}){index->
                            attachmentPdf(file,index,c.resources.displayMetrics.widthPixels).also{
                                val image=checkNotNull(it.picture)
                                assertTrue(image.width>=minOf(1080,c.resources.displayMetrics.widthPixels))
                                assertTrue(image.byteCount<=2_200_000*4)
                            }
                        }
                    }
                }
            }
            fun page(n:Int):SemanticsNodeInteraction{
                val label="项目协作与交付说明.pdf · 第 $n 页"
                ui.waitUntil(10_000){ui.onAllNodesWithContentDescription(label).fetchSemanticsNodes().isNotEmpty()}
                ui.waitForIdle()
                ui.onNodeWithText("$n / 3 页",substring=true).assertIsDisplayed()
                return ui.onNodeWithContentDescription(label).assertIsDisplayed()
            }
            page(1).performTouchInput{doubleClick()}
            page(1).performTouchInput{swipeUp()}
            page(1).performTouchInput{doubleClick()}
            page(1).performTouchInput{swipeUp()}
            page(2)
            if(InstrumentationRegistry.getArguments().getString("mori_daily")=="isolated"){
                val screen=ui.onNodeWithTag("documentSample").captureToImage().asAndroidBitmap()
                File(c.getExternalFilesDir(null),"document-page.png").outputStream().use{screen.compress(Bitmap.CompressFormat.PNG,100,it)}
            }
            ui.onNode(hasText("另存为") or hasContentDescription("另存为")).performClick()
            ui.runOnIdle{assertEquals(1,saved)}
            page(2).performTouchInput{swipeDown()}
            page(1)
        }finally{file.delete()}
    }

    @Test fun draggingIntoTodayAndPastTheLastTaskHaveSeparateDestinations(){
        val dates=TaskDateDrop()
        val today=java.time.LocalDate.of(2026,12,28)
        val rows=TaskGroups(listOf("签订合同","复核台账","寄出样品").mapIndexed{i,s->
            TodayTodo.Entry("item:$i","item",i.toString(),s,false,true)
        })
        val days=mutableListOf<Pair<String,java.time.LocalDate>>()
        val orders=mutableListOf<List<String>>()
        var taps=0
        ui.setContent{ MoriTheme(darkOverride=false){
            Column(Modifier.width(324.dp).height(364.dp).testTag("dropSurface")
                .background(MaterialTheme.colorScheme.background).padding(16.dp)){
                Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.End){
                    TaskToday(dates,today,true){taps++}
                }
                TaskList(Modifier.weight(1f),androidx.compose.foundation.lazy.rememberLazyListState(),
                    rows,true,dates,{true},{row,day->days.add(row.id to day)},{orders.add(it)}){_,row->
                    androidx.compose.material3.Text(row.text,modifier=Modifier.fillMaxWidth()
                        .height(60.dp).padding(12.dp))
                }
            }
        }}
        val surface=ui.onNodeWithTag("dropSurface")
        val bounds=surface.fetchSemanticsNode().boundsInRoot
        fun point(text:String)=ui.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.center-bounds.topLeft
        fun take(from:String,to:androidx.compose.ui.geometry.Offset){
            val start=point(from)
            surface.performTouchInput{down(start)}
            ui.mainClock.advanceTimeBy(800)
            surface.performTouchInput{moveTo(to,100);up()}
            ui.waitForIdle()
        }
        take("复核台账",point("今天"))
        ui.runOnIdle{
            assertEquals(listOf("1" to today),days)
            assertTrue(orders.isEmpty())
            assertEquals(0,taps)
        }
        take("签订合同",androidx.compose.ui.geometry.Offset(bounds.width*.55f,bounds.height*.84f))
        ui.runOnIdle{
            assertEquals(listOf(listOf("1","2","0")),orders)
            assertEquals(1,days.size)
            assertFalse(dates.active)
        }
        ui.onNodeWithText("今天").performTouchInput{click()}
        ui.runOnIdle{assertEquals(1,taps)}
    }

    @Test fun savingAConflictAlwaysNeedsAnExplicitChoice(){
        var kept=0
        var copies=0
        var removed by mutableStateOf(false)
        ui.setContent {
            MoriTheme {
                TaskEditConflictDialog(TaskEditConflict(removed,if(removed)emptyList()else listOf(
                    TaskDifference("文字","核对合同附件","核对项目资料"),TaskDifference("时间","12:30","14:00"))),keepEditing={kept++},saveCopy={copies++})
            }
        }
        ui.onNodeWithText("核对合同附件",substring=true).assertIsDisplayed()
        ui.onNodeWithText("14:00",substring=true).assertIsDisplayed()
        ui.onNodeWithText("继续编辑").performClick()
        ui.runOnIdle { assertEquals(1,kept);assertEquals(0,copies);removed=true }
        ui.onNodeWithText("这条待办已被删除").assertIsDisplayed()
        ui.onNodeWithText("另存为新待办").performClick()
        ui.runOnIdle{assertEquals(1,copies);assertEquals(1,kept)}
    }
}
