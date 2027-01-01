package dev.mori
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.*
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import kotlinx.coroutines.launch
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.*
internal data class SentAsset(val hasCopy:Boolean, val preview:String?)
data class SentFile(val id:String,val name:String,val size:Long,val at:Long=0,val preview:String="",val original:String="",val phase:String="已发送")
object SentFiles {
 val files=MutableStateFlow<List<SentFile>>(emptyList());val inUse=java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
 private fun folder(c:Context)=java.io.File(c.filesDir,"sent-previews").apply{mkdirs()}
 private var indexReadable=false
 private var snapshot:List<SentFile>?=null
 private var indexJson:String?=null
 private var indexRoot:java.io.File?=null
 private var originalsStamp=0L
 private fun validId(id:String)=id.matches(Regex("[0-9a-f-]{36}"))
 fun originalFile(c:Context,f:SentFile)=MoriOriginals.lookup(c.filesDir,f.id,f.original)
 private val previewPattern=Regex("[0-9a-f-]{36}\\.jpg")
 // Resolve each visible row once on IO. Avoid a second JNI lookup and
 // don't create a preview directory as a side effect of merely reading it.
 internal fun asset(c:Context,f:SentFile,thumbnail:Boolean):SentAsset {
    val local=originalFile(c,f)
    val source=if(!thumbnail)null else local ?: f.preview.takeIf { previewPattern.matches(it) }
        ?.let { java.io.File(java.io.File(c.filesDir,"sent-previews"),it) }?.takeIf { it.isFile }
    return SentAsset(local!=null,source?.let{Uri.fromFile(it).toString()})
 }
 fun previewUri(c:Context,f:SentFile):String?=asset(c,f,true).preview
 private fun readIndex(json:String):MutableList<SentFile>{
  val rows=JSONArray(json)
  return (0 until rows.length()).map{
   val o=rows.getJSONObject(it)
   SentFile(o.getString("id"),o.getString("name"),o.getLong("size"),o.optLong("at",0),
    o.optString("preview",""),o.optString("original",""),o.optString("phase","已发送"))
  }.toMutableList()
 }
 private fun remember(base:java.io.File,json:String,list:List<SentFile>,stamp:Long){
  files.value=list
  snapshot=files.value
  indexJson=json
  indexRoot=base
  originalsStamp=stamp
  indexReadable=true
 }
 @Synchronized fun load(c:Context){
  val base=c.filesDir
  val stamp=java.io.File(base,"sent-originals").lastModified()
  val raw=runCatching{c.getSharedPreferences("sent_files",0).getString("items","[]")}.getOrNull()
  if(indexReadable && base==indexRoot && raw==indexJson && stamp==originalsStamp && files.value===snapshot)return
  indexReadable=false
  val list=raw?.let{runCatching{readIndex(it)}.getOrNull()}
  val rows=list?:mutableListOf()
  // A process can exit after moving the file and before committing its index.
  MoriOriginals.recover(base,rows)
  val sorted=rows.sortedByDescending{it.at}
  if(list!=null)remember(base,raw,sorted,stamp)
  else{snapshot=null;indexJson=null;files.value=sorted}
 }
 private fun save(c:Context,list:List<SentFile>,prune:Boolean=true){
  check(indexReadable)
  val rows=JSONArray()
  list.forEach{rows.put(JSONObject().put("id",it.id).put("name",it.name).put("size",it.size).put("at",it.at)
   .put("preview",it.preview).put("original",it.original).put("phase",it.phase))}
  val json=rows.toString()
  val base=c.filesDir
  val stamp=java.io.File(base,"sent-originals").lastModified()
  indexReadable=false
  check(c.getSharedPreferences("sent_files",0).edit().putString("items",json).commit())
  remember(base,json,list,stamp)
  if(!prune)return
  val keep=list.map{it.preview}.toSet()
  folder(c).listFiles()?.filter{it.name.matches(Regex("[0-9a-f-]{36}\\.jpg"))&&it.name !in keep}?.forEach{it.delete()}
 }
 suspend fun recordDelivered(c:Context,name:String,size:Long,preview:suspend ()->android.graphics.Bitmap?):String{val id=add(c,name,size);preview()?.let{attachPreview(c,id,it)};return id}
 @Synchronized fun preparationFailed(c:Context,name:String,size:Long){load(c);save(c,listOf(SentFile(java.util.UUID.randomUUID().toString(),name.ifBlank{"文件"},size,System.currentTimeMillis(),phase="准备失败 · 请重新选择"))+files.value)}
 @Synchronized fun keepOriginal(c:Context,name:String,size:Long,source:java.io.File,phase:String="已发送"):String{
  load(c)
  check(indexReadable)
  val id=java.util.UUID.randomUUID().toString()
  MoriOriginals.retain(c.filesDir,c.cacheDir,source,id,name,size)
  try{
   save(c,listOf(SentFile(id,name,size,System.currentTimeMillis(),original=name,phase=phase))+files.value)
  }catch(e:Exception){indexReadable=false;throw RetainedOriginalFailure(e)}
  return id
 }
 @Synchronized fun attachPreview(c:Context,id:String,bitmap:android.graphics.Bitmap){load(c);check(indexReadable);if(files.value.none{it.id==id})return;require(validId(id));val target=java.io.File(folder(c),"$id.jpg");target.outputStream().use{check(bitmap.compress(android.graphics.Bitmap.CompressFormat.JPEG,94,it))};save(c,files.value.map{if(it.id==id)it.copy(preview=target.name)else it})}
 @Synchronized fun mark(c:Context,id:String,phase:String){load(c);save(c,files.value.map{if(it.id==id)it.copy(phase=phase)else it})}
 @Synchronized fun remove(c:Context,id:String){
  check(id !in inUse){"File is still sending"}
  load(c)
  check(indexReadable)
  val before=files.value
  val row=before.firstOrNull{it.id==id}?:return
  val managed=originalFile(c,row)
  // Persist the removal first. If the process exits here, recover() rediscovers
  // the retained original. Never remove the only copy on a failed index write.
  val remaining=before.filterNot{it.id==id}
  save(c,remaining,prune=false)
  if(managed!=null){
   if(!managed.delete()){
    save(c,before,prune=false)
    throw java.io.IOException("Cannot delete managed original")
   }
   managed.parentFile?.delete()
  }
  if(previewPattern.matches(row.preview)&&remaining.none{it.preview==row.preview}){
   java.io.File(java.io.File(c.filesDir,"sent-previews"),row.preview).delete()
  }
 }
 @Synchronized fun add(c:Context,name:String,size:Long,bitmap:android.graphics.Bitmap?=null):String{load(c);val id=java.util.UUID.randomUUID().toString();save(c,listOf(SentFile(id,name,size,System.currentTimeMillis()))+files.value);if(bitmap!=null)attachPreview(c,id,bitmap);return id}
 fun originalIntent(c:Context,f:SentFile):Intent{val file=originalFile(c,f)?:throw java.io.FileNotFoundException();val uri=androidx.core.content.FileProvider.getUriForFile(c,c.packageName+".files",file);val mime=android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.name.substringAfterLast('.',"").lowercase())?:"application/octet-stream";return Intent(Intent.ACTION_VIEW).setDataAndType(uri,mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)}
 fun openOriginal(c:Context,f:SentFile){c.startActivity(originalIntent(c,f))}
 @Synchronized fun clearPreviews(c:Context,allowed:()->Boolean={true}){
  load(c)
  check(indexReadable)
  val base=c.filesDir
  val next=files.value.map{f->
   check(allowed())
   MoriOriginals.clearPreview(base,f)
  }
  if(next!=files.value)save(c,next,prune=false)
  FileThumbnails.clear()
 }
 @Synchronized internal fun measure(c:Context,usage:StorageTotals,allowed:()->Boolean={true}){
  load(c)
  check(indexReadable)
  MoriOriginals.measure(c.filesDir,files.value,usage,allowed)
 }
 fun storedBytes(c:Context)=files.value.sumOf{originalFile(c,it)?.length()?:0L}
 fun previewBytes(c:Context)=folder(c).listFiles()?.sumOf{it.length()}?:0L
}
fun fileSize(size:Long):String{
    if(size<1024)return "$size B"
    val (unit,label)=when{
        size<1_048_576L->1024L to "KB"
        size<1_073_741_824L->1048576L to "MB"
        else->1073741824L to "GB"
    }
    val tenths=size/unit*10+(size%unit*10+unit/2)/unit
    return if(tenths%10==0L)"${tenths/10} $label" else "${tenths/10}.${tenths%10} $label"
}
fun fileDate(at:Long):String{if(at<=0)return "较早的文件";val date=java.time.Instant.ofEpochMilli(at).atZone(java.time.ZoneId.systemDefault()).toLocalDate();val today=java.time.LocalDate.now();return when(date){today->"今天";today.minusDays(1)->"昨天";else->"${date.monthValue}月${date.dayOfMonth}日"}}
fun fileTime(at:Long)=if(at<=0)""else java.time.Instant.ofEpochMilli(at).atZone(java.time.ZoneId.systemDefault()).format(java.time.format.DateTimeFormatter.ofPattern("HH:mm"))
fun isVisualFile(name:String)=name.substringAfterLast('.',"").lowercase() in setOf("jpg","jpeg","png","gif","webp","heic","heif","avif","bmp","mp4","mov","mkv","webm","3gp","m4v")
private fun receivedIntent(c:Context,f:ReceivedFile,share:Boolean):Intent {
    val uri=Uri.parse(f.uri)
    check(uri.scheme=="content")
    val mime=c.contentResolver.getType(uri)
        ?:android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.name.substringAfterLast('.',"").lowercase())
        ?:"application/octet-stream"
    if(!share)return Intent(Intent.ACTION_VIEW).setDataAndType(uri,mime)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    return Intent.createChooser(Intent(Intent.ACTION_SEND).setType(mime)
        .putExtra(Intent.EXTRA_STREAM,uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        .apply{clipData=android.content.ClipData.newRawUri("file",uri)},"分享文件")
}
internal fun videoTime(ms:Long):String {
    if(ms<=0L)return ""
    val seconds=(ms-1)/1000+1
    val minutes=seconds/60
    val tail=(seconds%60).toString().padStart(2,'0')
    return if(minutes<60)"$minutes:$tail" else
        (minutes/60).toString()+":"+(minutes%60).toString().padStart(2,'0')+":"+tail
}

