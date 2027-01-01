package dev.mori

import androidx.activity.compose.BackHandler
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.ui.unit.DpOffset
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject
import java.time.Instant
import java.time.format.DateTimeFormatter


private val clipClock=DateTimeFormatter.ofPattern("HH:mm")
/** Only masked previews and row versions survive a page read. */
internal data class ClipItem(
    val id:String,val preview:String,val at:Long,val secret:Boolean,
    val first:Long,val second:Long,val type:Int,val truncated:Boolean,val swatch:Long=-1
){
    companion object {
        fun from(row:ClipboardHistoryRow,search:ClipSearch=ClipSearch.empty):ClipItem {
            val shape=row.shape()
            val length=shape ushr 8
            val preview=if(row.secret)"敏感内容" else search.preview(row.text,length)
            return ClipItem(row.id,preview,row.at,row.secret,
                row.dots[0],row.dots[1],shape and 255,!row.secret&&preview!=row.text,
                if(!row.secret&&shape and 255==1)MoriHistoryText.swatch(row.text) else -1)
        }
    }
    fun same(row:ClipboardHistoryRow)=id==row.id&&at==row.at&&secret==row.secret&&
        first==row.dots[0]&&second==row.dots[1]
}
// Only the latest visible row may finish preparing contextual actions.
private data class ClipMenuRequest(val item:ClipItem,val formats:Int?=null)
internal data class ClipPage(
    val revision:Long,val matched:Int,val recording:Boolean,val sensitive:Boolean,val rows:List<ClipItem>,val bytes:Long,val total:Int
)
internal fun ClipboardHistoryStore.checked(item:ClipItem):ClipboardHistoryRow =
    find(item.id)?.takeIf(item::same)?:throw IllegalStateException("记录已更新，请重新选择。")

@Composable private fun ClipUndo(memory:HomeMemory,queued:List<ClipItem>){
    val seconds=memory.clipUndoSeconds
    TextButton(enabled=!memory.removingClips,onClick={memory.undoClips(queued)},
        modifier=Modifier.widthIn(min=82.dp).guardUndoPress(memory,queued)){
        Text(if(memory.removingClips)"删除中" else if(seconds>0)"撤销 ${seconds}s" else "撤销",maxLines=1)
    }
}

@Composable internal fun WorkspaceFilters(labels:List<String>,selected:Int,select:(Int)->Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(bottom=6.dp),
        horizontalArrangement=Arrangement.spacedBy(6.dp)){
        labels.forEachIndexed{i,name->
            FilterChip(selected=i==selected,onClick={select(i)},label={Text(name,maxLines=1)},
                shape=RoundedCornerShape(12.dp),border=null,
                colors=FilterChipDefaults.filterChipColors(containerColor=MaterialTheme.colorScheme.surface,
                    selectedContainerColor=MaterialTheme.colorScheme.secondaryContainer))
        }
    }
}

