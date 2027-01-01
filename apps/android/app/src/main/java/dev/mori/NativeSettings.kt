package dev.mori

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import kotlin.math.roundToInt
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val success:Color
    @Composable get()=taskSuccessColor()

@Composable internal fun SettingsHeading(label:String,first:Boolean=false){
    val density=androidx.compose.ui.platform.LocalDensity.current
    val inset=if(androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp>=820)36.dp else 20.dp
    Text(label,Modifier.padding(start=with(density){slot(inset,6.dp)},top=if(first)0.dp else 20.dp,bottom=7.dp)
        .height(with(density){13.sp.toDp()*1.4f}),
        color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=13.sp,lineHeight=18.2.sp,fontWeight=FontWeight.SemiBold,
        maxLines=1,overflow=TextOverflow.Ellipsis)
}

@Composable internal fun PermissionRow(title:String,granted:Boolean,enabled:Boolean,onClick:()->Unit){
    PermissionRow(title,granted,enabled,onClick,"去开启")
}
@Composable internal fun PermissionRow(title:String,granted:Boolean,enabled:Boolean,onClick:()->Unit,unavailable:String){
    if(unavailable!="去开启"){
        SettingsLink(title,if(granted)"已允许"else unavailable,enabled,granted,onClick)
        return
    }
    val ink=if(granted)success else MaterialTheme.colorScheme.primary
    Row(Modifier.fillMaxWidth().clickable(enabled=enabled,role=Role.Button,onClick=onClick)
        .padding(vertical=12.dp),verticalAlignment=Alignment.CenterVertically){
        Text(title,Modifier.weight(1f),fontSize=15.sp,lineHeight=22.5.sp,fontWeight=FontWeight.Medium)
        if(granted){
            MoriGlyph("check",Modifier.size(15.dp),ink)
            Spacer(Modifier.width(3.dp))
        }
        Text(if(granted)"已开启"else unavailable,color=ink,fontSize=13.sp,lineHeight=18.2.sp,
            fontWeight=if(granted)FontWeight.Medium else FontWeight.SemiBold)
        if(!granted){
            Spacer(Modifier.width(1.dp))
            MoriGlyph("next",Modifier.size(17.dp),ink)
        }
    }
}