/** Physical pixels already account for display density. Keep some crop
 * headroom without rounding every small phone tile up to a 512px image. */
internal fun artworkEdge(pixels:Float,crop:Boolean):Int{
    val target=pixels*(if(crop)1.4f else 1.15f)
    return when{
        target<=128f->128
        target<=192f->192
        target<=256f->256
        target<=384f->384
        target<=512f->512
        target<=768f->768
        else->1024
    }
}

@Composable fun FileArtwork(name:String,uri:String?,size:Long,modifier:Modifier=Modifier,
                           crop:Boolean=false,grid:Boolean=true,canPlay:Boolean=true,arriving:Boolean=false){
    val c=LocalContext.current
    val video=remember(name){FileThumbnails.isVideo(name)}
    BoxWithConstraints(modifier,contentAlignment=Alignment.Center){
        val edge=artworkEdge(maxOf(constraints.maxWidth,constraints.maxHeight).toFloat(),crop)
        key(uri,name,size,edge) {
            val image=if(uri.isNullOrBlank()) null else {
                val hit=remember { FileThumbnails.peek(uri,size,edge) }
                if(hit!=null)hit else {
                    val signal=remember{android.os.CancellationSignal()}
                    DisposableEffect(signal){onDispose{signal.cancel()}}
                    val waiting by rememberUpdatedState(arriving)
                    val bitmap by produceState<android.graphics.Bitmap?>(null){
                        val path=Uri.parse(uri)
                        val source=if(uri.endsWith(".jpg")&&uri.contains("/sent-previews/"))"preview.jpg"else name
                        value=FileThumbnails.load(c,path,source,size,signal,edge)
                        // Newly received content can appear in a notification
                        // before the provider finishes indexing it.
                        if(value==null&&waiting&&!signal.isCanceled){
                            kotlinx.coroutines.delay(FileThumbnails.RETRY_MS+100L)
                            if(waiting&&!signal.isCanceled)value=FileThumbnails.load(c,path,source,size,signal,edge)
                        }
                    }
                    bitmap
                }
            }
            if(image==null){
                FileMark(name,Modifier.size(if(grid)50.dp else 30.dp))
            }else {
                val ratio=image.width.toFloat()/image.height
                val width=minOf(maxWidth,maxHeight*ratio)
                Image(remember(image){image.asImageBitmap()},null,if(crop)Modifier.fillMaxSize()
                    else Modifier.size(width,width/ratio).clip(RoundedCornerShape(11.dp)),
                    filterQuality=androidx.compose.ui.graphics.FilterQuality.Medium,
                    contentScale=if(crop)androidx.compose.ui.layout.ContentScale.Crop else androidx.compose.ui.layout.ContentScale.Fit)
            }
            if(image!=null&&grid&&crop&&name.endsWith(".pdf",true)){
                Text("PDF",Modifier.align(Alignment.TopStart).padding(7.dp)
                    .background(Color(0xffad4144),RoundedCornerShape(4.dp))
                    .padding(horizontal=5.dp,vertical=1.dp),color=Color.White,
                    fontWeight=FontWeight.SemiBold,fontSize=10.sp)
            }
            if(video&&canPlay&&image!=null){
                if(grid){
                    Box(Modifier.size(44.dp).background(Color(0x990f1c31),RoundedCornerShape(50)),contentAlignment=Alignment.Center){
                        Canvas(Modifier.size(16.dp)){
                            val bounds=this.size
                            drawPath(Path().apply{
                                moveTo(bounds.width*.18f,0f)
                                lineTo(bounds.width,bounds.height/2)
                                lineTo(bounds.width*.18f,bounds.height)
                                close()
                            },Color.White)
                        }
                    }
                }
                val duration=remember(image){videoTime(FileThumbnails.duration(uri,size))}
                if(duration.isNotEmpty())Text(duration,
                    Modifier.align(Alignment.BottomEnd).padding(if(grid)8.dp else 2.dp)
                        .background(Color(0xc7101826),RoundedCornerShape(if(grid)7.dp else 4.dp))
                        .padding(horizontal=if(grid)7.dp else 3.dp,vertical=if(grid)4.dp else 1.dp),
                    color=Color.White,maxLines=1,fontSize=if(grid)12.sp else 10.sp,
                    lineHeight=if(grid)15.sp else 12.sp,fontWeight=FontWeight.Medium)
            }
        }
    }
}
@Composable fun FileRow(name:String,detail:String,uri:String?,size:Long,modifier:Modifier=Modifier,onOpen:(()->Unit)?=null,onClick:()->Unit){Row(modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable(onClick=onOpen?:onClick).padding(vertical=10.dp),verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(16.dp)){
 FileArtwork(name,uri,size,Modifier.size(72.dp,72.dp));Column(Modifier.weight(1f),verticalArrangement=Arrangement.spacedBy(5.dp)){Text(name,fontSize=16.sp,fontWeight=FontWeight.Medium,maxLines=2,overflow=TextOverflow.Ellipsis);Text(detail,fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant,maxLines=1,overflow=TextOverflow.Ellipsis)};MoriIconButton(onClick=onClick,modifier=Modifier.semantics{contentDescription=name+" 的操作"}){MoriGlyph("more",Modifier.size(18.dp),MaterialTheme.colorScheme.onSurfaceVariant)}
}}
@Composable private fun TransferStrip(name:String,phase:String,progress:Int,cancelLabel:String="取消接收",cancel:(()->Unit)?=null){
    val colors=MaterialTheme.colorScheme
    val percent=progress.coerceIn(0,100)
    val compact=LocalDensity.current.fontScale>1.2f ||
        androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp<365
    Surface(color=colors.surface,shape=RoundedCornerShape(12.dp),border=BorderStroke(.7.dp,colors.outlineVariant),
        modifier=Modifier.fillMaxWidth().padding(bottom=12.dp)){
        Row(Modifier.padding(start=12.dp,end=6.dp,top=10.dp,bottom=10.dp),verticalAlignment=Alignment.CenterVertically,
            horizontalArrangement=Arrangement.spacedBy(10.dp)){
            if(name.isNotBlank()&&!compact)FileMark(name,Modifier.size(30.dp,38.dp))
            Column(Modifier.weight(1f),verticalArrangement=Arrangement.spacedBy(5.dp)){
                if(name.isNotBlank())FileNameText(name,14.sp,FontWeight.Medium,maxLines=if(compact)2 else 1,lineHeight=19.sp)
                val status=if(phase=="等待续传")"等待连接 · 恢复后自动续传"else phase
                Text(if(percent in 1..99 && '%' !in status)"$status · $percent%"else status,
                    fontSize=12.sp,lineHeight=17.sp,color=colors.onSurfaceVariant,maxLines=2,overflow=TextOverflow.Ellipsis)
                if(name.isNotBlank()) {
                    if(percent>0)LinearProgressIndicator(progress={percent/100f},modifier=Modifier.fillMaxWidth().height(3.dp),gapSize=0.dp,drawStopIndicator={})
                    else Spacer(Modifier.height(3.dp))
                }
            }
            if(cancel!=null)MoriIconButton(onClick=cancel,modifier=Modifier.size(48.dp)
                .semantics{contentDescription=cancelLabel}){MoriGlyph("close",Modifier.size(16.dp),colors.onSurfaceVariant)}
        }
    }
}
@Composable internal fun ReceiveIssue(name:String, message:String, id:String, waiting:Boolean,
 retry:()->Unit, cancel:()->Unit){
 val colors=MaterialTheme.colorScheme
 val compact=LocalDensity.current.fontScale>1.2f || androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp<365
 Surface(color=colors.surface,shape=RoundedCornerShape(12.dp),border=BorderStroke(.7.dp,colors.outlineVariant),
  modifier=Modifier.fillMaxWidth().padding(bottom=10.dp)){
  Row(Modifier.padding(start=12.dp,end=4.dp,top=8.dp,bottom=8.dp),
      verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(6.dp)){
   if(!compact)FileMark(name,Modifier.size(30.dp,38.dp))
   Column(Modifier.weight(1f),verticalArrangement=Arrangement.spacedBy(3.dp)){
    FileNameText(name,14.sp,FontWeight.Medium,maxLines=if(compact)2 else 1,lineHeight=19.sp)
    Text(if(waiting)"等待重新接收"else message,fontSize=12.sp,lineHeight=17.sp,
         color=if(waiting)colors.onSurfaceVariant else colors.error)
   }
   if(!waiting)TextButton(onClick=retry,modifier=Modifier.heightIn(min=48.dp).testTag("receive-retry-"+id)){
    Text("重试",maxLines=1)
   }
   MoriIconButton(onClick=cancel,modifier=Modifier.size(48.dp)
     .semantics{contentDescription="取消接收 "+name}){MoriGlyph("close",Modifier.size(16.dp),colors.onSurfaceVariant)}
  }
 }
}

