package dev.mori

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import androidx.compose.ui.window.PopupProperties
import dev.mori.TaskDateDrop.Zone
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.*

@Composable internal fun taskSuccessColor(): Color =
    if(MaterialTheme.colorScheme.background.red<.5f)Color(0xff22c55e) else Color(0xff1b743d)
private val weekdays=listOf("一","二","三","四","五","六","日")
private val shortDay=DateTimeFormatter.ofPattern("M/d")
private val longDay=DateTimeFormatter.ofPattern("M月d日")

@Composable internal fun TaskToday(dates:TaskDateDrop,today:LocalDate,enabled:Boolean,choose:()->Unit){
    val colors=MaterialTheme.colorScheme
    val hot=dates.hover?.zone==Zone.QuickToday
    TextButton(enabled=enabled,onClick=choose,
        colors=if(hot)ButtonDefaults.textButtonColors(containerColor=colors.primary,contentColor=colors.onPrimary)
            else ButtonDefaults.textButtonColors(),
        modifier=Modifier.dayTarget(dates,Zone.QuickToday,today).defaultMinSize(minWidth=1.dp,minHeight=36.dp),
        contentPadding=PaddingValues(horizontal=6.dp)){
        Text("今天",maxLines=1,fontSize=13.sp,fontWeight=FontWeight.SemiBold)
    }
}

