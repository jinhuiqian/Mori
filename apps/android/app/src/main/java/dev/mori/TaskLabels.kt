package dev.mori

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest

private val dayTags = listOf(0xff4f7a65,0xff3b73b9,0xffc96646,0xffb7812c,0xff7d5ba6,0xff2d8a8a)
private val nightTags = listOf(0xff7db89b,0xff7aa8e8,0xffe58c6e,0xffdfb05c,0xffb192d6,0xff63baba)

internal fun tagColor(name:String,dark:Boolean):Color{
    var hash=2166136261L.toInt()
    for(unit in name)hash=((hash xor unit.code)*16777619) and Int.MAX_VALUE
    val palette=if(dark)nightTags else dayTags
    return Color(palette[hash%palette.size])
}

@Composable internal fun TaskTag(name:String,remove:(()->Unit)?=null){
    val ink=tagColor(name,MaterialTheme.colorScheme.background.red<.5f)
    val shape=RoundedCornerShape(if(remove==null)7.dp else 9.dp)
    val hit=if(remove==null)Modifier else Modifier.clickable(role=Role.Button,onClickLabel="移除标签",onClick=remove)
    Row(Modifier.clip(shape).background(ink.copy(alpha=.09f)).border(1.dp,ink.copy(alpha=.2f),shape).then(hit)
        .heightIn(min=if(remove==null)25.dp else 34.dp).padding(horizontal=8.dp,vertical=3.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(5.dp)){
        Box(Modifier.size(7.dp).background(ink,androidx.compose.foundation.shape.CircleShape))
        Text(name,Modifier.weight(1f,false),color=ink,fontWeight=FontWeight.Medium,fontSize=13.sp,
            lineHeight=18.2.sp,maxLines=1,overflow=TextOverflow.Ellipsis)
        if(remove!=null)MoriGlyph("close",Modifier.size(14.dp),ink)
    }
}

// The catalog is scoped to this computer. Open it only while picking or
// managing labels, and do not put drafts or label names in saved state.
@Composable
private fun choices(owner:HomeScope):List<String>?{
    var values by remember(owner){mutableStateOf<List<String>?>(null)}
    LaunchedEffect(owner){
        attempt({values=emptyList()}){
            val store=owner.guarded{Todos.get(owner.context,owner.peer)}
            store.changes.collectLatest{
                val names=withContext(Dispatchers.Default){store.labelChoices()}
                if(owner.current())values=names
            }
        }
    }
    return values
}

@Composable internal fun TaskDetailsDialog(
    owner:HomeScope,draft:TaskDraft,enabled:Boolean,failure:String,
    update:(TaskDraft)->Unit,close:()->Unit,commit:()->Unit
){
    val colors=MaterialTheme.colorScheme
    val existing=choices(owner)
    val selected=draft.labelValues()
    val query=draft.labelInput.trim()
    val choices=remember(existing,selected,query){
        existing.orEmpty().filter{it !in selected&&it.contains(query,true)}
    }
    var problem by remember(draft.id){mutableStateOf("")}
    val request=remember{FocusRequester()}
    fun add(name:String){
        if(!enabled||!owner.current())return
        try{
            update(draft.copy(labelInput=name).acceptLabelInput(existing.orEmpty()))
            problem=""
            request.requestFocus()
        }catch(e:IllegalArgumentException){problem=e.message.orEmpty()}
    }
    val compact=LocalConfiguration.current.screenWidthDp<365
    Dialog(onDismissRequest=close,properties=DialogProperties(usePlatformDefaultWidth=false)){
        Surface(Modifier.imePadding().padding(horizontal=if(compact)16.dp else 40.dp,vertical=16.dp)
            .widthIn(max=460.dp).fillMaxWidth(),shape=RoundedCornerShape(16.dp),
            border=BorderStroke(1.dp,colors.outlineVariant.copy(alpha=.8f)),color=colors.surface){
            Column(Modifier.padding(start=20.dp,end=20.dp,top=18.dp,bottom=16.dp)){
                Column(Modifier.weight(1f,false).verticalScroll(rememberScrollState())){
                    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically,
                        horizontalArrangement=Arrangement.spacedBy(10.dp)){
                        Box(Modifier.size(30.dp).background(colors.primaryContainer.copy(alpha=.12f),RoundedCornerShape(8.dp)),
                            contentAlignment=Alignment.Center){WorkspaceMark(Mark.Label,Modifier.size(16.dp),colors.primary)}
                        Text("标签与关联人",Modifier.weight(1f),fontSize=20.sp,lineHeight=26.sp,fontWeight=FontWeight.SemiBold)
                        if(selected.isNotEmpty()&&!compact)Text("已选 "+selected.size+"/6",
                            Modifier.background(colors.secondaryContainer,RoundedCornerShape(20.dp))
                                .padding(horizontal=8.dp,vertical=2.5.dp),color=colors.primary,
                            fontSize=12.sp,fontWeight=FontWeight.SemiBold)
                    }
                    Spacer(Modifier.height(14.dp))
                    if(selected.isNotEmpty()){
                        FlowRow(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(6.dp),
                            verticalArrangement=Arrangement.spacedBy(6.dp)){
                            selected.forEach{label->TaskTag(label){
                                if(enabled)update(draft.withLabels(selected-label))
                            }}
                        }
                        Spacer(Modifier.height(10.dp))
                    }
                    @Composable fun field(label:String,value:String,hint:String,modifier:Modifier=Modifier,
                        submit:(()->Unit)?=null,change:(String)->Unit){
                        val shape=RoundedCornerShape(11.dp)
                        var focused by remember{mutableStateOf(false)}
                        BasicTextField(value,change,modifier=modifier.fillMaxWidth().onFocusChanged{focused=it.isFocused}
                            .semantics{contentDescription=label}.background(if(focused)colors.surface else colors.background,shape)
                            .border(if(focused)1.5.dp else 1.dp,if(focused)colors.primaryContainer else colors.outlineVariant,shape)
                            .heightIn(min=48.dp).padding(horizontal=12.dp),enabled=enabled,singleLine=true,
                            textStyle=MaterialTheme.typography.bodyMedium.copy(color=colors.onSurface,fontSize=15.sp),
                            cursorBrush=SolidColor(colors.primaryContainer),
                            keyboardOptions=KeyboardOptions(imeAction=ImeAction.Done),
                            keyboardActions=if(submit==null)KeyboardActions.Default else KeyboardActions(onDone={submit()}),
                            decorationBox={inner->Row(verticalAlignment=Alignment.CenterVertically){
                                Box(Modifier.weight(1f),contentAlignment=Alignment.CenterStart){
                                    if(value.isEmpty())Text(hint,fontSize=15.sp,color=colors.onSurfaceVariant,
                                        maxLines=1,overflow=TextOverflow.Ellipsis)
                                    inner()
                                }
                                if(submit!=null&&value.isNotBlank())TextButton(onClick=submit,enabled=enabled){Text("添加")}
                            }})
                    }
                    field("标签",draft.labelInput,if(existing.isNullOrEmpty())"输入标签名，如工作"else"搜索标签，或输入名称回车新建…",
                        Modifier.focusRequester(request),{add(query)}){
                        if(it.length<=180){problem="";update(draft.copy(labelInput=it))}
                    }
                    ErrorLine(problem)
                    if(choices.isNotEmpty()){
                        Spacer(Modifier.height(10.dp))
                        LazyColumn(Modifier.fillMaxWidth().heightIn(max=200.dp).clip(RoundedCornerShape(12.dp))
                            .background(colors.background)){
                            items(choices,key={it}){name->
                                Row(Modifier.fillMaxWidth().clickable(enabled=enabled,onClickLabel="选用标签"){add(name)}
                                    .heightIn(min=40.dp).padding(horizontal=12.dp),verticalAlignment=Alignment.CenterVertically){
                                    Box(Modifier.size(8.dp).background(tagColor(name,colors.background.red<.5f),
                                        androidx.compose.foundation.shape.CircleShape))
                                    Spacer(Modifier.width(9.dp))
                                    Text(name,fontSize=14.sp,maxLines=1,overflow=TextOverflow.Ellipsis)
                                }
                            }
                        }
                    }else if(existing!=null&&existing.isEmpty()&&selected.isEmpty()&&query.isEmpty()){
                        Text("输入标签名并按回车，即可快速创建并选用标签。",Modifier.padding(top=12.dp,bottom=10.dp),
                            fontSize=13.sp,lineHeight=18.2.sp,color=colors.onSurfaceVariant)
                    }
                    Text("关联人",Modifier.padding(top=16.dp,bottom=6.dp),fontWeight=FontWeight.Medium,
                        fontSize=13.sp,lineHeight=18.2.sp,color=colors.onSurfaceVariant)
                    field("关联人",draft.person,"关联人（可选）"){if(it.length<=80)update(draft.copy(person=it))}
                    ErrorLine(failure)
                }
                Row(Modifier.fillMaxWidth().padding(top=18.dp),horizontalArrangement=Arrangement.spacedBy(8.dp,Alignment.End)){
                    TextButton(onClick=close,enabled=enabled,modifier=Modifier.widthIn(min=56.dp)){Text("取消")}
                    Button(onClick=commit,enabled=enabled,modifier=Modifier.widthIn(min=88.dp),shape=RoundedCornerShape(10.dp),
                        colors=ButtonDefaults.buttonColors(containerColor=colors.primaryContainer,
                            contentColor=colors.onPrimaryContainer)){Text("保存")}
                }
            }
        }
    }
}