@Composable internal fun ReceivingProgress(incoming:ReceivePresentation,cancel:(String)->Unit){
 AnimatedVisibility(incoming.busy||incoming.phase=="等待续传",
  enter=expandVertically(tween(200))+fadeIn(tween(160)),exit=shrinkVertically(tween(180))+fadeOut(tween(120))){
  // Replacing a transfer cancels the old pointer gesture. A finger that
  // went down on the first file cannot cancel the next one on release.
  key(incoming.id){
   TransferStrip(incoming.name,incoming.phase,incoming.progress){cancel(incoming.id)}
  }
 }
}

@Composable private fun ReceivingStatus(owner:HomeScope,memory:HomeMemory,
 failures:List<ReceiveFailure>,snackbar:SnackbarHostState){
 val c=LocalContext.current
 val scope=rememberCoroutineScope()
 val incoming=FileReceiveManager.presentation.collectAsState().value
 if(incoming.peer.isNotEmpty()&&incoming.peer!=owner.peer)return
 val saved=incoming.eventId.takeIf{incoming.phase=="已保存"}
 LaunchedEffect(saved){
  if(saved!=null&&memory.receivedNotice!=saved){
   memory.receivedNotice=saved
   snackbar.showSnackbar("文件已保存到手机")
  }
 }
 ReceivingProgress(incoming){id->scope.launch(Dispatchers.IO){if(owner.current())FileReceiveManager.cancelExpected(c,id)}}
 if(incoming.phase=="等待电脑确认")Text("文件已保存，正在向电脑确认。",fontSize=13.sp,
    color=MaterialTheme.colorScheme.onSurfaceVariant,modifier=Modifier.padding(bottom=8.dp))
 if(incoming.phase=="接收失败" && failures.none{it.id==incoming.id}){
  val reason=FileReceiveManager.status.collectAsState().value
  key(incoming.id){
   ReceiveIssue(incoming.name,reason.ifBlank{"接收未完成"},incoming.id,false,
    {scope.launch(Dispatchers.IO){if(owner.current())FileReceiveManager.retry(c,incoming.id)}},
    {scope.launch(Dispatchers.IO){if(owner.current())FileReceiveManager.cancelExpected(c,incoming.id)}})
  }
 }
}

