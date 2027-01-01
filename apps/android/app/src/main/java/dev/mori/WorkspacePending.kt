package dev.mori

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject
import java.time.LocalDate

@OptIn(ExperimentalLayoutApi::class)
@Composable internal fun PendingTasks(owner:HomeScope,memory:HomeMemory,day:LocalDate,close:()->Unit,select:(Map<String,Any>)->Unit){
    val scope=rememberCoroutineScope()
    val filters=listOf("all","today","overdue","future")
    var group by remember{mutableIntStateOf(0)}
    var requestedPages by remember(day,group){mutableIntStateOf(1)}
    var retry by remember(day,group){mutableIntStateOf(0)}
    var failed by remember(day,group){mutableStateOf(false)}
    var error by remember{mutableStateOf("")}
    var rows by remember(day,group){mutableStateOf<List<Map<String,Any>>>(emptyList())}
    var assets by remember(day,group){mutableStateOf<Map<String,List<TaskAsset>>>(emptyMap())}
    var revision by remember(day,group){mutableLongStateOf(-1)}
    var more by remember(day,group){mutableStateOf(false)}
    var overdue by remember{mutableIntStateOf(0)}
    var due by remember{mutableIntStateOf(0)}
    var saving by remember{mutableStateOf(false)}
    var completing by remember(owner,day,group){mutableStateOf<String?>(null)}
    var loading by remember(day,group){mutableStateOf(true)}
    LaunchedEffect(owner,day,group,requestedPages,retry){
        failed=false
        loading=true
        attempt({failed=true;loading=false;completing=null}){
            val store=owner.guarded{Todos.get(owner.context,owner.peer)}
            store.changes.collectLatest{next->
                val requested=requestedPages
                val filter=filters[group]
                // A normal append reads only the next 60 rows. A sync or a
                // completion rebuilds the loaded prefix in one snapshot so
                // LazyColumn can retain the visible key throughout.
                val append=requested>1&&next==revision&&rows.size==(requested-1)*TodoPending.pageSize
                val from=if(append)rows.size else 0
                loading=true
                val page=withContext(Dispatchers.IO){
                    store.pendingPage(day,filter,from,if(append)1 else requested)
                }
                val data=page.data
                if(!owner.present(HomePage.Todo)||!owner.current()||filter!=filters[group]||
                    requested!=requestedPages||data["revision"]!=store.revision||
                    append&&data["revision"]!=revision)return@collectLatest
                @Suppress("UNCHECKED_CAST")
                val list=data["entries"] as List<Map<String,Any>>
                assets=if(append)assets+page.assets else page.assets
                rows=if(append)rows+list else list
                more=data["more"]==true&&list.isNotEmpty()
                overdue=data["overdue"] as? Int?:0
                due=data["dueToday"] as? Int?:0
                revision=data["revision"] as Long
                completing=null
                loading=false
            }
        }
    }
    BackHandler { if(!saving)close() }
    val colors=MaterialTheme.colorScheme
    val movable=remember(rows){rows.filter{it["group"]=="overdue"&&it["kind"]=="item"&&it["repeat"]=="once"}}
    fun arrange(row:Map<String,Any>){
        if(saving||loading||failed||memory.editor!=null)return
        val expected=revision
        saving=true
        scope.launch{
            try{
                attempt({error=it}){
                    val draft=owner.guarded{Todos.get(owner.context,owner.peer).pendingSchedule(row,expected)}
                    if(owner.present(HomePage.Todo)&&owner.current()&&memory.editor==null&&revision==expected){
                        error=""
                        memory.editor=draft
                        memory.taskTool=RowTool.Schedule
                    }
                }
            }finally{saving=false}
        }
    }
    fun reschedule(items:List<Map<String,Any>>){
        if(saving||loading||failed||items.isEmpty())return
        val expected=revision
        saving=true
        scope.launch{
            try{
                attempt({error=it}){
                    owner.guarded{
                        val store=Todos.get(owner.context,owner.peer)
                        synchronized(store){
                            check(store.revision==expected){"清单已变化，请重新选择。"}
                            store.update{working->
                                for(item in items){
                                    TodoActions.reschedule(working,item["id"] as String,
                                        LocalDate.now().toString(),item["scheduleKey"] as String)
                                }
                            }
                        }
                    }
                    error=""
                }
            }finally{saving=false}
        }
    }
    Surface(Modifier.fillMaxSize().padding(horizontal=20.dp,vertical=14.dp),
        shape=RoundedCornerShape(14.dp),color=colors.surface,
        border=BorderStroke(.75.dp,colors.outlineVariant)){
        Column(Modifier.fillMaxWidth()){
            Row(Modifier.fillMaxWidth().heightIn(min=51.dp).padding(horizontal=8.dp),
                verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(6.dp)){
                TextButton(enabled=!saving,onClick=close){
                    MoriGlyph("back",Modifier.size(15.dp),colors.primary)
                    Spacer(Modifier.width(6.dp))
                    Text("返回待办",fontSize=13.sp)
                }
                Text("未完成清单",fontWeight=FontWeight.SemiBold,fontSize=14.sp)
            }
            val tabs=listOf("全部",if(due>0)"今天 $due"else "今天",if(overdue>0)"逾期 $overdue"else "逾期","之后")
            Row(Modifier.padding(horizontal=12.dp,vertical=4.dp).horizontalScroll(rememberScrollState())
                .background(colors.background,RoundedCornerShape(10.dp))
                .border(.75.dp,colors.outlineVariant,RoundedCornerShape(10.dp)).padding(3.dp)){
                tabs.forEachIndexed{n,text->
                    Surface(onClick={if(n!=group){group=n;error=""}},enabled=!saving,
                        shape=RoundedCornerShape(7.dp),shadowElevation=if(n==group)1.dp else 0.dp,
                        color=if(group==n)colors.surface else androidx.compose.ui.graphics.Color.Transparent){
                        Text(text,fontSize=13.sp,modifier=Modifier.padding(horizontal=11.dp,vertical=7.dp),
                            fontWeight=if(group==n)FontWeight.SemiBold else FontWeight.Medium,
                            color=if(n==2&&overdue>0)colors.error else if(n==group)colors.onSurface else colors.onSurfaceVariant)
                    }
                }
            }
            if(movable.size>1){
                TextButton(onClick={reschedule(movable)},enabled=!saving&&!loading&&!failed,modifier=Modifier.padding(start=10.dp)){
                    Text("将这 ${movable.size} 项移至今天",fontSize=13.sp)
                }
            }
            if(failed)Row(Modifier.fillMaxWidth().padding(horizontal=16.dp),verticalAlignment=Alignment.CenterVertically){
                Text("无法更新未完成清单",Modifier.weight(1f),fontSize=13.sp,color=colors.error)
                TextButton(onClick={retry++}){Text("重试")}
            }else ErrorLine(error)
            if(rows.isEmpty()&&loading)ListProgress("正在读取未完成的待办",Modifier.weight(1f))
            else if(rows.isEmpty())EmptyLine(if(failed)"" else "这里没有未完成的待办",Modifier.weight(1f))
            else key(group){LazyColumn(Modifier.fillMaxWidth().weight(1f),contentPadding=PaddingValues(top=8.dp,bottom=20.dp)){
                itemsIndexed(rows,key={_,row->row["key"].toString()}){i,row->
                    Column(listPlacement(Modifier.fillMaxWidth())){
                        val label=when(row["group"]){"today"->"今天";"overdue"->"逾期";"future"->"之后";else->""}
                        if(group==0&&label.isNotEmpty()&&(i==0||rows[i-1]["group"]!=row["group"])){
                            Text(label,Modifier.padding(start=16.dp,top=10.dp,bottom=5.dp),fontSize=13.sp,
                                fontWeight=FontWeight.SemiBold,color=if(row["group"]=="overdue")colors.error else colors.onSurfaceVariant)
                        }
                        Row(Modifier.fillMaxWidth().clickable(enabled=!saving&&!failed,role=Role.Button){select(row)}.padding(horizontal=6.dp,vertical=7.dp),
                            verticalAlignment=Alignment.CenterVertically){
                            if(row["canToggle"]==true){
                                Checkbox(completing==row["key"],enabled=!saving&&!failed&&!loading,onCheckedChange={
                                    saving=true
                                    completing=row["key"].toString()
                                    val expected=revision
                                    scope.launch{
                                        try{attempt({error=it;completing=null}){
                                            owner.guarded{
                                                val store=Todos.get(owner.context,owner.peer)
                                                synchronized(store){
                                                    check(store.revision==expected)
                                                    store.update{TodoPending.complete(it,JSONObject(row))}
                                                }
                                            }
                                            error=""
                                        }}finally{saving=false}
                                    }
                                })
                            }else{
                                Box(Modifier.size(48.dp),contentAlignment=Alignment.Center){
                                    WorkspaceMark(Mark.Pending,Modifier.size(19.dp),colors.primary)
                                }
                            }
                            Column(Modifier.weight(1f).padding(end=4.dp)){
                                val title=row["text"].toString()
                                val files=assets[row["key"]].orEmpty()
                                val featured=imageTask(files,title)
                                if(!featured)Text(title,maxLines=3,overflow=TextOverflow.Ellipsis)
                                if(files.isNotEmpty())AttachmentChips(owner,memory.filesInTodo,files,
                                    enabled=!saving&&!failed,featured=featured)
                                val minute=row["minute"] as? Int?:-1
                                val date=row["day"].toString().ifEmpty{"未安排日期"}
                                val late=row["group"]=="overdue"
                                FlowRow(Modifier.padding(top=3.dp),horizontalArrangement=Arrangement.spacedBy(8.dp)){
                                    if(minute<0||row["group"]!="today"){
                                        Text(date,fontSize=12.sp,lineHeight=22.sp,
                                            color=if(late)colors.error else colors.onSurfaceVariant)
                                    }
                                    if(minute>=0){
                                        val rule=TaskDraft.rules.indexOf(row["repeat"])
                                        val label=remember(minute,rule){
                                            "%02d:%02d".format(minute/60,minute%60)+
                                                if(rule>0)" · "+TaskDraft.ruleNames[rule] else ""
                                        }
                                        Surface(onClick={arrange(row)},enabled=!loading&&!saving&&!failed,
                                            color=colors.secondaryContainer,shape=RoundedCornerShape(16.dp)){
                                            Row(Modifier.padding(horizontal=8.dp,vertical=3.dp),verticalAlignment=Alignment.CenterVertically){
                                                WorkspaceMark(if(rule>0||row["kind"]=="routine")Mark.Repeat else Mark.Time,
                                                    Modifier.size(12.dp),colors.primary)
                                                Spacer(Modifier.width(4.dp))
                                                Text(label,fontSize=12.sp,lineHeight=17.sp,color=colors.primary,fontWeight=FontWeight.SemiBold)
                                            }
                                        }
                                    }
                                }
                            }
                            if(row["canToggle"]!=true)Text("${row["checksDone"]} / ${row["checksTotal"]}",
                                modifier=Modifier.padding(horizontal=10.dp),fontSize=13.sp,color=colors.primary)
                            if(row["group"]=="overdue"&&row["kind"]=="item"&&row["repeat"]=="once"){
                                TextButton(enabled=!loading&&!saving&&!failed,onClick={reschedule(listOf(row))}){
                                    Text("移至今天",fontSize=12.sp)
                                }
                            }
                        }
                        HorizontalDivider(Modifier.padding(horizontal=14.dp),color=colors.outlineVariant,thickness=.5.dp)
                    }
                }
                if(more&&!failed)item{TextButton(modifier=Modifier.fillMaxWidth(),enabled=!loading&&!saving,onClick={requestedPages++}){Text(if(loading)"正在加载…" else "加载更多")}}
            }}
        }
    }
}