@Composable internal fun TaskDate(
    owner:HomeScope,day:LocalDate,today:LocalDate,revision:Long?,compact:Boolean,expanded:Boolean,enabled:Boolean,
    drop:TaskDateDrop,expand:(Boolean)->Unit,choose:(LocalDate)->Unit,hasDraft:(LocalDate)->Boolean
){
    val success=taskSuccessColor()
    val colors=MaterialTheme.colorScheme
    val config=LocalConfiguration.current
    val readable=config.screenWidthDp/config.fontScale.coerceAtLeast(1f)
    val narrow=readable<370
    val tiny=readable<if(day==today)320 else 367
    val zone=drop.hover?.zone
    LaunchedEffect(zone,drop,enabled){
        if(enabled&&zone==Zone.Trigger){
            delay(540)
            drop.open()
        }
    }
    fun highlight(isHot:Boolean)=if(isHot)colors.secondaryContainer else Color.Transparent
    Box{
        Row(Modifier.dayTarget(drop,Zone.Trigger).background(highlight(zone==Zone.Trigger),RoundedCornerShape(8.dp))
            .heightIn(min=48.dp).clickable(enabled=enabled,role=Role.Button){expand(true)}
            .semantics{customActions=buildList{
                if(day.year>2000||day.dayOfYear>1)add(CustomAccessibilityAction("前一天"){choose(day.minusDays(1));true})
                if(day<LocalDate.of(2099,12,31))add(CustomAccessibilityAction("后一天"){choose(day.plusDays(1));true})
            }},verticalAlignment=Alignment.CenterVertically){
            val label=day.format(if(tiny)shortDay else longDay)+if(narrow)"" else " 周"+weekdays[day.dayOfWeek.value-1]
            Text(label,Modifier.weight(1f,false),fontWeight=FontWeight.SemiBold,
                fontSize=if(compact&&readable<292)15.sp else 17.sp,lineHeight=25.5.sp,letterSpacing=(-.3).sp,
                maxLines=1,overflow=TextOverflow.Ellipsis)
            Spacer(Modifier.width(3.dp))
            WorkspaceMark(Mark.Expand,Modifier.size(19.dp),colors.onSurfaceVariant.copy(alpha=.72f))
            if(!tiny)Spacer(Modifier.width(8.dp))
        }
        if(!expanded&&!drop.opened)return@Box
        var month by remember(day){mutableStateOf(YearMonth.from(day))}
        var marks by remember(owner,month,revision){mutableStateOf<List<MoriToday.Summary>>(emptyList())}
        LaunchedEffect(owner,month,revision){
            val shown=month
            attempt({}){
                val store=owner.guarded{Todos.get(owner.context,owner.peer)}
                val data=withContext(Dispatchers.Default){
                    val job=currentCoroutineContext()
                    store.calendarMonth(shown){job.ensureActive()}
                }
                if(owner.current()&&shown==month&&data.firstOrNull()?.revision==store.revision)marks=data
            }
        }
        fun move(step:Long){
            val next=month.plusMonths(step)
            if(next.year in 2000..2099)month=next
        }
        LaunchedEffect(drop,zone){
            if(zone==Zone.Previous||zone==Zone.Next){
                while(isActive&&drop.opened){
                    delay(540)
                    move(if(zone==Zone.Next)1 else -1)
                }
            }
        }
        fun pick(date:LocalDate){
            expand(false)
            if(enabled&&owner.current())choose(date)
        }
        // The finger that owns a drag cannot also swipe a clipped calendar.
        // Only advance while it rests near a scrollable edge.
        val calendarScroll=rememberScrollState()
        val rate=with(LocalDensity.current){160.dp.toPx()}
        val direction=drop.scrollEdge
        LaunchedEffect(drop,direction,month,rate){
            if(direction==0||!drop.opened)return@LaunchedEffect
            delay(200)
            calendarScroll.scroll{
                var last=withFrameNanos{it}
                while(isActive&&drop.opened&&direction==drop.scrollEdge){
                    val now=withFrameNanos{it}
                    val dt=((now-last)/1_000_000_000f).coerceIn(0f,.05f)
                    if(dt>0f&&scrollBy(direction*rate*dt)==0f)break
                    last=now
                }
            }
        }
        DropdownMenu(expanded=true,scrollState=calendarScroll,onDismissRequest={if(!drop.opened)expand(false)},
            properties=PopupProperties(focusable=!drop.opened,dismissOnClickOutside=!drop.opened,
                dismissOnBackPress=!drop.opened),shape=RoundedCornerShape(15.dp),
            containerColor=colors.surface,shadowElevation=0.dp,border=BorderStroke(.8.dp,colors.outlineVariant),
        offset=androidx.compose.ui.unit.DpOffset(0.dp,0.dp),
        modifier=Modifier.dayTarget(drop,Zone.Panel).width(minOf(if(config.fontScale>1.1f)328.dp else 259.dp,config.screenWidthDp.dp-24.dp))
                .heightIn(max=(config.screenHeightDp*.68f).dp)){
            Column(Modifier.fillMaxWidth().padding(horizontal=12.dp,vertical=4.dp).pointerInput(month){
                var distance=0f
                val velocity=VelocityTracker()
                detectHorizontalDragGestures(
                    onDragStart={distance=0f;velocity.resetTracking()},
                    onDragEnd={
                        val speed=velocity.calculateVelocity().x
                        if(kotlin.math.abs(distance)>=40.dp.toPx()||kotlin.math.abs(speed)>80.dp.toPx()){
                            move(if((if(kotlin.math.abs(distance)>=40.dp.toPx())distance else speed)<0)1 else -1)
                        }
                    },
                    onHorizontalDrag={change,dx->
                        distance+=dx
                        velocity.addPosition(change.uptimeMillis,change.position)
                    })
            }){
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                    MoriIconButton(onClick={move(-1)},enabled=month>YearMonth.of(2000,1),
                        modifier=Modifier.dayTarget(drop,Zone.Previous).size(34.dp).background(highlight(zone==Zone.Previous),CircleShape).semantics{contentDescription="上个月"}){
                        WorkspaceMark(Mark.Previous,Modifier.size(20.dp))
                    }
                    val preview=drop.destination?.takeIf{zone==Zone.Date&&it!=day&&YearMonth.from(it)==month}
                    Box(Modifier.weight(1f),contentAlignment=Alignment.Center){
                        val small=config.fontScale>1.25f||config.screenWidthDp<310
                        val heading=when{
                            preview!=null&&small->"${preview.monthValue}月${preview.dayOfMonth}日"
                            preview!=null->"${preview.year}年${preview.monthValue}月${preview.dayOfMonth}日"
                            small->"${month.year}/${month.monthValue}"
                            else->"${month.year} 年 ${month.monthValue} 月"
                        }
                        Text(heading,color=if(preview!=null)colors.primary else colors.onSurface,
                            fontSize=14.sp,fontWeight=FontWeight.SemiBold,maxLines=1,overflow=TextOverflow.Ellipsis)
                    }
                    TextButton(modifier=Modifier.dayTarget(drop,Zone.Today,today).width(if(config.fontScale>1.2f)58.dp else 42.dp).height(28.dp),
                            colors=ButtonDefaults.textButtonColors(containerColor=highlight(zone==Zone.Today),contentColor=if(zone==Zone.Today)colors.primary else colors.onSurfaceVariant),
                            onClick={pick(today)},contentPadding=PaddingValues(horizontal=3.dp)){Text("今天",maxLines=1)}
                    MoriIconButton(onClick={move(1)},enabled=month<YearMonth.of(2099,12),
                        modifier=Modifier.dayTarget(drop,Zone.Next).size(34.dp).background(highlight(zone==Zone.Next),CircleShape).semantics{contentDescription="下个月"}){MoriGlyph("next")}
                }
                Row(Modifier.fillMaxWidth()){
                    for(w in weekdays)Box(Modifier.weight(1f).heightIn(min=23.dp),contentAlignment=Alignment.Center){
                        Text(w,fontSize=13.sp,color=colors.onSurfaceVariant)
                    }
                }
                val offset=month.atDay(1).dayOfWeek.value-1
                repeat((offset+month.lengthOfMonth()+6)/7){week->
                    Row(Modifier.fillMaxWidth()){
                        repeat(7){i->
                            val n=7*week+i-offset+1
                            if(n !in 1..month.lengthOfMonth())Spacer(Modifier.weight(1f))
                            else{
                                val date=month.atDay(n)
                                val status=marks.getOrNull(n-1)
                                val count=status?.total?:0
                                val done=count>0&&status?.completed==count
                                val chosen=day==date
                                val hot=zone==Zone.Date&&drop.hover?.date==date&&!chosen
                                val highlighted=chosen||hot
                                val dot=when{
                                    hot->colors.onPrimary.copy(alpha=if(done).55f else .88f)
                                    highlighted->colors.onPrimaryContainer.copy(alpha=if(done).55f else .88f)
                                    done->success.copy(alpha=.6f)
                                    else->colors.primaryContainer.copy(alpha=.76f)
                                }
                                val bg=when{
                                    hot->colors.primary
                                    highlighted->colors.primaryContainer
                                    today==date->colors.secondaryContainer
                                    else->Color.Transparent
                                }
                                val parked=hasDraft(date)
                                val caption=(if(status==null)date.toString()else "$date，$count 条记录"+if(done)"，已全部完成"else"")+
                                    if(parked)"，有草稿"else""
                                val shape=RoundedCornerShape(10.dp)
                                val rim=if(!highlighted&&date==today)Modifier.border(1.dp,colors.primaryContainer.copy(alpha=.26f),shape)
                                    else Modifier
                                Column(Modifier.weight(1f).dayTarget(drop,Zone.Date,date).padding(2.dp).clip(shape)
                                    .background(bg).then(rim)
                                    .heightIn(min=40.dp).clickable(enabled=enabled,role=Role.Button){pick(date)}
                                    .semantics{contentDescription=caption;selected=chosen},
                                    horizontalAlignment=Alignment.CenterHorizontally,verticalArrangement=Arrangement.Center){
                                    Text(n.toString(),fontSize=14.sp,fontWeight=if(highlighted||date==today)FontWeight.SemiBold else FontWeight.Normal,
                                        color=if(hot)colors.onPrimary else if(highlighted)colors.onPrimaryContainer else if(date==today)colors.primary else colors.onSurface)
                                    Spacer(Modifier.height(4.dp))
                                    Row(Modifier.height(5.dp),horizontalArrangement=Arrangement.spacedBy(2.4.dp),verticalAlignment=Alignment.CenterVertically){
                                        repeat(minOf(if(parked)2 else 4,count)){Box(Modifier.size(5.dp).background(dot,CircleShape))}
                                        if(parked)Box(Modifier.size(8.dp,3.5.dp).background(
                                            if(hot)colors.onPrimary else if(highlighted)colors.onPrimaryContainer else if(colors.background.red<.5f)Color(0xfff5b85e)else Color(0xffb85a0d),
                                            CircleShape))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable internal fun TaskCount(page:TodayTodo.Projection){
    val total=page.total
    if(total==0)return
    val done=page.completed
    val colors=MaterialTheme.colorScheme
    val complete=done>=total
    val success=taskSuccessColor()
    val tint=if(complete)success else colors.primaryContainer
    val track=colors.outlineVariant
    val ratio by animateFloatAsState(done.toFloat()/total,tween(180,easing=homeCurve),label="todoProgress")
    Row(Modifier.clip(CircleShape).background(if(complete)tint.copy(alpha=.12f)else colors.surfaceContainer)
        .border(1.dp,if(complete)tint.copy(alpha=.32f)else track,CircleShape)
        .clearAndSetSemantics{contentDescription="已完成 $done / $total"}.padding(horizontal=8.dp,vertical=4.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(5.dp)){
        if(complete)WorkspaceMark(Mark.Success,Modifier.size(15.dp),tint)
        else Canvas(Modifier.size(15.dp)){
                val radius=(size.minDimension-2.4.dp.toPx())/2f
                drawCircle(track,radius,style=Stroke(2.2.dp.toPx()))
                if(ratio>0f)drawArc(tint,-90f,360f*ratio,false,
                    topLeft=androidx.compose.ui.geometry.Offset(1.2.dp.toPx(),1.2.dp.toPx()),
                    size=androidx.compose.ui.geometry.Size(radius*2,radius*2),
                    style=Stroke(2.4.dp.toPx(),cap=StrokeCap.Round))
        }
        Text("$done/$total",fontSize=13.sp,lineHeight=18.2.sp,fontWeight=FontWeight.SemiBold,
            style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"),
            color=if(complete)tint else colors.onSurfaceVariant,maxLines=1)
    }
}

@Composable internal fun CompletedToggle(done:Int,hidden:Boolean,enabled:Boolean,change:()->Unit){
    if(done>0)TextButton(onClick=change,enabled=enabled,modifier=Modifier.height(42.dp),contentPadding=PaddingValues(horizontal=8.dp)){
        Text(if(hidden)"显示已完成 ($done)"else"收起已完成",fontSize=13.sp,maxLines=1,overflow=TextOverflow.Ellipsis)
    }
}