@Composable private fun SendingProgress(live:State<FileTransferState>,batch:OutgoingBatch,owner:HomeScope,photo:(()->Unit)?){
 val c=LocalContext.current
 val state=live.value
 if(state.busy&&batch==FileTransferService.outgoingBatch)key(batch.id){
  val queued by FileTransferService.shares.waiting.collectAsState()
  val count=queued?.takeIf{it.previous==batch.id&&it.target.current(owner.peer,owner.generation)}?.count?:0
  SendingFooter(state,photo,count){
   if(owner.current())FileTransferService.cancelBatch(c,batch.id)
  }
 }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun NativeFiles(paired:Boolean,owner:HomeScope,memory:HomeMemory,viewport:WorkspaceSize){
 val c=LocalContext.current
 val compactHeight=viewport.compact
 val allReceived by FileReceiveManager.recent.collectAsState()
 val allSent by SentFiles.files.collectAsState()
 val revision by OutgoingJobs.changes.collectAsState()
 val peer=owner.peer
 val live=FileTransferService.state.collectAsState()
 val snapshot by remember(live){derivedStateOf(structuralEqualityPolicy()){
  FileTransferService.outgoingBatch to live.value.listState()
 }}
 val (batch,transfer)=snapshot
 val failures by FileReceiveManager.failures.collectAsState()
 val receiveFailures=remember(failures,peer){failures.filter{it.peer==peer}}
 val pane=memory.filePane
 val history=memory.sentTab
 val colors=MaterialTheme.colorScheme
 val narrow=viewport.textWidth<372
 val margin=viewport.fileInset
 val gridColumns=viewport.fileColumns
 val columns=if(memory.fileGrid)gridColumns else 1
 var selectedSent by remember{mutableStateOf<SentOperation?>(null)}
 var launching by remember{mutableStateOf(false)}
 var error by remember{mutableStateOf("")}
 var deleting by remember{mutableStateOf<ReceivedFile?>(null)}
 var deletingBusy by remember{mutableStateOf(false)}
 val scope=rememberCoroutineScope()
 val snackbar=remember{SnackbarHostState()}
 var retryIndex by remember{mutableIntStateOf(0)}
 val index=rememberFileIndex(owner,memory,allReceived,allSent,revision,retryIndex)
 val received=index.received
 val sent=index.sent
    var located by remember(owner,pane){mutableStateOf<FileArrival?>(null)}
    val arrival=memory.fileArrival
    if(arrival!=null && !index.loading && !index.filtering && !index.error){
        LaunchedEffect(owner,pane,arrival,index,columns,receiveFailures.size){
            if(memory.fileArrival!==arrival||!owner.present(HomePage.Files))return@LaunchedEffect
            memory.consumeFileArrival(arrival)
            if(arrival.peer!=peer||arrival.sent!=history||pane.fileQuery.isNotEmpty()||
                pane.fileKind!=0||pane.fileOrder!=0||pane.scroll.isScrollInProgress)return@LaunchedEffect
            val target=arrival.row(index,columns,receiveFailures.size)
            if(target!=null){
                pane.scroll.requestScrollToItem(target)
                located=arrival
            }else if(!history){
                snackbar.showSnackbar("文件已不在接收记录中")
            }
        }
    }
    if(located!=null)LaunchedEffect(located){
        kotlinx.coroutines.delay(2600)
        located=null
    }
    if(!index.loading&&!index.filtering&&!index.error)SideEffect{
    pane.layout(columns,if(history)0 else receiveFailures.size,if(history)sent.size else received.size){id->
        if(history)sent.indexOfFirst{it.id==id}else received.indexOfFirst{it.id==id}
    }
 }
 LaunchedEffect(if(transfer.busy) null else transfer.eventId){if(batch.peer==peer&&!transfer.busy&&(transfer.batchSummary||transfer.message.startsWith("电脑已保存"))&&memory.sentNotice!=transfer.eventId){memory.sentNotice=transfer.eventId;snackbar.showSnackbar(transfer.message)}}
 Surface(color=MaterialTheme.colorScheme.background,contentColor=MaterialTheme.colorScheme.onBackground,modifier=Modifier.fillMaxSize()){
  val side=margin.dp
  val end=with(LocalDensity.current){slot(side,side)}
  Column(Modifier.fillMaxSize().padding(start=side,end=end)){
   Row(Modifier.fillMaxWidth().padding(top=if(compactHeight)2.dp else 12.dp,bottom=if(compactHeight)4.dp else 14.dp),verticalAlignment=Alignment.CenterVertically){
    BoxWithConstraints(Modifier.weight(1f)){
        FileDirection(history,maxWidth,compactHeight,side){next->
            pane.focusFileSearch=false
            memory.sentTab=next
            error=""
        }
    }
    if(gridColumns>1){
        WorkspaceAction(if(memory.fileGrid)Mark.List else Mark.Grid,if(memory.fileGrid)"列表视图" else "网格视图",tint=colors.onSurfaceVariant){
            memory.fileGrid=!memory.fileGrid
        }
        Spacer(Modifier.width(4.dp))
    }
    TransferOptions(pane)
   }
   key(pane){FileSearch(pane)}
   if(index.error)Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
    Text("无法读取文件列表",Modifier.weight(1f),color=colors.error)
    TextButton(onClick={retryIndex++}){Text("重试")}
   }
   val sending=transfer.busy&&batch.peer==peer
   ReceivingStatus(owner,memory,receiveFailures,snackbar)
   if(batch.peer==peer&&!transfer.busy&&!transfer.batchSummary&&transfer.message.isNotBlank()&&
       !transfer.message.startsWith("电脑已保存")&&transfer.message!="选择文件后自动发送。"){
        val receiptIssue=transfer.message.contains("本机发送状态")
        Text(if(receiptIssue)"电脑已收到，本机状态未更新，原件仍保留。" else transfer.message,
            fontSize=13.sp,color=if(receiptIssue)colors.error else colors.onSurfaceVariant,modifier=Modifier.padding(bottom=8.dp))
   }
   if(error.isNotEmpty())Text(error,color=MaterialTheme.colorScheme.error,fontSize=13.sp)
   if(index.loading)ListProgress("正在读取文件列表",Modifier.weight(1f))
    else if(index.error)Spacer(Modifier.weight(1f))
    else FileViewport(Modifier.weight(1f),columns,index.filtering){ tileWidth ->
     LazyColumn(Modifier.fillMaxSize(),state=pane.scroll,contentPadding=PaddingValues(bottom=12.dp)){
    if(!history){
     items(receiveFailures,key={"receive-failure:"+it.peer+it.id}){failure->
      ReceiveIssue(failure.name,failure.message,failure.id,failure.retrying,
       {scope.launch(Dispatchers.IO){if(owner.current())FileReceiveManager.retry(c,failure.id)}},
       {scope.launch(Dispatchers.IO){if(owner.current())FileReceiveManager.cancelFailure(c,failure.id)}})
     }
    if(!index.filtering&&received.isEmpty()&&receiveFailures.isEmpty())item{Text(if(index.filtered)"没有匹配的文件"else"暂无收到的文件",Modifier.padding(vertical=24.dp),fontSize=15.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)}
     fileRows(received,columns,{it.id}){f->
        FileTile(columns>1,tileWidth,f.name,transferDetail(memory,f.at,f.size),f.uri,f.size,enabled=!index.filtering,
            highlighted=located?.matches(f)==true){action->
            if(action==FileOp.Delete)deleting=f
            else if(!launching&&(action==FileOp.Open||action==FileOp.Share)){
                launching=true
                error=""
                scope.launch{
                    try{
                        val next=withContext(Dispatchers.IO){
                            check(owner.filesCurrent()&&FileReceiveManager.recent.value.any{it.sameFile(f)})
                            receivedIntent(c,f,action==FileOp.Share)
                        }
                        check(owner.filesCurrent()&&FileReceiveManager.recent.value.any{it.sameFile(f)})
                        c.startActivity(next)
                    }catch(e:kotlinx.coroutines.CancellationException){throw e}
                    catch(_:Exception){error=if(action==FileOp.Share)"无法分享，请检查文件是否仍存在。"
                        else "文件已移动，或没有可以打开它的应用。"}
                    finally{launching=false}
                }
            }
        }
     }
    }else{
     if(!index.filtering&&sent.isEmpty())item{Text(if(index.filtered)"没有匹配的文件"else"暂无发送记录",Modifier.padding(vertical=24.dp),fontSize=15.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)}
     fileRows(sent,columns,{it.id}){f->
            val job=index.jobs[f.id]
        val label=deliveryLabel(f,job,transfer)
        val asset=sentAsset(owner,f)
        val actions=sentActions(owner,f,job,available=asset?.hasCopy?:false)
        key(f.original,f.preview,f.size,job?.wire,job?.phase,f.id in SentFiles.inUse) {
         FileTile(columns>1,tileWidth,f.name,transferDetail(memory,f.at,f.size,label),asset?.preview,f.size,
            actions,pending=asset==null,enabled=!index.filtering,
            highlighted=located?.let{it.sent&&it.id==f.id&&it.peer==job?.peer}==true){op->
             if(asset!=null&&owner.present(HomePage.Files))
               selectedSent=SentOperation(f,job,op,actions,asset.preview)
         }
        }
      }
     }
    }
    }
    SnackbarHost(snackbar){data->Snackbar(snackbarData=data,shape=RoundedCornerShape(14.dp),containerColor=MaterialTheme.colorScheme.onSurface,contentColor=MaterialTheme.colorScheme.surface,modifier=Modifier.padding(bottom=8.dp))}
   val typing=WindowInsets.ime.getBottom(androidx.compose.ui.platform.LocalDensity.current)>0
   if(sending){
    val photo=if(paired&&!typing&&batch.acceptsPhoto(peer,true)) photoAction(owner) else null
    SendingProgress(live,batch,owner,photo)
   }else if(viewport.showFileFooter(typing)){
    val count=if(history)sent.size else received.size
    FileFooter(
        if(narrow||index.loading||index.filtering||count==0)"" else if(index.filtered)"匹配 $count 项" else "共 $count 项",
        compactHeight,paired,!transfer.busy&&paired,owner,narrow
    )
   }
  }
 }
 deleting?.let{f->
    DeleteFilePrompt(f.name,FileActions(),deletingBusy,{deleting=null}){
        if(!deletingBusy){
            deletingBusy=true
            scope.launch{
                try{
                    withContext(Dispatchers.IO){
                        synchronized(Bridge){
                            check(owner.filesCurrent())
                            FileReceiveManager.deleteLocal(c,f.id,f)
                        }
                    }
                    deleting=null
                    error=""
                    snackbar.showSnackbar("文件已从手机删除")
                }catch(e:kotlinx.coroutines.CancellationException){throw e}
                catch(_:Exception){deleting=null;error="无法删除文件。请在系统文件管理器中处理后重试。"}
                finally{deletingBusy=false}
            }
        }
    }
 }
 selectedSent?.let{op->
    SentFileAction(owner,op,transfer,{selectedSent=null}){
        selectedSent=null
        scope.launch{snackbar.showSnackbar(it)}
    }
 }

}
@Composable private fun FileDirection(sent:Boolean,available:Dp,compactHeight:Boolean,side:Dp,change:(Boolean)->Unit){
    val colors=MaterialTheme.colorScheme
    val dark=colors.background.red<.5f
    val track=if(dark)Color(0xff131317) else lerp(colors.surfaceContainer,colors.onSurface,.028f)
    val thumb=if(dark)Color(0xff25252e)else colors.surface
    val edge=if(dark)Color.White.copy(alpha=.08f)else colors.outlineVariant.copy(alpha=.68f)
    val density=LocalDensity.current
    val direction=if(androidx.compose.ui.platform.LocalLayoutDirection.current==androidx.compose.ui.unit.LayoutDirection.Rtl)-1f else 1f
    val unit=with(density){13.5.sp.toDp()}
    val space=((available-6.dp)/2f).coerceAtLeast(0.dp)
    val short=space<unit*5f+24.dp
    val tiny=space<unit*4f+10.dp
    val cell=minOf(space,maxOf(84.dp,unit*(if(tiny)2f else if(short)4f else 5f)+24.dp))
    val row=maxOf(if(compactHeight)38.dp else 48.dp,unit*1.4f+14.dp)
    val shape=RoundedCornerShape(11.dp)
    val cap=RoundedCornerShape(8.5.dp)
    val amount by animateFloatAsState(if(sent)1f else 0f,tween(220,easing=homeCurve),label="selection-plate")
    // Measure from the same content origin as the list. Rounding two 3dp
    // edges separately would move every row on fractional-density devices.
    val top=if(compactHeight)2.dp else 12.dp
    val padding=with(density){PaddingValues(
        start=slot(side,3.dp),end=slot(side+3.dp+cell*2,3.dp),
        top=slot(top,3.dp),bottom=slot(top+3.dp+row,3.dp))}
    val focus=remember{listOf(FocusRequester(),FocusRequester())}
    Box(Modifier.width(cell*2f+6.dp).background(track,shape).border(.75.dp,edge,shape).padding(padding)){
        Box(Modifier.matchParentSize()){
            Box(Modifier.fillMaxWidth(.5f).height(row).graphicsLayer{translationX=size.width*amount*direction}
                .testTag("fileSelectionPlate")
                .shadow(1.dp,cap).background(thumb,cap)
                .border(.75.dp,colors.onSurface.copy(alpha=if(dark).1f else .05f),cap))
        }
        Row(Modifier.fillMaxWidth()){
            for(value in listOf(false,true)){
                val active=value==sent
                val full=if(value)"发送记录"else"收到的文件"
                val label=if(tiny){if(value)"发出"else"收到"}else if(!value&&short)"已接收"else full
                Box(Modifier.weight(1f).clip(cap).focusRequester(focus[if(value)1 else 0])
                    .semantics{if(label!=full)contentDescription=full}
                    .onPreviewKeyEvent { event->
                        if(event.type!=KeyEventType.KeyDown)return@onPreviewKeyEvent false
                        val next=when(event.key){
                            Key.DirectionLeft->direction<0f
                            Key.DirectionRight->direction>0f
                            else->return@onPreviewKeyEvent false
                        }
                        focus[if(next)1 else 0].requestFocus()
                        if(next!=sent)change(next)
                        true
                    }.selectable(active,role=Role.Tab,onClick={if(!active)change(value)})
                    .height(row),contentAlignment=Alignment.Center){
                    Text(label,fontSize=13.5.sp,lineHeight=18.9.sp,letterSpacing=.25.sp,maxLines=1,
                        overflow=TextOverflow.Ellipsis,fontWeight=if(active)FontWeight.SemiBold else FontWeight.Medium,
                        color=if(active)colors.onSurface else colors.onSurfaceVariant)
                }
            }
        }
    }
}

