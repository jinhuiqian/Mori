package dev.mori

import android.content.res.Configuration
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.key.*
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** The widget edits only the text of the selected occurrence's task.
 * Keep the field local to the visible dialog and the draft with its owner. */
@Composable internal fun WidgetEditor(
    text:String,busy:Boolean,error:String,change:(String)->Unit,cancel:()->Unit,save:()->Unit
){
    val focus=remember{FocusRequester()}
    val hardware=LocalConfiguration.current.keyboard==Configuration.KEYBOARD_QWERTY
    val colors=MaterialTheme.colorScheme
    val canSave=!busy&&text.isNotBlank()
    AlertDialog(
        onDismissRequest=cancel,
        containerColor=colors.surface,
        title={
            Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(10.dp)){
                Box(Modifier.size(30.dp).background(colors.primary.copy(alpha=.12f),RoundedCornerShape(8.dp)),
                    contentAlignment=Alignment.Center){
                    Canvas(Modifier.size(18.dp)){
                        val u=size.width/20f
                        fun line(x:Float,y:Float,end:Float,bottom:Float=y){
                            drawLine(colors.primary,Offset(x*u,y*u),Offset(end*u,bottom*u),2*u,StrokeCap.Round)
                        }
                        line(2f,4f,14f)
                        line(2f,9f,10f)
                        line(2f,14f,6f)
                        line(11f,16f,18f,9f)
                    }
                }
                Text("编辑待办",fontSize=19.sp,fontWeight=FontWeight.SemiBold)
            }
        },
        text={
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())){
                Row(Modifier.fillMaxWidth().padding(bottom=8.dp),verticalAlignment=Alignment.CenterVertically){
                    Text("待办内容",Modifier.weight(1f),fontWeight=FontWeight.Medium)
                    if(hardware)Text("Ctrl+Enter 保存",fontSize=12.sp,color=colors.onSurfaceVariant)
                }
                OutlinedTextField(text,{if(it.length<=8448)change(it)},enabled=!busy,minLines=3,maxLines=8,
                    shape=RoundedCornerShape(12.dp),placeholder={Text("内容")},
                    modifier=Modifier.fillMaxWidth().focusRequester(focus).onPreviewKeyEvent{
                        if(it.isCtrlPressed&&(it.key==Key.Enter||it.key==Key.NumPadEnter)){
                            if(it.type==KeyEventType.KeyDown&&canSave)save()
                            true
                        }else false
                    })
                ErrorLine(error)
            }
            LaunchedEffect(Unit){if(!busy)focus.requestFocus()}
        },
        confirmButton={Button(onClick=save,enabled=canSave){Text(if(busy)"正在保存…" else "保存")}},
        dismissButton={TextButton(onClick=cancel,enabled=!busy){Text("取消")}}
    )
}
