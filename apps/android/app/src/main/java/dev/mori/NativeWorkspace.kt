package dev.mori

import android.app.KeyguardManager
import kotlin.math.roundToInt
import android.view.HapticFeedbackConstants
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.graphics.drawscope.withTransform
import android.content.Context
import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.*
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

/** Ordinals are shared with mori_workspace::Page. Saved state contains routing only. */
internal enum class HomePage(val title:String) {
    Todo("待办"), Clipboard("剪贴板"), Library("电脑浏览手机文件"), Setup("后台与权限"),
    Updates("软件更新"), Diagnostics("连接自检"), Messages("电脑消息"), Settings("设置"),
    Files("文件"), Storage("存储与清理")
}

internal data class TodoDestination(val id:String,val day:String,val widget:Boolean=false,val routine:Boolean=false){
    companion object{
        fun from(target:Map<String,*>?):TodoDestination?{
            val id=target?.get("id") as? String?:return null
            val day=target["day"] as? String?:return null
            if(!TodoState.identifier.matches(id)||!TodoState.validDay(day))return null
            return TodoDestination(id,day,target["original"]!=true,target["kind"]=="routine")
        }
    }
}

internal class HomeState {
    var location by mutableIntStateOf(MoriWorkspace.homeRoute(0,0,0))
        private set
    val page get()=HomePage.entries[location and 15]
    val content get()=HomePage.entries[(location shr 4) and 15]
    var ready by mutableStateOf(false)
    var visible by mutableStateOf(false)
    var failure by mutableStateOf(false)
    var target by mutableStateOf<TodoDestination?>(null)
    var reminderInbox by mutableStateOf<Long?>(null)
    var serial by mutableLongStateOf(0L)
    var pending by mutableStateOf<Intent?>(null)
    private fun apply(op:Int,value:Int=0) {
        serial++
        pending=null
        target=null
        reminderInbox=null
        location=MoriWorkspace.homeRoute(location,op,value)
    }
    fun restore(value:Int){location=MoriWorkspace.homeRoute(value,4,0)}
    fun select(page:HomePage)=apply(1,page.ordinal)
    fun back()=apply(3)
    fun messageSettings(){
        if(content!=HomePage.Messages)arrive(HomePage.Messages)
        select(HomePage.Settings)
    }
    fun clearPrivate(){location=MoriWorkspace.homeRoute(location,5,0);target=null;reminderInbox=null}
    fun enqueue(intent:Intent) { serial++;pending=Intent(intent);target=null;reminderInbox=null }
    fun destination(intent:Intent):HomePage {
        var flags=0
        val names=arrayOf("openTodos","openClipboard","openLibrary","openSetup","openUpdates",
            "openDiagnostics","openMessages","openMessageSettings","openFiles")
        names.forEachIndexed { i,key->if(intent.getBooleanExtra(key,false))flags=flags or (1 shl i) }
        if(intent.getBooleanExtra("openCompanion",false))flags=flags or 128
        return HomePage.entries[MoriWorkspace.page(flags)]
    }
    fun arrive(page:HomePage,destination:TodoDestination?=null) { apply(2,page.ordinal);target=destination }
}

/** Every UI read/write is tied to the same active peer, unlock and visibility lifetime. */
internal class HomeScope(val context:Context,val peer:String,val generation:Long,private val state:HomeState) {
    @Volatile var active=true
    fun present(page:HomePage)=active&&state.visible&&state.ready&&!state.failure&&state.page==page&&
        peer==RememberedComputers.active.value&&generation==Bridge.presentationGeneration.get()
    fun current():Boolean {
        val flags=(if(active&&state.visible&&state.ready&&!state.failure)1 else 0) or
            (if(!context.getSystemService(KeyguardManager::class.java).isKeyguardLocked)2 else 0) or
            (if(peer.isNotEmpty()&&RememberedComputers.active.value==peer)4 else 0) or
            (if(Bridge.paired(context)&&runCatching{transferPeer(context)}.getOrNull()==peer)8 else 0)
        return MoriWorkspace.homeCurrent(flags,generation,Bridge.presentationGeneration.get())
    }
    fun filesCurrent():Boolean{
        if(peer.isNotEmpty())return current()
        return active&&state.ready&&state.visible&&!state.failure&&!Bridge.paired(context)&&
            RememberedComputers.active.value.isEmpty()&&generation==Bridge.presentationGeneration.get()&&
            !context.getSystemService(KeyguardManager::class.java).isKeyguardLocked
    }
    fun checkCurrent(){ check(current()){"电脑已切换，请重新操作"} }
}