@Composable internal fun SendingFooter(transfer:FileTransferState,photo:(()->Unit)?,queued:Int=0,cancel:()->Unit){
    Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(10.dp),verticalAlignment=Alignment.CenterVertically){
        Box(Modifier.weight(1f)){
            val title=transfer.fileName
            val phase=if(title.isNotBlank())transfer.message.removeSuffix(" · $title") else transfer.message
            val progress=if(queued>0)"$phase · $queued 个排队中" else phase
            val label=if(queued>0)"取消本次和排队的发送" else "取消本次发送"
            TransferStrip(title,progress,transfer.progress,label,if(transfer.step==SendingStep.Cancelling)null else cancel)
        }
        if(photo!=null)Box(Modifier.padding(bottom=12.dp)){
            PhotoButton(photo,compact=true,enabled=true,iconOnly=true)
        }
    }
}

@Composable private fun photoAction(owner:HomeScope):()->Unit{
    val c=LocalContext.current
    val view=LocalView.current
    return {
        if(owner.current() && owner.present(HomePage.Files) &&
            FileTransferService.outgoingBatch.acceptsPhoto(owner.peer,FileTransferService.state.value.busy)){
            view.performHapticFeedback(android.view.HapticFeedbackConstants.VIRTUAL_KEY)
            c.startActivity(CameraSendActivity.forWorkspace(c,owner))
        }
    }
}

