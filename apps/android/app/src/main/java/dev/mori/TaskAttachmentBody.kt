package dev.mori

import android.graphics.Bitmap
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.pager.VerticalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.*
import kotlin.math.min

@Composable internal fun AttachmentPreview(owner:HomeScope,asset:TaskAsset,snapshot:StoredAttachment,
    busy:Boolean,close:()->Unit,open:()->Unit,save:()->Unit,share:()->Unit,remove:()->Unit){
    Dialog(onDismissRequest=close,properties=DialogProperties(usePlatformDefaultWidth=false,decorFitsSystemWindows=false)){
        key(owner,asset.id,asset.sha,snapshot.file,snapshot.modified){
            AttachmentStage(asset.name,snapshot.status,busy,close,open,save,share,remove){page->
                owner.readAttachment(asset,snapshot,page)
            }
        }
    }
}

@Composable internal fun AttachmentStage(name:String,status:String,busy:Boolean,close:()->Unit,open:()->Unit,
    save:()->Unit,share:()->Unit,remove:()->Unit,decode:suspend(Int)->AttachmentContent){
    val type=AttachmentType.of(name)
    val document=type==AttachmentType.Text
    val pdf=type==AttachmentType.Pdf
    var pages by rememberSaveable { mutableIntStateOf(1) }
    val pager=rememberPagerState{pages}
    val description=if(pdf&&pages>1)"${pager.currentPage+1} / $pages 页 · $status" else status
    val theme=MaterialTheme.colorScheme
    val light=document&&theme.background.luminance()>.5f
    val stage=if(light)theme.background else Color(0xff0b0c10)
    val bar=if(light)theme.surface else Color(0xff13141a)
    val ink=if(light)theme.onSurface else Color(0xfff4f4f6)
    val muted=if(light)theme.onSurfaceVariant else Color(0xff9e9ea8)
    AttachmentBars(light,stage)
    BoxWithConstraints(Modifier.fillMaxSize().background(stage).safeDrawingPadding()){
        val narrow=maxWidth<560.dp
        val labels=narrow&&maxHeight>=400.dp&&(maxWidth-20.dp)/4>=with(LocalDensity.current){60.sp.toDp()+6.dp}
        val actionColor=if(light)theme.primary else Color(0xffa8c7ff)
        val actions:@Composable RowScope.()->Unit={
            @Composable fun RowScope.tool(mark:Mark,label:String,action:()->Unit){
                val tint=if(mark==Mark.Delete){
                    if(light)theme.error else Color(0xffffb4ab)
                }else actionColor
                val frame=if(narrow)Modifier.weight(1f)else Modifier.width(48.dp)
                val name=if(labels)Modifier else Modifier.semantics{contentDescription=label}
                Column(frame.then(name).heightIn(min=if(labels)52.dp else 48.dp)
                    .clickable(enabled=!busy,role=Role.Button,onClick=action).padding(vertical=6.dp),
                    horizontalAlignment=Alignment.CenterHorizontally,verticalArrangement=Arrangement.Center){
                    WorkspaceMark(mark,Modifier.size(20.dp),tint)
                    if(labels)Text(label,Modifier.padding(top=4.dp),fontSize=12.sp,lineHeight=16.sp,color=tint,maxLines=1)
                }
            }
            tool(Mark.External,"打开原文件",open)
            tool(Mark.Save,"另存为",save)
            tool(Mark.Share,"分享",share)
            tool(Mark.Delete,"删除附件",remove)
        }
        Column(Modifier.fillMaxSize()){
            Column(Modifier.fillMaxWidth().background(bar).padding(start=8.dp,end=12.dp,top=4.dp,bottom=4.dp)){
                Row(verticalAlignment=Alignment.CenterVertically){
                    MoriToolbarButton("返回",onClick=close){MoriGlyph("back",Modifier.size(23.dp),ink)}
                    Column(Modifier.weight(1f).padding(start=8.dp)){
                        FileNameText(name,15.5.sp,FontWeight.SemiBold,color=ink)
                        Text(description,Modifier.padding(top=2.dp),fontSize=12.5.sp,color=muted,maxLines=1,overflow=TextOverflow.Ellipsis)
                    }
                    if(!narrow)Row(content=actions)
                }
                if(narrow)Row(Modifier.fillMaxWidth(),content=actions)
            }
            HorizontalDivider(color=ink.copy(alpha=.07f))
            val body=Modifier.weight(1f).fillMaxWidth()
            if(pdf){
                VerticalPager(state=pager,modifier=body,pageSpacing=6.dp){index->
                    AttachmentPage(index,"$name · 第 ${index+1} 页",true,ink,muted,actionColor,decode){pages=it}
                }
            }else{
                Box(body.background(if(light)theme.surface else stage)){
                    AttachmentPage(0,name,false,ink,muted,actionColor,decode){}
                }
            }
        }
    }
}

