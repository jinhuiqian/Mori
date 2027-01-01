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
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.provider.Settings

@Composable internal fun DiagnosticsPanel(owner:HomeScope,connect:()->Unit) {
    val c=LocalContext.current
    val active by SelfCheck.state.collectAsState()
    var ticket by remember(owner){mutableLongStateOf(0L)}
    var feedback by remember(owner){mutableStateOf("")}
    val current=SelfCheck.currentRun()
    val result=if(ticket>0&&ticket==current)active else CheckResult()
    val flags=(if(owner.active)1 else 0) or (if(result.running)2 else 0) or
        (if(result.awaiting)4 else 0) or (if(result.passed)8 else 0) or
        (if(result.action==CheckAction.PAIR)16 else 0) or (if(result.action==CheckAction.WIFI)32 else 0) or
        (if(result.cancelled)64 else 0)
    val plan=MoriMaintenance.diagnostics(flags,ticket,current)
    DisposableEffect(owner){onDispose{if(ticket!=0L)SelfCheck.stopRun(ticket)}}
    Text("检测局域网发现、配对状态与模拟通知送达。",color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=14.sp)
    MoriGroup{
        result.rows.forEachIndexed{i,row->
            if(i!=0)MoriLine()
            Column(Modifier.fillMaxWidth().padding(vertical=12.dp)){
                Row(verticalAlignment=Alignment.CenterVertically){
                    Text(row.step.label,Modifier.weight(1f),fontWeight=FontWeight.Medium)
                    val color=when(row.mark){
                        CheckMark.PASS->MaterialTheme.colorScheme.primary
                        CheckMark.FAIL->MaterialTheme.colorScheme.error
                        else->MaterialTheme.colorScheme.onSurfaceVariant
                    }
                    Text(row.mark.label,fontSize=13.sp,color=color)
                }
                if(row.detail.isNotBlank())Text(row.detail,fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
                if(row.mark==CheckMark.RUNNING)LinearProgressIndicator(Modifier.fillMaxWidth().padding(top=9.dp))
            }
        }
    }
    if(plan and 2!=0)OutlinedButton(modifier=Modifier.fillMaxWidth(),onClick={
        SelfCheck.stopRun(ticket)
        ticket=SelfCheck.currentRun()
    }){Text("取消自检")}
    if(plan and 4!=0){
        Text("请根据电脑上实际看到的结果确认。")
        Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(10.dp)){
            OutlinedButton(modifier=Modifier.weight(1f),onClick={
                if(owner.filesCurrent())SelfCheck.confirmRun(ticket,false)
            }){Text("没看到")}
            Button(modifier=Modifier.weight(1f),onClick={
                if(owner.filesCurrent())SelfCheck.confirmRun(ticket,true)
            }){Text("看到了")}
        }
    }
    if(plan and 16!=0)Text("自检通过，已由你确认电脑弹窗可见。",color=MaterialTheme.colorScheme.primary)
    if(plan and 128!=0)Text("自检已取消，未完成的步骤不会记为通过。")
    if(plan and 32!=0)OutlinedButton(onClick=connect,modifier=Modifier.fillMaxWidth()){Text("去连接设备")}
    if(plan and 64!=0)OutlinedButton(onClick={
        if(runCatching{c.startActivity(Intent(Settings.ACTION_WIFI_SETTINGS))}.isFailure)feedback="请打开系统 Wi-Fi 设置。"
    },modifier=Modifier.fillMaxWidth()){Text("打开 Wi-Fi 设置")}
    if(plan and 1!=0){
        val start={
            if(owner.filesCurrent()){
                feedback=""
                ticket=SelfCheck.start(c){owner.present(HomePage.Diagnostics)}
            }
        }
        if(result.awaiting)TextButton(onClick=start){Text("没注意，再测一次")}
        else Button(onClick=start,modifier=Modifier.fillMaxWidth().heightIn(min=48.dp)){
            Text(if(ticket==0L)"开始自检"else"重新自检")
        }
    }
    if(plan and 8!=0)TextButton(onClick={
        if(owner.filesCurrent()&&ticket==SelfCheck.currentRun()){
            val report=SelfCheck.report(c)
            if(owner.filesCurrent()&&ticket==SelfCheck.currentRun())runCatching{
                val data=ClipData.newPlainText("Mori 自检",report)
                data.description.extras=android.os.PersistableBundle().apply {
                    putBoolean("android.content.extra.IS_SENSITIVE",true)
                }
                c.getSystemService(ClipboardManager::class.java).setPrimaryClip(data)
            }.onSuccess{feedback="自检结果已复制"}.onFailure{feedback="复制失败，请重试。"}
        }
    }){Text("复制自检结果")}
    if(feedback.isNotEmpty())Text(feedback,fontSize=13.sp)
    Text("仅验证当前局域网连接与弹窗可达，不影响现有配对。",color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=13.sp)
}

@Composable internal fun UpdatesPanel(owner:HomeScope,requests:WorkspaceRequests){
    val c=LocalContext.current
    if(!remember(c){UpdateManager.usesPrivateChannel(c)}){
        PublicUpdatesPanel()
        return
    }
    val state by UpdateManager.state.collectAsState()
    val installed=remember{UpdateManager.installed(c)}
    val version=remember{UpdateManager.version(c)}
    val release=state.available?.takeIf{it.versionCode>installed}
    val busy=state.downloading||requests.busy
    val notice=requests.notice(HomePage.Updates)
    MoriGroup{
        Row(Modifier.fillMaxWidth().padding(vertical=16.dp),verticalAlignment=Alignment.CenterVertically){
            Column(Modifier.weight(1f)){
                Text("Mori",fontWeight=FontWeight.SemiBold,fontSize=18.sp)
                Text("当前版本 v$version",color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=13.sp)
            }
            if(release!=null)Text(if(state.ready)"待安装"else"可更新",color=MaterialTheme.colorScheme.primary)
        }
        if(release!=null){
            MoriLine()
            Row(Modifier.fillMaxWidth().padding(vertical=14.dp)){
                Text(if(release.versionName==version)"v$version 有修订版" else "新版本 v${release.versionName}",Modifier.weight(1f))
                Text(fileSize(release.sizeBytes),color=MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        if(busy){
            if(state.downloading)LinearProgressIndicator(progress={state.progress.coerceIn(0,100)/100f},modifier=Modifier.fillMaxWidth())
            else LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        val status=notice.ifEmpty{state.status}
        if(status.isNotEmpty())Text(status+if(state.downloading)" · "+state.progress+"%"else"",
            Modifier.padding(vertical=12.dp),fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if(release!=null)Button(modifier=Modifier.fillMaxWidth().heightIn(min=48.dp),enabled=!busy,
        onClick={requests.update(owner,release.sha256)}){Text(if(state.ready)"继续安装"else"下载并安装")}
    OutlinedButton(enabled=!busy,modifier=Modifier.fillMaxWidth().heightIn(min=48.dp),
        onClick={requests.checkUpdates(owner)}){Text("检查更新")}
    Text("从配对电脑获取同一签名的更新包。请勿卸载后重装。",fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
}
