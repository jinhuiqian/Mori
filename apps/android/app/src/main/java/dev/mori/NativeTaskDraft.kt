package dev.mori

import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.LocalDate
import java.time.ZoneId
import java.util.UUID
import kotlin.concurrent.withLock

internal fun taskId()=UUID.randomUUID().toString().replace("-","")

internal data class TaskAsset(
    val id:String, val name:String, val sha:String="", val size:Long=0,
    val uri:Uri?=null, val camera:File?=null,
    val available:Boolean=false
)

internal data class TaskDifference(val field:String,val local:String,val synced:String)
internal class TaskEditConflict(
    val removed:Boolean=false,val differences:List<TaskDifference> = emptyList()
):IllegalStateException("待办已更新，请重新打开。")

// A long shared introduction can otherwise hide the actual edit in both
// previews. Crop near the first differing character, at grapheme boundaries.
internal fun textDifference(label:String,left:String,right:String):TaskDifference {
    val prefix=left.commonPrefixWith(right).length
    fun excerpt(text:String):String {
        if(text.isEmpty())return "无"
        if(text.length<=36)return text
        val chars=java.text.BreakIterator.getCharacterInstance().apply{setText(text)}
        var start=if(chars.isBoundary(prefix))prefix else chars.preceding(prefix).coerceAtLeast(0)
        repeat(7){if(start>0)start=chars.preceding(start).coerceAtLeast(0)}
        var end=start
        repeat(36){if(end<text.length)end=chars.following(end).takeIf{it>=0}?:text.length}
        return (if(start>0)"…" else "")+text.substring(start,end)+(if(end<text.length)"…" else "")
    }
    return TaskDifference(label,excerpt(left),excerpt(right))
}

