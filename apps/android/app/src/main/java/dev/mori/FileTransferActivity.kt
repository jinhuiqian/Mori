package dev.mori

import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.OpenableColumns
import android.net.Uri
import android.os.Bundle
import android.os.Process
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.text.font.FontWeight
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

class FileTransferActivity : ComponentActivity() {
    private var selection by mutableStateOf(SharedSelection())
    private var target by mutableStateOf(ShareTarget("", 0))
    private var submitted = false
    private var resumed = false
    private var picking = false
    private var external = false

    private fun activeTarget() = synchronized(Bridge) {
        ShareTarget(runCatching { transferPeer(this) }.getOrDefault(""), Bridge.presentationGeneration.get())
    }

    private fun deviceName() = RememberedComputers.rows.value.firstOrNull { it.id == target.peer }
        ?.name?.trim()?.takeIf { it.isNotEmpty() } ?: "当前电脑"

    private fun pickFiles() {
        if (picking || submitted) return
        target = activeTarget()
        picking = true
        selection = SharedSelection()
        external = false
        try {
            picker.launch(arrayOf("*/*"))
        } catch (_: Exception) {
            picking = false
            selection = SharedSelection(issue = "无法打开文件选择器")
        }
    }

    private val picker = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { files ->
        if (picking && !submitted) {
            picking = false
            if (files.isEmpty()) finish() else {
                selection = SharedSelection.checked(files)
                sendIfReady()
            }
        }
    }

    private fun receive(incoming: Intent) {
        if (submitted || isFinishing) return
        if (picking) {
            Toast.makeText(this, "请先完成当前文件选择", Toast.LENGTH_SHORT).show()
            return
        }
        val destination = activeTarget()
        val next = SharedSelection.receive(incoming)
        val fromOutside = incoming.action in listOf(Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE, Intent.ACTION_VIEW)
        // An ordinary OPEN request isn't permission to transmit a file.
        // Never auto-forward an external URI solely on Mori's own media access.
        val review = next.review || fromOutside && next.items.any { uri ->
            runCatching {
                checkUriPermission(uri, Process.myPid(), Process.myUid(), Intent.FLAG_GRANT_READ_URI_PERMISSION) !=
                    PackageManager.PERMISSION_GRANTED
            }.getOrDefault(true)
        }
        val checked = next.copy(review = review)
        if (selection.items.isNotEmpty()) {
            val combined = selection.append(checked)
            val issue = when {
                target != destination -> SHARE_CHANGED
                combined.issue.isNotEmpty() -> combined.issue
                next.items.isEmpty() -> "已有文件等待发送"
                else -> ""
            }
            if (issue.isNotEmpty()) {
                Toast.makeText(this, "$issue，未添加新的文件", Toast.LENGTH_SHORT).show()
                return
            }
            selection = combined
        } else {
            target = destination
            external = fromOutside
            selection = checked
        }
        if (!fromOutside && incoming.getBooleanExtra("pick", false)) pickFiles()
    }

    private fun sendIfReady() {
        if (submitted || isFinishing || picking || !resumed ||
            selection.items.isEmpty() || selection.issue.isNotEmpty()) return
        val now = activeTarget()
        if (now.peer.isEmpty()) {
            selection = SharedSelection(issue = "请先连接电脑，再选择要发送的文件")
            return
        }
        if (!target.current(now.peer, now.generation)) {
            selection = SharedSelection(issue = SHARE_CHANGED)
            return
        }
        if (selection.review) return
        val work = Intent(this, FileTransferService::class.java)
            .putExtra("targetPeer", target.peer).putExtra("shareGeneration", target.generation)
            .putParcelableArrayListExtra("files", ArrayList(selection.items))
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        val previous = FileTransferService.state.value
        val ticket=FileTransferService.reserveShare(target,selection.items.size,previous.busy) ?: return
        work.putExtra("shareTicket",ticket.id)
        val starting = FileTransferState("正在开始发送…", 0, true)
        try {
            work.clipData = selection.grant()
            if (!previous.busy && !FileTransferService.state.compareAndSet(previous, starting)) {
                FileTransferService.shares.release(ticket.id)
                return
            }
            checkNotNull(startForegroundService(work))
            submitted = true
        } catch (_: Exception) {
            FileTransferService.shares.release(ticket.id)
            if (!previous.busy) FileTransferService.state.compareAndSet(starting, previous)
            selection = selection.copy(review=true,issue="未能开始发送，请重试")
            return
        }
        val notifications=getSystemService(NotificationManager::class.java)
        if (external && notifications.areNotificationsEnabled() &&
            notifications.getNotificationChannel(SendingFileNotification.CHANNEL)?.importance!=NotificationManager.IMPORTANCE_NONE) {
            val note=if(previous.busy)"已排队 · ${selection.items.size} 个文件发往${deviceName()}" else "正在准备发送到${deviceName()}"
            Toast.makeText(this,note, Toast.LENGTH_SHORT).show()
            finish()
        } else showHome()
    }

