package dev.mori

import androidx.compose.foundation.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.*
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.ui.platform.LocalView
import android.view.HapticFeedbackConstants
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.*
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

internal enum class Mark(val resource: Int) {
    Sync(R.drawable.mori_sync_rounded),
    Eye(R.drawable.mori_visibility_outlined),
    Delete(R.drawable.mori_delete_outline_rounded),
    Search(R.drawable.mori_search_rounded),
    Multi(R.drawable.mori_checklist_rounded),
    Copy(R.drawable.mori_content_copy_rounded),
    Clip(R.drawable.mori_attach_file_rounded),
    Camera(R.drawable.mori_photo_camera_outlined),
    Label(R.drawable.mori_sell_outlined),
    Pending(R.drawable.mori_pending_actions_outlined),
    Send(R.drawable.mori_file_upload_outlined),
    Grid(R.drawable.mori_grid_view_rounded),
    List(R.drawable.mori_format_list_bulleted_rounded),
    External(R.drawable.mori_open_in_new_rounded),
    Code(R.drawable.mori_code_rounded),
    Grip(R.drawable.mori_drag_indicator_rounded),
    More(R.drawable.mori_more_horiz_rounded),
    Offline(R.drawable.mori_sync_disabled_rounded),
    Filter(R.drawable.mori_tune_rounded),
    Save(R.drawable.mori_save_alt_rounded),
    Share(R.drawable.mori_share_outlined),
    Light(R.drawable.mori_light_mode_rounded),
    Dark(R.drawable.mori_dark_mode_rounded),
    SystemTheme(R.drawable.mori_brightness_auto_rounded),
    Success(R.drawable.mori_check_circle_rounded),
    Task(R.drawable.mori_add_task_rounded),
    Time(R.drawable.mori_schedule_rounded),
    Hidden(R.drawable.mori_visibility_off_outlined),
    Batch(R.drawable.mori_checklist_rtl_rounded),
    Checked(R.drawable.mori_task_alt_rounded),
    Previous(R.drawable.mori_chevron_left_rounded),
    Expand(R.drawable.mori_expand_more_rounded),
    OutlineCopy(R.drawable.mori_copy_outlined),
    Repeat(R.drawable.mori_event_repeat_rounded),
    Pause(R.drawable.mori_pause_circle_outline_rounded),
    Reminder(R.drawable.mori_notifications_none_rounded),
    Edit(R.drawable.mori_edit_outlined),
    Add(R.drawable.mori_add_rounded),
    Calendar(R.drawable.mori_calendar_today_outlined),
    Enabled(R.drawable.mori_check_circle_outline_rounded),
    Up(R.drawable.mori_keyboard_arrow_up_rounded),
    Keyboard(R.drawable.mori_keyboard_rounded),
    Folder(R.drawable.mori_folder_open_rounded),
}

@Composable internal fun WorkspaceMark(mark:Mark,modifier:Modifier=Modifier.size(20.dp),
    tint:Color=LocalContentColor.current){
    Icon(painterResource(mark.resource),contentDescription=null,modifier=modifier,tint=tint)
}

@Composable internal fun WorkspaceAction(mark:Mark,label:String,enabled:Boolean=true,
    tint:Color=MaterialTheme.colorScheme.onSurface,origin:Dp?=null,action:()->Unit){
    val side=when(mark){
        Mark.More,Mark.Multi,Mark.Batch,Mark.Search,Mark.Filter->48.dp
        else->44.dp
    }
    val width=if(origin==null)side else with(androidx.compose.ui.platform.LocalDensity.current){slot(origin,side)}
    PreciseTouch(width,side){
        MoriIconButton(onClick=action,enabled=enabled,modifier=Modifier.size(width,side).semantics{contentDescription=label}){
            val edge=when(mark){
                Mark.Grid,Mark.List->18.dp
                Mark.Batch,Mark.Label->19.dp
                Mark.More->21.dp
                else->20.dp
            }
            WorkspaceMark(mark,Modifier.size(edge),tint=tint)
        }
    }
}

@Composable internal fun WorkspaceSearchToggle(open:Boolean,label:String,toggle:()->Unit){
    MoriToolbarButton(if(open)"关闭搜索"else label,onClick=toggle){
        if(open)WorkspaceMark(Mark.Up,Modifier.size(22.dp))
        else WorkspaceMark(Mark.Search,Modifier.size(22.dp))
    }
}