@Composable private fun PhotoButton(launch:()->Unit,compact:Boolean,enabled:Boolean,iconOnly:Boolean=false){
    val colors=MaterialTheme.colorScheme
    if(iconOnly){
        FilledTonalIconButton(onClick=launch,enabled=enabled,
            modifier=Modifier.size(48.dp).semantics{contentDescription="拍照到电脑"},
            colors=IconButtonDefaults.filledTonalIconButtonColors(containerColor=colors.secondaryContainer,contentColor=colors.primary)){
            WorkspaceMark(Mark.Camera)
        }
    }else{
        FilledTonalButton(onClick=launch,enabled=enabled,
            modifier=Modifier.sizeIn(minWidth=if(compact)52.dp else 88.dp,minHeight=48.dp).semantics{contentDescription="拍照到电脑"},
            contentPadding=PaddingValues(horizontal=if(compact)12.dp else 16.dp),
            colors=ButtonDefaults.filledTonalButtonColors(containerColor=colors.secondaryContainer,contentColor=colors.primary)){
            if(!compact){WorkspaceMark(Mark.Camera);Spacer(Modifier.width(8.dp))}
            Text("拍照",fontSize=14.sp,letterSpacing=.1.sp,fontWeight=FontWeight.SemiBold,maxLines=1)
        }
    }
}