@JvmInline
private value class Frame(val bits:Long) {
    fun has(bit:Int)=bits and (1L shl bit)!=0L
    val welcome get()=has(4)
    val settings get()=has(6)
    val inset get()=((bits ushr 28) and 255).toInt().dp
    val header get()=((bits ushr 36) and 255).toInt().dp
    val bottom get()=((bits ushr 44) and 255).toInt().dp
    val selected get()=(bits.toInt() shr 2) and 3
    val pages get()=(0..2).mapNotNull { HomePage.entries.getOrNull((bits ushr (16+4*it)).toInt() and 15) }
}
internal val homeCurve=Easing{ MoriWorkspace.homeEase(false,it.toDouble()).toFloat() }
private val homeSpring=Easing{ MoriWorkspace.homeEase(true,it.toDouble()).toFloat() }
private val LocalArtwork=staticCompositionLocalOf<WorkspaceArtwork?> { null }

// The selection indicator uses a two-segment, emphasized curve. Opacity
// finishes in 100 ms independently of its 220 ms horizontal expansion.
private val firstArc = CubicBezierEasing(.3f, 0f, .8f, .15f)
private val lastArc = CubicBezierEasing(.05f, .7f, .1f, 1f)
private fun indicatorWidth(t:Float):Float {
    if(t<=0f)return 0f
    val progress=if(t<1f/6f) .4f*firstArc.transform(t*6f)
        else .4f+.6f*lastArc.transform(((6f*t-1f)/5f).coerceIn(0f,1f))
    return .4f+.6f*progress
}

@Composable private fun Feature(page:HomePage,dp:Int,selected:Boolean?=null,selectedDp:Int=dp) {
    val sheet=LocalArtwork.current ?: rememberArtwork(R.drawable.workspace_navigation,96)
    val tile=when(page){
        HomePage.Todo -> 0
        HomePage.Clipboard -> 1
        HomePage.Files -> 2
        HomePage.Settings -> 3
        HomePage.Messages -> 4
        else -> 5
    }
    val resting=if(selected==null)dp.dp else (dp*.94f).dp
    val active=(selectedDp*1.04f).dp
    val target=if(selected==true)1f else 0f
    val transition=if(selected!=null)rowMotion(target,180,homeSpring)else null
    val pixels=with(LocalDensity.current){(if(selected==true)active else resting).roundToPx()}
    val image=remember(sheet,tile,pixels){sheet.tile(tile,pixels)}
    Canvas(Modifier.size(if(selected==null)dp.dp else 26.dp)){
        val fraction=transition?.value?:target
        val alpha=if(selected==null)1f else .83f+.17f*fraction.coerceIn(0f,1f)
        if(fraction==target){
            // One-to-one on the pixel grid while still. Only animation
            // frames need a fractional transform.
            drawImage(image,dstSize=IntSize(pixels,pixels),
                dstOffset=IntOffset(((size.width-pixels)*.5f).roundToInt(),((size.height-pixels)*.5f).roundToInt()),
                alpha=alpha,filterQuality=FilterQuality.Low)
        }else{
            val edge=resting.toPx()+(active.toPx()-resting.toPx())*fraction
            withTransform({
                translate((size.width-edge)*.5f,(size.height-edge)*.5f)
                scale(edge/image.width,edge/image.height,Offset.Zero)
            }){drawImage(image,alpha=alpha)}
        }
    }
}