@Composable private fun ClipboardPreferences(policy:ClipPage,enabled:Boolean,
    close:()->Unit,configure:(Boolean?,Boolean?)->Unit){
    val colors=MaterialTheme.colorScheme
    Surface(Modifier.fillMaxWidth().padding(top=7.dp,bottom=12.dp),shape=RoundedCornerShape(12.dp),
        color=colors.surface,border=BorderStroke(.75.dp,colors.outlineVariant.copy(alpha=.76f))){
        Column(Modifier.padding(horizontal=13.dp).padding(bottom=12.dp)){
            Row(Modifier.fillMaxWidth().heightIn(min=44.dp),verticalAlignment=Alignment.CenterVertically){
                WorkspaceMark(Mark.Filter,Modifier.size(15.dp),colors.onSurfaceVariant)
                Text("记录设置",Modifier.padding(start=8.dp).weight(1f),fontSize=14.sp,fontWeight=FontWeight.SemiBold)
                MoriToolbarButton("收起记录设置",close){MoriGlyph("close",Modifier.size(16.dp),colors.onSurfaceVariant)}
            }
            HorizontalDivider(color=colors.outlineVariant.copy(alpha=.62f))
            Row(Modifier.fillMaxWidth().heightIn(min=56.dp)
                .toggleable(policy.recording,enabled=enabled,role=Role.Switch,onValueChange={configure(it,null)}),
                verticalAlignment=Alignment.CenterVertically){
                Column(Modifier.weight(1f).padding(end=8.dp)){
                    Text("记录剪贴板",fontSize=14.sp,fontWeight=FontWeight.Medium)
                    Text("只控制这台手机的记录，已有内容保留。",fontSize=12.sp,lineHeight=17.sp,color=colors.onSurfaceVariant)
                }
                Switch(policy.recording,null,enabled=enabled)
            }
            HorizontalDivider(color=colors.outlineVariant.copy(alpha=.62f))
            Row(Modifier.fillMaxWidth().heightIn(min=52.dp)
                .toggleable(policy.sensitive,enabled=enabled&&policy.recording,role=Role.Switch,onValueChange={configure(null,it)}),
                verticalAlignment=Alignment.CenterVertically){
                Text("记录敏感内容",Modifier.weight(1f),fontSize=14.sp,fontWeight=FontWeight.Medium)
                Switch(policy.sensitive,null,enabled=enabled&&policy.recording)
            }
            Text("应用标记为敏感的内容只保存在这台手机，不参与同步。",
                color=colors.onSurfaceVariant,fontSize=12.sp,lineHeight=17.sp)
            val narrow=LocalConfiguration.current.run{screenWidthDp/fontScale<370}
            val retention=if(narrow)" · 30 天 · 1000 条 / 20\u00A0MB"else " · 保留 30 天 · 上限 1000 条 / 20\u00A0MB"
            Text("占用 "+((policy.bytes+512)/1024)+"\u00A0KB"+retention,
                Modifier.fillMaxWidth().padding(top=7.dp).background(colors.background,RoundedCornerShape(8.dp))
                    .padding(horizontal=10.dp,vertical=6.dp),
                fontSize=12.sp,lineHeight=17.sp,color=colors.onSurfaceVariant)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class,ExperimentalMaterial3Api::class)
@Composable internal fun NativeClipboard(owner:HomeScope,memory:HomeMemory,pane:WorkspaceSize){
    val context=LocalContext.current
    val scope=rememberCoroutineScope()
    val query=memory.query
    val highlight=remember(query){if(query.isBlank())ClipSearch.empty else ClipSearch(query)}
    val kind=memory.clipKind
    val limit=memory.clipLimit
    fun filter(text:String=query,category:Int=kind){
        if(memory.filterClips(text,category))scope.launch{memory.clips.scrollToItem(0)}
    }
    val pages=memory.visiblePages
    val opened=remember(query,kind,limit,pages){
        pages.clips(query,kind,limit,android.os.SystemClock.elapsedRealtime())
            ?.takeIf{owner.present(HomePage.Clipboard)}
    }
    var page by remember(query,kind,pages){mutableStateOf(opened?.value)}
    var loadedLimit by remember(query,kind,pages){mutableIntStateOf(limit)}
    // Keep only a screenful of ordinary, read-only previews during a new
    // search. No old gestures, disclosed text or items from another peer.
    var previous by remember(owner,pages){mutableStateOf<List<ClipItem>>(emptyList())}
    var failure by remember(query,kind){mutableStateOf("")}
    var loadFailure by remember(query,kind){mutableStateOf(false)}
    var retry by remember{mutableIntStateOf(0)}
    var expanded by remember(query,kind){mutableStateOf(false)}
    var settings by memory.showClipSettings
    BackHandler(settings){settings=false}
    var search by remember{mutableStateOf(query.isNotBlank())}
    var requestFocus by remember{mutableStateOf(false)}
    val keyboard=LocalFocusManager.current
    fun closeSearch(){search=false;requestFocus=false;filter("");keyboard.clearFocus()}
    BackHandler(search){closeSearch()}
    var batch by remember(query,kind){mutableStateOf(false)}
    var options by remember(owner,query,kind){mutableStateOf<ClipMenuRequest?>(null)}
    val selection=remember(query,kind){mutableStateListOf<ClipItem>()}
    var deleting by remember(query,kind){mutableStateOf<List<ClipItem>?>(null)}
    var clear by remember(query,kind){mutableStateOf<Pair<Long,Int>?>(null)}
    var detail by remember(query,kind){mutableStateOf<Pair<ClipItem,String>?>(null)}
    var feedback by remember{mutableStateOf("")}
    var copied by remember(query,kind){mutableStateOf<Pair<String,Long>?>(null)}
    LaunchedEffect(copied){if(copied!=null){delay(2000);copied=null}}
    var writing by remember{mutableStateOf(false)}
    val busy=writing || page==null || loadFailure
    fun exitBatch(){batch=false;selection.clear()}
    BackHandler(batch){exitBatch()}
    BackHandler(detail!=null){detail=null}
    LaunchedEffect(query,kind,limit,pages,retry){
        loadFailure=false
        attempt({loadFailure=true;previous=emptyList();page=null;detail=null}){
            val store=owner.guarded{ClipboardHistory.get(owner.context,owner.peer)}
            store.changes.collectLatest{ revision ->
                if(page?.revision!=revision && detail?.first?.secret==true)detail=null
                if(opened!=null&&opened.source.get()===store&&store.revision==opened.value.revision&&page===opened.value){
                    withContext(Dispatchers.IO){store.refreshRetention()}
                    if(store.revision==opened.value.revision){
                        previous=opened.value.rows.filterNot{it.secret}
                        return@collectLatest
                    }
                }
                val next=withContext(Dispatchers.IO){store.visiblePage(query,kind,limit)}
                if(!owner.present(HomePage.Clipboard)||!owner.current()||next.revision!=store.revision)return@collectLatest
                page=next
                loadedLimit=limit
                previous=next.rows.take(30).filterNot{it.secret}
                if(query.isEmpty()&&kind==0&&limit==30){
                    pages.retain(VisibleWorkspacePages.History(store,next,android.os.SystemClock.elapsedRealtime()))
                }
                if(selection.isNotEmpty())selection.retainAll(next.rows.toHashSet())
                if(detail!=null&&detail?.first !in next.rows)detail=null
            }
        }
    }
    LaunchedEffect(feedback){if(feedback.isNotEmpty()){delay(1500);feedback=""}}
    LaunchedEffect(detail?.first){if(detail?.first?.secret==true){delay(15000);detail=null}}
    fun operate(action:(ClipboardHistoryStore)->Unit,done:()->Unit={}){
        if(busy||writing||!owner.present(HomePage.Clipboard)||memory.query!=query||memory.clipKind!=kind)return
        writing=true
        failure=""
        scope.launch{
            try{
                attempt({failure=it}){
                    owner.guarded{
                        val store=ClipboardHistory.get(owner.context,owner.peer)
                        synchronized(store){action(store)}
                    }
                    if(owner.current())done()
                }
            }finally{writing=false}
        }
    }
    fun copy(items:List<ClipItem>,join:String?=null){
        if(items.isEmpty())return
        operate({store->
            val value=if(join==null)store.checked(items.single()).text else{
                items.forEach{check(!it.secret);store.checked(it)}
                store.mergeForCopy(items.map{it.id},join)
            }
            val secret=items.singleOrNull()?.secret==true
            owner.copyText(value,secret)
            runCatching{store.capture(value,secret)}
        }){
            if(items.size==1)copied=items.single().id to android.os.SystemClock.elapsedRealtime()
            else feedback="已合并复制 "+items.size+" 条记录"
            exitBatch()
            if(detail?.first?.secret==true)detail=null
        }
    }
    fun convert(item:ClipItem,kind:Int){
        if(item.secret)return
        operate({store->
            val value=store.checked(item).formatted(kind)
            owner.copyText(value,false)
            runCatching{store.capture(value,false)}
        }){feedback=when(kind){1->"已复制链接";2->"已合并段内换行";else->"已复制 Markdown 表格"}}
    }
    fun readClip(item:ClipItem,done:(String)->Unit){
        var text=""
        operate({text=it.checked(item).text}){
            if(owner.present(HomePage.Clipboard)&&memory.query==query&&memory.clipKind==kind)done(text)
        }
    }
    fun toggle(item:ClipItem){
        if(item.secret)return
        if(!selection.remove(item))selection.add(item)
    }
    val queued=memory.queuedClips
    val visible=page?.rows ?: previous
    val rows=remember(visible,queued){visible.withoutPending(queued)}
    val target = options?.item
    if(target!=null){
        val cancel = busy || batch || memory.clips.isScrollInProgress || target !in rows
        BackHandler(options?.formats==null){options=null}
        LaunchedEffect(target,cancel){
            if(cancel){options=null;return@LaunchedEffect}
            if(options?.formats!=null)return@LaunchedEffect
            attempt({ if(options?.item==target){options=null;failure=it} }){
                // A read must not enter the page-wide writing state. Text
                // stays with the store and every action verifies it anew.
                val mask=owner.guarded{ClipboardHistory.get(owner.context,owner.peer).formatsFor(target)}
                if(options?.item==target){
                    options=if(owner.present(HomePage.Clipboard)&&owner.current()&&
                            memory.query==query&&memory.clipKind==kind&&target in page?.rows.orEmpty())
                        ClipMenuRequest(target,mask) else null
                }
            }
        }
    }
    val order=if(batch)remember(selection.toList()){
        selection.mapIndexed{index,item->item.id to index}.toMap()
    }else emptyMap()
    fun remove(item:ClipItem){
        if(busy||item !in rows||!owner.current())return
        detail=null
        memory.stageClips(listOf(item),android.os.SystemClock.elapsedRealtime())
    }
    val colors=MaterialTheme.colorScheme
    val zone=memory.calendarZone
    val dates=remember(rows,zone){rows.map{Instant.ofEpochMilli(it.at).atZone(zone).toLocalDate()}}
    val totals=remember(dates){dates.groupingBy{it}.eachCount()}
    val tight=pane.textWidth<355
    LaunchedEffect(memory.clipRemovalError){
        if(memory.clipRemovalError.isNotEmpty()){delay(4000);memory.clipRemovalError=""}
    }
    val inset=if(pane.width>=820)36.dp else if(tight)14.dp else 20.dp
    Column(Modifier.fillMaxSize().padding(horizontal=inset)){
        Box(Modifier.weight(1f)){
        LazyColumn(Modifier.fillMaxSize(),state=memory.clips,contentPadding=PaddingValues(bottom=16.dp)){
        item(key="history-header"){
            Column(Modifier.fillMaxWidth().padding(top=12.dp)){
            Row(Modifier.fillMaxWidth().heightIn(min=48.dp),verticalAlignment=Alignment.CenterVertically){
                Column(Modifier.weight(1f)){
                    Text("剪贴板",fontWeight=FontWeight.SemiBold,fontSize=17.sp,lineHeight=25.5.sp,letterSpacing=(-.3).sp,maxLines=1)
                    OfflineStatus(history=true)
                }
                WorkspaceSearchToggle(search,"搜索剪贴板"){
                    if(search)closeSearch()else{search=true;requestFocus=true}
                }
                if(!batch&&queued.isEmpty()&&rows.any{!it.secret}){
                    WorkspaceAction(Mark.Batch,"多选合并复制",!busy,colors.onSurface){
                        keyboard.clearFocus()
                        detail=null
                        settings=false
                        batch=true
                    }
                }
                if(!batch)Box{
                    WorkspaceAction(Mark.More,"更多剪贴板操作",enabled=page!=null&&!busy){expanded=true}
                    DropdownMenu(expanded=expanded&&page!=null,onDismissRequest={expanded=false},
                        offset=DpOffset(0.dp,(-48).dp),shape=RoundedCornerShape(12.dp),
                        tonalElevation=0.dp,shadowElevation=6.dp,border=BorderStroke(.75.dp,colors.outlineVariant.copy(alpha=.65f)),
                    containerColor=colors.surface,modifier=Modifier.widthIn(min=168.dp)){
                        page?.let{p->
                            DropdownMenuItem(text={Text(if(settings)"收起记录设置"else "记录设置")},
                                leadingIcon={WorkspaceMark(Mark.Filter,Modifier.size(17.dp),colors.onSurfaceVariant)},
                                onClick={expanded=false;keyboard.clearFocus();settings=!settings})
                            DropdownMenuItem(text={Text(if(p.matched<p.total)"清空全部历史" else "清空历史",color=colors.error)},
                                leadingIcon={WorkspaceMark(Mark.Delete,Modifier.size(17.dp),colors.error)},
                                enabled=queued.isEmpty()&&!busy&&p.total>0,
                                onClick={expanded=false;keyboard.clearFocus();clear=p.revision to p.total})
                        }
                    }
                }
            }
            val policy=page
        if(policy!=null){
            val content:@Composable ()->Unit={
                ClipboardPreferences(policy,!busy,close={settings=false}){recording,sensitive->
                    operate({store->
                        store.update{state->
                            if(recording!=null)check(state.recording==policy.recording)
                            if(sensitive!=null)check(state.sensitive==policy.sensitive)
                            state.configure(recording,sensitive,0)
                        }
                    })
                }
            }
            AnimatedVisibility(settings,
                        enter=expandVertically(tween(180,easing=homeCurve))+fadeIn(tween(130)),
                        exit=shrinkVertically(tween(180,easing=homeCurve))+fadeOut(tween(100))){content()}
        }
        if(search)WorkspaceSearchField(query,"搜索历史",requestFocus,{requestFocus=false},
            reset={filter("")},change={filter(it)})
        BoxWithConstraints(Modifier.fillMaxWidth().padding(top=10.dp,bottom=14.dp)){
            val scaled=with(LocalDensity.current){13.sp.toDp()}
            val count=if(maxWidth>=maxOf(42.dp,scaled*2+10.dp)*6)6 else 3
            // Presentation order is independent from the persisted type numbers.
            Column(Modifier.widthIn(max=maxOf(68.dp,scaled*2+20.dp)*count)){
                for(group in listOf(0,1,4,5,2,3).chunked(count))Row(Modifier.fillMaxWidth()){
                    for(i in group){
                        val selected=kind==i
                        Box(Modifier.weight(1f).heightIn(min=40.dp)
                            .clip(RoundedCornerShape(24.dp))
                            .background(if(selected)colors.secondaryContainer else Color.Transparent)
                            .semantics{this.selected=selected}
                            .clickable(role=Role.Tab){filter(category=i)},
                            contentAlignment=Alignment.Center){
                            Text(MoriLists.formats[i],fontSize=13.sp,lineHeight=18.2.sp,maxLines=1,
                                fontWeight=if(selected)FontWeight.SemiBold else FontWeight.Medium,
                                color=if(selected)colors.primary else colors.onSurfaceVariant)
                        }
                    }
                }
            }
        }
            }
        }
        if(loadFailure)item{
            Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                Text("无法读取剪贴板历史",Modifier.weight(1f),fontSize=14.sp,color=colors.error)
                TextButton(onClick={retry++}){Text("重试")}
            }
        }
        if(!loadFailure&&rows.isEmpty())item{
            val emptyArea=Modifier.fillMaxWidth().heightIn(min=168.dp)
            if(page==null)ListProgress("正在读取剪贴板",emptyArea)
            else EmptyLine(if(query.isEmpty()&&kind==0)"暂无记录"else"没有符合条件的记录",emptyArea)
        }
            val today=memory.today
            itemsIndexed(rows,key={_,item->item.id}) {at,item->
                val date=dates[at]
                if(at==0||dates[at-1]!=date){
                    val name=when(date){
                        today->"今天"
                        today.minusDays(1)->"昨天"
                        else->date.toString()
                    }
                    Row(Modifier.padding(start=4.dp,top=if(at==0)4.dp else 14.dp,bottom=6.dp),
                        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(6.dp)){
                        Text(name,fontSize=13.sp,lineHeight=18.2.sp,fontWeight=FontWeight.SemiBold,
                            color=if(date==today)colors.onSurface else colors.onSurfaceVariant)
                        Text(totals[date].toString(),fontSize=12.sp,lineHeight=16.8.sp,fontWeight=FontWeight.Medium,
                            color=colors.onSurfaceVariant.copy(alpha=.72f))
                    }
                }
                val openLink={
                    readClip(item){value->
                        val uri=Uri.parse(value.trim())
                        if(uri.scheme?.lowercase() !in listOf("http","https")||uri.host.isNullOrBlank()||uri.userInfo!=null||
                            runCatching{context.startActivity(Intent(Intent.ACTION_VIEW,uri))}.isFailure)failure="无法打开链接，请重试。"
                    }
                }
                val picked=order[item.id]?:-1
                val shown=detail?.takeIf{!batch&&it.first==item}?.second
                val selected=if(batch&&!item.secret)Modifier.toggleable(picked>=0,enabled=!busy,role=Role.Checkbox){toggle(item)}else Modifier
                val reveal={
                    if(shown!=null)detail=null
                    else readClip(item){detail=item to it}
                }
                Box(listPlacement(Modifier.fillMaxWidth(),keepExit=false).padding(bottom=6.dp)){
                ClipGestureRow(item,!batch&&!busy&&!memory.removingClips,
                    copy={copy(listOf(item))},remove={remove(item)}){
                Surface(modifier=selected,shape=RoundedCornerShape(14.dp),
                    border=BorderStroke(.75.dp,if(picked>=0)colors.primary.copy(alpha=.36f)
                        else colors.outlineVariant.copy(alpha=if(colors.background.red<.5f).75f else .5f)),
                    color=if(picked>=0)colors.secondaryContainer.copy(alpha=.55f) else colors.surface){
                    Column(Modifier.fillMaxWidth().padding(start=14.dp,end=10.dp,top=11.dp,bottom=8.dp)){
                        val code=!item.secret&&item.type==4
                        val link=!item.secret&&item.type==3

                        Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.Top){
                            if(batch&&!item.secret){
                                Box(Modifier.padding(end=8.dp).size(22.dp)
                                    .background(if(picked>=0)colors.primaryContainer else Color.Transparent,RoundedCornerShape(6.dp))
                                    .border(1.dp,if(picked>=0)colors.primaryContainer else colors.onSurfaceVariant,RoundedCornerShape(6.dp)),
                                    contentAlignment=Alignment.Center){
                                    if(picked>=0)Text((picked+1).toString(),fontSize=12.sp,color=colors.onPrimaryContainer)
                                }
                            }
                            ClipTextBody(item,shown,batch,!busy,reveal,if(page==null)ClipSearch.empty else highlight)
                        }
                        Spacer(Modifier.height(6.dp))
                        Row(Modifier.fillMaxWidth().heightIn(min=if(batch)30.dp else 48.dp),verticalAlignment=Alignment.CenterVertically){
                            if(item.swatch>=0&&!tight){
                                val shape=RoundedCornerShape(4.5.dp)
                                Box(Modifier.size(15.dp).background(Color(item.swatch.toInt()),shape)
                                    .border(.8.dp,colors.onSurface.copy(alpha=.2f),shape))
                                Spacer(Modifier.width(6.dp))
                            }else if((code||item.type==2)&&!item.secret&&!tight){
                                Box(Modifier.background(colors.background,RoundedCornerShape(6.dp))
                                    .border(.7.dp,colors.outlineVariant,RoundedCornerShape(6.dp)).padding(horizontal=5.dp,vertical=3.dp)){
                                    if(code)WorkspaceSymbolImage(WorkspaceSymbol.ClipCode,Modifier.size(13.dp))
                                    else WorkspaceMark(Mark.Folder,Modifier.size(13.dp),colors.onSurfaceVariant)
                                }
                                Spacer(Modifier.width(6.dp))
                            }
                            Text(remember(item.at,zone){Instant.ofEpochMilli(item.at).atZone(zone).format(clipClock)},Modifier.weight(1f),fontSize=13.sp,lineHeight=18.2.sp,
                                style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"),
                                color=colors.onSurfaceVariant,maxLines=1,overflow=TextOverflow.Ellipsis)
                            if(!batch){
                                if(link)WorkspaceAction(Mark.External,"打开链接",!busy,colors.primary,action=openLink)
                                ClipCopyAction(copied?.first==item.id,link&&pane.textWidth<300,!busy){
                                    copy(listOf(item))
                                }
                                if(item.secret){
                                    WorkspaceAction(Mark.Delete,"删除此记录",!busy&&!memory.removingClips,
                                        colors.onSurfaceVariant){remove(item)}
                                }else Box{
                                    val request=options?.takeIf{it.item==item}
                                    MoriToolbarButton("更多操作",enabled=!busy,onClick={
                                        options=if(request==null)ClipMenuRequest(item)else null
                                    }){
                                        WorkspaceMark(Mark.More,Modifier.size(18.dp),
                                            if(request==null)colors.onSurfaceVariant else colors.primary)
                                    }
                                    ClipRowMenu(request?.formats!=null&&!busy,request?.formats?:0,!memory.removingClips,
                                        dismiss={if(options?.item==item)options=null},convert={convert(item,it)},
                                        remove={remove(item)})
                                }
                            }
                        }
                        }
                    }
                }
            }
            }
            if(!loadFailure&&(page?.rows?.size?:0)<(page?.matched?:0))item{
                val appending=limit!=loadedLimit
                TextButton(enabled=!appending,onClick={
                    if(memory.clipLimit==loadedLimit&&memory.query==query&&memory.clipKind==kind){
                        memory.showMore(page?.matched?:0)
                    }
                },modifier=Modifier.fillMaxWidth()){Text(if(appending)"正在加载…"else"加载更多")}
            }
        }
        if(page==null&&!loadFailure&&rows.isNotEmpty()){
            ListProgress("正在筛选剪贴板",Modifier.align(Alignment.TopCenter),overlay=true)
        }
        }
        // Keep operation failures visible when the title has scrolled away.
        ErrorLine(failure.ifEmpty{memory.clipRemovalError})
        if(queued.isNotEmpty()){
            Surface(Modifier.fillMaxWidth().padding(vertical=8.dp),shape=RoundedCornerShape(14.dp),
                color=colors.surface,border=BorderStroke(.75.dp,colors.outlineVariant)){
                Row(Modifier.heightIn(min=50.dp).padding(horizontal=12.dp),verticalAlignment=Alignment.CenterVertically){
                    val sync=if(queued.all{it.secret})"仅本机" else if(queued.any{it.secret})"只同步普通记录的删除"
                    else when(syncMode(history=true)){
                        0->"重连后同步到电脑"
                        3->"同步到电脑"
                        else->"恢复同步后更新电脑"
                    }
                    Text("将删除 ${queued.size} 条 · $sync",Modifier.weight(1f).semantics{liveRegion=LiveRegionMode.Polite},fontSize=13.sp)
                    ClipUndo(memory,queued)
                }
            }
        }else if(feedback.isNotBlank())Text(feedback,color=colors.primary,fontSize=13.sp,modifier=Modifier.padding(vertical=6.dp))
        if(batch){
            val normal=remember(rows){rows.filterNot{it.secret}}
            val all=normal.isNotEmpty()&&selection.size==normal.size
            ClipboardBatchBar(selection.size,all,!busy&&normal.isNotEmpty(),
                select={if(all)selection.clear() else selection.selectRemaining(normal)},
                copy={separator->copy(selection.toList(),separator)},
                delete={deleting=selection.toList()},close=::exitBatch)
        }
    }
    val removing=deleting
    val revision=clear?.first
    val total=clear?.second
    if(removing!=null||revision!=null){
        val cancel={deleting=null;clear=null}
        val stale=if(revision!=null)page?.revision!=revision else remember(rows,removing){
            val available=rows.toHashSet()
            removing.orEmpty().any{it !in available}
        }
        AlertDialog(containerColor=colors.surface,shape=RoundedCornerShape(18.dp),onDismissRequest=cancel,title={
            Text(when{
                stale->"剪贴板历史已更新"
                revision!=null->"清空全部 $total 条记录？"
                removing?.size==1->"删除这条记录？"
                else->"删除所选 ${removing?.size} 条记录？"
            })
        },
            text={Text(when{
                stale->"记录已变化，请重新选择。"
                revision!=null->owner.deletionNotice(MoriEditor.CLEAR_CLIPS)
                removing?.all{it.secret}==true->"只从这台手机删除。"
                else->owner.deletionNotice(MoriEditor.REMOVE_CLIPS)
            })},
            confirmButton={if(stale)TextButton(onClick=cancel){Text("知道了")}else TextButton(enabled=!busy,onClick={
                cancel()
                if(revision==null){
                    if(owner.current()&&owner.present(HomePage.Clipboard)&&
                        memory.stageClips(checkNotNull(removing),android.os.SystemClock.elapsedRealtime())){
                        exitBatch()
                        detail=null
                    }
                }else operate({store->
                    check(store.revision==revision)
                    store.update{it.clear(0)}
                }){exitBatch();feedback="已清空历史"}
            }){Text(if(revision!=null)"清空历史"else"删除",color=colors.error)}},
            dismissButton={if(!stale)TextButton(onClick=cancel){Text("取消")}})
    }
}
