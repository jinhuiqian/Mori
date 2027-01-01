package dev.mori

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.time.LocalDate

internal fun TaskDraft.initialReminder(now:java.time.ZonedDateTime):Int{
    if(minute>=0)return minute
    val local=now.withZoneSameInstant(java.time.ZoneId.of(zone))
    if(day!=null&&day!=local.toLocalDate())return 540
    return ((local.hour*60+local.minute)/15*15+15).coerceAtMost(1439)
}

/** Time and cadence are one edit. Only the explicit remove action bypasses confirmation. */
@Composable internal fun TaskTimeDialog(draft:TaskDraft,enabled:Boolean,failure:String,
    close:()->Unit,save:(TaskDraft)->Unit){
    val now=remember(draft.id){java.time.ZonedDateTime.now()}
    val date=draft.day?:now.withZoneSameInstant(java.time.ZoneId.of(draft.zone)).toLocalDate()
    var rule by remember(draft.id){mutableIntStateOf(draft.repeat)}
    val current=draft.routineKey!=null
    val title=when{
        current->"固定待办 · 从 $date 起"
        draft.repeat>0->"重复提醒 · 从 $date 起"
        else->"提醒 · $date"
    }
    TaskSchedulePicker(false,date,draft.initialReminder(now),close,
        timeTitle=title,enabled=enabled,error=failure,
        remove=if(draft.minute<0)null else {{save(draft.copy(minute=-1,repeat=0))}},
        options={
            if(!current)WorkspaceFilters(TaskDraft.ruleNames,rule){if(enabled)rule=it}
        }){day,time->
        if(enabled&&time!=null){
            if(draft.day==day&&draft.minute==time&&draft.repeat==rule)close()
            else save(draft.copy(day=day,minute=time,repeat=rule))
        }
    }
}

/** Keep changes local until confirmation. Compose calendar dates are UTC midnights. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun TaskSchedulePicker(
    date: Boolean, day: LocalDate, minute: Int, close: () -> Unit,
    dateTitle: String = "选择日期", timeTitle: String = "选择提醒时间",
    enabled: Boolean = true, error: String = "", remove: (() -> Unit)? = null,
    options: @Composable () -> Unit = {}, confirm: (LocalDate, Int?) -> Unit
) {
    val colors = MaterialTheme.colorScheme
    val surface = colors.surfaceContainerHigh
    if (date) {
        val state = rememberDatePickerState(
            initialSelectedDateMillis = day.coerceIn(LocalDate.of(2000,1,1),LocalDate.of(2099,12,31))
                .toEpochDay() * 86400000L,
            yearRange = 2000..2099
        )
        DatePickerDialog(
            onDismissRequest = close,
            confirmButton = {
                TextButton(enabled = state.selectedDateMillis != null, onClick = {
                    state.selectedDateMillis?.let { confirm(LocalDate.ofEpochDay(it / 86400000L), null) }
                }) { Text("确定") }
            },
            dismissButton = { TextButton(onClick = close) { Text("取消") } }
        ) {
            DatePicker(state=state, title={
                Text(dateTitle, Modifier.padding(start=24.dp,top=16.dp), fontSize=13.sp)
            })
        }
        return
    }
    val state = rememberTimePickerState(minute/60, minute%60, is24Hour=true)
    Dialog(onDismissRequest = { if(enabled)close() },
        properties = DialogProperties(usePlatformDefaultWidth=false)) {
        Surface(Modifier.imePadding().padding(12.dp).widthIn(max=384.dp).panelArrival(),
            shape = RoundedCornerShape(22.dp), color = surface) {
            BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal=16.dp,vertical=8.dp)){
                // The numeric editor also fits a split screen. Avoid changing
                // mode when the IME itself changes the available height.
                val narrow=maxWidth<272.dp
                val compact=narrow||maxHeight<460.dp
                var typing by remember { mutableStateOf(compact) }
                Column(horizontalAlignment=Alignment.CenterHorizontally){
                    Column(Modifier.weight(1f,fill=false).verticalScroll(rememberScrollState()),
                        horizontalAlignment=Alignment.CenterHorizontally) {
                        Row(Modifier.fillMaxWidth().heightIn(min=48.dp),
                            verticalAlignment=Alignment.CenterVertically){
                            Text(timeTitle,Modifier.weight(1f),fontSize=14.sp,fontWeight=FontWeight.Medium)
                            if(remove!=null)TextButton(enabled=enabled,onClick=remove){
                                Text("移除提醒",color=colors.error)
                            }
                        }
                        Spacer(Modifier.height(8.dp))
                        if(typing||narrow)TimeInput(state)
                        else TimePicker(state,layoutType=TimePickerLayoutType.Vertical)
                        options()
                    }
                    if(error.isNotBlank())Text(error,Modifier.fillMaxWidth(),fontSize=13.sp,color=colors.error)
                    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                        if(!narrow)MoriToolbarButton(if(typing)"切换到表盘" else "输入时间",
                            onClick={if(enabled)typing=!typing}){
                            WorkspaceMark(if(typing)Mark.Time else Mark.Keyboard,Modifier.size(22.dp),colors.onSurface)
                        }
                        Spacer(Modifier.weight(1f))
                        TextButton(enabled=enabled,onClick=close){Text("取消")}
                        TextButton(enabled=enabled,onClick={confirm(day,state.hour*60+state.minute)}){Text("确定")}
                    }
                }
            }
        }
    }
}