// Start the incoming page's clock on activation. The tab can paint its
// selection before a LazyColumn measures the destination. No timer delay,
// offscreen page, captured pixels or background reads of the next page.
private class TabMotion(private val scope:CoroutineScope) {
    class Tap(val from:HomePage,val to:HomePage,val serial:Long,val spec:Int,initial:Float) {
        val fraction=Animatable(initial)
        var job:Job?=null
    }
    // A tap can arrive between changing the route and laying out the new
    // tabs. Keep the pending tap on this owner, not on the outgoing slot.
    var queued by mutableStateOf<Tap?>(null)
        private set
    private var current:Tap?=null
    fun discard(){queued?.job?.cancel();queued=null}
    fun stop(){discard();current?.job?.cancel();current=null}
    fun start(from:HomePage,to:HomePage,serial:Long) {
        discard()
        val initial=current?.takeIf{it.to==from&&it.job?.isActive==true}
            ?.fraction?.value?.coerceIn(.5f,1f)?:0f
        val tap=Tap(from,to,serial,MoriWorkspace.homeMotion(from.ordinal,to.ordinal,false),initial)
        queued=tap
        tap.job=scope.launch(start=CoroutineStart.UNDISPATCHED){
            tap.fraction.animateTo(1f,tween(if(initial>0f)100 else tap.spec and 65535,easing=homeCurve))
        }
    }
    fun commit(tap:Tap,owner:HomeScope,state:HomeState,go:(HomePage)->Unit){
        if(queued!==tap)return
        if(state.serial!=tap.serial||!owner.present(tap.from)){discard();return}
        // A rejected or superseded tap must never freeze the active page
        // half-transparent. Only retire its clock on a committed change.
        queued=null
        current?.job?.cancel()
        current=tap
        go(tap.to)
    }
    fun progress(from:HomePage,to:HomePage,serial:Long):Animatable<Float,AnimationVector1D>?=
        current?.takeIf{it.serial+1==serial&&it.to==to&&it.from==from}?.fraction
}

