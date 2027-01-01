package dev.mori

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.*
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest

internal data class AttachmentSave(val asset:TaskAsset,val destination:Uri?=null)

// Scoped to one paired computer. Persist picker ownership across rotation,
// but never put a bitmap, document body or permission into saved state.
internal class AttachmentViewerState {
    var selected by mutableStateOf<TaskAsset?>(null)
    var menu by mutableStateOf(false)
    var confirm by mutableStateOf(false)
    var save by mutableStateOf<AttachmentSave?>(null)
    fun show(asset:TaskAsset,actions:Boolean){
        selected=asset
        menu=actions
        confirm=false
    }
    fun close(){
        selected=null
        menu=false
        confirm=false
    }
    fun clear(){close();save=null}
}

private fun TaskAsset.mime():String =
    MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
        ?:"application/octet-stream"

private fun Context.notice(text:String)=Toast.makeText(this,text,Toast.LENGTH_SHORT).show()

internal fun HomeScope.openAttachment(c:Context,asset:TaskAsset,share:Boolean){
    if(!current())return
    try{
        val uri=attachmentUri(asset)
        val intent=if(share)Intent(Intent.ACTION_SEND).setType(asset.mime()).putExtra(Intent.EXTRA_STREAM,uri)
            else Intent(Intent.ACTION_VIEW).setDataAndType(uri,asset.mime())
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        c.startActivity(if(share)Intent.createChooser(intent,"分享附件")else intent)
    }catch(_:android.content.ActivityNotFoundException){
        c.notice("没有可打开此文件的应用。")
    }catch(_:Exception){c.notice("附件暂不可用，请检查同步状态。")}
}

// Replace only an automatic image title when a real preview is available.
// An authored description or a meaningful file name stays visible.
internal fun imageTask(files:List<TaskAsset>,text:String):Boolean{
    if(files.isEmpty()||files.none{it.available}||files.any{AttachmentType.of(it.name)!=AttachmentType.Image})return false
    val title=text.trim()
    return title.isEmpty() || title=="图片" || title=="截图待办" || title=="${files.size} 个附件" ||
        (files.size==1 && title==files[0].name && title.substringBeforeLast('.') in setOf("截图","待办照片","粘贴图片","图片"))
}

internal fun inlineAssets(files:List<TaskAsset>,text:String,width:Float):Boolean{
    if(files.isEmpty()||text.isBlank())return false
    val pictures=files.all{AttachmentType.of(it.name)==AttachmentType.Image}
    val narrow=width<(if(pictures)410 else 480)||text.contains('\n')
    return if(pictures)files.size<=(if(narrow)1 else 2) else !narrow&&files.size==1
}