@Composable
internal fun TaskLabelField(owner:HomeScope,draft:TaskDraft,enabled:Boolean,update:(TaskDraft)->Unit){
    val known=choices(owner).orEmpty()
    val selected=remember(draft.labels,draft.id){draft.labelValues()}
    val colors=MaterialTheme.colorScheme
    var problem by remember(draft.id){mutableStateOf("")}
    val suggestions=remember(known,selected,draft.labelInput){
        val word=draft.labelInput.trim()
        known.filter{it.contains(word,true)&&it !in selected}
    }
    fun add(){
        if(!enabled||!owner.current())return
        try{update(draft.acceptLabelInput(known));problem=""}
        catch(e:IllegalArgumentException){problem=e.message.orEmpty()}
    }
    OutlinedTextField(draft.labelInput,{if(it.length<=180){update(draft.copy(labelInput=it));problem=""}},
        enabled=enabled,colors=workspaceFieldColors(),shape=RoundedCornerShape(12.dp),
        modifier=Modifier.fillMaxWidth(),singleLine=true,label={Text("标签")},
        placeholder={Text("搜索或新建标签")},keyboardOptions=KeyboardOptions(imeAction=ImeAction.Done),
        keyboardActions=KeyboardActions(onDone={add()}),
        trailingIcon=if(draft.labelInput.isBlank())null else {{TextButton(enabled=enabled,onClick=::add){Text("添加")}}})
    if(selected.isNotEmpty()||suggestions.isNotEmpty()){
        LazyRow(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(6.dp)){
            items(selected+suggestions,key={it}){label->
                val chosen=label in selected
                Surface(shape=RoundedCornerShape(10.dp),
                    color=if(chosen)colors.primary.copy(alpha=.10f)else colors.background,
                    border=BorderStroke(.7.dp,if(chosen)colors.primary.copy(alpha=.38f)else colors.outlineVariant)){
                    Row(Modifier.heightIn(min=36.dp).clickable(enabled=enabled,role=Role.Button,
                        onClickLabel=if(chosen)"移除标签" else "选用标签"){
                        if(!owner.current())return@clickable
                        if(!chosen&&selected.size>=6){problem="每项最多 6 个标签。";return@clickable}
                        val next=if(chosen)selected-label else selected+label
                        update(draft.withLabels(next).copy(labelInput=if(chosen)draft.labelInput else ""))
                        problem=""
                    }.padding(horizontal=10.dp,vertical=5.dp),verticalAlignment=Alignment.CenterVertically){
                        Text(label,fontSize=13.sp,color=if(chosen)colors.primary else colors.onSurfaceVariant)
                        if(chosen){
                            Spacer(Modifier.width(5.dp))
                            MoriGlyph("close",Modifier.size(13.dp),colors.primary)
                        }
                    }
                }
            }
        }
    }
    ErrorLine(problem)
}