internal data class TaskDraft(
    val id:String,
    val version:String?,
    val text:String,
    val day:LocalDate?,
    val minute:Int=-1,
    val repeat:Int=0,
    val zone:String=ZoneId.systemDefault().id,
    val labels:String="",
    val person:String="",
    val assets:List<TaskAsset> = emptyList(),
    val sourceDraft:String?=null,
    val card:Boolean=false,
    private val pickedLabels:List<String>?=null,
    val labelInput:String="",
    val routineKey:String?=null,
    private val expectedSchedule:String?=null,
    // References only the immutable version opened by this editor. It never
    // owns a picker URI, a camera file or a second copy of attachment bytes.
    private val baseline:TaskDraft?=null,
    private val doneWhenOpened:Boolean=false
) {
    // Imported labels are opaque strings. A comma can be part of a label.
    fun labelValues():List<String> = pickedLabels?.takeIf{it.joinToString("，")==labels}
        ?: labels.split(',','，').map(String::trim).filter(String::isNotEmpty).distinct()

    fun withLabels(values:List<String>):TaskDraft {
        val selected=values.distinct()
        return copy(labels=selected.joinToString("，"),pickedLabels=selected)
    }

    // Accept pasted lists as well as a single new label. A known label
    // with punctuation wins over automatic splitting.
    fun acceptLabelInput(catalog:List<String>):TaskDraft {
        val raw=labelInput.trim()
        if(raw.isEmpty())return this
        val current=labelValues().toMutableList()
        val exact=catalog.firstOrNull{it.equals(raw,true)}
        val names=if(exact!=null)listOf(exact)else raw.split(',','，').map(String::trim).filter(String::isNotEmpty)
        require(names.isNotEmpty()){ "请输入标签名。" }
        for(name in names){
            require(TodoDetails.validLabel(name)){ "每个标签最多 24 个字符。" }
            if(current.none{it.equals(name,true)})current.add(catalog.firstOrNull{it.equals(name,true)}?:name)
        }
        require(current.size<=6){"每项最多 6 个标签。"}
        return withLabels(current).copy(labelInput="")
    }

    companion object {
        val rules=listOf("once","daily","weekdays","weekly")
        val ruleNames=listOf("不重复","每天","工作日","每周")
        fun fresh(day:LocalDate,text:String="",sourceDraft:String?=null)=
            TaskDraft(taskId(),null,text,day,sourceDraft=sourceDraft)
        fun load(state:TodoState,id:String):TaskDraft {
            val row=state.find(id)?.takeIf{it.kind=="item"}?:error("待办已移除。")
            val schedule=row.obj("schedule")
            val assets=state.visible().filter{it.kind=="attachment"&&it.text("parent")==id}
                .sortedBy{it.number("created")}.map{TaskAsset(it.id,it.text("name"),it.text("sha"),it.number("size"))}
            val opened=TaskDraft(id,versionOf(state,row),row.content,
                schedule?.getString("day")?.let{LocalDate.parse(it)},schedule?.getInt("minute")?:-1,
                schedule?.getString("repeat")?.let{rules.indexOf(it)}?:0,
                schedule?.getString("zone")?:ZoneId.systemDefault().id,
                person=row.details["relatedPerson"]?.value as? String?:"",assets=assets).withLabels(TodoDetails.labels(row))
            return opened.copy(baseline=opened,doneWhenOpened=row.flag("done"))
        }
        fun routine(state:TodoState,id:String,day:LocalDate,key:String):TaskDraft {
            val date=day.toString()
            val rule=TodoChecklist.guard(state,id,date,key)
            val root=checkNotNull(state.find(id))
            val def=checkNotNull(rule.obj("definition"))
            val parent=TodoRoutines.dayId(id,date)
            val assets=state.visible().filter{it.kind=="attachment"&&it.text("parent")==parent}
                .sortedBy{it.number("created")}.map{TaskAsset(it.id,it.text("name"),it.text("sha"),it.number("size"))}
            return TaskDraft(id,routineVersion(state,root,date,key),def.getString("content"),day,
                minute=def.getInt("minute"),zone=def.getString("zone"),
                person=root.details["relatedPerson"]?.value as? String?:"",assets=assets,routineKey=key,
                expectedSchedule=TodoRoutines.signature(state,id))
                .withLabels(TodoDetails.labels(root))
        }
        private fun routineVersion(state:TodoState,root:TodoRow,date:String,key:String):String {
            val parent=TodoRoutines.dayId(root.id,date)
            val files=state.visible().filter{it.kind=="attachment"&&it.text("parent")==parent}
                .sortedBy{it.id}.map{it.json().toString()}
            return TodayTodo.version(root.json(),date,key,state.find(parent)?.json(),files)
        }
        private fun versionOf(state:TodoState,row:TodoRow):String {
            val files=state.visible().filter{it.kind=="attachment"&&it.text("parent")==row.id}
                .sortedBy{it.id}.map{it.json().toString()}
            return TodayTodo.version(row.json(),files)
        }
    }
    private fun existing(state:TodoState):TodoRow?{
        val row=state.find(id)
        if(routineKey!=null){
            val date=checkNotNull(day).toString()
            TodoChecklist.guard(state,id,date,routineKey)
            check(row!=null&&row.kind=="routine"&&routineVersion(state,row,date,routineKey)==version){
                "待办已更新，请重新打开。"
            }
            return row
        }
        check(if(version==null)state.rows.none{it.id==id}
              else row!=null&&row.kind=="item"&&versionOf(state,row)==version){"待办已更新，请重新打开。"}
        return row
    }
    fun deleteFrom(state:TodoState){
        check(existing(state)!=null)
        if(routineKey==null)state.delete(id)
        else TodoRoutines.applyDay(state,id,checkNotNull(day).toString(),"skip",routineKey)
    }
    fun buildPatch(before:TodoRow?):JSONObject{
        if(routineKey!=null)return detailPatch(before)
        val clean=if(before!=null&&before.content==text)text else text.trim()
        if(card){
            require(before!=null&&clean.length in 1..8448)
            return JSONObject().also{if(clean!=before.content)writeContent(it,clean)}
        }
        val tags=labelValues()
        val freshCount=assets.count{it.uri!=null}
        when(MoriLists.edit(clean.length,minute,repeat,tags.size,if(version==null)assets.size else freshCount)){
            1->require(clean.isEmpty()&&assets.isNotEmpty()){"请填写待办，最多 8448 个字符。"}
            2->error("重复提醒需要先设置时间。")
            3->error("每项最多 6 个标签。")
            4->error("一次最多添加 8 个附件。")
        }
        require(clean.length<=8448&&assets.map{it.id}.distinct().size==assets.size)
        require(day!=null||minute<0)
        val content=clean.ifEmpty{assets.first().name}
        val patch=JSONObject()
        if(before==null){
            patch.put("type","task").put("done",false).put("created",System.currentTimeMillis())
        }
        if(content!=before?.content)writeContent(patch,content)
        val old=before?.obj("schedule")
        val new=day?.let{JSONObject().put("day",it.toString()).put("minute",minute)
            .put("repeat",rules[repeat]).put("zone",zone)}
        if(listOf("day","minute","repeat","zone").any{old?.optString(it)!=new?.optString(it)}){
            require(new==null||TodoState.validSchedule(new))
            patch.put("schedule",new?:JSONObject.NULL)
            if(before!=null&&minute>=0)patch.put("done",false)
        }
        val metadata=detailPatch(before)
        metadata.keys().forEach{patch.put(it,metadata.get(it))}
        return patch
    }
    private fun detailPatch(before:TodoRow?):JSONObject{
        val tags=labelValues()
        val details=JSONObject()
        if(tags!=(before?.let(TodoDetails::labels)?:emptyList<String>()))details.put("labels",JSONArray(tags))
        if(person.trim()!=(before?.details?.get("relatedPerson")?.value?:""))details.put("relatedPerson",person.trim())
        return TodoDetails.read(details)
    }
    private fun writeContent(patch:JSONObject,content:String){
        var length=minOf(240,content.length)
        if(length<content.length&&content[length-1].isHighSurrogate())length--
        patch.put("content",content).put("title",content.take(length)).put("body","")
    }
    internal fun applyTo(state:TodoState,prepared:List<TaskAsset>) {
        applyChecked(state,prepared,existing(state))
    }

    // Keep strict version checks for deletion and recurring rules. An ordinary
    // editor may keep independent changes made on the other device.
    internal fun saveEditor(state:TodoState,prepared:List<TaskAsset>){
        val base=baseline
        if(base==null||version==null||routineKey!=null||base.id!=id||base.version!=version){
            applyTo(state,prepared)
            return
        }
        val row=state.find(id)?.takeIf{it.kind=="item"}?:throw TaskEditConflict(removed=true)
        val current=load(state,id)
        if(current.version==version){
            applyChecked(state,prepared,row)
            return
        }
        val changes=mutableListOf<TaskDifference>()
        fun <T> merge(field:String,old:T,local:T,remote:T,display:(T)->String):T=when{
            local==old -> remote
            remote==old||remote==local -> local
            else -> {
                changes+=textDifference(field,display(local),display(remote))
                local
            }
        }
        val body=merge("文字",base.text,text,current.text){it}
        if(card){
            if(changes.isNotEmpty())throw TaskEditConflict(differences=changes)
            current.copy(text=body,card=true,assets=emptyList()).applyChecked(state,prepared,row)
            return
        }
        fun TaskDraft.sameTime(other:TaskDraft)=day==other.day && minute==other.minute &&
            repeat==other.repeat && zone==other.zone
        fun timing(value:TaskDraft):String=buildList{
            if(day!=current.day)add(value.day?.toString()?:"未指定日期")
            if(minute!=current.minute)add(if(value.minute<0)"无提醒" else
                "%02d:%02d".format(java.util.Locale.ROOT,value.minute/60,value.minute%60))
            if(repeat!=current.repeat)add(ruleNames.getOrNull(value.repeat)?:"其他重复规则")
            if(zone!=current.zone)add(value.zone)
            if(doneWhenOpened!=current.doneWhenOpened)add(if(value.doneWhenOpened)"已完成" else "未完成")
        }.joinToString(" · ")
        val schedule=when {
            sameTime(base)||sameTime(current)->current
            current.sameTime(base) && (minute<0||doneWhenOpened==current.doneWhenOpened)->this
            else->{
                changes+=TaskDifference("时间",timing(this),timing(current))
                this
            }
        }
        val contact=merge("关联人",base.person,person,current.person){it}
        val tags=merge("标签",base.labelValues(),labelValues(),current.labelValues()){it.joinToString("、")}
        // Remove only an attachment deliberately removed from this draft.
        // Never treat a concurrently received attachment as a local deletion.
        val prior=base.assets.associateBy{it.id}
        val kept=assets.filter{it.uri==null}.associateBy{it.id}
        val removed=prior.keys-kept.keys
        val replaced=current.assets.firstOrNull{it.id in removed && prior[it.id]!=it}
        if(replaced!=null){
            changes+=TaskDifference("附件","移除 "+prior.getValue(replaced.id).name,"已更新 "+replaced.name)
        }
        kept.values.firstOrNull{prior[it.id]!=it}?.let{file->
            changes+=TaskDifference("附件",file.name,prior[file.id]?.name?:"已移除")
        }
        if(changes.isNotEmpty())throw TaskEditConflict(differences=changes)
        val files=current.assets.filterNot{it.id in removed}+assets.filter{it.uri!=null}
        current.copy(text=body,day=schedule.day,minute=schedule.minute,repeat=schedule.repeat,zone=schedule.zone,
            person=contact,assets=files)
            .withLabels(tags)
            .applyChecked(state,prepared,row)
    }

    internal fun separateCopy():TaskDraft =
        TaskDraft(id=taskId(),version=null,text=text,day=day,minute=minute,zone=zone,
            person=if(card)"" else person,assets=assets.filter{it.uri!=null})
            .withLabels(if(card)emptyList() else labelValues())

    private fun applyChecked(state:TodoState,prepared:List<TaskAsset>,before:TodoRow?) {
        val patch=buildPatch(before)
        if(card){
            check(prepared.isEmpty())
            if(patch.length()>0)state.patch(id,"item",patch,0)
            return
        }
        val parent=if(routineKey==null)id else TodoRoutines.dayId(id,checkNotNull(day).toString())
        val old=state.visible().filter{it.kind=="attachment"&&it.text("parent")==parent}
        val kept=assets.filter{it.uri==null}.associateBy{it.id}
        check(kept.all{(key,a)->old.any{it.id==key&&it.text("sha")==a.sha}})
        check(assets.filter{it.uri!=null}.map{it.id}==prepared.map{it.id})
        if(routineKey==null){
            if(patch.length()>0)state.patch(id,"item",patch,0)
        }else{
            // Details are shared by the series. A photo belongs only to the
            // requested occurrence. Time edits append a new dated rule and
            // retain the check IDs, weekdays, time zone and earlier history.
            val date=checkNotNull(day).toString()
            val rule=TodoChecklist.guard(state,id,date,routineKey)
            val definition=checkNotNull(rule.obj("definition"))
            require(definition.getString("content")==text&&repeat==0)
            if(patch.length()>0)state.patch(id,"routine",patch,0)
            if(prepared.isNotEmpty())TodoChecklist.ensureDay(state,id,date,0)
            if(minute!=definition.getInt("minute")){
                TodoRoutines.applyRule(state,id,JSONObject().put("id",id).put("day",date)
                    .put("expectedKey",routineKey).put("changeId",taskId())
                    .put("expectedSchedule",checkNotNull(expectedSchedule))
                    .put("definition",JSONObject(definition.toString()).put("minute",minute)))
            }
        }
        old.filterNot{it.id in kept}.forEach{state.delete(it.id)}
        prepared.forEach{file->
            check(state.rows.none{it.id==file.id})
            state.patch(file.id,"attachment",JSONObject().put("parent",parent).put("name",file.name)
                .put("size",file.size).put("sha",file.sha).put("created",System.currentTimeMillis()),0)
        }
    }
    fun release(){assets.forEach{it.camera?.delete()}}
}