@OptIn(ExperimentalLayoutApi::class,ExperimentalFoundationApi::class)
@Composable internal fun AttachmentChips(owner:HomeScope,state:AttachmentViewerState,files:List<TaskAsset>,enabled:Boolean,inline:Boolean=false,featured:Boolean=false){
    val colors=MaterialTheme.colorScheme
    val c=LocalContext.current
    val scope=rememberCoroutineScope()
    val layout=when{
        inline->Modifier.padding(start=8.dp,end=2.dp,top=4.dp)
        featured->Modifier.fillMaxWidth()
        else->Modifier.fillMaxWidth().padding(top=6.dp)
    }
    FlowRow(layout,horizontalArrangement=Arrangement.spacedBy(6.dp),
        verticalArrangement=Arrangement.spacedBy(6.dp)){
        files.forEach{asset->key(asset.id,asset.sha,asset.available){
            val type=AttachmentType.of(asset.name)
            val image=type==AttachmentType.Image
            val open=when(type){
                AttachmentType.Image->"查看图片"
                AttachmentType.External->"打开"
                else->"预览附件"
            }
            val primary=featured && files.size==1
            val radius=RoundedCornerShape(if(primary)11.dp else 8.dp)
            val frame=Modifier.clip(radius).background(colors.background).border(
                1.dp,colors.outlineVariant.copy(alpha=.9f),radius
            ).combinedClickable(enabled=enabled,role=Role.Button,onClickLabel=if(asset.available)open else "查看附件状态",
                onLongClickLabel="附件操作",onLongClick={if(owner.current())state.show(asset,true)}){
                if(owner.current())when{
                    !asset.available->scope.launch{
                        val message=withContext(Dispatchers.IO){
                            runCatching{owner.storedAttachment(asset).status}.getOrDefault("附件已变化，请重新打开。")
                        }
                        if(owner.present(HomePage.Todo))c.notice(message)
                    }
                    type==AttachmentType.External->owner.openAttachment(c,asset,false)
                    else->state.show(asset,false)
                }
            }
            if(image){
                val edge=when{primary->218;inline->40;featured->72;else->60}
                val scale=if(primary)Modifier.widthIn(max=edge.dp).fillMaxWidth().height(108.dp)
                    else Modifier.size(edge.dp)
                Box(frame.then(scale).semantics{contentDescription=asset.name},contentAlignment=Alignment.Center){
                    if(asset.available)TaskThumbnail(owner,asset,edge,primary)
                    else WorkspaceMark(Mark.Sync,Modifier.size(17.dp),colors.onSurfaceVariant)
                }
            }else{
                Row(frame.widthIn(max=if(inline)132.dp else 340.dp).heightIn(min=40.dp).padding(horizontal=7.dp,vertical=4.dp),
                    verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(5.dp)){
                    if(asset.available){
                        FileMark(asset.name,Modifier.size(20.dp))
                    }else WorkspaceMark(Mark.Save,Modifier.size(14.dp),colors.onSurfaceVariant)
                    FileNameText(asset.name,12.5.sp,FontWeight.Medium,lineHeight=17.5.sp,
                        color=if(asset.available)colors.onSurface else colors.onSurfaceVariant)
                }
            }
        }}
    }
}

@Composable internal fun ComposerAttachments(owner:HomeScope,memory:HomeMemory,enabled:Boolean){
    val colors=MaterialTheme.colorScheme
    val activity=LocalContext.current
    val files=memory.draftFiles
    androidx.compose.foundation.lazy.LazyRow(Modifier.fillMaxWidth().padding(top=6.dp),horizontalArrangement=Arrangement.spacedBy(8.dp)){
        items(files.size,key={files[it].id}){i->
            val asset=files[i]
            val picture=AttachmentType.of(asset.name)==AttachmentType.Image
            val shape=RoundedCornerShape(10.dp)
            Box(Modifier.size(if(picture)88.dp else 144.dp,76.dp).clip(shape)
                .background(colors.background).border(1.dp,colors.outlineVariant,shape).clickable(enabled=enabled){
                    if(owner.present(HomePage.Todo))owner.openAttachment(activity,asset,false)
                },contentAlignment=Alignment.Center){
                if(picture)TaskThumbnail(owner,asset,88)
                else FileNameText(asset.name,13.sp,FontWeight.Medium,maxLines=2,lineHeight=18.sp)
                Box(Modifier.align(Alignment.TopEnd).size(36.dp).clip(androidx.compose.foundation.shape.CircleShape)
                    .background(colors.surface.copy(alpha=.90f))
                    .clickable(enabled=enabled,role=Role.Button){memory.removeFile(asset)}
                    .semantics{contentDescription=if(picture)"移除图片"else"移除附件"},
                    contentAlignment=Alignment.Center){MoriGlyph("close",Modifier.size(18.dp))}
            }
        }
    }
}

@Composable internal fun TaskPicture(image:android.graphics.Bitmap,primary:Boolean){
    val tall=primary&&image.height>image.width*2.4
    val scale=when{
        tall->ContentScale.FillWidth
        primary->ContentScale.Fit
        else->ContentScale.Crop
    }
    Image(remember(image){image.asImageBitmap()},null,Modifier.fillMaxSize(),
        alignment=if(tall)Alignment.TopCenter else Alignment.Center,contentScale=scale)
}

