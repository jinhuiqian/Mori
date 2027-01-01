package dev.mori
import android.content.Intent
import android.provider.Settings
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.foundation.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import android.os.SystemClock
import kotlinx.coroutines.delay
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import kotlinx.coroutines.launch
import kotlinx.coroutines.isActive
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.withContext
import kotlinx.coroutines.Dispatchers

internal object DeviceMenuCommands {val pending=kotlinx.coroutines.flow.MutableStateFlow(false);fun open(){pending.value=true}}

private val discoveryPorts = setOf(32750)

@Composable internal fun deviceStatus(paired:Boolean,expanded:Boolean):Map<String,Any>{
 val c=LocalContext.current
 val active=RememberedComputers.active.collectAsState().value
 val epoch=Bridge.workspaceEpoch.collectAsState().value
 val watch by UpdateManager.watchStatus.collectAsState()
 val net by PeerNetworkMonitor.availability.collectAsState()
 val sync by remember{CompanionLink.state.map{it.connected}.distinctUntilChanged()}.collectAsState(CompanionLink.state.value.connected)
 val background by BackgroundSyncService.running.collectAsState()
 return remember(active,epoch,paired,net,watch,sync,background,expanded){
    val allowed=android.os.Build.VERSION.SDK_INT<33||c.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)==android.content.pm.PackageManager.PERMISSION_GRANTED
    LinkPresentation.snapshot(active,epoch,paired,net,watch,sync&&CompanionLink.connectedTo(c),
        background,CompanionLink.enabled(c),CodexMessages.enabled(c),
        allowed&&c.getSystemService(android.app.NotificationManager::class.java).areNotificationsEnabled())
 }
}

@Composable internal fun DeviceTrigger(
    paired:Boolean, busy:Boolean, welcome:Boolean, expanded:Boolean,
    status:Map<String,Any>, open:()->Unit
) {
 val active=RememberedComputers.active.collectAsState().value
 val rows by RememberedComputers.rows.collectAsState()
 val angle by animateFloatAsState(if(expanded)180f else 0f,tween(180,easing=homeCurve),label="device-chevron")
 val connected=status["phase"]=="ready"
 val partial=status["phase"]=="partial"
 Box{
  if(welcome){
   Button(onClick=open,enabled=!busy,shape=RoundedCornerShape(14.dp),colors=ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.primaryContainer,contentColor=MaterialTheme.colorScheme.onPrimaryContainer),modifier=Modifier.widthIn(min=124.dp).heightIn(min=48.dp)){
    Text("连接电脑")
   }
  } else {
   val name=rows.firstOrNull{it.id==active}?.name
   val title=when{
       !paired->if(busy)"连接中" else "连接电脑"
       status["phase"]=="network"->"等待网络"
       status["phase"]=="reconnecting"->"正在重连"
       status["phase"]=="inactive"->"待切回"
       status["phase"]=="attention"->"连接异常"
       else->name?:if(connected)"已连接" else "未连接"
   }
   val colors=MaterialTheme.colorScheme
   OutlinedButton(onClick=open,shape=RoundedCornerShape(50),
       border=BorderStroke(1.dp,colors.outlineVariant),colors=ButtonDefaults.outlinedButtonColors(containerColor=colors.background),
       modifier=Modifier.widthIn(max=184.dp).defaultMinSize(minHeight=38.dp).semantics{contentDescription="连接设备"+if(name.isNullOrBlank())""else" · "+name;stateDescription=LinkPresentation.selectedStatus(status["phase"] as? String)},
       contentPadding=PaddingValues(horizontal=12.dp,vertical=5.dp)){
      val dot=if(connected)Color(0xff269655)else if(status["phase"]=="attention")colors.error else if(partial||status["phase"]=="inactive")Color(0xffbf7b1b)else colors.onSurfaceVariant
      Box(Modifier.size(10.dp).background(dot.copy(alpha=.14f),RoundedCornerShape(50)).padding(2.dp)
          .background(dot,RoundedCornerShape(50)))
      Spacer(Modifier.width(8.dp))
      Text(title,fontSize=14.sp,fontWeight=FontWeight.SemiBold,maxLines=1,overflow=TextOverflow.Ellipsis,
          modifier=Modifier.weight(1f,false),color=colors.onSurface)
      Spacer(Modifier.width(4.dp))
      MoriGlyph("down",Modifier.size(14.dp).rotate(angle),colors.onSurfaceVariant)
   }
  }
 }
}