@Composable private fun FileFooter(summary:String,short:Boolean,paired:Boolean,canSend:Boolean,owner:HomeScope,narrow:Boolean){
    val c=LocalContext.current
    val view=LocalView.current
    val compact=narrow || with(LocalDensity.current){14.sp.toDp()>17.dp}
    val colors=MaterialTheme.colorScheme
    val interaction=remember{MutableInteractionSource()}
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(if(pressed).97f else 1f,
        tween(if(pressed)100 else 180,easing=homeCurve),label="send-press")
    fun launchFiles(){
        if(!owner.current()||!owner.present(HomePage.Files)||FileTransferService.state.value.busy)return
        view.performHapticFeedback(android.view.HapticFeedbackConstants.VIRTUAL_KEY)
        c.startActivity(Intent(c,FileTransferActivity::class.java).putExtra("pick",true))
    }
    Row(Modifier.fillMaxWidth().padding(vertical=if(short)4.dp else 8.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)){
        Text(summary,Modifier.weight(1f),fontSize=13.sp,lineHeight=18.2.sp,color=colors.onSurfaceVariant,
            maxLines=1,overflow=TextOverflow.Ellipsis)
        if(paired)PhotoButton(photoAction(owner),compact,canSend)
        Button(onClick=::launchFiles,enabled=canSend,interactionSource=interaction,
            modifier=Modifier.sizeIn(minWidth=if(compact)0.dp else 119.dp,minHeight=48.dp).graphicsLayer{scaleX=scale;scaleY=scale},
            contentPadding=PaddingValues(horizontal=18.dp),
            colors=ButtonDefaults.buttonColors(containerColor=colors.primaryContainer,contentColor=colors.onPrimaryContainer)){
            MoriGlyph("upload",Modifier.size(19.dp),LocalContentColor.current)
            Spacer(Modifier.width(8.dp))
            Text("发送文件",maxLines=1,fontSize=14.sp,letterSpacing=.1.sp,fontWeight=FontWeight.SemiBold)
        }
    }
}

/** Clip both drawing and semantics at the viewport. The 48dp touch
 * expansion of the scrolling parent must not leak onto the footer. Items
 * inside it still inherit the normal target size. */
@Composable private fun FileViewport(modifier:Modifier, columns:Int, filtering:Boolean,content:@Composable (Int)->Unit) {
    val configuration=LocalViewConfiguration.current
    PreciseTouch(0.dp,0.dp) {
        BoxWithConstraints(modifier.fillMaxWidth().clipToBounds()) {
            val gap=with(LocalDensity.current){10.dp.roundToPx()}
            val width=((constraints.maxWidth-gap*(columns-1))/columns).coerceAtLeast(0)
            CompositionLocalProvider(LocalViewConfiguration provides configuration) { content(width) }
            if(filtering)ListProgress("正在筛选文件",Modifier.align(Alignment.TopCenter),overlay=true)
        }
    }
}

@Composable private fun sentAsset(owner:HomeScope,file:SentFile):SentAsset? {
    val thumbnail=isVisualFile(file.name)||file.name.endsWith(".pdf",ignoreCase=true)
    if(file.original.isBlank()&&(!thumbnail||file.preview.isEmpty()))return SentAsset(false,null)
    var ready by remember(owner,file.id,file.original,file.preview,file.size,thumbnail){mutableStateOf<SentAsset?>(null)}
    LaunchedEffect(owner,file.id,file.original,file.preview,file.size,thumbnail) {
        val asset=withContext(Dispatchers.IO) {
            if(!owner.present(HomePage.Files))return@withContext null
            try { SentFiles.asset(owner.context,file,thumbnail) }
            catch (_:SecurityException) { SentAsset(false,null) }
        }
        if(owner.present(HomePage.Files))ready=asset
    }
    return ready
}