@Composable private fun HomeTabs(frame:Frame,top:Boolean,owner:HomeScope,state:HomeState,
    motion:TabMotion,go:(HomePage)->Unit) {
    val colors=MaterialTheme.colorScheme
    val tap=motion.queued
    if(tap!=null)SideEffect{motion.commit(tap,owner,state,go)}
    fun choose(page:HomePage){
        if(page==state.page){motion.discard();return}
        if(!android.animation.ValueAnimator.areAnimatorsEnabled()){
            motion.discard()
            go(page)
        }else motion.start(state.page,page,state.serial)
    }
    val pages=remember(frame.bits shr 16 and 0xfffL){frame.pages}
    if(!top){
        val view=LocalView.current
        Row(Modifier.fillMaxWidth().height(frame.bottom).background(colors.surface).drawWithCache{
            val depth=12.dp.toPx()
            val shade=Brush.verticalGradient(listOf(Color.Transparent,Color(0x07101827)),-depth,0f)
            val line=(.75.dp.toPx()).roundToInt().coerceAtLeast(1).toFloat()
            onDrawBehind{
                drawRect(shade,Offset(0f,-depth),Size(size.width,depth))
                drawRect(colors.outlineVariant.copy(alpha=.68f),size=Size(size.width,line))
            }
        },
            verticalAlignment=Alignment.CenterVertically){
            pages.forEachIndexed { i,p->
                val selected=if(tap!=null)tap.to==p else frame.selected==i
                val interaction=remember{androidx.compose.foundation.interaction.MutableInteractionSource()}
                val pressed by interaction.collectIsPressedAsState()
                val target=if(selected)1f else 0f
                val highlight=rowMotion(target,220,LinearEasing)
                val fade=rowMotion(target,110,LinearEasing)
                val press=rowMotion(if(pressed)1f else 0f,if(pressed)75 else 140)
                Column(Modifier.weight(1f).fillMaxHeight()
                    .selectable(selected,interactionSource=interaction,
                        indication=null,role=Role.Tab,onClick={
                            if(!selected)view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                            choose(p)
                        }),
                    horizontalAlignment=Alignment.CenterHorizontally,
                    verticalArrangement=Arrangement.Center){
                    // Paint the actual bounds. Scaling a rounded layer
                    // squashes its corners and keeps a transparent layer alive.
                    Box(Modifier.size(64.dp,32.dp).drawBehind{
                        val progress=highlight?.value?:target
                        val opacity=fade?.value?:target
                        val radius=14.dp.toPx()
                        if(progress>0f && opacity>0f){
                            val width=size.width*indicatorWidth(progress)
                            drawRoundRect(colors.secondaryContainer,Offset((size.width-width)*.5f,0f),
                                Size(width,size.height),CornerRadius(minOf(radius,width/2)),alpha=opacity)
                        }
                        val down=press?.value?:0f
                        if(down>0f)drawRoundRect(colors.onSurface,cornerRadius=CornerRadius(radius),alpha=.07f*down)
                    },contentAlignment=Alignment.Center){
                        Feature(p,22,selected,selectedDp=23)
                    }
                    Spacer(Modifier.height(4.dp))
                    Text(p.title,style=MaterialTheme.typography.labelSmall,fontSize=12.sp,lineHeight=16.8.sp,maxLines=1,
                        fontWeight=if(selected)FontWeight.SemiBold else FontWeight.Medium,
                        color=if(selected)colors.primary else colors.onSurfaceVariant)
                }
            }
        }
    }else Row(horizontalArrangement=Arrangement.spacedBy(4.dp)){
        pages.forEachIndexed { i,p->
            val selected=if(tap!=null)tap.to==p else frame.selected==i
            val amount=rowMotion(if(selected)1f else 0f,150)
            Row(Modifier.height(44.dp).clip(RoundedCornerShape(13.dp))
                .drawBehind{
                    val alpha=amount?.value?:if(selected)1f else 0f
                    if(alpha>0f)drawRect(colors.secondaryContainer,alpha=alpha)
                }
                .selectable(selected,role=Role.Tab,onClick={choose(p)})
                .padding(horizontal=if(frame.has(8))10.dp else 15.dp),
                verticalAlignment=Alignment.CenterVertically){
                if(!frame.has(9)){Feature(p,22,selected);Spacer(Modifier.width(7.dp))}
                Text(p.title,style=MaterialTheme.typography.labelLarge,fontSize=14.sp,fontWeight=FontWeight.Medium,maxLines=1,
                    color=if(selected)colors.primary else colors.onSurfaceVariant)
            }
        }
    }
}

/** Same 190 × 106 logical canvas as the original pairing illustration.
 * The logo uses the existing application artwork in both themes. */
@Composable private fun PairingArtwork() {
    val dark=MaterialTheme.colorScheme.background.luminance()<.5f
    val ink=if(dark)Color(0xff8998b2) else Color(0xff4b6080)
    val frame=if(dark)Color(0xff172337) else Color(0xfff8fbff)
    val glass=if(dark)Color(0xff2d415d) else Color(0xffdae8ff)
    Box(Modifier.size(190.dp,106.dp)){
        Canvas(Modifier.matchParentSize()){
            val canvas=drawContext.canvas
            canvas.save()
            canvas.scale(size.width/190f,size.height/106f)
            fun box(x:Float,y:Float,w:Float,h:Float,r:Float,color:Color){
                drawRoundRect(color,androidx.compose.ui.geometry.Offset(x,y),androidx.compose.ui.geometry.Size(w,h),
                    androidx.compose.ui.geometry.CornerRadius(r))
            }
            box(59f,78f,14f,15f,2f,ink)
            box(42f,91f,48f,4f,2f,ink)
            box(2f,3f,128f,80f,10f,ink)
            box(5f,6f,122f,74f,7f,frame)
            box(9f,10f,114f,66f,5f,glass)
            box(145f,26f,42f,77f,10f,ink)
            box(148f,29f,36f,71f,7f,frame)
            box(151f,32f,30f,65f,5f,glass)
            box(160f,30f,12f,3f,1.5f,ink)
            box(159f,95f,14f,2f,1f,ink)
            box(155f,47f,22f,21f,5f,Color(0xff2b65eb))
            box(159f,53f,14f,2.4f,1.2f,Color.White)
            box(159f,59f,9f,2.4f,1.2f,Color.White)
            repeat(4){
                val at=androidx.compose.ui.geometry.Offset(101f+12f*it,54f)
                drawCircle(frame,5f,at)
                drawCircle(if(dark)Color(0xff60e2bc) else Color(0xff119f81),3.1f,at)
            }
            canvas.restore()
        }
        Image(painterResource(R.drawable.mori_logo),null,Modifier.offset(48.dp,24.dp).size(36.dp))
    }
}

