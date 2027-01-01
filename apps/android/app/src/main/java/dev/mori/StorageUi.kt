package dev.mori

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*

internal data class UsageSnapshot(val copies:Long,val received:Long,val previews:Long,val rebuildable:Long)

/** Fixed-size JNI batch, reused even when the inbox has several thousand files. */
internal class StorageTotals {
    private val data=LongArray(4+2048)
    private var used=4
    private fun flush(){
        if(used>4)check(MoriMaintenance.usage(data,used)==4)
        used=4
    }
    fun add(kind:Int,size:Long){
        if(used==data.size)flush()
        data[used++]=kind.toLong()
        data[used++]=size
    }
    fun result():UsageSnapshot{
        flush()
        return UsageSnapshot(data[0],data[1],data[2],data[3])
    }
}

@Composable internal fun StoragePanel(owner:HomeScope){
    val context=owner.context
    var usage by remember(owner){mutableStateOf<UsageSnapshot?>(null)}
    var reading by remember(owner){mutableStateOf(true)}
    var message by remember(owner){mutableStateOf("")}
    val scope=rememberCoroutineScope()
    suspend fun calculate(clear:Boolean){
        reading=true
        message=""
        try{
            val next=withContext(Dispatchers.IO){
                val task=currentCoroutineContext()
                check(owner.filesCurrent())
                if(clear)SentFiles.clearPreviews(context){task.isActive&&owner.filesCurrent()}
                val sizes=StorageTotals()
                SentFiles.measure(context,sizes){task.isActive&&owner.filesCurrent()}
                task.ensureActive()
                check(owner.filesCurrent())
                FileReceiveManager.load(context)
                for(f in FileReceiveManager.recent.value)if(!f.deleted)sizes.add(1,f.size)
                sizes.result()
            }
            if(owner.filesCurrent()){
                usage=next
                if(clear)message="可重建的预览缓存已清理，原件保留。"
            }
        }catch(e:CancellationException){throw e}
        catch(_:Exception){
            if(owner.filesCurrent())message=if(clear)"清理未完成，请刷新后重试。"else"未能读取存储大小，请重试。"
        }
        finally{reading=false}
    }
    LaunchedEffect(owner){calculate(false)}
    val sizes=usage
    if(sizes!=null){
        MoriGroup{
            StorageValue("发送副本",sizes.copies)
            MoriLine()
            StorageValue("收到的文件",sizes.received)
            MoriLine()
            StorageValue("预览缓存",sizes.previews)
        }
    }
    if(reading)LinearProgressIndicator(Modifier.fillMaxWidth())
    OutlinedButton(shape=androidx.compose.foundation.shape.RoundedCornerShape(13.dp),
        enabled=!reading&&sizes!=null&&sizes.rebuildable>0,
        onClick={scope.launch{calculate(true)}},modifier=Modifier.fillMaxWidth().heightIn(min=48.dp)){
        Text("清理预览缓存")
    }
    Text("仅清理可重新生成的缩略图预览，不删除原件。",fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
    TextButton(enabled=!reading,onClick={scope.launch{calculate(false)}}){Text("刷新")}
    if(message.isNotEmpty())Text(message,style=MaterialTheme.typography.bodyMedium)
}
@Composable private fun StorageValue(label:String,size:Long){
    Row(Modifier.fillMaxWidth().heightIn(min=58.dp),verticalAlignment=Alignment.CenterVertically){
        Text(label,Modifier.weight(1f))
        Text(fileSize(size),color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
