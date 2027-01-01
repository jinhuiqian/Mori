package dev.mori
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.WindowManager
import androidx.compose.foundation.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextMotion
import kotlin.math.roundToInt
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
private tailrec fun Context.owner():Activity?=when(this){is Activity->this;is ContextWrapper->baseContext.owner();else->null}
// Original Geist faces cover Latin and numbers. Android supplies CJK and emoji.
private val moriFamily = FontFamily(
    Font(R.font.mori_geist_regular, FontWeight.Normal),
    Font(R.font.mori_geist_medium, FontWeight.Medium),
    Font(R.font.mori_geist_semibold, FontWeight.SemiBold),
    Font(R.font.mori_geist_italic, FontWeight.Normal, FontStyle.Italic),
    Font(R.font.mori_geist_medium_italic, FontWeight.Medium, FontStyle.Italic),
    Font(R.font.mori_geist_semibold_italic, FontWeight.SemiBold, FontStyle.Italic),
)

private fun moriText(size: Int, weight: FontWeight = FontWeight.Normal): TextStyle {
    val line = when {
        size >= 20 -> 1.3f
        size >= 15 -> 1.5f
        else -> 1.4f
    }
    return TextStyle(fontFamily = moriFamily, fontSize = size.sp, lineHeight = line.em,
        fontWeight = weight, letterSpacing = 0.sp,
        // Keep the leading of Chinese fallback glyphs and Geist centred on
        // the same line. Use hinted text in controls, including after motion.
        platformStyle = PlatformTextStyle(includeFontPadding = false),
        lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
        textMotion = TextMotion.Static,
        fontFeatureSettings = if (size <= 14) "tnum" else null)
}

private val moriTypography = Typography(
    displayLarge = moriText(36, FontWeight.SemiBold),
    displayMedium = moriText(30, FontWeight.SemiBold),
    displaySmall = moriText(26, FontWeight.SemiBold),
    headlineLarge = moriText(26, FontWeight.SemiBold),
    headlineMedium = moriText(24, FontWeight.SemiBold),
    headlineSmall = moriText(22, FontWeight.SemiBold),
    titleLarge = moriText(20, FontWeight.SemiBold),
    titleMedium = moriText(16, FontWeight.Medium),
    titleSmall = moriText(15, FontWeight.SemiBold),
    // Original Android paragraphs inherit Material bodyMedium tracking.
    // Keep it in sp so display and accessibility scaling remain independent.
    bodyLarge = moriText(16).copy(letterSpacing=.25.sp),
    bodyMedium = moriText(15).copy(letterSpacing=.25.sp),
    bodySmall = moriText(13),
    labelLarge = moriText(14, FontWeight.Medium),
    labelMedium = moriText(13, FontWeight.SemiBold),
    labelSmall = moriText(12, FontWeight.SemiBold),
)

/** Quantize the endpoints of adjacent slots, not every width separately.
 * The latter accumulates a whole pixel every two rows on a 420 dpi display. */
internal fun androidx.compose.ui.unit.Density.slot(start:Dp,span:Dp):Dp =
    ((start+span).roundToPx()-start.roundToPx()).toDp()