@Composable private fun Welcome(connect:@Composable ()->Unit) {
    Box(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),contentAlignment=Alignment.Center){
        Column(Modifier.widthIn(max=440.dp),horizontalAlignment=Alignment.CenterHorizontally){
            PairingArtwork()
            Spacer(Modifier.height(20.dp))
            Text("跨设备传文件、同步待办",fontSize=18.sp,fontWeight=FontWeight.SemiBold,textAlign=androidx.compose.ui.text.style.TextAlign.Center)
            Spacer(Modifier.height(9.dp))
            Text("手机和电脑连入同一网络\n电脑端打开「设备」→「连接手机」",fontSize=13.5.sp,lineHeight=22.sp,
                color=MaterialTheme.colorScheme.onSurfaceVariant,textAlign=androidx.compose.ui.text.style.TextAlign.Center)
            Spacer(Modifier.height(22.dp))
            connect()
        }
    }
}

// Only the next navigation reads this value. Committing the current page
// should not invalidate the first frame of its own transition.
private class LastPage(var value:HomePage)

/** The outgoing subtree is disposed before the new page starts animating. */
@Composable private fun Entry(page:HomePage,state:HomeState,motion:TabMotion,content:@Composable ()->Unit) {
    val previous=remember { LastPage(page) }
    val spec=remember(page){MoriWorkspace.homeMotion(previous.value.ordinal,page.ordinal,!android.animation.ValueAnimator.areAnimatorsEnabled())}
    SideEffect{previous.value=page}
    val duration=spec and 65535
    val shift=(spec shr 16).toByte()
    val opacity=(spec ushr 24)/100f
    val tab=remember(page){if(duration==0)null else motion.progress(previous.value,page,state.serial)}
    val transition=tab?:remember(page){Animatable(if(duration==0)1f else 0f)}
    if(tab==null&&duration>0)LaunchedEffect(page){transition.animateTo(1f,tween(duration,easing=homeCurve))}
    Box(Modifier.fillMaxSize().graphicsLayer{
        val t=transition.value
        translationX=shift.toInt()*density*(1f-t)
        alpha=opacity+(1f-opacity)*t
    }){content()}
}

// Page changes only invalidate the active pane and its back/attachment
// handlers. Leave the device session, artwork and permission observers alone.
@Composable private fun PageHandlers(state:HomeState,owner:HomeScope,memory:HomeMemory){
    TaskViewer(owner,memory.filesInTodo,owner.present(HomePage.Todo))
    BackHandler(state.page!=HomePage.Todo){state.back()}
}

// Use the content constraints after system bars, cutouts, tabs and IME
// padding. Height only changes density, never the file grid's columns.
internal data class WorkspaceSize(val width:Float,val compact:Boolean,val scale:Float){
    val textWidth get()=width/scale
    val fileInset get()=if(width>=820f)36 else if(textWidth<372f)12 else 20
    val fileColumns:Int get(){
        val room=width-2*fileInset
        if(room<275*scale)return 1
        val preferred=if(room<720)2 else (room/440).toInt().coerceIn(3,5)
        return minOf(preferred,(room/(137.5f*scale)).toInt().coerceAtLeast(1))
    }
    fun showFileFooter(typing:Boolean)=!typing || width>=820f && !compact
}

