package dev.mori

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.sp

internal enum class FileOp { Open, Share, Delete, Retry, Details }
internal data class FileActions(
    val sent:Boolean=false, val hasCopy:Boolean=true, val remove:Boolean=true, val retry:Boolean=false
) {
    val tap get() = if(hasCopy) FileOp.Open else FileOp.Details
    val canRetry get() = retry && hasCopy
    val hasMenu get() = hasCopy && (remove || canRetry)
    val direct: FileOp? get() = when {
        hasMenu -> null
        hasCopy -> FileOp.Share
        remove -> FileOp.Delete
        else -> null
    }
    val removeLabel get() = if (!sent) "删除文件" else if (hasCopy) "删除副本和记录" else "删除记录"
    val removeMessage get() = when {
        !sent -> "将从手机删除此文件，电脑上的文件不受影响。"
        hasCopy -> "将删除手机里的 Mori 副本和发送记录。若未另存，请先保留文件。"
        else -> "只删除手机上的发送记录，两端文件都会保留。"
    }
    val destructive get() = !sent || hasCopy
}

@Composable internal fun FileTileMenu(
    actions: FileActions, expanded: Boolean, show: (Boolean) -> Unit, invoke: (FileOp) -> Unit,
    grid:Boolean=false,enabled:Boolean=true
) {
    val direct = actions.direct
    if (!actions.hasMenu && direct == null) return
    val label = when (direct) {
        FileOp.Share -> "分享文件"
        FileOp.Delete -> actions.removeLabel
        else -> "更多操作"
    }
    val colors = MaterialTheme.colorScheme
    Box {
        PreciseTouch(48.dp,48.dp) {
            IconButton(
                enabled = enabled,
                onClick = { if (direct == null) show(true) else invoke(direct) },
                modifier = Modifier.size(48.dp).semantics { contentDescription = label }
            ) {
                val tint = if (grid) colors.onSurface else colors.onSurfaceVariant
                Box(
                    if (grid) Modifier.size(30.dp).background(colors.surface.copy(alpha = .93f),CircleShape)
                    else Modifier.size(30.dp),
                    contentAlignment = Alignment.Center
                ) {
                    when (direct) {
                        FileOp.Delete -> WorkspaceMark(Mark.Delete, Modifier.size(18.dp), tint)
                        FileOp.Share -> MoriGlyph("upload", Modifier.size(18.dp), tint)
                        else -> WorkspaceMark(Mark.More, Modifier.size(18.dp), tint)
                    }
                }
            }
        }
        if (direct != null) return@Box
        var attached by remember { mutableStateOf(false) }
        if (expanded && !attached) SideEffect { attached = true }
        // Anchor on the current item, away from the finger. Use a
        // vertical fallback for narrow grid cells and large accessibility text.
    if(expanded||attached)DropdownMenu(expanded=expanded&&enabled,onDismissRequest={show(false)},
        offset=if(grid||androidx.compose.ui.platform.LocalConfiguration.current.fontScale>1.25f)
            DpOffset(0.dp,(-48).dp) else DpOffset((if(actions.sent)-162 else -138).dp,(-24).dp),
        containerColor=colors.surface,
            tonalElevation=0.dp,shadowElevation=6.dp,shape=RoundedCornerShape(12.dp),
            border=BorderStroke(.75.dp,colors.outlineVariant.copy(alpha=.65f))) {
            @Composable fun item(action:FileOp,label:String,icon:@Composable ()->Unit) {
                DropdownMenuItem(enabled=expanded&&enabled,onClick={show(false);invoke(action)},contentPadding=PaddingValues(horizontal=13.dp),text={
                    Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(10.dp)){
                        icon()
                        Text(label,fontSize=14.sp,color=if(action==FileOp.Delete&&actions.destructive)colors.error else colors.onSurface)
                    }
                })
            }
            if(actions.hasCopy) {
                item(FileOp.Share,"分享"){MoriGlyph("upload",Modifier.size(17.dp),colors.onSurfaceVariant)}
            }
            if(actions.canRetry) item(FileOp.Retry,"重试发送"){WorkspaceMark(Mark.Sync,Modifier.size(17.dp),colors.onSurfaceVariant)}
            if(actions.remove) item(FileOp.Delete,actions.removeLabel){WorkspaceMark(Mark.Delete,Modifier.size(17.dp),if(actions.destructive)colors.error else colors.onSurfaceVariant)}
        }
    }
}

@Composable internal fun DeleteFilePrompt(
    name:String, actions:FileActions, busy:Boolean, cancel:()->Unit, confirm:()->Unit
) {
    val colors=MaterialTheme.colorScheme
    AlertDialog(onDismissRequest={if(!busy)cancel()},containerColor=colors.surface,shape=RoundedCornerShape(19.dp),
        modifier=Modifier.widthIn(max=356.dp),
        title={Text(actions.removeLabel+"？",fontSize=20.sp,fontWeight=FontWeight.SemiBold)},
        text={Text(name+"\n"+actions.removeMessage,
            fontSize=14.sp,lineHeight=21.sp,color=colors.onSurfaceVariant)},
        confirmButton={
            Button(onClick=confirm,enabled=!busy,shape=RoundedCornerShape(12.dp),
                modifier=Modifier.widthIn(min=88.dp).heightIn(min=48.dp),
                colors=if(actions.destructive)ButtonDefaults.buttonColors(containerColor=colors.error,contentColor=colors.onError)
                    else ButtonDefaults.buttonColors()){
                Text(if (busy) "处理中…" else if (actions.sent && !actions.hasCopy) "删除记录" else "删除")
            }
        },
        dismissButton={TextButton(enabled=!busy,onClick=cancel){Text("取消")}}
    )
}