@Composable fun MoriTheme(darkOverride:Boolean?=null,content:@Composable ()->Unit){val c=LocalContext.current
 val dark=darkOverride?:moriDark(c, LocalConfiguration.current)
 val light=remember { lightColorScheme(
  primary=Color(0xff2459bd),onPrimary=Color.White,primaryContainer=Color(0xff2d68df),onPrimaryContainer=Color.White,
  background=Color(0xfff2f5fa),surface=Color.White,onSurface=Color(0xff1d2a42),onBackground=Color(0xff1d2a42),
  surfaceContainer=Color(0xffe8eef6),onSurfaceVariant=Color(0xff58657a),outlineVariant=Color(0xffdce3ee),
  secondaryContainer=Color(0xffe6efff),onSecondaryContainer=Color(0xff1d2a42),
  outline=Color(0xffb9c7d9),surfaceContainerHigh=Color.White,surfaceContainerLow=Color.White,
  surfaceContainerHighest=Color(0xffe8eef6),surfaceVariant=Color(0xffe8eef6),surfaceTint=Color.White
 ) }
 val night=remember { darkColorScheme(
  primary=Color(0xff6da3ff),onPrimary=Color(0xff0b1b37),primaryContainer=Color(0xff2d68df),onPrimaryContainer=Color.White,
  background=Color(0xff0a0a0c),surface=Color(0xff111114),onSurface=Color(0xfff4f4f6),onBackground=Color(0xfff4f4f6),
  surfaceContainer=Color(0xff18181d),onSurfaceVariant=Color(0xff9e9ea8),outlineVariant=Color(0xff242429),
  secondaryContainer=Color(0xff182338),onSecondaryContainer=Color(0xffd5e4ff),
  outline=Color(0xff484851),surfaceContainerHigh=Color(0xff18181d),surfaceContainerLow=Color(0xff111114),
  surfaceContainerHighest=Color(0xff25252c),surfaceVariant=Color(0xff18181d),surfaceTint=Color(0xff111114)
 ) }
 val t by animateFloatAsState(if(dark)1f else 0f,tween(220,easing=homeCurve),label="theme")
 val colors=when(t){
  0f->light
  1f->night
  else->{
   fun shade(a:Color,b:Color)=androidx.compose.ui.graphics.lerp(a,b,t)
   (if(dark)night else light).copy(
    primary=shade(light.primary,night.primary),onPrimary=shade(light.onPrimary,night.onPrimary),
    background=shade(light.background,night.background),surface=shade(light.surface,night.surface),
    onBackground=shade(light.onBackground,night.onBackground),onSurface=shade(light.onSurface,night.onSurface),
    surfaceContainer=shade(light.surfaceContainer,night.surfaceContainer),onSurfaceVariant=shade(light.onSurfaceVariant,night.onSurfaceVariant),
    secondaryContainer=shade(light.secondaryContainer,night.secondaryContainer),outlineVariant=shade(light.outlineVariant,night.outlineVariant)
   )
  }
 }
 val window=c.owner()?.window
 DisposableEffect(window,dark) {
  val applyBars=Runnable{window?.let(::applyFlySystemBars)}
  window?.let {
   it.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS)
   it.clearFlags(WindowManager.LayoutParams.FLAG_TRANSLUCENT_NAVIGATION)
   applyBars.run()
   it.decorView.post(applyBars)
  }
  onDispose{window?.decorView?.removeCallbacks(applyBars)}
 }
 MaterialTheme(typography=moriTypography,colorScheme=colors,shapes=Shapes(small=RoundedCornerShape(10.dp),medium=RoundedCornerShape(14.dp),large=RoundedCornerShape(22.dp))){CompositionLocalProvider(LocalContentColor provides colors.onSurface){Box(Modifier.fillMaxSize().background(colors.background)){content();SystemNavigationProtection()}}}
}
@Composable fun MoriGlyph(kind:String,modifier:Modifier=Modifier.size(20.dp),
    color:Color=MaterialTheme.colorScheme.onSurface){
    val resource = when(kind) {
        "photo" -> R.drawable.mori_photo_outlined
        "upload" -> R.drawable.mori_upload_rounded
        "document" -> R.drawable.mori_description_outlined
        "message" -> R.drawable.mori_message_outlined
        "cast" -> R.drawable.mori_cast_rounded
        "computer" -> R.drawable.mori_computer_outlined
        "inbox" -> R.drawable.mori_move_to_inbox_outlined
        "send" -> R.drawable.mori_send_rounded
        "close" -> R.drawable.mori_close_rounded
        "down" -> R.drawable.mori_keyboard_arrow_down_rounded
        "more" -> R.drawable.mori_more_vert_baseline
        "back" -> R.drawable.mori_arrow_back_rounded
        "next" -> R.drawable.mori_chevron_right_rounded
        "check" -> R.drawable.mori_check_rounded
        "gear" -> R.drawable.mori_settings_outlined
        else -> return
    }
    Icon(painterResource(resource),contentDescription=null,modifier=modifier,tint=color)
}
@Composable fun MoriHeader(title:String,onBack:(()->Unit)?=null,onSettings:(()->Unit)?=null){Row(Modifier.fillMaxWidth().height(56.dp),verticalAlignment=Alignment.CenterVertically){if(onBack!=null)MoriIconButton(onClick=onBack,modifier=Modifier.semantics{contentDescription="返回"}){MoriGlyph("back",color=MaterialTheme.colorScheme.primary)}else{Image(painterResource(R.drawable.mori_logo),null,Modifier.size(32.dp));Spacer(Modifier.width(10.dp))};Text(title,style=MaterialTheme.typography.titleLarge,fontWeight=FontWeight.SemiBold,modifier=Modifier.weight(1f));if(onSettings!=null)MoriIconButton(onClick=onSettings,modifier=Modifier.semantics{contentDescription="设置"}){MoriGlyph("gear")}}}
@Composable internal fun workspaceFieldColors():TextFieldColors{
 val c=MaterialTheme.colorScheme
 return OutlinedTextFieldDefaults.colors(
  focusedBorderColor=c.primaryContainer,unfocusedBorderColor=c.outlineVariant,
  unfocusedContainerColor=c.background,focusedContainerColor=c.surface,
  unfocusedLabelColor=c.onSurfaceVariant,focusedLabelColor=c.primary,
  cursorColor=c.primaryContainer)
}
/** These shadows use the original blur radii and offsets. Construct the
 * native paints once per size/theme change, not during scroll or key input. */
