package dev.mori

import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONArray
import java.time.LocalDate

private val weekdays=listOf("一","二","三","四","五","六","日")
internal fun routinePeriod(days:JSONArray):String{
    val set=(0 until days.length()).map{days.getInt(it)}.toSortedSet()
    return when(set){
        (1..7).toSet()->"每天"
        (1..5).toSet()->"工作日"
        setOf(6,7)->"周末"
        else->"周"+set.joinToString("、"){weekdays[it-1]}
    }
}
private fun minuteText(n:Int)=if(n<0)"不提醒" else "%02d:%02d".format(n/60,n%60)
private fun TodoRow.schedule():String {
    val d=checkNotNull(obj("definition"))
    if(!d.getBoolean("enabled"))return "已停用"
    val time=d.getInt("minute")
    val period=routinePeriod(d.getJSONArray("days"))
    return if(time<0)period else "$period · ${minuteText(time)} 提醒"
}
private fun RoutineRow.summary(today:Boolean=true):String=buildList {
    if(plan.current==null)add("$effective 生效")
    add(rule.schedule())
    val prefix=if(today)"今天" else "当天"
    when {
        skipped -> add(prefix+"已跳过")
        done -> add(prefix+"已完成")
        plan.occurs -> add(prefix+"待办")
    }
    if(!plan.occurs || skipped || done) {
        plan.next?.takeUnless{plan.current==null&&it==effective}?.let{add("下次 $it")}
    }
}.joinToString(" · ")

@Composable private fun RoutineIcon(mark:Mark=Mark.Repeat,tint:Color=MaterialTheme.colorScheme.primary) {
    Box(Modifier.size(32.dp).background(tint.copy(alpha=.11f),RoundedCornerShape(9.dp)),
        contentAlignment=Alignment.Center){WorkspaceMark(mark,Modifier.size(17.dp),tint)}
}