@Composable private fun AttachmentPage(index:Int,name:String,pdf:Boolean,ink:Color,muted:Color,
    accent:Color,decode:suspend(Int)->AttachmentContent,count:(Int)->Unit){
    var content by remember(index){mutableStateOf<AttachmentContent?>(null)}
    var failed by remember(index){mutableStateOf(false)}
    var problem by remember(index){mutableStateOf<String?>(null)}
    var reload by remember(index){mutableIntStateOf(0)}
    LaunchedEffect(index,reload){
        failed=false
        try{
            val result=withContext(Dispatchers.IO){decode(index)}
            ensureActive()
            count(result.pages)
            content=result
        }catch(e:CancellationException){throw e}
        catch(_:java.nio.charset.CharacterCodingException){problem="无法识别文字编码，请打开原文件查看"}
        catch(_:SecurityException){if(pdf)problem="无法预览受保护的 PDF，请打开原文件查看" else failed=true}
        catch(_:AttachmentPreviewTooLarge){problem="附件较大，请打开原文件查看"}
        catch(_:Exception){failed=true}
        catch(_:OutOfMemoryError){failed=true}
    }
    Box(Modifier.fillMaxSize().then(if(pdf)Modifier.padding(6.dp)else Modifier),
        contentAlignment=Alignment.Center){
        val loaded=content
        when{
            loaded?.picture!=null->PictureBody(loaded.picture,name,pdf)
            loaded?.text!=null->AttachmentDocument(loaded.text,ink,muted)
            problem!=null->Text(problem.orEmpty(),Modifier.padding(20.dp),color=muted,textAlign=TextAlign.Center)
            failed->TextButton(onClick={reload++}){
                WorkspaceMark(Mark.Sync,tint=muted)
                Text("暂时无法预览，点击重试",Modifier.padding(start=8.dp),color=muted)
            }
            else->CircularProgressIndicator(Modifier.size(24.dp),color=accent,strokeWidth=2.dp)
        }
    }
}

// Dialog windows have their own bar controller. The activity can be light
// while its photo reader is dark, including on three-button navigation.
@Suppress("DEPRECATION")
@Composable private fun AttachmentBars(light:Boolean,stage:Color){
    val view=LocalView.current
    val window=(view.parent as? DialogWindowProvider)?.window?:return
    val density=LocalDensity.current
    val taps=WindowInsets.tappableElement
    val buttons=taps.getBottom(density)>0||taps.getLeft(density,LayoutDirection.Ltr)>0||
        taps.getRight(density,LayoutDirection.Ltr)>0
    LaunchedEffect(window,light,buttons){
        window.decorView.setBackgroundColor(stage.toArgb())
        window.statusBarColor=android.graphics.Color.TRANSPARENT
        window.navigationBarColor=android.graphics.Color.TRANSPARENT
        val bars=WindowCompat.getInsetsController(window,view)
        bars.isAppearanceLightStatusBars=light
        bars.isAppearanceLightNavigationBars=light&&!buttons
        window.isNavigationBarContrastEnforced=buttons&&light
    }
}

// The decoder is bounded independently from the visual scale. Draw only the
// visible viewport, even for a very long screen capture zoomed to 8x.
@Composable private fun PictureBody(source:Bitmap,name:String,pdf:Boolean){
    val picture=remember(source){source.asImageBitmap()}
    val tall=!pdf&&picture.height>picture.width*2.4
    var zoom by remember(picture){mutableFloatStateOf(1f)}
    var pan by remember(picture){mutableStateOf(Offset.Zero)}
    fun fit(w:Float,h:Float)=if(tall)w/picture.width else min(w/picture.width,h/picture.height)
    fun center(w:Float,h:Float,w1:Float,h1:Float)=Offset((w-w1)/2,if(tall&&h1>h)0f else (h-h1)/2)
    fun clamp(delta:Float,area:Float,image:Float,base:Float)=if(image<=area)0f else delta.coerceIn(area-image-base,-base)
    fun transform(view:IntSize,focus:Offset,delta:Offset,ratio:Float){
        if(view.width==0||view.height==0)return
        val w=view.width.toFloat()
        val h=view.height.toFloat()
        val start=fit(w,h)
        val next=(zoom*ratio).coerceIn(1f,8f)
        val wide=picture.width*start
        val high=picture.height*start
        val old=center(w,h,wide*zoom,high*zoom)
        val origin=old+Offset(clamp(pan.x,w,wide*zoom,old.x),clamp(pan.y,h,high*zoom,old.y))
        val base=center(w,h,wide*next,high*next)
        val moved=focus+(origin-focus)*(next/zoom)+delta-base
        pan=Offset(clamp(moved.x,w,wide*next,base.x),clamp(moved.y,h,high*next,base.y))
        zoom=next
    }
    Canvas(Modifier.fillMaxSize().semantics{contentDescription=name}
        .pointerInput(picture){
            detectTapGestures(onDoubleTap={point->
                transform(size,point,Offset.Zero,if(zoom>1.01f)1f/zoom else 2.4f)
            })
        }
        .pointerInput(picture,pdf){
            // Hand a one-finger swipe at fit size to the document pager.
            // Once the reader pinches, keep this gesture on the current page.
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed=false)
                var own=false
                var travel=Offset.Zero
                do{
                    val event=awaitPointerEvent()
                    val multi=event.changes.count{it.pressed}>1
                    if(!own && event.changes.any{it.positionChanged() && it.isConsumed})break
                    val movement=event.calculatePan()
                    travel+=movement
                    if(multi||(!pdf||zoom>1.001f)&&travel.getDistance()>viewConfiguration.touchSlop)own=true
                    if(own){
                        val center=event.calculateCentroid(useCurrent=false)
                        if(center!=Offset.Unspecified)transform(size,center,movement,event.calculateZoom())
                        event.changes.forEach{if(it.positionChanged())it.consume()}
                    }
                }while(event.changes.any{it.pressed})
            }
        }){
        val factor=fit(size.width,size.height)*zoom
        val width=picture.width*factor
        val height=picture.height*factor
        val base=center(size.width,size.height,width,height)
        val x=base.x+clamp(pan.x,size.width,width,base.x)
        val y=base.y+clamp(pan.y,size.height,height,base.y)
        withTransform({
            clipRect(0f,0f,size.width,size.height)
            translate(x,y)
            scale(factor,factor,Offset.Zero)
        }){drawImage(picture,srcSize=IntSize(picture.width,picture.height),filterQuality=FilterQuality.Medium)}
    }
}