internal fun Modifier.paperShadow(color:Color,radius:Dp,editor:Boolean=false)=drawWithCache{
    val dark=color.red<.5f
    val base=if(dark&&!editor)Color.Black else Color(0xff101827)
    val corner=radius.toPx()
    fun layer(blur:Int,y:Int,alpha:Float)=android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).also{
        it.color=color.toArgb()
        it.setShadowLayer(blur.dp.toPx(),0f,y.dp.toPx(),base.copy(alpha=alpha).toArgb())
    }
    val soft=if(editor)layer(16,-2,.06f)else layer(if(dark)18 else 12,3,if(dark).32f else .035f)
    val edge=if(editor)null else layer(2,1,if(dark).24f else .04f)
    onDrawBehind{
        val canvas=drawContext.canvas.nativeCanvas
        canvas.drawRoundRect(0f,0f,size.width,size.height,corner,corner,soft)
        if(edge!=null)canvas.drawRoundRect(0f,0f,size.width,size.height,corner,corner,edge)
    }
}

@Composable fun MoriGroup(inset:Boolean=true,content:@Composable ColumnScope.()->Unit){
    val colors=MaterialTheme.colorScheme
    val raised=colors.surfaceContainer==colors.surface
    val edge=if(colors.background.red<.5f)Color.White.copy(alpha=.075f)else colors.outlineVariant.copy(alpha=.88f)
    val shadow=if(raised)Modifier.paperShadow(colors.surface,16.dp)else Modifier
    Surface(color=colors.surfaceContainer,contentColor=colors.onSurface,shape=RoundedCornerShape(16.dp),
        border=if(raised)BorderStroke(1.dp,edge)else null,modifier=Modifier.fillMaxWidth().then(shadow)){
        val padding=if(!inset)Modifier else Modifier.padding(horizontal=16.dp,vertical=if(raised)2.dp else 0.dp)
        Column(padding,content=content)
    }
}

@Composable fun MoriRow(title:String,value:String="",onClick:()->Unit) =
    SettingsLink(title,value,true,false,onClick)