private fun <T> LazyListScope.fileRows(files:List<T>,columns:Int,id:(T)->String,content:@Composable (T)->Unit){
    items((files.size+columns-1)/columns,key={i->"files:"+id(files[i*columns])}){i->
        val placed=if(columns==1)listPlacement(keepExit=false)else Modifier
        Row(placed.fillMaxWidth().padding(bottom=if(columns>1)10.dp else 8.dp),horizontalArrangement=Arrangement.spacedBy(10.dp)){
            repeat(columns){j->
                val index=i*columns+j
                Box(Modifier.weight(1f)){if(index<files.size)key(id(files[index])){content(files[index])}}
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable internal fun FileTile(grid:Boolean,tileWidth:Int,name:String,detail:TransferDetail,uri:String?,size:Long,
    actions:FileActions=FileActions(),pending:Boolean=false,enabled:Boolean=true,highlighted:Boolean=false,invoke:(FileOp)->Unit){
    var menu by remember(name,size){mutableStateOf(false)}
    var waitingForOpen by remember(name,size){mutableStateOf(false)}
    if(!enabled && (menu||waitingForOpen)) SideEffect{menu=false;waitingForOpen=false}
    if(enabled&&waitingForOpen&&!pending)LaunchedEffect(Unit){
        waitingForOpen=false
        invoke(actions.tap)
    }
    val hasMenu=!pending && actions.hasMenu
    if(menu&&!hasMenu)SideEffect{menu=false}
    val colors=MaterialTheme.colorScheme
    val shape=RoundedCornerShape(14.dp)
    val background=if(highlighted)lerp(colors.surface,colors.primary,.09f)else colors.surface
    val border=if(highlighted)colors.primary.copy(alpha=.76f)
        else colors.outlineVariant.copy(alpha=if(colors.background.red<.5f).72f else .55f)
    val card=Modifier.fillMaxWidth().clip(shape).background(background)
        .border(if(highlighted)1.5.dp else .75.dp,border,shape).combinedClickable(
            enabled=enabled,
            onClickLabel=if(pending) "打开文件或查看详情" else if(actions.tap==FileOp.Open)"打开文件" else "查看详情",
            onClick={
                menu=false
                if(pending)waitingForOpen=true else invoke(actions.tap)
            },
            onLongClick=if(hasMenu)({waitingForOpen=false;menu=true})else null,
            onLongClickLabel=if(hasMenu)"更多操作" else null
        )
        .semantics(mergeDescendants=true){
        contentDescription=name+" · "+detail.full
        if(pending) stateDescription="正在检查文件" else if(highlighted)stateDescription="通知中的文件"
    }
    val ext=remember(name){name.substringAfterLast('.',"").lowercase()}
    val art:@Composable (Modifier)->Unit={modifier->
        Box(modifier.background(colors.surfaceContainer),contentAlignment=Alignment.Center){
            if(isVisualFile(name)||ext=="pdf"){
                FileArtwork(name,uri,size,Modifier.fillMaxSize(),crop=true,grid=grid,
                    canPlay=!pending&&actions.tap==FileOp.Open,arriving=highlighted)
            }else FileMark(name,Modifier.size(if(grid)50.dp else 30.dp))
        }
    }
    val label:@Composable ()->Unit={
        // The list knows the tile constraint. The conservative bound allows
        // most short names to skip a nested subcomposition and text layout.
        val reserved=with(LocalDensity.current){(if(grid)20.dp else 147.dp).roundToPx()}
        FileNameText(name,13.5.sp,FontWeight.Medium,maxLines=2,lineHeight=18.9.sp,
            minimumWidthPx=(tileWidth-reserved).coerceAtLeast(0))
        val available=(tileWidth-reserved)/with(LocalDensity.current){12.sp.toPx()}
        val metadata=remember(detail,available,grid){detail.visible(available,grid)}
        Text(metadata,fontSize=12.sp,lineHeight=16.8.sp,style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"),
            color=colors.onSurfaceVariant,maxLines=if(actions.sent||grid)2 else 1,overflow=TextOverflow.Ellipsis)
    }
    val more:@Composable ()->Unit={
        if (pending) {
            // Reserve the slot so metadata arrival never moves a finger target.
            // A short read needs no progress animation.
            var slow by remember { mutableStateOf(false) }
            LaunchedEffect(Unit) { kotlinx.coroutines.delay(220); slow = true }
            Box(Modifier.size(48.dp),contentAlignment = Alignment.Center) {
                if (slow || waitingForOpen) CircularProgressIndicator(Modifier.size(17.dp),strokeWidth=2.dp)
            }
        } else {
            FileTileMenu(actions,menu, { open ->
                if (open) waitingForOpen = false
                menu = open
            },invoke,grid=grid,enabled=enabled)
        }
    }
    if(grid){
        Column(card){
            val short=androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp<420
            Box(Modifier.fillMaxWidth().heightIn(max=if(short)132.dp else 240.dp).aspectRatio(4f/3f)){
                art(Modifier.fillMaxSize())
                Box(Modifier.align(Alignment.TopEnd)){more()}
            }
            Column(Modifier.fillMaxWidth().heightIn(min=64.dp).padding(horizontal=10.dp,vertical=8.dp),
                verticalArrangement=Arrangement.spacedBy(3.dp,Alignment.CenterVertically)){label()}
        }
    }else{
        Row(card.heightIn(min=76.dp).padding(start=10.dp,end=4.dp,top=10.dp,bottom=10.dp),verticalAlignment=Alignment.CenterVertically,
            horizontalArrangement=Arrangement.spacedBy(12.dp)){
            art(Modifier.size(58.dp,48.dp).clip(RoundedCornerShape(9.dp)))
            Column(Modifier.weight(1f).padding(bottom=.75.dp),verticalArrangement=Arrangement.spacedBy(3.5.dp)){label()}
            more()
        }
    }
}