@Composable internal fun NativeWorkspace(
    state:HomeState, workspace:WorkspaceMemory, onSetup:()->Unit, onNavigate:(HomePage)->Unit,
    maintenance:@Composable (HomePage,HomeScope)->Unit
){
    // The device chooser stays alive while the pairing transaction is committing.
    // Rebind the shell only once it closes, and only for a changed workspace.
    // This also re-subscribes to the committed state after first pairing.
    var bound by remember { mutableLongStateOf(Bridge.presentationGeneration.get()) }
    var setupOffer by remember { mutableStateOf<Long?>(null) }
    key(bound) {
        WorkspaceBody(state, workspace, onSetup, onNavigate, maintenance, setupOffer,
            { setupOffer = it }, { bound = Bridge.presentationGeneration.get() })
    }
}

@Composable private fun WorkspaceBody(
    state:HomeState, workspace:WorkspaceMemory, onSetup:()->Unit, onNavigate:(HomePage)->Unit,
    maintenance:@Composable (HomePage,HomeScope)->Unit,
    setupOffer:Long?, changeOffer:(Long?)->Unit, onDeviceClosed:()->Unit
){
    val c=LocalContext.current
    val selected=RememberedComputers.active.collectAsState().value
    val paired=Bridge.pairing.collectAsState().value
    val devices=RememberedComputers.rows.collectAsState().value
    val connection by Bridge.state.collectAsState()
    val epoch=Bridge.workspaceEpoch.collectAsState().value
    val mirror by remember { MirrorService.state.map{it.active to it.needsConsent}.distinctUntilChanged() }
        .collectAsState(MirrorService.state.value.let{it.active to it.needsConsent})
    val received by remember {FileReceiveManager.recent.map{it.isNotEmpty()}.distinctUntilChanged()}.collectAsState(FileReceiveManager.recent.value.isNotEmpty())
    val sent by remember {SentFiles.files.map{it.isNotEmpty()}.distinctUntilChanged()}.collectAsState(SentFiles.files.value.isNotEmpty())
    val colors=MaterialTheme.colorScheme
    val memory=remember(workspace,selected,epoch){workspace.bind(selected,epoch)}
    val owner=remember(selected,epoch){HomeScope(c.applicationContext,selected,epoch,state)}
    // Keep only the discovery request across the trip to system settings.
    // The dialog, scan and any pairing challenge still stop in the background.
    var resumeDiscovery by remember(owner){ mutableStateOf(false) }
    val mirrorSheet=remember(owner){mutableStateOf(false)}
    val tabScope=rememberCoroutineScope()
    val tabMotion=remember(owner){TabMotion(tabScope)}
    DisposableEffect(owner,state.visible){onDispose{tabMotion.stop()}}
    DisposableEffect(owner){onDispose{owner.active=false}}
    val symbols=if(!state.visible)null else remember(c){
        lazy(LazyThreadSafetyMode.NONE){WorkspaceArtwork(ImageBitmap.imageResource(c.resources,R.drawable.workspace_symbols),72)}
    }
    key(selected,epoch){
        ClipRemovalEffect(owner,memory)
        CompositionLocalProvider(LocalSymbolSheet provides symbols){
            TaskEditor(owner,memory,state.visible&&state.ready&&!state.failure)
            PageHandlers(state,owner,memory)
        }
    }
    val density=LocalDensity.current
    val bars=WindowInsets.systemBars.union(WindowInsets.displayCutout)
    val flags=7 or (if(devices.isNotEmpty()||paired)8 else 0) or
        (if(!state.visible)16 else 0) or (if(state.failure)32 else 0) or
        (if(received||sent)64 else 0) or 128 or (if(mirror.second)256 else 0)
    val go:(HomePage)->Unit=remember(state,onNavigate){
        {destination->if(destination!=state.page)onNavigate(destination)}
    }
    Surface(Modifier.fillMaxSize(),color=colors.background){
        if(!state.ready||!state.visible||state.failure){
            Box(Modifier.fillMaxSize(),contentAlignment=Alignment.Center){
                if(state.failure)Text("无法读取已有设备信息，请重新打开 Mori。")
                else if(state.visible)CircularProgressIndicator()
            }
            return@Surface
        }
        // The hidden workspace retains its draft and picker owners only.
        // Its rendered navigation tiles can be rebuilt from the bundled sheet.
        val icon=rememberArtwork(R.drawable.workspace_navigation,96)
        CompositionLocalProvider(LocalArtwork provides icon,LocalSymbolSheet provides symbols){
            var devicesOpen by remember { mutableStateOf(resumeDiscovery) }
            val request by DeviceMenuCommands.pending.collectAsState()
            LaunchedEffect(request) {
                if (request) {
                    devicesOpen = true
                    DeviceMenuCommands.pending.value = false
                }
            }
            val status = deviceStatus(paired,devicesOpen)
            if (devicesOpen) DevicePanel(
                connection.busy || memory.writingTask.value || memory.editorSaving.value,
                status,{changeOffer(Bridge.presentationGeneration.get())},memory.hasPendingTask(),
                resumeDiscovery,{resumeDiscovery=true}
            ) {
                devicesOpen = false
                resumeDiscovery = false
                onDeviceClosed()
            }
            BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(bars)){
                val page=state.page
                val frame=remember(state.location,flags,maxWidth,maxHeight,density.fontScale){
                    Frame(MoriWorkspace.homeFrame(state.location,flags,maxWidth.value.toDouble(),
                        maxHeight.value.toDouble(),14.0*density.fontScale))
                }
                if(frame.bits<0)return@BoxWithConstraints
                val deviceMenu:@Composable (Boolean)->Unit={welcome->
                    DeviceTrigger(paired,connection.busy,welcome,devicesOpen,status) { devicesOpen=true }
                }
                Column(Modifier.fillMaxSize()){
                    Row(Modifier.fillMaxWidth().background(colors.surface).heightIn(min=frame.header)
                        .padding(start=frame.inset-6.dp,end=frame.inset-8.dp),verticalAlignment=Alignment.CenterVertically){
                        when{
                            frame.settings||page==HomePage.Messages->{
                                val back=when(page){
                                    HomePage.Messages->"返回"
                                    HomePage.Settings->if(!paired&&devices.isEmpty())"返回首页" else "返回"+state.content.title
                                    else->"返回设置"
                                }
                                MoriToolbarButton(back,onClick=state::back){MoriGlyph("back",Modifier.size(21.dp))}
                                Spacer(Modifier.width(4.dp))
                                if(page==HomePage.Messages&&devices.isNotEmpty()){
                                    Box(Modifier.weight(1f)){deviceMenu(false)}
                                }else Text(page.title,Modifier.weight(1f),fontSize=17.sp,fontWeight=FontWeight.SemiBold,maxLines=1,overflow=TextOverflow.Ellipsis)
                            }
                            frame.welcome->{
                                Image(painterResource(R.drawable.mori_logo),null,Modifier.size(32.dp))
                                Text("Mori",Modifier.padding(start=9.dp).weight(1f),fontSize=18.sp,fontWeight=FontWeight.SemiBold)
                            }
                            frame.has(12)->Box(Modifier.weight(1f)){deviceMenu(false)}
                            frame.has(11)->{HomeTabs(frame,true,owner,state,tabMotion,go);Spacer(Modifier.weight(1f))}
                            else->Spacer(Modifier.weight(1f))
                        }
                        if(frame.has(13))deviceMenu(false)
                        if(frame.has(14)){
                            key(owner){
                                MirrorSourceAction(owner,devices.firstOrNull{it.id==owner.peer}?.name.orEmpty(),
                                    paired&&!connection.busy,mirror.first,mirror.second,mirrorSheet){
                                    Feature(HomePage.Library,24)
                                }
                            }
                        }
                        if(frame.has(15))MoriToolbarButton("结束投屏",onClick={MirrorService.stop(c)}){MoriGlyph("close")}
                        if(!frame.settings)MoriToolbarButton("设置",onClick={go(HomePage.Settings)}){Feature(HomePage.Settings,24)}
                    }
                    HorizontalDivider(color=colors.outlineVariant.copy(alpha=.78f),thickness=1.dp)
                    // Like the original 3dp feedback slot, reserve it even
                    // when idle. Short operations never flash a progress bar.
                    var showProgress by remember{mutableStateOf(false)}
                    LaunchedEffect(connection.busy){
                        showProgress=false
                        if(connection.busy){kotlinx.coroutines.delay(220);showProgress=true}
                    }
                    val feedbackHeight=with(density){
                        (slot(frame.header,4.dp).roundToPx()-1.dp.roundToPx()).coerceAtLeast(1).toDp()
                    }
                    Box(Modifier.height(feedbackHeight).fillMaxWidth()){
                        if(showProgress&&android.animation.ValueAnimator.areAnimatorsEnabled()){
                            LinearProgressIndicator(Modifier.fillMaxSize(),color=colors.primary,trackColor=colors.outlineVariant)
                        }else HorizontalDivider(thickness=1.dp,color=if(showProgress)colors.primary else colors.outlineVariant)
                    }
                    // The bottom bar stays at the bottom of the window. An
                    // IME covers it, so count that space only once. Applying
                    // both heights left a dead strip above the keyboard.
                    val bottomBar=if(frame.has(10))frame.bottom else 0.dp
                    BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().background(colors.background)
                        .consumeWindowInsets(PaddingValues(bottom=bottomBar)).imePadding()){
                        val textScale=with(density){14.sp.toDp().value/14f}
                        val short=maxHeight<360.dp
                        val pane=remember(maxWidth,short,textScale){WorkspaceSize(maxWidth.value,short,textScale)}
                        key(selected,epoch){
                            Entry(page,state,tabMotion){
                                when{
                                    frame.welcome->Welcome{deviceMenu(true)}
                                    frame.settings->maintenance(page,owner)
                                    page==HomePage.Files->key(memory.transferOpens){NativeFiles(paired,owner,memory,pane)}
                                    !paired||selected.isEmpty()->Box(Modifier.fillMaxSize(),contentAlignment=Alignment.Center){deviceMenu(true)}
                                    page==HomePage.Todo->NativeTodos(owner,memory,state,frame.has(52),frame.has(53),pane)
                                    page==HomePage.Clipboard->NativeClipboard(owner,memory,pane)
                                    page==HomePage.Messages->NativeMessages(owner)
                                }
                            }
                        }
                        // Pairing already works in the foreground. Keep the user
                        // on their task and let them opt into background access.
                        if (setupOffer==epoch && paired && !devicesOpen && selected.isNotEmpty()) {
                            val offer=remember(owner){SnackbarHostState()}
                            // Keep the first task's editor, attachment row and Save reachable.
                            // Dismiss the hint when the user starts typing or changes page.
                            val gap=if(page==HomePage.Todo) 132.dp else 10.dp
                            val offeredOn=remember(offer){page}
                            val dismiss=page!=offeredOn || frame.settings || maxHeight<gap+112.dp ||
                                WindowInsets.ime.getBottom(density)>0
                            if(!dismiss)SnackbarHost(offer,Modifier.align(Alignment.BottomCenter)
                                .padding(horizontal=10.dp).padding(bottom=gap))
                            LaunchedEffect(offer,dismiss) {
                                if(dismiss){changeOffer(null);return@LaunchedEffect}
                                val result=offer.showSnackbar(
                                    "锁屏后也要同步？",
                                    actionLabel="设置后台",withDismissAction=true,duration=SnackbarDuration.Long
                                )
                                changeOffer(null)
                                if(result==SnackbarResult.ActionPerformed && owner.current())onSetup()
                            }
                        }
                    }
                    if(frame.has(10))HomeTabs(frame,false,owner,state,tabMotion,go)
                }
            }
        }
    }
}