@Composable internal fun SettingsLink(title:String,value:String,enabled:Boolean,accent:Boolean,onClick:()->Unit){
    val colors=MaterialTheme.colorScheme
    val tint=if(accent)taskSuccessColor()else colors.onSurfaceVariant
    // The settings sheet may occupy only part of the display. Measure the
    // actual text at this font scale before reserving a trailing value.
    Layout(
        modifier=Modifier.fillMaxWidth().clickable(enabled=enabled,role=Role.Button,onClick=onClick),
        content={
            Text(title,fontSize=15.sp,lineHeight=22.5.sp,fontWeight=FontWeight.Medium)
            if(value.isNotEmpty())Text(value,color=tint,fontSize=13.sp,lineHeight=18.2.sp,
                fontWeight=if(accent)FontWeight.Medium else FontWeight.Normal,
                style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"))
            MoriGlyph("next",Modifier.size(18.dp),colors.onSurfaceVariant)
        }
    ){items,bounds->
        val loose=bounds.copy(minWidth=0,minHeight=0)
        val arrow=items.last().measure(loose)
        val width=bounds.maxWidth
        val room=(width-arrow.width-4.dp.roundToPx()).coerceAtLeast(0)
        val gap=10.dp.roundToPx()
        val note=if(items.size==3)items[1].measure(loose.copy(maxWidth=room))else null
        val stack=note!=null&&items[0].maxIntrinsicWidth(Constraints.Infinity)+gap+note.width>room
        val label=items[0].measure(loose.copy(maxWidth=if(stack||note==null)room else (room-gap-note.width).coerceAtLeast(0)))
        val separation=if(stack)2.dp.roundToPx()else 0
        val textHeight=if(stack)label.height+separation+checkNotNull(note).height
            else maxOf(label.height,note?.height?:0)
        val height=bounds.constrainHeight(maxOf((if(stack)72.dp else 56.dp).roundToPx(),textHeight+16.dp.roundToPx()))
        layout(width,height){
            val top=(height-textHeight)/2
            label.placeRelative(0,if(stack)top else (height-label.height)/2)
            if(note!=null)note.placeRelative(if(stack)0 else room-note.width,
                if(stack)top+label.height+separation else (height-note.height)/2)
            arrow.placeRelative(width-arrow.width,(height-arrow.height)/2)
        }
    }
}
@Composable fun MoriLine(phase:Int=0){
    val colors=MaterialTheme.colorScheme
    val raised=colors.surface==colors.surfaceContainer
    val tint=if(!raised)colors.outlineVariant else if(colors.background.red<.5f)Color.White.copy(alpha=.065f)
        else colors.outlineVariant.copy(alpha=.65f)
    // Integral device rows avoid doubled, faint separators on fractional
    // densities. Keep row spacing and the original visual weight independent.
    val height=with(androidx.compose.ui.platform.LocalDensity.current){
        if(raised)slot(phase.dp,1.dp)else .5.dp
    }
    Canvas(Modifier.fillMaxWidth().height(height)){
        val ideal=(if(raised).75.dp else .5.dp).toPx()
        val thickness=ideal.roundToInt().coerceAtLeast(1).toFloat().coerceAtMost(size.height)
        if(thickness>0f)drawRect(tint.copy(alpha=(tint.alpha*ideal/thickness).coerceAtMost(1f)),
            topLeft=androidx.compose.ui.geometry.Offset(0f,((size.height-thickness)*.5f).roundToInt().toFloat()),
            size=androidx.compose.ui.geometry.Size(size.width,thickness))
    }
}

@Composable fun MoriSwitch(checked:Boolean,onCheckedChange:(Boolean)->Unit,enabled:Boolean=true,
    label:String="验证码同步",rowHandlesTap:Boolean=false){
    val colors=MaterialTheme.colorScheme
    val dark=colors.background.red<.5f
    val off=if(dark)Color(0xff2c2c34)else Color(0xffd2dce9)
    val disabled=if(dark)Color(0xff18181d)else Color(0xffe8eef6)
    var drag by remember(checked,enabled){mutableStateOf<Float?>(null)}
    val change by rememberUpdatedState(onCheckedChange)
    val direction=if(LocalLayoutDirection.current==LayoutDirection.Rtl)-1 else 1
    val value by animateFloatAsState(drag?:if(checked)1f else 0f,
        if(drag==null)tween(180,easing=homeCurve)else androidx.compose.animation.core.snap(),label="switch")
    val press=if(rowHandlesTap)Modifier else Modifier
        .toggleable(value=checked,enabled=enabled,role=Role.Switch,onValueChange=onCheckedChange)
        .semantics{contentDescription=label}
    // A drag consumes the pointer sequence. The parent switch row must
    // not toggle a second time when the user releases the thumb.
    val swipe=if(!enabled)Modifier else Modifier.pointerInput(checked,direction){
        detectHorizontalDragGestures(
            onDragStart={drag=if(checked)1f else 0f},
            onDragCancel={drag=null},
            onDragEnd={
                val result=drag?.let{it>=.5f}
                drag=null
                if(result!=null&&result!=checked)change(result)
            }
        ){event,dx->
            event.consume()
            drag=((drag?:0f)+direction*dx/20.dp.toPx()).coerceIn(0f,1f)
        }
    }
    Box(Modifier.size(60.dp,48.dp).then(press).then(swipe),contentAlignment=Alignment.Center){
        Canvas(Modifier.size(52.dp,32.dp)){
            val track=if(enabled)androidx.compose.ui.graphics.lerp(off,colors.primaryContainer,value)
                else disabled.copy(alpha=.7f)
            val corner=androidx.compose.ui.geometry.CornerRadius(size.height/2)
            drawRoundRect(track,cornerRadius=corner)
            if(value<1f){
                val stroke=1.dp.toPx()
                drawRoundRect(colors.onSurface.copy(alpha=.08f*(1f-value)),
                    topLeft=androidx.compose.ui.geometry.Offset(stroke/2,stroke/2),
                    size=androidx.compose.ui.geometry.Size(size.width-stroke,size.height-stroke),
                    cornerRadius=corner,style=androidx.compose.ui.graphics.drawscope.Stroke(stroke))
            }
            val x=size.height/2+(size.width-size.height)*if(direction==1)value else 1f-value
            drawCircle(Color.White.copy(alpha=if(enabled)1f else .68f),12.dp.toPx(),
                androidx.compose.ui.geometry.Offset(x,size.height/2))
        }
    }
}
// Brief pressure response shares the platform animation scale; no animation runs while idle.
// Lazy rows have no animation to play just because they entered the viewport.
// Materialize the animator on the first real state change. Commit via
// SideEffect so an abandoned composition cannot change the previous value.
private class RestingValue(val start:Float) { var changed=false }

@Composable internal fun rowMotion(target:Float,duration:Int,easing:Easing=homeCurve):State<Float>?{
    val initial=remember{RestingValue(target)}
    if(!initial.changed && initial.start==target)return null
    val position=remember{Animatable(initial.start)}
    if(!initial.changed)SideEffect{initial.changed=true}
    LaunchedEffect(target){
        if(duration==0)position.snapTo(target)
        else position.animateTo(target,tween(duration,easing=easing))
    }
    return position.asState()
}

@Composable fun MoriIconButton(
    onClick:()->Unit,modifier:Modifier=Modifier,enabled:Boolean=true,content:@Composable ()->Unit
){
    val interaction=remember{MutableInteractionSource()}
    val pressed by interaction.collectIsPressedAsState()
    val down=pressed&&enabled
    val amount=rowMotion(if(down).95f else 1f,if(down)80 else 150)
    val face=if(enabled)modifier else modifier.graphicsLayer{alpha=.38f}
    // Apply disabled opacity once for inherited, tinted and full-colour art.
    IconButton(onClick=onClick,enabled=enabled,interactionSource=interaction,
        colors=IconButtonDefaults.iconButtonColors(disabledContentColor=LocalContentColor.current),
        modifier=face){
            // Press only the artwork. Keep touch and accessibility bounds
            // stable and leave no retained transform after release.
            Box(Modifier.drawWithContent{
                val factor=amount?.value?:1f
                if(factor==1f)drawContent() else scale(factor){this@drawWithContent.drawContent()}
            },contentAlignment=Alignment.Center){content()}
        }
}

@Composable fun MoriToolbarButton(
    label:String,onClick:()->Unit,enabled:Boolean=true,active:Boolean=false,content:@Composable ()->Unit
){
    MoriIconButton(onClick=onClick,enabled=enabled,
        modifier=Modifier.size(48.dp).semantics{contentDescription=label}){
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(12.dp))
            .background(if(active)MaterialTheme.colorScheme.secondaryContainer else Color.Transparent),
            contentAlignment=Alignment.Center){content()}
    }
}

@Composable private fun SystemNavigationProtection(){val density=androidx.compose.ui.platform.LocalDensity.current;val direction=androidx.compose.ui.platform.LocalLayoutDirection.current;val inset=WindowInsets.navigationBars;val bottom=with(density){inset.getBottom(density).toDp()};val left=with(density){inset.getLeft(density,direction).toDp()};val right=with(density){inset.getRight(density,direction).toDp()};val color=MaterialTheme.colorScheme.background;Box(Modifier.fillMaxSize()){if(bottom>32.dp)Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(bottom).background(color));if(left>32.dp)Box(Modifier.align(Alignment.CenterStart).fillMaxHeight().width(left).background(color));if(right>32.dp)Box(Modifier.align(Alignment.CenterEnd).fillMaxHeight().width(right).background(color))}}
