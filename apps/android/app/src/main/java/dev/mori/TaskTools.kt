package dev.mori

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import java.time.LocalDate

private enum class TaskPanel { Menu,Labels,Reminders,Permissions }
private data class AlertRow(val id:String,val key:String,val title:String,val checklist:Boolean,val day:String,val time:String)

@Composable
internal fun TaskTools(owner:HomeScope,home:HomeState,enabled:Boolean,openRoutines:()->Unit,showTask:(String,LocalDate)->Unit){
    var panel by remember(owner){mutableStateOf<TaskPanel?>(null)}
    var due by remember(owner){mutableStateOf<List<AlertRow>?>(null)}
    var failed by remember(owner){mutableStateOf(false)}
    LaunchedEffect(owner,home.reminderInbox,enabled) {
        if(home.reminderInbox==owner.generation && enabled && owner.present(HomePage.Todo)){
            panel=TaskPanel.Reminders
            home.reminderInbox=null
        }
    }
    val colors=MaterialTheme.colorScheme
    val showing=panel==TaskPanel.Menu||panel==TaskPanel.Reminders
    if(showing){
        LaunchedEffect(owner){
            failed=false
            attempt({failed=true;due=emptyList()}){
                val store=owner.guarded{Todos.get(owner.context,owner.peer)}
                // Store commits and alarm broadcasts both advance this signal.
                // Attachment progress should not rebuild the reminders dialog.
                TodoReminders.changes.collectLatest{
                    val items=withContext(Dispatchers.Default){
                        val now=System.currentTimeMillis()
                        val zone=java.time.ZoneId.systemDefault()
                        val today=java.time.Instant.ofEpochMilli(now).atZone(zone).toLocalDate()
                        store.activeReminders(now).asReversed().map{row->
                            AlertRow(row.getString("id"),TodoReminders.key(row),row.getString("title"),
                                row.optBoolean("checklist"),row.optString("day").ifEmpty { row.getString("occurrenceDay") },
                                reminderWhen(row,today,zone))
                        }
                    }
                    if(owner.current())due=items
                }
            }
        }
    }
    Box{
        WorkspaceAction(Mark.More,"更多待办选项",enabled){due=null;panel=TaskPanel.Menu}
        DropdownMenu(expanded=panel==TaskPanel.Menu,onDismissRequest={panel=null},
            modifier=Modifier.widthIn(min=166.dp),offset=DpOffset(0.dp,(-44).dp),
            containerColor=colors.surface,shape=RoundedCornerShape(12.dp),
            border=BorderStroke(.7.dp,colors.outlineVariant),shadowElevation=5.dp){
            DropdownMenuItem(text={Text("管理固定待办")},leadingIcon={
                WorkspaceSymbolImage(WorkspaceSymbol.Repeating,Modifier.size(18.dp),colors.onSurfaceVariant)
            },onClick={panel=null;openRoutines()})
            DropdownMenuItem(text={Text("管理标签")},leadingIcon={
                WorkspaceMark(Mark.Label,Modifier.size(18.dp),colors.onSurfaceVariant)
            },onClick={panel=TaskPanel.Labels})
            if(!due.isNullOrEmpty())DropdownMenuItem(text={Text("待处理提醒")},leadingIcon={
                WorkspaceSymbolImage(WorkspaceSymbol.Alarm,Modifier.size(18.dp),colors.onSurfaceVariant)
            },onClick={panel=TaskPanel.Reminders})
            DropdownMenuItem(text={Text("提醒权限")},leadingIcon={
                WorkspaceSymbolImage(WorkspaceSymbol.Notification,Modifier.size(18.dp),colors.onSurfaceVariant)
            },onClick={panel=TaskPanel.Permissions})
        }
    }
    when(panel){
        TaskPanel.Labels->LabelManager(owner){panel=null}
        TaskPanel.Reminders->ActiveReminders(owner,due,failed,{due=null;panel=null},showTask)
        TaskPanel.Permissions->ReminderPermissions(owner){panel=null}
        else->Unit
    }
}