@Composable private fun TaskThumbnail(owner:HomeScope,asset:TaskAsset,sideDp:Int,primary:Boolean=false){
    val edge=with(androidx.compose.ui.platform.LocalDensity.current){artworkEdge(sideDp.dp.toPx(),!primary)}
    // produceState restarts the producer on a key change but retains the
    // old state value. Give the new asset its own bitmap and cancellation.
    key(owner,asset,edge){
        TaskThumbnailContent(owner,asset,edge,primary)
    }
}

@Composable private fun TaskThumbnailContent(owner:HomeScope,asset:TaskAsset,edge:Int,primary:Boolean){
    var failed by remember{mutableStateOf(false)}
    val signal=remember{android.os.CancellationSignal()}
    DisposableEffect(signal){onDispose{signal.cancel()}}
    val thumbnail by produceState<android.graphics.Bitmap?>(null){
        try{
            val uri=withContext(Dispatchers.IO){owner.attachmentUri(asset)}
            val image=FileThumbnails.load(owner.context,uri,asset.name,asset.size,signal,edge,asset.sha)
            if(owner.present(HomePage.Todo)){
                value=image
                failed=image==null
            }
        }catch(e:CancellationException){throw e}
        catch(_:Exception){failed=true}
    }
    val image=thumbnail
    when{
        image!=null->TaskPicture(image,primary)
        failed&&primary->Column(Modifier.padding(8.dp),horizontalAlignment=Alignment.CenterHorizontally){
            WorkspaceSymbolImage(WorkspaceSymbol.Picture,Modifier.size(22.dp),MaterialTheme.colorScheme.onSurfaceVariant)
            FileNameText(asset.name,13.sp,FontWeight.Medium,maxLines=2)
        }
        failed->WorkspaceSymbolImage(WorkspaceSymbol.Picture,Modifier.size(15.dp),MaterialTheme.colorScheme.onSurfaceVariant)
        else->ListProgress("正在读取附件",Modifier.fillMaxSize())
    }
}