@Composable private fun AttachmentDocument(doc:AttachmentText,ink:Color,muted:Color){
    Column(Modifier.fillMaxSize().padding(16.dp)){
        if(doc.truncated)Text("部分预览",Modifier.padding(bottom=8.dp),color=muted)
        if(doc.rows!=null)AttachmentTable(doc.rows,ink,muted)
        else SelectionContainer(Modifier.fillMaxSize().verticalScroll(rememberScrollState())){
            Text(doc.text.ifEmpty{"（空文件）"},fontFamily=FontFamily.Monospace,fontSize=13.5.sp,lineHeight=21.sp,color=ink)
        }
    }
}

private val numberCell=Regex("""[+-]?[\d,]+(?:\.\d+)?%?""")

@Composable private fun AttachmentTable(rows:List<List<String>>,ink:Color,muted:Color){
    val columns=rows.maxOf{it.size}
    val heading=rows.size>1&&rows.first().count{it.isNotEmpty()}>=2&&rows.first().none(numberCell::matches)
    val em=with(LocalDensity.current){14.sp.toDp()}
    val widths=remember(rows,em){
        val data=MutableList(columns){em*3.3f+24.dp}
        for(row in rows)row.forEachIndexed{i,value->
            var length=0f
            var at=0
            while(length<20f&&at<value.length){
                val point=value.codePointAt(at)
                length+=if(point>=0x2e80)1.05f else .62f
                at+=Character.charCount(point)
            }
            data[i]=maxOf(data[i],em*min(length,20f)+27.dp)
        }
        data
    }
    val numeric=remember(rows){
        val data=if(heading)rows.drop(1)else rows
        List(columns){i->
            val cells=data.mapNotNull{it.getOrNull(i)?.takeIf(String::isNotEmpty)}
            cells.isNotEmpty()&&cells.all(numberCell::matches)
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize()){
        val fixed=heading&&maxHeight>=em*7&&rows.first().all{it.length<=16&&!it.contains('\n')}
        val total=widths.fold(0.dp){sum,w->sum+w}
        val extra=maxOf(0.dp,maxWidth-total)/columns
        val start=if(fixed)1 else 0
        @Composable fun line(index:Int){
            val header=heading&&index==0
            Row(Modifier.fillMaxWidth().background(if(header)ink.copy(alpha=.05f)else Color.Transparent)){
                repeat(columns){col->
                    Text(rows[index].getOrNull(col).orEmpty(),Modifier.width(widths[col]+extra).padding(horizontal=12.dp,vertical=10.dp),
                        color=if(header)muted else ink,fontWeight=if(header)FontWeight.SemiBold else FontWeight.Normal,
                        fontSize=14.sp,lineHeight=19.6.sp,textAlign=if(numeric[col])TextAlign.End else TextAlign.Start,
                        style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"))
                }
            }
            HorizontalDivider(color=ink.copy(alpha=.1f))
        }
        val scroll=rememberScrollState()
        val overflow=total>maxWidth
        val viewport=maxWidth
        Column(Modifier.padding(bottom=if(overflow)14.dp else 0.dp)
            .horizontalScroll(scroll).width(maxOf(total,viewport))){
            if(fixed)line(0)
            LazyColumn(Modifier.fillMaxWidth().weight(1f)){
                items(rows.size-start){line(it+start)}
            }
        }
        if(overflow)Canvas(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(7.dp)){
            val max=scroll.maxValue
            if(max>0&&max<Int.MAX_VALUE){
                val width=(size.width*size.width/(size.width+max)).coerceIn(min(24.dp.toPx(),size.width),size.width)
                val left=(size.width-width)*(scroll.value.toFloat()/max)
                drawRoundRect(muted.copy(alpha=.5f),Offset(left,0f),Size(width,size.height),CornerRadius(size.height/2))
            }
        }
    }
}