@Composable private fun ChangeToggle(label:String,expanded:Boolean,click:()->Unit) {
    Row(Modifier.fillMaxWidth()
        .semantics { stateDescription=if(expanded)"已展开" else "已收起" }
        .clickable(role=Role.Button,onClick=click).heightIn(min=40.dp).padding(horizontal=12.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        WorkspaceMark(if(expanded)Mark.Up else Mark.Expand,Modifier.size(18.dp),MaterialTheme.colorScheme.onSurfaceVariant)
        Text(label,style=MaterialTheme.typography.bodySmall,fontWeight=FontWeight.Medium,
            color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun RoutineCard(item:RoutineRow, enabled:Boolean, edit:(TodoRow)->Unit) {
    val c=MaterialTheme.colorScheme
    val badge=when{
        !item.enabled->"已停用"
        item.done->"今日完成"
        item.skipped->"今日跳过"
        item.plan.current==null->"待生效"
        else->"生效中"
    }
    val tint=when{
        !item.enabled || item.plan.current==null->c.onSurfaceVariant
        item.done->if(c.surface.luminance()<.5f)Color(0xff22c55e) else Color(0xff1b743d)
        else->c.primary
    }
    val icon=when{!item.enabled->Mark.Pause;item.done->Mark.Enabled;else->Mark.Repeat}
    val upcoming=remember(item){item.future}
    var show by remember(item.id){mutableStateOf(false)}
    Surface(modifier=Modifier.fillMaxWidth(),color=c.background,shape=RoundedCornerShape(12.dp),
        border=BorderStroke(1.dp,c.outlineVariant.copy(alpha=if(item.enabled).85f else .55f))) {
        Column {
            Row(Modifier.fillMaxWidth().clickable(enabled=enabled,role=Role.Button,onClickLabel="编辑"){
                edit(item.rule)
            }.padding(start=12.dp,end=10.dp,top=11.dp,bottom=11.dp),
                verticalAlignment=Alignment.CenterVertically) {
                RoutineIcon(icon,tint)
                Spacer(Modifier.width(11.dp))
                Column(Modifier.weight(1f),verticalArrangement=Arrangement.spacedBy(3.dp)) {
                    Row(verticalAlignment=Alignment.CenterVertically) {
                        Text(TodoMarkup.plain(item.text),Modifier.weight(1f),maxLines=2,
                            overflow=TextOverflow.Ellipsis,style=MaterialTheme.typography.titleSmall,
                            color=if(item.enabled)c.onSurface else c.onSurfaceVariant)
                        Spacer(Modifier.width(8.dp))
                        Text(badge,Modifier.background(tint.copy(alpha=.10f),RoundedCornerShape(99.dp))
                            .padding(horizontal=7.dp,vertical=2.dp),style=MaterialTheme.typography.labelSmall,
                            fontWeight=FontWeight.Medium,color=tint)
                    }
                    Text(item.summary(),style=MaterialTheme.typography.bodySmall,color=c.onSurfaceVariant)
                }
                MoriGlyph("next",Modifier.padding(start=4.dp).size(19.dp),c.onSurfaceVariant)
            }
            if(upcoming.isNotEmpty()){
                HorizontalDivider(Modifier.padding(horizontal=12.dp),.75.dp,c.outlineVariant)
                ChangeToggle("后续调整（${upcoming.size}）",show){show=!show}
                androidx.compose.animation.AnimatedVisibility(
                    visible=show,enter=expandVertically(tween(200)),exit=shrinkVertically(tween(200))
                ){
                    LazyColumn(Modifier.fillMaxWidth().heightIn(max=288.dp).background(c.surface)) {
                        items(upcoming,key={it.id}){row->
                            Row(Modifier.fillMaxWidth().clickable(enabled=enabled,role=Role.Button,
                                onClickLabel="编辑后续调整"){edit(row)}
                                .padding(start=32.dp,end=12.dp,top=8.dp,bottom=8.dp),
                                verticalAlignment=Alignment.CenterVertically){
                                Column(Modifier.weight(1f)){
                                    Text(row.obj("definition")!!.getString("content"),maxLines=2,overflow=TextOverflow.Ellipsis)
                                    Text(row.text("day")+" 生效 · "+row.schedule(),color=c.onSurfaceVariant,style=MaterialTheme.typography.bodySmall)
                                }
                                WorkspaceMark(Mark.Edit,Modifier.size(16.dp),c.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable internal fun RoutineDialog(
    rows:List<RoutineRow>?,busy:Boolean,error:String,close:()->Unit,edit:(RoutineDraft)->Unit
){
    RoutineSurface(busy,close){
        ErrorLine(error)
        RoutineList(rows,busy,close,edit)
    }
}

@Composable private fun RoutineSurface(busy:Boolean,close:()->Unit,body:@Composable ColumnScope.()->Unit){
    val colors=MaterialTheme.colorScheme
    Dialog(onDismissRequest={if(!busy)close()},properties=DialogProperties(usePlatformDefaultWidth=false,decorFitsSystemWindows=false)){
        Surface(Modifier.safeDrawingPadding().imePadding().padding(horizontal=14.dp,vertical=20.dp).widthIn(max=540.dp)
            .heightIn(max=540.dp).fillMaxWidth().panelArrival(),
            color=colors.surface,shape=RoundedCornerShape(16.dp),border=BorderStroke(.8.dp,colors.outlineVariant)){
            Column(Modifier.fillMaxWidth(),content=body)
        }
    }
}

@Composable private fun RoutineList(rows:List<RoutineRow>?,busy:Boolean,close:()->Unit,edit:(RoutineDraft)->Unit) {
    val c=MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().padding(start=18.dp,top=12.dp,end=8.dp,bottom=10.dp),
        verticalAlignment=Alignment.CenterVertically){
        RoutineIcon()
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)){
            Text("固定待办",style=MaterialTheme.typography.titleLarge)
            if(!rows.isNullOrEmpty()) Text("${rows.count{it.enabled}} 项生效 · 共 ${rows.size} 项",
                style=MaterialTheme.typography.labelSmall,fontWeight=FontWeight.Normal,color=c.onSurfaceVariant)
        }
        Button(onClick={edit(RoutineDraft(null,LocalDate.now()))},enabled=!busy,
            shape=RoundedCornerShape(9.dp),colors=ButtonDefaults.buttonColors(
                containerColor=c.primaryContainer,contentColor=c.onPrimaryContainer),
            contentPadding=PaddingValues(horizontal=12.dp,vertical=6.dp)){
            WorkspaceMark(Mark.Add,Modifier.size(17.dp))
            Spacer(Modifier.width(8.dp))
            Text("新建")
        }
        MoriToolbarButton("关闭",onClick=close,enabled=!busy){MoriGlyph("close",Modifier.size(19.dp))}
    }
    HorizontalDivider(thickness=1.dp,color=c.outlineVariant.copy(alpha=.75f))
    if(rows.isNullOrEmpty()){
        if (rows != null) Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())
            .padding(horizontal=16.dp,vertical=44.dp),horizontalAlignment=Alignment.CenterHorizontally){
            Surface(color=c.background,shape=CircleShape,border=BorderStroke(1.dp,c.outlineVariant)){
                WorkspaceMark(Mark.Repeat,Modifier.padding(12.dp).size(20.dp),c.onSurfaceVariant)
            }
            Spacer(Modifier.height(10.dp))
            Text("暂无固定待办",fontSize=14.sp,fontWeight=FontWeight.SemiBold)
            Spacer(Modifier.height(4.dp))
            Text("添加每周重复的例行事项，到期会自动出现在当天待办中",fontSize=13.sp,
                color=c.onSurfaceVariant,textAlign=androidx.compose.ui.text.style.TextAlign.Center)
        }
        return
    }
    LazyColumn(Modifier.fillMaxWidth(),contentPadding=PaddingValues(start=16.dp,end=16.dp,top=12.dp,bottom=10.dp),
        verticalArrangement=Arrangement.spacedBy(8.dp)){
        items(rows,key={it.id}){ row->
            Box(listPlacement()){ RoutineCard(row,!busy){edit(RoutineDraft.edit(row,it))} }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun Routines(owner:HomeScope,day:LocalDate,entry:String,close:()->Unit){
    var rows by remember{mutableStateOf<List<RoutineRow>?>(null)}
    val selected=entry
    val reference=remember(entry,day){if(entry.isEmpty())LocalDate.now() else day}
    var draft by remember{mutableStateOf<RoutineDraft?>(null)}
    var busy by remember{mutableStateOf(false)}
    var error by remember{mutableStateOf("")}
    val scope=rememberCoroutineScope()
    LaunchedEffect(reference,owner){
        attempt({error=it}){
            val store=owner.guarded{Todos.get(owner.context,owner.peer)}
            store.changes.collectLatest {
                val next=withContext(Dispatchers.IO){store.routineRows(reference)}
                if(owner.current())rows=next
            }
        }
    }
    fun write(command:(TodoStore)->Unit){
        if(busy)return
        busy=true
        error=""
        scope.launch{
            try{
                owner.guarded{command(Todos.get(owner.context,owner.peer))}
                if(owner.current())close()
            }catch(e:CancellationException){throw e}
            catch(_:Exception){error="保存未完成，请检查安排是否已在其他设备上修改。"}
            finally{busy=false}
        }
    }
    val edit=draft
    if(edit!=null){
        RoutineEditor(edit,busy,error,
            update={draft=it.copy(change=taskId());error=""},
            save={write{TodoRoutines.save(it,edit.request())}},
            cancel={draft=null;error=""})
        return
    }
    if(selected.isEmpty()){
        RoutineDialog(rows,busy,error,close){draft=it}
        return
    }
    RoutineSurface(busy,close){
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal=16.dp,vertical=10.dp)){
            ErrorLine(error)
            val item=rows?.find{it.id==selected}
            if(item!=null){
                // Do not replace an in-flight note with a newer remote value.
                val opened=remember(item.id){item}
                var note by remember(item.id){mutableStateOf(opened.note)}
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                    Text(TodoMarkup.plain(item.text),Modifier.weight(1f),fontWeight=FontWeight.SemiBold,maxLines=2,overflow=TextOverflow.Ellipsis)
                    TextButton(enabled=!busy&&note==opened.note,onClick={draft=RoutineDraft.edit(item)}){Text("编辑规则")}
                }
                Text(item.summary(day==LocalDate.now()),color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=13.sp)
                if(item.plan.occurs){
                    OutlinedTextField(note,{if(it.length<=8448)note=it},enabled=!busy,label={Text(day.toString()+" 备注")},shape=RoundedCornerShape(12.dp),colors=workspaceFieldColors(),
                        modifier=Modifier.fillMaxWidth().padding(top=8.dp),maxLines=5)
                    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                        TextButton(enabled=!busy&&note==opened.note,onClick={
                            write{item.setSkipped(it,!item.skipped)}
                        }){Text(if(item.skipped)"恢复当天"else"跳过当天")}
                        Spacer(Modifier.weight(1f))
                        Button(enabled=!busy&&note!=opened.note,onClick={
                            write{opened.saveNote(it,note)}
                        }){Text("保存备注")}
                    }
                }
            }else if(rows!=null)Text("固定待办已移除。",Modifier.padding(vertical=14.dp))
        }
    }
}

@Composable private fun RoutineSettings(
    draft:RoutineDraft, enabled:Boolean, update:(RoutineDraft)->Unit, open:(String)->Unit
){
    val colors=MaterialTheme.colorScheme
    val accent=colors.primary
    val muted=colors.onSurfaceVariant
    Surface(shape=RoundedCornerShape(12.dp),border=BorderStroke(.75.dp,colors.outlineVariant),
        color=colors.background,modifier=Modifier.fillMaxWidth()){
        Column {
            Row(Modifier.fillMaxWidth().clickable(enabled=enabled,role=Role.Button){open("day")}
                .padding(horizontal=14.dp,vertical=10.dp),verticalAlignment=Alignment.CenterVertically,
                horizontalArrangement=Arrangement.spacedBy(10.dp)){
                WorkspaceMark(Mark.Calendar,Modifier.size(18.dp),muted)
                Text("生效日期",Modifier.weight(1f),fontWeight=FontWeight.Medium)
                Text(draft.day.toString(),Modifier.background(colors.surface,RoundedCornerShape(7.dp))
                    .border(.75.dp,colors.outlineVariant,RoundedCornerShape(7.dp)).padding(horizontal=9.dp,vertical=4.dp),
                    style=MaterialTheme.typography.bodySmall,fontWeight=FontWeight.Medium)
            }
            HorizontalDivider(Modifier.padding(horizontal=14.dp),.75.dp,colors.outlineVariant)
            val timed=draft.minute>=0
            fun toggle(on:Boolean){
                if(on) open("time") else update(draft.copy(minute=-1))
            }
            Row(Modifier.fillMaxWidth().clickable(enabled=enabled){toggle(!timed)}
                .padding(horizontal=14.dp,vertical=6.dp),verticalAlignment=Alignment.CenterVertically){
                WorkspaceMark(Mark.Reminder,Modifier.size(18.dp),if(timed)accent else muted)
                Column(Modifier.weight(1f).padding(start=10.dp)){
                    Text("定时提醒",fontWeight=FontWeight.Medium)
                    Text(if(timed)"在所选日期的 ${minuteText(draft.minute)} 提醒" else "仅在当天列表显示",
                        fontSize=12.sp,color=muted)
                }
                if(timed) TextButton(enabled=enabled,onClick={open("time")},shape=RoundedCornerShape(7.dp),
                    colors=ButtonDefaults.textButtonColors(containerColor=colors.secondaryContainer),
                    contentPadding=PaddingValues(horizontal=8.dp)){
                    Text(minuteText(draft.minute),fontSize=13.sp)
                }
                Spacer(Modifier.width(6.dp))
                MoriSwitch(timed,::toggle,enabled=enabled,label="定时提醒")
            }
            if(draft.source!=null){
                HorizontalDivider(Modifier.padding(horizontal=14.dp),.75.dp,colors.outlineVariant)
                Row(Modifier.fillMaxWidth().clickable(enabled=enabled){update(draft.copy(enabled=!draft.enabled))}
                    .padding(horizontal=14.dp,vertical=4.dp),verticalAlignment=Alignment.CenterVertically){
                    WorkspaceMark(if(draft.enabled)Mark.Enabled else Mark.Pause,Modifier.size(18.dp),if(draft.enabled)accent else muted)
                    Text("启用固定待办",Modifier.weight(1f).padding(start=10.dp),fontWeight=FontWeight.Medium)
                    MoriSwitch(draft.enabled,{update(draft.copy(enabled=it))},enabled=enabled,label="启用固定待办")
                }
            }
        }
    }
}

@Composable private fun RoutineAdjustments(draft:RoutineDraft,later:List<TodoRow>,available:Dp){
    val c=MaterialTheme.colorScheme
    if(later.isNotEmpty()){
        var open by remember(draft.day){mutableStateOf(false)}
        Surface(Modifier.padding(top=10.dp),shape=RoundedCornerShape(10.dp),color=c.background,
            border=BorderStroke(.75.dp,c.outlineVariant)){
            Column {
                ChangeToggle("查看将被覆盖的 ${later.size} 项调整",open){open=!open}
                androidx.compose.animation.AnimatedVisibility(visible=open,enter=expandVertically(tween(200)),
                    exit=shrinkVertically(tween(200))){
                    LazyColumn(Modifier.fillMaxWidth().heightIn(max=available)){
                        items(later,key={it.id}){rule->
                            Column(Modifier.padding(horizontal=14.dp,vertical=8.dp)){
                                Text(rule.text("day")+" 起 · "+rule.schedule(),style=MaterialTheme.typography.bodySmall,fontWeight=FontWeight.Medium)
                                Text(rule.obj("definition")!!.getString("content"),maxLines=2,overflow=TextOverflow.Ellipsis,fontSize=12.sp,color=c.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        }
    }
}
@Composable private fun RoutineImpact(draft:RoutineDraft,count:Int,compact:Boolean){
    val c=MaterialTheme.colorScheme
    val message=when {
        draft.source==null->"从 ${draft.day} 起安排，每个日期独立处理。"
        else->{
            val action=if(draft.enabled)"更新" else "停用"
            val scope=if(draft.day<LocalDate.now())"历史及后续安排" else "安排"
            "从 ${draft.day} 起${action}${scope}，更早记录保留。"
        }
    }
    val notice=when{
        count==0->message
        compact->"将覆盖 $count 项已安排的后续调整。"
        else->message+"\n将覆盖 $count 项已安排的后续调整。"
    }
    Text(notice,Modifier.fillMaxWidth().background(c.background,RoundedCornerShape(8.dp))
        .padding(horizontal=10.dp,vertical=8.dp),style=MaterialTheme.typography.bodySmall,color=c.onSurfaceVariant)
}

@Composable internal fun RoutineEditor(
    draft:RoutineDraft,busy:Boolean,error:String,update:(RoutineDraft)->Unit,save:()->Unit,cancel:()->Unit
){
    var picker by remember{mutableStateOf("")}
    val later=remember(draft.source,draft.day){
        val date=draft.day.toString()
        draft.source?.plan?.changes.orEmpty().dropWhile{it.text("day")<=date}
    }
    Dialog(onDismissRequest={if(!busy)cancel()},properties=DialogProperties(
        usePlatformDefaultWidth=false,decorFitsSystemWindows=false,dismissOnClickOutside=false)){
        val palette=MaterialTheme.colorScheme
        BoxWithConstraints(Modifier.safeDrawingPadding().imePadding().padding(16.dp).widthIn(max=496.dp).fillMaxWidth().panelArrival()){
            val compact=maxHeight<420.dp || LocalDensity.current.fontScale>1.3f
            val pin=maxHeight>300.dp && LocalDensity.current.fontScale<=1.6f
            val available=(maxHeight*0.2f).coerceIn(105.dp,174.dp)
            Surface(Modifier.fillMaxWidth(),
                shape=RoundedCornerShape(16.dp),color=palette.surface,border=BorderStroke(.8.dp,palette.outlineVariant)){
                Column(Modifier.padding(16.dp),verticalArrangement=Arrangement.spacedBy(8.dp)){
                    Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(10.dp)){
                        RoutineIcon()
                        Text(if(draft.source==null)"新建固定待办"else"编辑固定待办",style=MaterialTheme.typography.titleLarge)
                    }
                    Column(Modifier.weight(1f,false).verticalScroll(rememberScrollState())){
                        OutlinedTextField(draft.text,{if(it.length<=8448)update(draft.copy(text=it))},modifier=Modifier.fillMaxWidth(),
                            label={Text("待办内容")},placeholder={Text("要固定做什么？")},minLines=2,maxLines=5,enabled=!busy,
                            shape=RoundedCornerShape(10.dp),textStyle=MaterialTheme.typography.bodyLarge,colors=workspaceFieldColors())
                        val colors=MaterialTheme.colorScheme
                        Row(Modifier.fillMaxWidth().padding(top=12.dp,bottom=8.dp),
                            verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.SpaceBetween){
                            Text("每周重复",fontSize=15.sp,fontWeight=FontWeight.SemiBold)
                            Row(Modifier.weight(1f,false).horizontalScroll(rememberScrollState()),horizontalArrangement=Arrangement.spacedBy(4.dp)){
                                for((name,days)in listOf("工作日" to 1..5,"周末" to 6..7,"每天" to 1..7)){
                                    val active=draft.weekdays==days.toSet()
                                    Surface(onClick={update(draft.copy(weekdays=days.toSet()))},enabled=!busy,
                                        color=if(active)colors.secondaryContainer else colors.surface,shape=CircleShape,
                                        border=BorderStroke(1.dp,if(active)colors.primaryContainer.copy(alpha=.34f) else colors.outlineVariant)){
                                        Text(name,Modifier.padding(horizontal=9.dp,vertical=4.dp),maxLines=1,fontSize=12.sp,
                                            color=if(active)colors.primary else colors.onSurfaceVariant,
                                            fontWeight=if(active)FontWeight.SemiBold else FontWeight.Medium)
                                    }
                                }
                            }
                        }
                        Row(Modifier.fillMaxWidth().padding(bottom=14.dp),horizontalArrangement=Arrangement.spacedBy(6.dp)){
                            weekdays.forEachIndexed{i,label->
                                val d=i+1
                                val on=d in draft.weekdays
                                Surface(selected=on,onClick={update(draft.copy(weekdays=if(on)draft.weekdays-d else draft.weekdays+d))},
                                    enabled=!busy,modifier=Modifier.weight(1f).heightIn(min=36.dp),shape=RoundedCornerShape(9.dp),
                                    border=BorderStroke(1.dp,if(on)colors.primaryContainer else colors.outlineVariant),
                                    color=if(on)colors.primaryContainer else colors.background){
                                    Box(contentAlignment=Alignment.Center){
                                        Text(label,fontSize=13.sp,fontWeight=if(on)FontWeight.SemiBold else FontWeight.Medium,color=if(on)colors.onPrimaryContainer else colors.onSurface)
                                    }
                                }
                            }
                        }
                        RoutineSettings(draft,!busy,update){picker=it}
                        RoutineAdjustments(draft,later,available)
                        if(!pin) RoutineImpact(draft,later.size,compact)
                    }
                    if(pin) RoutineImpact(draft,later.size,compact)
                    ErrorLine(error)
                    Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.End){
                        TextButton(enabled=!busy,onClick=cancel){Text("取消")}
                        Button(enabled=!busy&&draft.text.isNotBlank()&&draft.weekdays.isNotEmpty(),onClick=save,
                            colors=ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.primaryContainer,
                                contentColor=MaterialTheme.colorScheme.onPrimaryContainer),shape=RoundedCornerShape(10.dp)){Text(if(busy)"正在保存…"else"保存")}
                    }
                }
            }
        }
    }
    if(picker.isNotEmpty())key(picker){
        TaskSchedulePicker(picker=="day",draft.day,draft.minute.takeIf{it>=0}?:540,
            close={picker=""},dateTitle="选择生效日期"){ date,time ->
            if(!busy) update(if(time==null)draft.copy(day=date) else draft.copy(minute=time))
            picker=""
        }
    }
}