    private fun showHome() {
        startActivity(Intent(this, MainActivity::class.java).putExtra("openFiles", true)
            .putExtra("filesPeer", target.peer).putExtra("openSent", true)
            .putExtra("selfCheckPair", !Bridge.paired(this))
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        receive(intent)
        sendIfReady()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putStringArrayList("selection", ArrayList(selection.items.map { it.toString() }))
        outState.putBoolean("submitted", submitted)
        outState.putBoolean("picking", picking)
        outState.putBoolean("review", selection.review)
        outState.putBoolean("external", external)
        outState.putString("targetPeer", target.peer)
        outState.putLong("shareGeneration", target.generation)
        outState.putString("note", selection.issue)
        super.onSaveInstanceState(outState)
    }

    override fun onResume() {
        super.onResume()
        resumed=true
        sendIfReady()
    }

    override fun onPause(){
        resumed=false
        super.onPause()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState?.containsKey("selection") != true) receive(intent) else {
            target = ShareTarget(savedInstanceState.getString("targetPeer", ""), savedInstanceState.getLong("shareGeneration"))
            val files = savedInstanceState.getStringArrayList("selection").orEmpty().map(Uri::parse)
            selection = if (files.isEmpty()) SharedSelection(issue = savedInstanceState.getString("note", ""))
                else SharedSelection.checked(files, savedInstanceState.getBoolean("review"))
            submitted = savedInstanceState.getBoolean("submitted")
            picking = savedInstanceState.getBoolean("picking")
            external = savedInstanceState.getBoolean("external")
        }
        if (submitted) { finish(); return }
        setContent {
            MoriTheme {
                val state by FileTransferService.state.collectAsState()
                val device by RememberedComputers.active.collectAsState()
                val reserved by FileTransferService.shares.waiting.collectAsState()
                // No work for progress ticks. A full slot leaves the displayed
                // batch intact until the previous handoff has been claimed.
                LaunchedEffect(selection,if(state.busy) FileTransferService.activeBatch else state.eventId,
                    device,reserved?.id) { sendIfReady() }
                val paired = Bridge.paired(this@FileTransferActivity)
                val shown = selection
                val destination = target
                val computers by RememberedComputers.rows.collectAsState()
                val files = shown.items
                val pending = files.isNotEmpty() && (shown.review || state.busy)
                val computer = computers.firstOrNull { it.id == destination.peer }?.name
                    ?.trim()?.takeIf { it.isNotEmpty() } ?: "当前电脑"
                LaunchedEffect(destination, pending) {
                    if (pending && computers.none { it.id == destination.peer }) {
                        withContext(Dispatchers.IO) {
                            runCatching {
                                synchronized(Bridge) {
                                    if (destination == activeTarget()) RememberedComputers.load(this@FileTransferActivity)
                                }
                            }
                        }
                    }
                }
                key(destination) {
                    SharedFilesView(shown,state,computer,paired,emptyList(),close={finish()},
                        proceed=proceed@{
                            if(shown!==selection||target!=destination||submitted)return@proceed
                            if(!paired)showHome()
                            else if(shown.review && files.isNotEmpty()){
                                selection=shown.copy(review=false,issue="")
                                sendIfReady()
                            }else pickFiles()
                        },omit={uri->
                            if(!submitted && shown===selection && target==destination)selection=shown.omit(uri)
                        },full=reserved!=null)
                }
            }
        }
    }
}