private suspend fun HomeScope.exportAttachment(asset:TaskAsset,uri:Uri)=withContext(Dispatchers.IO){
    require(uri.scheme=="content"&&uri.authority!=context.packageName+".files")
    val snapshot=storedAttachment(asset)
    check(snapshot.local)
    val job=currentCoroutineContext()
    fun valid(){
        job.ensureActive()
        check(present(HomePage.Todo))
        check(Todos.get(context,peer).attachment(asset.id,asset.sha)!=null)
    }
    snapshot.file.inputStream().use{source->
        valid()
        checkNotNull(context.contentResolver.openOutputStream(uri,"wt")).use{output->
            MoriStream.copy(source,output,asset.size,guard=::valid)
        }
    }
    val latest=storedAttachment(asset)
    check(latest.local&&latest.modified==snapshot.modified)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun TaskViewer(owner:HomeScope,state:AttachmentViewerState,visible:Boolean){
    val c=LocalContext.current
    val scope=rememberCoroutineScope()
    // Keep the launcher registered while DocumentsUI covers the activity.
    val pick=rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()){result->
        val pending=state.save?:return@rememberLauncherForActivityResult
        val destination=result.data?.data
        if(pending.destination!=null)return@rememberLauncherForActivityResult
        state.save=if(owner.active&&owner.generation==Bridge.presentationGeneration.get()&&
            result.resultCode==Activity.RESULT_OK&&destination?.scheme=="content")pending.copy(destination=destination)else null
    }
    if(!visible)return
    state.save?.let{save->save.destination?.let{uri->
        LaunchedEffect(save,owner){
            // Claim once. If writing is interrupted, never replay into the destination.
            try{
                owner.exportAttachment(save.asset,uri)
                if(owner.current())c.notice("已保存")
            }catch(e:CancellationException){throw e}
            catch(_:Exception){if(owner.current())c.notice("保存未完成，请重试。")}
            finally{if(state.save===save)state.save=null}
        }
    }}
    val asset=state.selected?:return
    val type=AttachmentType.of(asset.name)
    var stored by remember(owner,asset){mutableStateOf<StoredAttachment?>(null)}
    var deleting by remember(asset){mutableStateOf(false)}
    LaunchedEffect(owner,asset){
        try{
            val store=owner.guarded{Todos.get(c,owner.peer)}
            store.changes.collectLatest{
                val next=withContext(Dispatchers.IO){owner.storedAttachment(asset)}
                if(owner.present(HomePage.Todo)&&state.selected==asset){
                    if(!next.local&&!state.menu)state.close()else stored=next
                }
            }
        }catch(e:CancellationException){throw e}
        catch(_:Exception){if(state.selected==asset)state.close()}
    }
    val snapshot=stored?:return
    val busy=deleting||state.save!=null
    fun launch(save:Boolean,share:Boolean=false){
        if(busy||!owner.current()||state.selected!=asset)return
        if(save){
            state.save=AttachmentSave(asset)
            try{
                pick.launch(Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(asset.mime()).putExtra(Intent.EXTRA_TITLE,asset.name))
            }catch(_:Exception){state.save=null;c.notice("无法选择保存位置。")}
        }else owner.openAttachment(c,asset,share)
        if(state.menu)state.close()
    }
    if(state.menu){
        ModalBottomSheet(onDismissRequest={state.close()},containerColor=MaterialTheme.colorScheme.background,
            sheetState=rememberModalBottomSheetState(skipPartiallyExpanded=true)){
            Column(Modifier.fillMaxWidth().padding(horizontal=22.dp).padding(bottom=12.dp)){
                FileNameText(asset.name,16.sp,FontWeight.SemiBold,maxLines=2)
                Text(snapshot.status,Modifier.padding(top=3.dp,bottom=12.dp),fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
                HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
                if(snapshot.local){
                    AttachmentChoice(Mark.Save,"另存为",!busy){launch(true)}
                    AttachmentChoice(Mark.Share,"分享",!busy){launch(false,true)}
                    HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
                }
                AttachmentChoice(Mark.Delete,"删除附件",!busy){state.confirm=true}
            }
        }
    }else{
        AttachmentPreview(owner,asset,snapshot,busy,close=state::close,open={launch(false)},
            save={launch(true)},share={launch(false,true)},remove={state.confirm=true})
    }
    if(state.confirm){
        AlertDialog(onDismissRequest={if(!deleting)state.confirm=false},
            title={Text("删除附件？")},
            text={Text("“"+asset.name+"”\n"+owner.deletionNotice(MoriEditor.REMOVE_ATTACHMENT))},
            confirmButton={TextButton(enabled=!busy,onClick={
                if(busy||!owner.current()||state.selected!=asset)return@TextButton
                deleting=true
                scope.launch{
                    try{
                        val job=currentCoroutineContext()
                        owner.guarded{
                            Todos.get(c,owner.peer).commit({job.isActive&&owner.current()&&owner.present(HomePage.Todo)}){
                                it.removeCheckedAttachment(asset)
                            }
                        }
                        if(state.selected==asset)state.close()
                    }catch(e:CancellationException){throw e}
                    catch(_:Exception){if(owner.current())c.notice("附件已变化或暂时不可用。")}
                    finally{deleting=false}
                }
            }){Text("删除",color=MaterialTheme.colorScheme.error)}},
            dismissButton={TextButton(enabled=!deleting,onClick={state.confirm=false}){Text("取消")}})
    }
}

@Composable private fun AttachmentChoice(mark:Mark,label:String,enabled:Boolean,act:()->Unit){
    val tint=if(mark==Mark.Delete)MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    Row(Modifier.fillMaxWidth().heightIn(min=55.dp).clickable(enabled=enabled,role=Role.Button,onClick=act).padding(start=8.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(16.dp)){
        WorkspaceMark(mark,tint=if(mark==Mark.Delete)tint else MaterialTheme.colorScheme.onSurfaceVariant)
        Text(label,fontSize=15.sp,color=tint)
    }
}