/** Keep the unselected suffix of a search intact when a long paste
 * replaces part of the query. Only trim committed text. */
internal fun searchEdit(before:TextFieldValue, next:TextFieldValue):TextFieldValue{
    val max=160
    if(next.text.length<=max||next.composition!=null)return next
    val right=before.text.length-before.selection.max
    val keep=if(before.text.length<=max && right>0 &&
        next.text.regionMatches(next.text.length-right,before.text,before.selection.max,right))right else 0
    var edge=max-keep
    if(edge>0&&next.text[edge-1].isHighSurrogate())edge--
    val safe=next.text.take(edge)+before.text.takeLast(keep)
    return TextFieldValue(safe,TextRange(edge))
}

/** Keep the IME preedit local. Only a committed query may reload the list or
 * change the scroll anchor. A reattached header does not summon the keyboard. */
@Composable internal fun WorkspaceSearchField(
    value:String,hint:String,requestFocus:Boolean,requested:()->Unit,
    filtered:Boolean=false,reset:()->Unit,change:(String)->Unit,
    filters:(@Composable ()->Unit)?=null
){
    val colors=MaterialTheme.colorScheme
    val manager=LocalFocusManager.current
    val focus=remember{FocusRequester()}
    var field by remember{mutableStateOf(TextFieldValue(value,TextRange(value.length)))}
    LaunchedEffect(value){
        if(field.composition==null&&field.text!=value)field=TextFieldValue(value,TextRange(value.length))
    }
    LaunchedEffect(requestFocus){
        if(requestFocus){
            focus.requestFocus()
            field=field.copy(selection=TextRange(0,field.text.length))
            requested()
        }
    }
    val shape=RoundedCornerShape(12.dp)
    Row(Modifier.fillMaxWidth().padding(top=12.dp,bottom=4.dp),verticalAlignment=Alignment.CenterVertically){
        Row(Modifier.weight(1f).clip(shape).background(colors.surface)
            .border(.8.dp,colors.outlineVariant.copy(alpha=.72f),shape).heightIn(min=45.dp)
            .clickable(interactionSource=remember{androidx.compose.foundation.interaction.MutableInteractionSource()},
                indication=null){focus.requestFocus()},verticalAlignment=Alignment.CenterVertically){
            Box(Modifier.width(38.dp),contentAlignment=Alignment.Center){
                WorkspaceMark(Mark.Search,Modifier.size(19.dp),colors.onSurfaceVariant)
            }
            BasicTextField(field,{next->
                val accepted=searchEdit(field,next)
                field=accepted
                if(accepted.composition==null&&accepted.text!=value)change(accepted.text)
            },singleLine=true,modifier=Modifier.weight(1f).focusRequester(focus)
                .semantics{contentDescription=hint}.padding(vertical=10.dp),
                textStyle=MaterialTheme.typography.bodyMedium.copy(fontSize=15.sp,lineHeight=22.5.sp,color=colors.onSurface),
                cursorBrush=SolidColor(colors.primaryContainer),
                keyboardOptions=KeyboardOptions(imeAction=ImeAction.Search),
                keyboardActions=KeyboardActions(onSearch={
                    // Some IMEs send Search before their final composition update.
                    if(field.composition!=null){
                        field=searchEdit(field,field.copy(composition=null))
                        if(field.text!=value)change(field.text)
                    }
                    manager.clearFocus()
                }),
                decorationBox={inner->Box{
                    if(field.text.isEmpty())Text(hint,color=colors.onSurfaceVariant,fontSize=15.sp,lineHeight=22.5.sp)
                    inner()
                }})
            if(filtered||field.text.isNotEmpty())MoriToolbarButton(
                if(field.text.isNotEmpty())"清除搜索" else "重置筛选和排序",onClick={
                if(field.text.isNotEmpty()){
                    field=TextFieldValue()
                    change("")
                    focus.requestFocus()
                }else reset()
            }){MoriGlyph("close",Modifier.size(18.dp),colors.onSurfaceVariant)}
            else Spacer(Modifier.width(10.dp))
        }
        if(filters!=null){
            Spacer(Modifier.width(4.dp))
            filters()
        }
    }
}