@Composable private fun sharedName(uri:Uri, index:Int):String {
    val resolver=LocalContext.current.contentResolver
    val signal=remember(uri){android.os.CancellationSignal()}
    DisposableEffect(signal){onDispose{signal.cancel()}}
    val value by produceState<String?>(null,uri,signal){
        value=withContext(Dispatchers.IO){
            runCatching {
                resolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME),null,null,null,signal)?.use {
                    if(it.moveToFirst())it.getString(0)?.take(256)?.replace('\n',' ')?.replace('\r',' ')?.trim()
                    else null
                }
            }.getOrNull()?.takeIf(String::isNotBlank)
        }
    }
    return value?:"文件 ${index+1}"
}

@Composable internal fun SharedFilesView(
    selection: SharedSelection, state: FileTransferState, device: String, paired: Boolean,
    names: List<String>, close: () -> Unit, proceed: () -> Unit,
    omit:((Uri)->Unit)?=null,full:Boolean=false
) {
    val files=selection.items
    val waiting=files.isNotEmpty() && state.busy && !selection.review
    val theme=MaterialTheme.colorScheme
    Surface(Modifier.fillMaxSize(),color=theme.background) {
        Column(Modifier.safeDrawingPadding()) {
            MoriHeader(if(waiting)"等待发送" else "发送文件",close)
            LazyColumn(modifier=Modifier.fillMaxWidth().weight(1f),
                contentPadding=PaddingValues(horizontal=20.dp,vertical=14.dp),
                verticalArrangement=Arrangement.spacedBy(6.dp)) {
                if (selection.issue.isNotEmpty()) item {Text(selection.issue,color=theme.error)}
                if(files.isNotEmpty()){
                    item {
                        Text(device,fontSize=20.sp,fontWeight=FontWeight.SemiBold,color=theme.onSurface)
                        Text(when{
                            waiting && full->"队列已满 · 离开此页将取消本次分享"
                            waiting->"上一批结束后自动发送 ${files.size} 个文件"
                            else->"已选择 ${files.size} 个文件"
                        },Modifier.padding(top=5.dp,bottom=8.dp),fontSize=14.sp,color=theme.onSurfaceVariant)
                    }
                    if(waiting) item {
                        if(state.awaitingReceipt||state.progress<=0)LinearProgressIndicator(Modifier.fillMaxWidth())
                        else LinearProgressIndicator(progress={state.progress.coerceIn(0,100)/100f},modifier=Modifier.fillMaxWidth())
                        Text(state.message,Modifier.padding(vertical=6.dp),fontSize=13.sp,color=theme.onSurfaceVariant)
                    }
                    if(waiting||selection.review)itemsIndexed(files,key={_,uri->uri}) { index,uri->
                        val name=names.getOrNull(index)?:sharedName(uri,index)
                        Row(Modifier.fillMaxWidth().heightIn(min=54.dp),verticalAlignment=Alignment.CenterVertically) {
                            FileMark(name,Modifier.size(28.dp,34.dp))
                            Box(Modifier.weight(1f).padding(horizontal=12.dp)){
                                FileNameText(name,14.sp,FontWeight.Medium,maxLines=2,lineHeight=19.sp,color=theme.onSurface)
                            }
                            if(selection.review&&files.size>1&&omit!=null){
                                MoriIconButton(onClick={omit(uri)},modifier=Modifier.size(48.dp)
                                    .semantics{contentDescription="从本次分享移除 $name"}){
                                    MoriGlyph("close",Modifier.size(16.dp),theme.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }else if(state.busy)item{Text(state.message,color=theme.onSurfaceVariant)}
            }
            if(!waiting&&(files.isEmpty()||selection.review||!paired)){
                val blocked=paired&&full&&selection.review&&files.isNotEmpty()
                Button(onClick=proceed,enabled=!blocked,
                    modifier=Modifier.fillMaxWidth().padding(horizontal=20.dp,vertical=14.dp).heightIn(min=48.dp)){
                    Text(when {
                        !paired->"去连接电脑"
                        blocked->"等待发送位置"
                        selection.review&&selection.issue.isNotEmpty()->"重试发送"
                        selection.review->if(state.busy)"加入发送队列" else "发送到电脑"
                        selection.issue.isNotEmpty()->"重新选择文件"
                        else->"选择文件"
                    })
                }
            }
        }
    }
}