/** One dialog above the workspace survives the welcome -> paired layout change. */
@Composable internal fun DevicePanel(
    busy:Boolean, status:Map<String,Any>, offerSetup:()->Unit, pendingTask:Boolean,
    resumeDiscovery:Boolean, onWifiOpened:()->Unit, close:()->Unit
) {
    val c=LocalContext.current
    val scope=rememberCoroutineScope()
    val rows by RememberedComputers.rows.collectAsState()
    val active=RememberedComputers.active.collectAsState().value
    val epoch=Bridge.workspaceEpoch.collectAsState().value
    val online by DevicePresence.online.collectAsState()
    val colors=MaterialTheme.colorScheme
    var error by remember{mutableStateOf("")}
    var choosing by remember{mutableStateOf("")}
    var showNearby by remember{mutableStateOf(rows.isEmpty() || resumeDiscovery)}
    val observed by NearbyConnect.state.collectAsState()
    val request=remember(observed){NearbyConnect.presentation()}
    val nearby=request.state
    val connected=status["phase"]=="ready"
    val partial=status["phase"]=="partial"
    val phase=status["phase"] as? String
    val requestPhone=phase=="inactive"
    val retry=status["canRetry"]==true
    DisposableEffect(showNearby,c){
        val owner=nearbyOwner(c)
        val observer=androidx.lifecycle.LifecycleEventObserver{_,event->
            when(event){
                androidx.lifecycle.Lifecycle.Event.ON_STOP->NearbyConnect.stop()
                androidx.lifecycle.Lifecycle.Event.ON_START->NearbyConnect.start(c,additionalPorts=discoveryPorts)
                else->Unit
            }
        }
        if(showNearby){
            if(owner==null)NearbyConnect.start(c,additionalPorts=discoveryPorts)
            else owner.lifecycle.addObserver(observer)
        }
        onDispose{
            if(showNearby){
                owner?.lifecycle?.removeObserver(observer)
                NearbyConnect.stop()
            }
        }
    }
    LaunchedEffect(showNearby,request.revision,nearby.phase){
        if(showNearby&&nearby.phase=="done"&&NearbyConnect.presentation()==request){
            BackgroundSyncService.restoreOnOpen(c)
            close()
            if(!BackgroundSyncService.running.value && !c.getSharedPreferences("setup",0).getBoolean("completed",false))offerSetup()
        }
    }
    val pairing=nearby.phase in listOf("connecting","waiting","confirm")
    // The newly committed peer can appear before the confirmation sheet
    // closes. Do not show it twice or label it disconnected mid-handshake.
    val visibleRows=if(showNearby&&(pairing||nearby.phase=="done")) emptyList() else rows
    // A new workspace retires unsaved text and camera grants. Retrying the
    // same computer never changes workspace and requires no confirmation.
    var discardFor by remember(active,epoch){mutableStateOf<String?>(null)}
    fun choose(id:String){
        if(choosing.isNotEmpty()||busy||pairing)return
        if(id.isEmpty()){showNearby=true;error="";return}
        val selected=id==active
        if(selected&&connected){ close();return }
        if(selected&&!retry&&!requestPhone)return
        choosing=id;error=""
        scope.launch{
            val job=coroutineContext
            fun current()=job.isActive && Bridge.presentationGeneration.get()==epoch &&
                RememberedComputers.active.value==active
            try{
                if(selected){
                    withContext(Dispatchers.IO){
                        if(requestPhone)RememberedComputers.requestCurrentPhone(c,id,::current)
                        else if(current())ConnectionHealth.retry(c)
                    }
                }else RememberedComputers.select(c,id,allowed=::current)
                close()
            }catch(e:kotlinx.coroutines.CancellationException){throw e}
            catch(e:Exception){error=(e as? BridgeFailure)?.message?:"暂时无法连接，上线后会自动重试"}
            finally{choosing=""}
        }
    }
    fun requestChange(id:String){
        if(pendingTask && (id.isEmpty()||id!=active))discardFor=id else choose(id)
    }
    Dialog(onDismissRequest=close,properties=DialogProperties(usePlatformDefaultWidth=false)){
        Surface(
            Modifier.imePadding().padding(20.dp).widthIn(max=460.dp).heightIn(max=620.dp).fillMaxWidth().panelArrival(),
            shape=RoundedCornerShape(18.dp),color=colors.surface,
            border=BorderStroke(.75.dp,colors.outlineVariant)
        ){
            Column(Modifier.padding(start=20.dp,top=14.dp,end=14.dp,bottom=20.dp)){
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically) {
                    Surface(shape=RoundedCornerShape(9.dp),color=colors.secondaryContainer,
                        border=BorderStroke(.75.dp,colors.primary.copy(alpha=.16f))){
                        Box(Modifier.size(32.dp),contentAlignment=Alignment.Center){
                            MoriGlyph("computer",Modifier.size(17.dp),colors.primary)
                        }
                    }
                    Text(if(visibleRows.isEmpty())"连接电脑" else "连接设备",Modifier.padding(start=10.dp).weight(1f),fontSize=17.5.sp,fontWeight=FontWeight.SemiBold)
                    MoriToolbarButton("关闭连接设备",onClick=close){MoriGlyph("close",Modifier.size(18.dp))}
                }
                HorizontalDivider(Modifier.padding(top=10.dp,bottom=12.dp,end=6.dp),thickness=.75.dp,color=colors.outlineVariant)
                Column(Modifier.weight(1f,fill=false).verticalScroll(rememberScrollState()).padding(end=6.dp)){
                    visibleRows.forEach{row->
                        val selected=row.id==active
                        val selectionColor by animateColorAsState(if(selected)MaterialTheme.colorScheme.secondaryContainer else Color.Transparent,
                            tween(180),label="device-selection")
                        val action=when{
                            selected&&requestPhone->"切回本机"
                            selected&&retry->"重试连接"
                            selected->"当前设备"
                            else->"切换到"
                        }
                        Surface(color=selectionColor,shape=RoundedCornerShape(12.dp),
                            border=BorderStroke(.75.dp,if(selected)colors.primary.copy(alpha=.30f) else colors.outlineVariant),
                            modifier=Modifier.fillMaxWidth().padding(bottom=8.dp)
                            .semantics{contentDescription=action+" "+row.name;this.selected=selected}
                            .then(if(selected&&!connected&&!retry&&!requestPhone)Modifier else Modifier.clickable(
                                enabled=choosing.isEmpty()&&!busy&&!pairing,onClickLabel=action
                            ){requestChange(row.id)})){
                            Row(Modifier.padding(12.dp),verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(12.dp)){
                                Box(Modifier.size(36.dp).background(if(selected)colors.surface else colors.background,RoundedCornerShape(9.dp)),
                                    contentAlignment=Alignment.Center){
                                    MoriGlyph("computer",Modifier.size(19.dp),if(selected)colors.primary else colors.onSurfaceVariant)
                                }
                                Column(Modifier.weight(1f)){
                                    Text(row.name,fontSize=15.sp,maxLines=1,overflow=TextOverflow.Ellipsis)
                                    Row(verticalAlignment=Alignment.CenterVertically){
                                        val green=if(selected)connected else online[row.id]==true
                                        Box(Modifier.size(6.dp).background(if(green)Color(0xff269655)else colors.onSurfaceVariant.copy(alpha=.55f),RoundedCornerShape(50)))
                                        Spacer(Modifier.width(6.dp))
                                        Text(when{
                                        choosing==row.id->"正在连接"
                                        selected->LinkPresentation.selectedStatus(phase)
                                        online[row.id]==true->"在线"
                                        else->"离线"
                                    },fontSize=12.sp,color=MaterialTheme.colorScheme.onSurfaceVariant,modifier=Modifier.padding(top=2.dp))
                                    }
                                }
                                AnimatedContent(targetState=if(choosing==row.id)1 else if(selected)2 else 0,
                                    transitionSpec={fadeIn(tween(150)) togetherWith fadeOut(tween(100))},label="device-row-state"){state->
                                    when(state){
                                        1->CircularProgressIndicator(Modifier.size(17.dp),strokeWidth=1.5.dp)
                                        2->Box(Modifier.size(18.dp).background(colors.primary,RoundedCornerShape(50)),contentAlignment=Alignment.Center){
                                            MoriGlyph("check",Modifier.size(13.dp),colors.onPrimary)
                                        }
                                        else->Spacer(Modifier.size(17.dp))
                                    }
                                }
                            }
                        }
                    }
                    if(visibleRows.isNotEmpty()&&(partial||phase=="attention")&&status["detail"] is String){
                        Text(status["detail"].toString(),Modifier.padding(start=9.dp,end=9.dp,bottom=5.dp),
                            fontSize=13.sp,lineHeight=19.sp,color=if(partial)colors.onSurfaceVariant else colors.error)
                    }
                    if(visibleRows.isNotEmpty())HorizontalDivider(Modifier.padding(vertical=12.dp),color=colors.outlineVariant)
                    if(!showNearby){
                        OutlinedButton(onClick={requestChange("")},enabled=!busy&&choosing.isEmpty(),
                            shape=RoundedCornerShape(10.dp),contentPadding=PaddingValues(horizontal=14.dp)){
                            Text("＋",fontSize=18.sp)
                            Spacer(Modifier.width(6.dp))
                            Text("连接新设备")
                        }
                    }else NearbyChoices(request,enabled=!busy&&choosing.isEmpty(),onWifiOpened=onWifiOpened)
                    if(error.isNotBlank())Text(error,Modifier.padding(top=12.dp),fontSize=13.sp,color=colors.error)
                }
            }
        }
    }
    discardFor?.let{id->
        val target=rows.firstOrNull{it.id==id}
        AlertDialog(onDismissRequest={discardFor=null},shape=RoundedCornerShape(18.dp),
            containerColor=colors.surface,
            title={Text(when{ id.isEmpty()->"连接新电脑？";target==null->"电脑已移除";else->"切换到「${target.name}」？" })},
            text={Text(if(id.isNotEmpty()&&target==null)"请重新选择电脑。" else "切换电脑后，未保存的待办和附件会丢失。")},
            confirmButton={TextButton(enabled=!busy&&!pairing&&(id.isEmpty()||target!=null),
                onClick={discardFor=null;choose(id)}){
                Text(if(id.isEmpty())"继续连接" else "放弃并切换",color=colors.error)
            }},
            dismissButton={TextButton(onClick={discardFor=null}){Text("取消")}}
        )
    }
}

