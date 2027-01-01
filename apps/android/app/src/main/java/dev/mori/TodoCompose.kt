package dev.mori
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

internal data class TodoComposeImage(val id:String,val name:String,val bytes:ByteArray)
internal fun TodoStore.composed(id:String,content:String,schedule:JSONObject,images:List<String>,details:JSONObject=JSONObject()):Boolean {
 require(id.matches(Regex("[a-f0-9]{32}"))){"保存请求无效。"}
 val state=snapshot();val row=state.find(id)?:return false;val old=row.obj("schedule")
 val same=old!=null&&listOf("day","minute","repeat","zone").all{old.optString(it)==schedule.optString(it)}
 check(row.content==content&&same&&TodoDetails.matches(row,details)&&state.visible().filter{it.kind=="attachment"&&it.text("parent")==id}.map{it.id}.sorted()==images.sorted()){"此事项已保存，请在列表中继续编辑。"};return true
}
internal fun TodoStore.compose(id:String,text:String,schedule:JSONObject,images:List<TodoComposeImage>,details:JSONObject=JSONObject(),valid:()->Boolean):String {
 val content=text.trim().ifEmpty{if(images.isNotEmpty())"图片"else""}
 require(content.length in 1..8448&&images.size<=8&&images.map{it.id}.distinct().size==images.size&&TodoState.validSchedule(schedule)){"内容或日期无效，每条最多添加 8 个附件。"}
 blobGate.lock();val created=mutableListOf<File>();var committed=false
 try {
  check(valid());if(composed(id,content,schedule,images.map{it.id},details))return id
  check(snapshot().rows.none{it.id==id||images.any{i->i.id==it.id}}){"事项或附件已保存或删除。"}
  require(images.all{it.bytes.size<=16*1024*1024}&&images.sumOf{it.bytes.size.toLong()}<=64L*1024*1024&&bytes()+images.sumOf{it.bytes.size.toLong()}<=TodoStore.STORAGE_LIMIT){"附件过大或空间不足。"}
  for(image in images){check(valid());val part=File(blob(image.id).path+".part");part.parentFile!!.mkdirs();check(part.createNewFile());created.add(part);part.outputStream().use{it.write(image.bytes);it.fd.sync()}}
  synchronized(Bridge){check(valid());update{s->
   check(valid()&&s.rows.none{it.id==id||images.any{i->i.id==it.id}})
   var length=minOf(content.length,240);if(length<content.length&&Character.isHighSurrogate(content[length-1]))length--
   val now=System.currentTimeMillis()
   val patch=JSONObject().put("content",content).put("title",content.substring(0,length)).put("body","").put("type","task").put("done",false).put("created",now).put("schedule",JSONObject(schedule.toString()))
   details.keys().forEach{patch.put(it,details.get(it))}
   s.patch(id,"item",patch,0)
   for(image in images){s.patch(image.id,"attachment",JSONObject().put("parent",id).put("name",image.name).put("size",image.bytes.size.toLong()).put("sha",MessageDigest.getInstance("SHA-256").digest(image.bytes).joinToString(""){"%02x".format(it)}).put("created",now),0);val target=blob(image.id);check(!target.exists()&&File(target.path+".part").renameTo(target));created.add(target)}
  }}
  committed=true;return id
 }finally{if(!committed)created.forEach{it.delete()};blobGate.unlock()}
}
