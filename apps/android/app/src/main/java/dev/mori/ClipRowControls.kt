package dev.mori

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*

/** Only ordinary text participates in Android's selection service. A secret is
 * reloaded on demand and owned by the foreground page, never a scroll item. */
@Composable internal fun ClipTextBody(item:ClipItem,full:String?,batch:Boolean,enabled:Boolean,toggle:()->Unit,search:ClipSearch=ClipSearch.empty){
    val colors=MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth()){
        if(item.secret){
            if(full!=null)Text(full,Modifier.padding(top=10.dp),fontSize=15.sp,lineHeight=22.5.sp)
            TextButton(onClick=toggle,enabled=enabled&&!batch,contentPadding=PaddingValues(horizontal=4.dp)){
                WorkspaceMark(if(full==null)Mark.Eye else Mark.Hidden,Modifier.size(16.dp),colors.onSurfaceVariant)
                Spacer(Modifier.width(7.dp))
                Text(if(full==null)"显示敏感内容"else"隐藏内容",fontSize=13.sp,color=colors.onSurfaceVariant)
            }
            return@Column
        }
        val code=item.type==4
        val mono=code||item.type==1||item.type==2
        val decoration=if(!batch&&code){
            val shape=RoundedCornerShape(10.dp)
            Modifier.fillMaxWidth().background(colors.background,shape).border(1.dp,colors.outlineVariant.copy(alpha=.8f),shape)
                .padding(horizontal=if(full==null)11.dp else 13.dp,vertical=if(full==null)9.dp else 11.dp)
        }else Modifier.fillMaxWidth()
        var wrapped by remember(item){mutableStateOf(false)}
        val plain=full?:item.preview
        val tint=colors.primary.copy(alpha=.16f)
        val display=remember(plain,search,tint){
            val runs=search.highlights(plain)
            if(runs.isEmpty())AnnotatedString(plain) else buildAnnotatedString {
                append(plain)
                val mark=SpanStyle(background=tint)
                for(run in runs)addStyle(mark,run.first,run.last+1)
            }
        }
        @Composable fun body(){
            Text(display,modifier=decoration,color=if(item.type==3)colors.primary else colors.onSurface,
                fontFamily=if(mono)FontFamily.Monospace else MaterialTheme.typography.bodyLarge.fontFamily,
                fontSize=if(mono)15.5.sp else 16.sp,lineHeight=if(mono)23.25.sp else 24.sp,
                maxLines=if(full==null)4 else Int.MAX_VALUE,overflow=if(full==null)TextOverflow.Ellipsis else TextOverflow.Clip,
                onTextLayout={if(full==null)wrapped=it.hasVisualOverflow})
        }
        if(batch||!enabled)body() else SelectionContainer{body()}
        if(!batch&&(full!=null||wrapped||item.truncated)){
            TextButton(onClick=toggle,enabled=enabled,modifier=Modifier.align(Alignment.End)
                .padding(top=4.dp).height(28.dp),contentPadding=PaddingValues(horizontal=8.dp,vertical=2.dp)){
                Text(if(full==null)"展开全文"else"收起",fontSize=12.sp,fontWeight=FontWeight.SemiBold)
                Spacer(Modifier.width(5.dp))
                MoriGlyph("down",Modifier.size(15.dp).graphicsLayer{rotationZ=if(full==null)0f else 180f},colors.primary)
            }
        }
    }
}

@Composable internal fun ClipCopyAction(copied:Boolean,iconOnly:Boolean,enabled:Boolean,copy:()->Unit){
    val colors=MaterialTheme.colorScheme
    val ink=if(copied)taskSuccessColor()else colors.primary
    val caption=if(copied)"已复制"else"复制"
    TextButton(enabled=enabled,onClick=copy,modifier=Modifier.heightIn(min=48.dp)
        .widthIn(min=48.dp).semantics{if(copied)liveRegion=LiveRegionMode.Polite
            if(iconOnly)contentDescription=caption},
        colors=ButtonDefaults.textButtonColors(containerColor=if(copied)ink.copy(alpha=.09f)
            else androidx.compose.ui.graphics.Color.Transparent,contentColor=ink),
        contentPadding=PaddingValues(horizontal=if(iconOnly)0.dp else 14.dp)){
        if(copied)MoriGlyph("check",Modifier.size(18.dp),ink)
        else WorkspaceMark(Mark.OutlineCopy,Modifier.size(18.dp),ink)
        if(!iconOnly){
            Spacer(Modifier.width(8.dp))
            Box(Modifier.width(with(LocalDensity.current){14.sp.toDp()*3.2f}),contentAlignment=Alignment.Center){
                Text(caption,fontSize=14.sp,fontWeight=FontWeight.Medium,maxLines=1)
            }
        }
    }
}