@Composable
internal fun LabelManager(owner:HomeScope,close:()->Unit){
    val catalog=choices(owner)
    val scope=rememberCoroutineScope()
    val colors=MaterialTheme.colorScheme
    val input=remember{FocusRequester()}
    var focused by remember{mutableStateOf(false)}
    var name by remember(owner){mutableStateOf("")}
    val narrow=LocalConfiguration.current.screenWidthDp<370
    var removing by remember(owner){mutableStateOf<String?>(null)}
    var busy by remember(owner){mutableStateOf(false)}
    var error by remember(owner){mutableStateOf("")}
    fun write(label:String,delete:Boolean){
        if(busy||!owner.current()||!owner.present(HomePage.Todo))return
        if(!TodoDetails.validLabel(label)){error="请输入 24 个字符以内的标签名。";return}
        if(!delete&&catalog.orEmpty().any{it.equals(label,true)}){error="已有同名标签";return}
        busy=true;error=""
        scope.launch{
            try{
                owner.guarded{
                    val store=Todos.get(owner.context,owner.peer)
                    store.commit({owner.current()&&owner.present(HomePage.Todo)}){next->
                        if(delete){
                            check(label in next.labelCatalog){"标签已变化，请重新选择。"}
                            TodoDetails.deleteLabel(next,label)
                        }else TodoDetails.createLabel(next,label)
                    }
                }
                if(!delete)name=""
            }catch(e:CancellationException){throw e}
            catch(e:Exception){
                error=when(e.message){
                    "已有同名标签","标签已变化，请重新选择。"->e.message.orEmpty()
                    else->"标签未保存，请重试。"
                }
            }finally{busy=false}
        }
    }
    Dialog(onDismissRequest={if(!busy)close()},properties=DialogProperties(usePlatformDefaultWidth=false)){
        Surface(modifier=Modifier.imePadding().padding(horizontal=if(narrow)20.dp else 40.dp,vertical=14.dp).widthIn(max=400.dp).fillMaxWidth().heightIn(max=480.dp).panelArrival(),
            shape=RoundedCornerShape(16.dp),color=colors.surface,border=BorderStroke(.8.dp,colors.outlineVariant.copy(alpha=.8f))){
            Column{
                Row(Modifier.fillMaxWidth().padding(start=18.dp,top=7.dp,end=8.dp,bottom=3.dp),
                    verticalAlignment=Alignment.CenterVertically){
                    Box(Modifier.size(28.dp).background(colors.primary.copy(alpha=.12f),RoundedCornerShape(8.dp)),
                        contentAlignment=Alignment.Center){WorkspaceMark(Mark.Label,Modifier.size(16.dp),colors.primary)}
                    Text("管理标签",Modifier.weight(1f).padding(start=10.dp),fontWeight=FontWeight.SemiBold,fontSize=18.sp)
                    MoriToolbarButton("关闭",enabled=!busy,onClick=close){MoriGlyph("close")}
                }
                Row(Modifier.fillMaxWidth().padding(horizontal=16.dp,vertical=8.dp),
                    horizontalArrangement=Arrangement.spacedBy(8.dp),verticalAlignment=Alignment.CenterVertically){
                    BasicTextField(value=name,onValueChange={name=it;error=""},enabled=!busy,
                        modifier=Modifier.weight(1f).focusRequester(input).onFocusChanged{focused=it.isFocused}
                            .background(colors.background,RoundedCornerShape(9.dp))
                            .border(.8.dp,if(focused)colors.primary else colors.outlineVariant,RoundedCornerShape(9.dp)),
                        textStyle=MaterialTheme.typography.bodyMedium.copy(fontSize=14.sp,color=colors.onSurface),
                        cursorBrush=SolidColor(colors.primary),singleLine=true,
                        keyboardOptions=KeyboardOptions(imeAction=ImeAction.Done),
                        keyboardActions=KeyboardActions(onDone={if(name.isNotBlank())write(name.trim(),false)}),
                        decorationBox={field->Box(Modifier.fillMaxWidth().heightIn(min=41.dp)
                            .padding(horizontal=11.dp,vertical=7.dp),contentAlignment=Alignment.CenterStart){
                            if(name.isEmpty())Text("输入新标签名快速添加…",fontSize=13.5.sp,
                                color=colors.onSurfaceVariant,maxLines=1,overflow=TextOverflow.Ellipsis)
                            field()
                        }})
                    Button(onClick={if(name.isBlank())input.requestFocus() else write(name.trim(),false)},
                        enabled=!busy&&catalog!=null,modifier=Modifier.heightIn(min=36.dp),
                        shape=RoundedCornerShape(10.dp),contentPadding=PaddingValues(horizontal=12.dp,vertical=6.dp)){
                        Text("新建")
                    }
                }
                if(error.isNotEmpty())Box(Modifier.padding(horizontal=16.dp)){ErrorLine(error)}
                HorizontalDivider(Modifier.padding(top=5.dp),color=colors.outlineVariant,thickness=.7.dp)
                if(catalog==null)Box(Modifier.padding(22.dp).align(Alignment.CenterHorizontally)){
                    CircularProgressIndicator(modifier=Modifier.size(20.dp),strokeWidth=2.dp)
                }else if(catalog.isEmpty())Text("还没有标签，在上方输入名称即可新建",
                    Modifier.padding(20.dp).align(Alignment.CenterHorizontally),color=colors.onSurfaceVariant,fontSize=13.sp)
                else LazyColumn(Modifier.weight(1f,false).padding(14.dp).background(colors.background,RoundedCornerShape(11.dp))
                    .border(.7.dp,colors.outlineVariant,RoundedCornerShape(11.dp))){
                    items(catalog,key={it}){label->
                        Row(Modifier.fillMaxWidth().padding(start=12.dp,end=4.dp),verticalAlignment=Alignment.CenterVertically){
                            Text(label,Modifier.weight(1f),fontSize=14.sp,maxLines=2,overflow=TextOverflow.Ellipsis)
                            WorkspaceAction(Mark.Delete,"删除标签 $label",!busy,colors.onSurfaceVariant){removing=label}
                        }
                    }
                }
            }
        }
    }
    removing?.let{label->
        AlertDialog(onDismissRequest={removing=null},containerColor=colors.surface,shape=RoundedCornerShape(18.dp),
            title={Text("删除标签")},
            text={Text("将从所有待办和每日记录中移除「$label」，保留事项本身。")},
            confirmButton={TextButton(onClick={removing=null;write(label,true)}){Text("删除",color=colors.error)}},
            dismissButton={TextButton(onClick={removing=null}){Text("取消")}})
    }
}