@Composable internal fun ThemeChoices(current:String,select:(String)->Unit){
    val colors=MaterialTheme.colorScheme
    val view=LocalView.current
    val narrow=androidx.compose.ui.platform.LocalConfiguration.current.run{screenWidthDp/fontScale<355}
    val soft=if(colors.background.red<.5f)Color(0xff18181d)else Color(0xffe8eef6)
    Row(Modifier.fillMaxWidth().padding(6.dp).clip(RoundedCornerShape(11.dp)).background(soft).padding(3.dp)){
        for((mode,label,mark) in listOf(Triple("light","浅色",Mark.Light),Triple("dark","深色",Mark.Dark),
            Triple("system","跟随系统",Mark.SystemTheme))){
            val active=mode==current
            val interaction=remember{MutableInteractionSource()}
            val pressed by interaction.collectIsPressedAsState()
            val position by animateFloatAsState(if(active)1f else 0f,tween(180,easing=homeCurve),label="theme-tab")
            val scale by animateFloatAsState(if(pressed).97f else 1f,tween(if(pressed)100 else 180,easing=homeCurve),label="theme-press")
            val shape=RoundedCornerShape(8.5.dp)
            val fill=if(colors.background.red<.5f)Color(0xff25252c)else colors.surface
            Surface(Modifier.weight(if(mode=="system")14f else 10f).graphicsLayer{scaleX=scale;scaleY=scale},
                shape=shape,color=fill.copy(alpha=position),shadowElevation=position.dp,
                border=BorderStroke(.75.dp,colors.outlineVariant.copy(alpha=.72f*position))){
                Row(Modifier.selectable(active,interactionSource=interaction,indication=null,role=Role.RadioButton,onClick={
                        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                        select(mode)
                    }).heightIn(min=44.dp).padding(horizontal=6.dp,vertical=9.dp),
                    horizontalArrangement=Arrangement.Center,verticalAlignment=Alignment.CenterVertically){
                    if(!narrow){
                        WorkspaceMark(mark,Modifier.size(15.dp),if(active)colors.primary else colors.onSurfaceVariant)
                        Spacer(Modifier.width(5.dp))
                    }
                    Text(label,fontSize=13.sp,lineHeight=18.2.sp,maxLines=1,
                        color=if(active)colors.onSurface else colors.onSurfaceVariant,
                        fontWeight=if(active)FontWeight.SemiBold else FontWeight.Medium)
                }
            }
        }
    }
}

@Composable internal fun syncMode(history:Boolean):Int{
    val c=androidx.compose.ui.platform.LocalContext.current.applicationContext
    val status by remember(c,history){
        CompanionLink.state.map{if(it.connected)CompanionLink.syncState(c,history)else 0}.distinctUntilChanged()
    }.collectAsState(remember(c,history){CompanionLink.syncState(c,history)})
    return status
}

@Composable internal fun HomeScope.deletionNotice(kind:Int):String{
    val peers by RememberedComputers.rows.collectAsState()
    val label=peers.firstOrNull{it.id==peer}?.name.orEmpty()
    val status=syncMode(kind==MoriEditor.REMOVE_CLIPS||kind==MoriEditor.CLEAR_CLIPS)
    return remember(label,status,kind){MoriEditor.deletion(label,status,kind)}
}

@Composable internal fun OfflineStatus(history:Boolean=false){
    val status=syncMode(history)
    if(status==3){
        val ink=MaterialTheme.colorScheme.onSurfaceVariant
        Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(5.dp)){
            WorkspaceMark(Mark.Sync,Modifier.size(14.dp),ink)
            Text("与电脑同步",color=ink,fontSize=12.sp,lineHeight=17.sp,maxLines=1)
        }
        return
    }
    val ink=if(MaterialTheme.colorScheme.background.luminance()>.5f)Color(0xff924b12) else Color(0xffffbd82)
    Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(6.dp)){
        WorkspaceMark(Mark.Offline,Modifier.size(14.dp),ink)
        Text(when(status){0->"离线待同步";1->"同步需更新电脑";else->"同步暂停"},color=ink,fontSize=12.sp,lineHeight=17.sp,maxLines=1)
    }
}