@Composable private fun Granted(label:String,enabled:Boolean,open:()->Unit){
    val ink=success
    Box(Modifier.heightIn(min=48.dp).clickable(enabled=enabled,role=Role.Button,onClick=open),contentAlignment=Alignment.Center){
        Row(Modifier.background(ink.copy(alpha=.09f),CircleShape).padding(horizontal=12.dp,vertical=6.dp),
            verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(4.dp)){
            MoriGlyph("check",Modifier.size(14.dp),ink)
            Text(label,fontSize=13.sp,color=ink,fontWeight=FontWeight.Medium)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable internal fun BackgroundPermissions(
    plan:Int,facts:SetupFacts,wanted:Boolean,blocked:Boolean,working:Boolean,feedback:String,
    pair:()->Unit,begin:()->Unit,pause:()->Unit,notifications:()->Unit,battery:()->Unit,
    toggle:(Boolean)->Unit
){
    val ready=plan and 8!=0
    val missing=plan and 3
    val title=when{
        ready->"后台连接已就绪"
        !facts.paired->"连接电脑后开启后台"
        working->"正在设置后台连接"
        missing>0->"锁屏后保持连接"
        else->"后台连接待开启"
    }
    SettingsHeading("后台与权限",first=true)
    MoriGroup{
        Row(Modifier.fillMaxWidth().padding(top=12.dp,bottom=10.dp),
            horizontalArrangement=Arrangement.spacedBy(8.dp),verticalAlignment=Alignment.CenterVertically){
            if(ready)WorkspaceMark(Mark.Success,Modifier.size(17.dp),success)
            Text(title,Modifier.weight(1f),fontSize=15.sp,lineHeight=22.5.sp,fontWeight=FontWeight.SemiBold,
                color=if(ready)success else MaterialTheme.colorScheme.onSurface)
            val shape=RoundedCornerShape(12.dp)
            val padding=PaddingValues(horizontal=14.dp,vertical=0.dp)
            val height=with(androidx.compose.ui.platform.LocalDensity.current){maxOf(34.dp,14.sp.toDp()*1.4f+10.dp)}
            val fill=ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.primaryContainer,contentColor=MaterialTheme.colorScheme.onPrimaryContainer)
            if(!facts.paired || plan and 16!=0 || (plan and 32!=0 && missing>0)){
                // A 34dp face inside the original 48dp touch target.
                Box(Modifier.heightIn(min=48.dp),contentAlignment=Alignment.Center){
                    val size=Modifier.height(height)
                    when{
                        !facts.paired->Button(onClick=pair,enabled=!blocked,shape=shape,colors=fill,modifier=size,contentPadding=padding){Text("去连接")}
                        plan and 16!=0->OutlinedButton(onClick=pause,shape=shape,modifier=size,contentPadding=padding){Text("暂停")}
                        else->Button(onClick=begin,enabled=!blocked,shape=shape,colors=fill,modifier=size,contentPadding=padding){Text("设置后台")}
                    }
                }
            }
        }
        if(working)LinearProgressIndicator(Modifier.fillMaxWidth().height(3.dp))
        if(feedback.isNotBlank())Text(feedback,Modifier.padding(vertical=8.dp),
            fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
        if(ready){
            FlowRow(Modifier.fillMaxWidth().padding(bottom=6.dp),horizontalArrangement=Arrangement.spacedBy(8.dp)){
                Granted("通知",!blocked,notifications)
                Granted("后台运行",!blocked,battery)
            }
        }else{
            PermissionRow("通知",facts.notifications,!blocked,notifications)
            MoriLine()
            PermissionRow("后台运行",facts.battery,!blocked,battery)
        }
        // Once permission is available, the switch alone handles starting and
        // stopping. Preserve Stop even if a running service loses permission.
        if(wanted||facts.background||facts.notifications){
            MoriLine(if(ready)0 else 1)
            LinkSwitch("后台连接",wanted||facts.background,if(wanted&&!facts.background)"后台服务尚未运行"else"",
                !blocked&&(facts.paired||wanted||facts.background),toggle)
        }
        if(!ready&&(android.os.Build.MANUFACTURER.equals("vivo",true)||android.os.Build.BRAND.equals("iqoo",true))){
            Text("锁屏收不到时，请在系统中允许后台高耗电。",Modifier.padding(bottom=12.dp),
                fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable internal fun VerificationPermissions(
    peer:String,plan:Int,sms:Boolean,listener:Boolean,enabled:Boolean,openSms:()->Unit,openListener:()->Unit
){
    var expanded by rememberSaveable(peer){mutableStateOf(false)}
    val ready=plan and 64!=0
    Column{
        Row(Modifier.fillMaxWidth().semantics{stateDescription=if(expanded)"已展开"else"已收起"}
            .clickable(role=Role.Button){expanded=!expanded}.heightIn(min=65.dp).padding(vertical=10.dp),
            verticalAlignment=Alignment.CenterVertically){
            Column(Modifier.weight(1f).padding(end=8.dp)){
                Text("验证码提醒",fontSize=15.sp,lineHeight=22.5.sp,fontWeight=FontWeight.Medium)
                Text(if(ready)"已开启，验证码会显示在电脑灵动岛"else"按需开启，在电脑上查看短信验证码",
                    fontSize=13.sp,lineHeight=18.2.sp,color=if(ready)success else MaterialTheme.colorScheme.onSurfaceVariant)
            }
            val angle by androidx.compose.animation.core.animateFloatAsState(if(expanded)180f else 0f,
                androidx.compose.animation.core.tween(200),label="verification-expansion")
            WorkspaceMark(Mark.Expand,Modifier.size(22.dp).rotate(angle),MaterialTheme.colorScheme.onSurfaceVariant)
        }
        AnimatedVisibility(expanded){
            Column(Modifier.padding(start=10.dp)){
                PermissionRow("短信接收",sms,enabled,openSms)
                if(plan and 128!=0){
                    MoriLine()
                    PermissionRow("通知访问 · 备用",listener,enabled,openListener)
                }
            }
        }
    }
}

/** Original setup panel geometry in physical pixels, including wrapping
 * the status chip onto its own line for larger accessibility fonts. */
@Composable internal fun GuideRow(
    title:String,detail:String,granted:Boolean,working:Boolean,enabled:Boolean,onClick:()->Unit
){
    val colors=MaterialTheme.colorScheme
    val ink=when{granted->success;working->colors.primary;else->colors.onSurfaceVariant}
    val label=when{granted->"已完成";working->"进行中";else->"待设置"}
    Layout(
        modifier=Modifier.fillMaxWidth().semantics(mergeDescendants=true){}
            .clickable(enabled=enabled,role=Role.Button,onClick=onClick),
        content={
            Text(title,fontSize=16.sp,fontWeight=FontWeight.Medium)
            Row(Modifier.background(ink.copy(alpha=.1f),CircleShape).padding(horizontal=10.dp,vertical=4.dp),
                verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(5.dp)){
                Box(Modifier.size(5.dp).background(ink,CircleShape))
                Text(label,color=ink,fontSize=12.sp,fontWeight=FontWeight.SemiBold)
            }
            Text(detail,fontSize=13.sp,color=colors.onSurfaceVariant)
            if(working)LinearProgressIndicator()
        }
    ){children,constraints->
        val width=constraints.maxWidth
        val limits=constraints.copy(minWidth=0,minHeight=0)
        val name=children[0].measure(limits)
        val badge=children[1].measure(limits)
        val description=children[2].measure(limits.copy(minWidth=width))
        val row=IntArray(24)
        row[0]=width;row[1]=(density*1000).roundToInt()
        row[2]=name.width;row[3]=name.height;row[4]=badge.width;row[5]=badge.height
        row[6]=description.height;row[7]=if(working)1 else 0
        if(!MoriSetup.layout(row))return@Layout layout(width,0){}
        val progress=children.getOrNull(3)?.measure(Constraints.fixed(width,row[15]))
        layout(width,row[16].coerceIn(constraints.minHeight,constraints.maxHeight)){
            name.placeRelative(row[0],row[1])
            badge.placeRelative(row[4],row[5])
            description.placeRelative(row[8],row[9])
            progress?.placeRelative(row[12],row[13])
        }
    }
}