/** Keep the escape and delete targets fixed as more rows are chosen. */
@Composable internal fun ClipboardBatchBar(
    count:Int, all:Boolean, enabled:Boolean, select:()->Unit, copy:(String?)->Unit,
    delete:()->Unit, close:()->Unit
) {
    val colors=MaterialTheme.colorScheme
    val ready=enabled&&count>0
    val multi=count>1
    val radius=RoundedCornerShape(10.dp)
    Surface(Modifier.fillMaxWidth().padding(vertical=7.dp),shape=RoundedCornerShape(15.dp),
        color=colors.surface,shadowElevation=2.dp,border=BorderStroke(.75.dp,colors.outlineVariant)){
        BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal=6.dp,vertical=3.dp)){
            val em=with(LocalDensity.current){13.sp.toDp()}
            val split=maxWidth<em*14f+162.dp
            val manage:@Composable RowScope.()->Unit={
                Box(Modifier.weight(1f),contentAlignment=Alignment.CenterStart){
                    Text(if(split)"已选 $count 条"else"$count 条",modifier=Modifier
                        .semantics{contentDescription="已选 $count 条"}
                        .background(colors.secondaryContainer,radius).padding(horizontal=7.dp,vertical=5.dp),
                        fontSize=12.sp,fontWeight=FontWeight.Medium,color=colors.primary,maxLines=1)
                }
                TextButton(onClick=select,enabled=enabled,
                    modifier=Modifier.widthIn(min=48.dp).semantics{contentDescription=if(all)"取消全选"else"全选本页"},
                    contentPadding=PaddingValues(horizontal=6.dp)){
                    Text(if(all)"取消"else"全选",fontSize=13.sp)
                }
            }
            val joins:@Composable RowScope.()->Unit={
                Button(onClick={copy(if(multi)"\n"else null)},enabled=ready,
                    modifier=if(split)Modifier.weight(1f)else Modifier.width(if(multi)em*4+18.dp else em*8+40.dp),
                    shape=radius,contentPadding=PaddingValues(horizontal=5.dp),
                    colors=ButtonDefaults.buttonColors(containerColor=colors.primaryContainer,contentColor=colors.onPrimaryContainer)){
                    Text(if(multi)"换行复制"else"复制",fontSize=13.sp,maxLines=1)
                }
                if(multi){
                    Spacer(Modifier.width(4.dp))
                    OutlinedButton(onClick={copy(" ")},enabled=ready,
                        modifier=if(split)Modifier.weight(1f)else Modifier.width(em*4+18.dp),
                        shape=radius,contentPadding=PaddingValues(horizontal=5.dp)){
                        Text("空格拼接",fontSize=13.sp,maxLines=1)
                    }
                }
            }
            Column{
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                    manage()
                    if(!split)joins()
                    IconButton(onClick=delete,enabled=ready,modifier=Modifier.size(48.dp).semantics{contentDescription="删除所选记录"}){
                        WorkspaceMark(Mark.Delete,Modifier.size(18.dp),if(ready)colors.error else LocalContentColor.current)
                    }
                    IconButton(onClick=close,modifier=Modifier.size(48.dp).semantics{contentDescription="退出多选"}){
                        MoriGlyph("close",Modifier.size(16.dp),colors.onSurfaceVariant)
                    }
                }
                if(split)Row(Modifier.fillMaxWidth().padding(start=4.dp,end=4.dp,bottom=2.dp),verticalAlignment=Alignment.CenterVertically){
                    joins()
                }
            }
        }
    }
}

@Composable internal fun ClipRowMenu(open:Boolean,formats:Int,canDelete:Boolean,
    dismiss:()->Unit,convert:(Int)->Unit,remove:()->Unit){
    // Keep the outgoing menu's height unchanged during the closing animation.
    var lastMask by remember{mutableIntStateOf(-1)}
    if(!open&&lastMask<0)return
    if(open&&lastMask!=formats)SideEffect{lastMask=formats}
    val mask=if(open)formats else lastMask
    val colors=MaterialTheme.colorScheme
    DropdownMenu(expanded=open,onDismissRequest=dismiss,modifier=Modifier.widthIn(min=156.dp),
        offset=DpOffset(0.dp,(-48).dp),shape=RoundedCornerShape(12.dp),containerColor=colors.surface,
        shadowElevation=6.dp,border=BorderStroke(.75.dp,colors.outlineVariant.copy(alpha=.65f))){
        @Composable fun entry(title:String,mark:Mark,destructive:Boolean=false,action:()->Unit){
            val tint=if(destructive)colors.error else colors.onSurface
            Row(Modifier.fillMaxWidth().clickable(enabled=open&&(!destructive||canDelete),role=Role.Button){
                dismiss()
                action()
            }.heightIn(min=48.dp).padding(horizontal=16.dp,vertical=7.dp),verticalAlignment=Alignment.CenterVertically){
                WorkspaceMark(mark,Modifier.size(17.dp),if(destructive)tint else colors.onSurfaceVariant)
                Spacer(Modifier.width(10.dp))
                Text(title,color=tint,fontSize=14.sp,maxLines=2,overflow=TextOverflow.Ellipsis)
            }
        }
        if(mask and 1!=0)entry("只复制链接",Mark.Copy){convert(1)}
        if(mask and 2!=0)entry("合并段内换行并复制",Mark.Copy){convert(2)}
        if(mask and 4!=0)entry("复制为 Markdown 表格",Mark.Copy){convert(4)}
        if(mask and 7!=0)Box(Modifier.fillMaxWidth().height(8.dp),contentAlignment=Alignment.Center){
            HorizontalDivider(Modifier.padding(horizontal=8.dp),color=colors.outlineVariant)
        }
        entry("删除",Mark.Delete,true,remove)
    }
}