@Composable
private fun ActiveReminders(owner:HomeScope,rows:List<AlertRow>?,failed:Boolean,close:()->Unit,showTask:(String,LocalDate)->Unit){
    val colors=MaterialTheme.colorScheme
    val scope=rememberCoroutineScope()
    var writing by remember{mutableStateOf(false)}
    var error by remember{mutableStateOf("")}
    fun act(row:AlertRow,action:String){
        if(writing||!owner.current()||!owner.present(HomePage.Todo))return
        error=""
        writing=true
        scope.launch{
            try{
                val ok=owner.guarded{
                    if(action=="view")TodoReminders.active(owner.context,owner.peer,row.key)!=null
                    else TodoReminders.action(owner.context,owner.peer,row.key,action)
                }
                if(!ok){error="提醒已处理或时间已变化。";return@launch}
                if(owner.current()&&owner.present(HomePage.Todo)){
                    if(action=="view"){
                        close()
                        showTask(row.id,LocalDate.parse(row.day))
                    }else if(rows?.size==1)close()
                }
            }catch(e:CancellationException){throw e}
            catch(_:Exception){error="提醒已变化，请重新打开。"}
            finally{writing=false}
        }
    }
    val title=if(rows!=null&&rows.size>1)"待处理提醒 · "+rows.size else "待处理提醒"
    AlertDialog(onDismissRequest={if(!writing)close()},containerColor=colors.surface,
        shape=RoundedCornerShape(18.dp),title={Text(title,fontSize=18.sp,fontWeight=FontWeight.SemiBold)},
        text={Column{
            if(failed)Text("暂时无法读取提醒，请重新打开。",color=colors.error)
            else if(rows==null)LinearProgressIndicator(Modifier.fillMaxWidth())
            else if(rows.isEmpty())Text("提醒已处理。",color=colors.onSurfaceVariant)
            else LazyColumn(Modifier.fillMaxWidth().heightIn(max=420.dp)){
                items(rows,key={it.key}){row->
                    Row(Modifier.fillMaxWidth().clickable(enabled=!writing,role=Role.Button,
                        onClickLabel=if(row.checklist)"查看清单" else "查看待办"){act(row,"view")}
                        .heightIn(min=48.dp).padding(vertical=6.dp),verticalAlignment=Alignment.CenterVertically){
                        Column(Modifier.weight(1f).padding(end=12.dp)){
                            Text(row.time,fontSize=13.sp,lineHeight=18.sp,color=colors.onSurfaceVariant)
                            Text(row.title,fontSize=15.sp,lineHeight=22.sp,fontWeight=FontWeight.Medium,
                                maxLines=3,overflow=TextOverflow.Ellipsis,color=colors.onSurface)
                        }
                        WorkspaceMark(Mark.Previous,Modifier.size(18.dp).rotate(180f),colors.onSurfaceVariant)
                    }
                    FlowRow(Modifier.fillMaxWidth()){
                        if(!row.checklist)TextButton(enabled=!writing,onClick={act(row,"complete")}){Text("完成")}
                        TextButton(enabled=!writing,onClick={act(row,"snooze")}){Text("10 分钟后")}
                        TextButton(enabled=!writing,onClick={act(row,"dismiss")}){Text("忽略本次",color=colors.onSurfaceVariant)}
                    }
                    HorizontalDivider(color=colors.outlineVariant,thickness=.6.dp)
                }
            }
            ErrorLine(error)
        }},
        confirmButton={TextButton(enabled=!writing,onClick=close){Text("关闭")}})
}

@Composable
private fun ReminderPermissions(owner:HomeScope,close:()->Unit){
    val c=LocalContext.current
    val colors=MaterialTheme.colorScheme
    val manager=remember(c){c.getSystemService(NotificationManager::class.java)}
    val ask=rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()){granted->
        if(granted&&owner.current())TodoReminders.changed(c)
    }
    val notification=manager.areNotificationsEnabled()&&
        (manager.getNotificationChannel(TodoReminders.ALARM_CHANNEL)?.importance?:NotificationManager.IMPORTANCE_HIGH)>=NotificationManager.IMPORTANCE_HIGH
    val exact=Build.VERSION.SDK_INT<31||c.getSystemService(AlarmManager::class.java).canScheduleExactAlarms()
    val fullscreen=Build.VERSION.SDK_INT<34||manager.canUseFullScreenIntent()
    val pkg=Uri.fromParts("package",c.packageName,null)
    var error by remember{mutableStateOf("")}
    fun open(intent:Intent){
        if(!owner.current()||!owner.present(HomePage.Todo))return
        runCatching{c.startActivity(intent)}.onSuccess{close()}.onFailure{error="无法打开系统设置，请从手机设置中查看 Mori 的提醒权限。"}
    }
    fun notices(){
        if(!owner.current()||!owner.present(HomePage.Todo))return
        if(Build.VERSION.SDK_INT>=33&&c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){
            runCatching{ask.launch(Manifest.permission.POST_NOTIFICATIONS)}.onSuccess{close()}.onFailure{error="无法请求通知权限。"}
        }else if(manager.areNotificationsEnabled()&&manager.getNotificationChannel(TodoReminders.ALARM_CHANNEL)!=null){
            open(Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE,c.packageName)
                .putExtra(Settings.EXTRA_CHANNEL_ID,TodoReminders.ALARM_CHANNEL))
        }else open(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE,c.packageName))
    }
    @Composable fun option(title:String,granted:Boolean,canOpen:Boolean,onClick:()->Unit){
        Box(Modifier.fillMaxWidth().clickable(enabled=canOpen,role=Role.Button,onClick=onClick)
            .heightIn(min=54.dp).padding(horizontal=24.dp,vertical=11.dp),contentAlignment=Alignment.CenterStart){
            Text((if(granted)"已开启 · " else "")+title,fontSize=14.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    Dialog(onDismissRequest=close,properties=DialogProperties(usePlatformDefaultWidth=false)){
        Surface(modifier=Modifier.padding(24.dp).width(280.dp).panelArrival(),color=colors.surface,
            shape=RoundedCornerShape(20.dp)){
            Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom=11.dp)){
                Text("提醒权限",Modifier.padding(start=24.dp,top=21.dp,end=20.dp,bottom=10.dp),
                    fontWeight=FontWeight.SemiBold,fontSize=20.sp)
                option("准时提醒",exact,Build.VERSION.SDK_INT>=31){
                    if(Build.VERSION.SDK_INT>=31)open(Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM,pkg))
                }
                option("通知与声音",notification,true,::notices)
                option("锁屏弹窗",fullscreen,Build.VERSION.SDK_INT>=34){
                    if(Build.VERSION.SDK_INT>=34)open(Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT,pkg))
                }
                if(error.isNotEmpty())Box(Modifier.padding(horizontal=24.dp)){ErrorLine(error)}
            }
        }
    }
}