// Stream only on save. Keep provider reads and hashing outside Bridge and the
// store monitor. Failed, stale and cancelled drafts only roll back their own blobs.
internal fun HomeScope.persist(draft:TaskDraft,valid:()->Boolean){
    val store=Todos.get(context,peer)
    val staged=mutableListOf<File>()
    var committed=false
    store.blobGate.withLock {
        try{
            fun verify(){check(valid()&&current()){"电脑已切换，附件未保存。"}}
            verify()
            val fresh=draft.assets.filter{it.uri!=null}
            require(fresh.size<=8)
            val free=if(fresh.isEmpty())0L else TodoStore.STORAGE_LIMIT-store.bytes()
            var total=0L
            val prepared=fresh.mapIndexed{index,a->
                val uri=checkNotNull(a.uri)
                require(uri.scheme=="content"&&a.id.matches(Regex("[a-f0-9]{32}")))
                val target=store.blob(a.id)
                target.parentFile!!.mkdirs()
                val part=File(target.path+".part")
                check(!target.exists()&&part.createNewFile())
                staged.add(part)
                val (size,hash)=checkNotNull(context.contentResolver.openInputStream(uri)).use{input->
                    part.outputStream().use{out->
                        MoriEditor.stage(input,out,index,total,free){
                            check(valid() && active && generation==Bridge.presentationGeneration.get())
                        }.also{out.fd.sync()}
                    }
                }
                if(a.camera!=null)check(size>0){"未能读取照片，请重新拍照。"}
                total+=size
                verify()
                a.copy(size=size,sha=hash)
            }
            synchronized(Bridge){
                verify()
                store.commit({valid()&&current()}){state->
                    verify()
                    draft.saveEditor(state,prepared)
                    // Keep files as .part until the metadata transaction owns the store.
                    prepared.forEach{a->
                        val target=store.blob(a.id)
                        check(!target.exists()&&File(target.path+".part").renameTo(target))
                        staged.add(target)
                    }
                }
                committed=true
            }
        }finally{
            if(!committed)staged.forEach{it.delete()}
        }
    }
}