@Composable private fun NearbyChoices(request:NearbyPresentation,enabled:Boolean,onWifiOpened:()->Unit){
    val context=LocalContext.current
    val colors=MaterialTheme.colorScheme
    val focus=LocalFocusManager.current
    val state=request.state
    val revision=request.revision
    var address by remember{mutableStateOf("")}
    var manual by remember{mutableStateOf(false)}
    var message by remember(revision,state.scan==NearbyScan.OFFLINE){mutableStateOf("")}
    fun retry(){
        manual=false
        if(!NearbyConnect.retryIfCurrent(context,revision,discoveryPorts))message="连接请求已变化，请重新核对。"
    }
    fun submit(){
        val host=address.trim()
        if(!enabled||host.isEmpty()||state.scan==NearbyScan.DIRECT)return
        message=when{
            !DiscoveryProof.privateAddress(host)->"请输入电脑配对窗口中的局域网 IP。"
            !NearbyConnect.probeHost(context,revision,host,additionalPorts=discoveryPorts)->"连接状态已变化，请重试。"
            else->{focus.clearFocus();""}
        }
    }
    when(state.phase){
        "done"->Text("已连接 "+state.name,fontSize=15.sp,fontWeight=FontWeight.Medium)
        "connecting","waiting","confirm"->{
            Text(state.name,fontSize=18.sp,fontWeight=FontWeight.SemiBold)
            Text(state.message,Modifier.padding(top=8.dp),fontSize=13.sp,color=colors.onSurfaceVariant)
            if(state.comparison.isNotEmpty()){
                Surface(Modifier.padding(top=16.dp),shape=RoundedCornerShape(13.dp),color=colors.secondaryContainer,
                    border=BorderStroke(1.dp,colors.primary.copy(alpha=.32f))){
                    SelectionContainer {
                        Text(state.comparison,Modifier.padding(horizontal=18.dp,vertical=14.dp),color=colors.primary,
                            fontSize=if(state.comparison.length>12)19.sp else 26.sp,letterSpacing=1.sp,
                            fontWeight=FontWeight.SemiBold)
                    }
                }
            }
            val seconds by produceState(0L,revision,state.deadline){
                if(state.deadline!=0L)do{
                    value=((state.deadline-SystemClock.elapsedRealtime()+999L)/1000L).coerceAtLeast(0)
                    if(value>0L)delay(1000L)
                }while(value>0L)
            }
            if(seconds>0)Text("$seconds 秒内确认",Modifier.padding(top=10.dp),fontSize=13.sp,color=colors.onSurfaceVariant)
            val confirm=state.phase=="confirm"
            Row(Modifier.padding(top=20.dp),horizontalArrangement=Arrangement.spacedBy(12.dp)){
                if(confirm)Button(
                    enabled=enabled&&state.comparison.isNotEmpty()&&seconds>0,
                    onClick={if(!NearbyConnect.confirmIfCurrent(revision))message="连接请求已变化，请重新核对。"},
                    shape=RoundedCornerShape(12.dp),modifier=Modifier.heightIn(min=48.dp)
                ){Text("一致，连接")}
                TextButton(onClick=::retry){Text(if(confirm)"拒绝"else"取消连接")}
            }
        }
        else->{
            val probing=state.scan==NearbyScan.DIRECT
            val nearby=state.peers.isNotEmpty()
            val failed=state.phase=="error"
            val lookup=when{
                nearby->"选择附近的电脑"
                failed->"连接未完成"
                state.scan==NearbyScan.OFFLINE->"等待网络连接"
                state.scan==NearbyScan.EMPTY->"暂未发现电脑"
                probing->"正在连接"
                else->"正在查找附近的电脑…"
            }
            Text(lookup,Modifier.semantics{liveRegion=LiveRegionMode.Polite},
                fontSize=16.sp,fontWeight=FontWeight.SemiBold)
            if(!nearby){
                Text(state.message.ifBlank{"在电脑端打开「设备」→「连接手机」"},Modifier.padding(top=6.dp),
                    fontSize=13.sp,lineHeight=19.sp,color=if(failed)colors.error else colors.onSurfaceVariant)
            }
            state.peers.forEach{peer->
                Surface(Modifier.padding(top=8.dp).fillMaxWidth(),color=colors.background,shape=RoundedCornerShape(12.dp),
                    border=BorderStroke(.75.dp,colors.outlineVariant)){
                    Row(Modifier.clickable(enabled=enabled){
                        if(!NearbyConnect.chooseIfCurrent(context,revision,peer.host+":"+peer.port))
                            message="设备已不在附近列表，请重新查找。"
                    }.heightIn(min=60.dp).padding(horizontal=12.dp),verticalAlignment=Alignment.CenterVertically){
                        Surface(shape=RoundedCornerShape(10.dp),color=colors.surface,border=BorderStroke(.75.dp,colors.outlineVariant)){
                            Box(Modifier.size(36.dp),contentAlignment=Alignment.Center){MoriGlyph("computer",Modifier.size(19.dp),colors.primary)}
                        }
                        Column(Modifier.padding(horizontal=14.dp).weight(1f)){
                            Text(peer.name,maxLines=2,overflow=TextOverflow.Ellipsis,fontSize=15.sp,fontWeight=FontWeight.Medium)
                            if(state.peers.count{it.name.equals(peer.name,true)}>1){
                                Text(peer.host,fontSize=12.sp,color=colors.onSurfaceVariant)
                            }
                        }
                        MoriGlyph("next",Modifier.size(16.dp),colors.onSurfaceVariant)
                    }
                }
            }
            if(!nearby && state.scan==NearbyScan.OFFLINE){
                OutlinedButton(enabled=enabled,shape=RoundedCornerShape(12.dp),
                    modifier=Modifier.padding(top=14.dp).fillMaxWidth().heightIn(min=48.dp),
                    onClick={
                        message=""
                        runCatching{context.startActivity(Intent(Settings.ACTION_WIFI_SETTINGS))}
                            .onSuccess{onWifiOpened()}
                            .onFailure{message="请在系统设置中连接 Wi-Fi。"}
                    }){Text("打开 Wi-Fi 设置")}
            }else if(!manual && !nearby && (failed || state.scan==NearbyScan.EMPTY)){
                Row(Modifier.padding(top=8.dp),horizontalArrangement=Arrangement.spacedBy(8.dp)){
                    if(failed)TextButton(onClick=::retry,enabled=enabled){Text("重新查找")}
                    TextButton(enabled=enabled,onClick={manual=true}){
                        Text("手动连接",color=colors.onSurfaceVariant)
                    }
                }
            }else if(manual && !nearby && state.scan!=NearbyScan.OFFLINE){
                Text("电脑配对窗口 → 查看连接地址",Modifier.padding(top=12.dp),fontSize=13.sp,
                    color=colors.onSurfaceVariant)
                val field=remember{FocusRequester()}
                Row(Modifier.padding(top=12.dp),verticalAlignment=Alignment.CenterVertically){
                    OutlinedTextField(address,{if(it.length<=40){address=it;message=""}},
                        Modifier.weight(1f).focusRequester(field),singleLine=true,enabled=enabled&&!probing,
                        placeholder={Text("电脑 IP")},keyboardOptions=KeyboardOptions(keyboardType=KeyboardType.Uri,
                            imeAction=ImeAction.Done,autoCorrectEnabled=false),keyboardActions=KeyboardActions(onDone={submit()}),
                        shape=RoundedCornerShape(12.dp),colors=workspaceFieldColors())
                    Spacer(Modifier.width(8.dp))
                    Button(onClick=::submit,enabled=enabled&&!probing&&address.isNotBlank(),
                        modifier=Modifier.heightIn(min=48.dp),shape=RoundedCornerShape(12.dp)){Text("连接")}
                }
                LaunchedEffect(field){if(!probing)field.requestFocus()}
                if(!probing)TextButton(onClick={manual=false;message="";if(failed)retry()}){
                    Text("返回查找")
                }
            }
        }
    }
    if(message.isNotEmpty())Text(message,Modifier.padding(top=12.dp),fontSize=13.sp,color=colors.error)
}
