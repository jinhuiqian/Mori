package dev.mori

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.*
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable internal fun InlineContent(memory:HomeMemory,writing:Boolean,cancel:()->Unit,save:()->Unit){
    val title=memory.inlineTask?:return
    val focus=remember(title.id){FocusRequester()}
    val colors=MaterialTheme.colorScheme
    LaunchedEffect(title.id){focus.requestFocus()}
    Column(Modifier.fillMaxWidth()){
        BasicTextField(memory.inlineText,{if(it.text.length<=8448)memory.inlineText=it},
            readOnly=writing,minLines=1,maxLines=8,modifier=Modifier.fillMaxWidth()
                .focusRequester(focus).semantics{contentDescription="编辑待办内容"}
                .onPreviewKeyEvent{key->
                    if(key.type==KeyEventType.KeyDown&&key.key==Key.Enter&&key.isCtrlPressed){
                        if(!writing&&memory.inlineText.composition==null)save()
                        true
                    }else false
                },
            textStyle=MaterialTheme.typography.bodyLarge.copy(color=colors.onSurface,fontSize=16.sp,lineHeight=24.sp),
            cursorBrush=SolidColor(colors.primaryContainer))
        Spacer(Modifier.height(4.dp))
        HorizontalDivider(thickness=1.5.dp,color=colors.primaryContainer.copy(alpha=.65f))
        Row(Modifier.fillMaxWidth().padding(top=6.dp),horizontalArrangement=Arrangement.End){
            MoriToolbarButton("取消编辑",enabled=!writing,onClick=cancel){
                MoriGlyph("close",Modifier.size(19.dp),colors.onSurfaceVariant)
            }
            MoriToolbarButton("保存内容",enabled=!writing&&memory.inlineText.composition==null&&memory.inlineText.text.isNotBlank(),onClick=save){
                MoriGlyph("check",Modifier.size(20.dp),colors.primary)
            }
        }
    }
}
