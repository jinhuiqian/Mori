package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

internal object MoriHistoryText {
 init { System.loadLibrary("mori_android") }
 external fun inspect(text:String):Int
 external fun formats(text:String):Int
 external fun swatch(text:String):Long
 external fun formatted(text:String,kind:Int):String?
 fun type(shape:Int)=when(shape and 255){
  1->"color"
  2->"path"
  3->"link"
  4->"code"
  else->"text"
 }
}

internal data class ClipboardHistoryRow(val id:String,val text:String,val dots:LongArray,val at:Long,val source:Int,val secret:Boolean){
 private var estimatedBytes:Long?=null
 private var presentation:Int?=null
 private var formatMask:Int?=null
 internal fun formats():Int=if(secret)0 else formatMask?:MoriHistoryText.formats(text).also{formatMask=it}
 internal fun formatted(kind:Int):String{
  require(!secret&&kind in setOf(1,2,4)&&formats() and kind!=0)
  return checkNotNull(MoriHistoryText.formatted(text,kind))
 }
 internal fun shape()=if(secret)0 else presentation?:MoriHistoryText.inspect(text).also{presentation=it}
 fun estimatedStorageBytes():Long=estimatedBytes?:ClipboardHistoryState.storageCost(text).also{estimatedBytes=it}
 fun copyRow()=merged(dots.clone(),secret)
 fun merged(nextDots:LongArray,isSecret:Boolean)=copy(dots=nextDots,secret=isSecret).also{
  it.estimatedBytes=estimatedBytes
  // Copies change only vector clocks. Reuse the two integer hints unless
  // privacy changed; never carry a readable hint into a protected row.
  if(!secret&&!isSecret){it.presentation=presentation;it.formatMask=formatMask}
 }
 // Never include protected text in summaries, search matches or previews.
 fun matches(query:String,type:String):Boolean {
  if(secret)return query.isEmpty()&&type=="all"
  return (type=="all"||type==MoriHistoryText.type(shape()))&&text.contains(query,true)
 }
 fun preview():Map<String,Any> {
  val shape=shape()
  val length=shape ushr 8
  return mapOf("id" to id,"text" to text.take(length),"truncated" to (length<text.length),
    "type" to MoriHistoryText.type(shape),
    "at" to at,"source" to source,"secret" to secret)
 }
 fun json()=JSONObject().put("id",id).put("text",text).put("dots",JSONArray(dots.toList())).put("at",at).put("source",source).put("secret",secret)
 companion object {fun read(o:JSONObject)=ClipboardHistoryRow(o.getString("id"),o.getString("text"),pair(o.getJSONArray("dots")),o.getLong("at"),o.getInt("source"),o.getBoolean("secret"))}
}
internal fun pair(a:JSONArray):LongArray{require(a.length()==2);return longArrayOf(a.getLong(0),a.getLong(1))}
internal class ClipboardHistoryState {
 var vector=longArrayOf(0,0);var epoch=longArrayOf(0,0);var policy=longArrayOf(0,0);var sensitivePolicy=longArrayOf(0,0)
 var recording=true;var sensitive=false;var rows=mutableListOf<ClipboardHistoryRow>()
 fun header()=JSONObject().put("vector",JSONArray(vector.toList())).put("epoch",JSONArray(epoch.toList())).put("policy",JSONArray(policy.toList())).put("sensitivePolicy",JSONArray(sensitivePolicy.toList())).put("recording",recording).put("sensitive",sensitive)
 // The transfer object contains ordinary rows only. Its neutral policy fields
 // describe the wire format, never a device's local opt-in.
 fun forSync()=ClipboardHistoryState().also { out ->
  out.vector=vector.clone()
  out.epoch=epoch.clone()
  for(row in rows)if(!row.secret)out.rows.add(row.copyRow())
 }
 fun applyLocalConsent(){
  if(sensitivePolicy[0]==0L || sensitivePolicy[1]!=0L)sensitive=false
 }
 fun json()=header().put("rows",JSONArray(rows.map{it.json()}))
 fun copy()=ClipboardHistoryState().also{it.vector=vector.clone();it.epoch=epoch.clone();it.policy=policy.clone();it.sensitivePolicy=sensitivePolicy.clone();it.recording=recording;it.sensitive=sensitive;it.rows=rows.map{r->r.copyRow()}.toMutableList()}
 fun sameContents(other:ClipboardHistoryState):Boolean {
  if(recording!=other.recording||sensitive!=other.sensitive||rows.size!=other.rows.size||
   !vector.contentEquals(other.vector)||!epoch.contentEquals(other.epoch)||
   !policy.contentEquals(other.policy)||!sensitivePolicy.contentEquals(other.sensitivePolicy))return false
  return rows.indices.all{i->
   val row=rows[i];val prior=other.rows[i]
   row.id==prior.id&&row.text==prior.text&&row.at==prior.at&&row.source==prior.source&&
    row.secret==prior.secret&&row.dots.contentEquals(prior.dots)
  }
 }
 private fun clock()=maxOf(vector.max(),epoch[0],maxOf(policy[0],sensitivePolicy[0]))+1
 fun add(text:String,secret:Boolean,actor:Int,now:Long){if(!recording||(secret&&!sensitive)||!allowed(text))return;val id=id(text);val existing=rows.firstOrNull{it.id==id};val dots=existing?.dots?.clone()?:longArrayOf(0,0);vector[actor]=clock();dots[actor]=vector[actor];rows.removeAll{it.id==id};rows.add(ClipboardHistoryRow(id,text,dots,now,actor,secret||(existing?.secret?:false)));prune(now)}
 fun delete(id:String){rows.removeAll{it.id==id}}
 fun clear(actor:Int){epoch=longArrayOf(clock(),actor.toLong());rows.clear()}
 fun configure(enabled:Boolean?,includeSensitive:Boolean?,actor:Int){enabled?.let{policy=longArrayOf(clock(),actor.toLong());recording=it};includeSensitive?.let{sensitivePolicy=longArrayOf(clock(),actor.toLong());sensitive=it}}
 fun prune(now:Long){rows=MoriSync.prune(rows,now)}
 fun merge(other:ClipboardHistoryState,now:Long)=MoriSync.merge(this,other,now)
 fun validate(){
  fun valid(p:LongArray)=p.size==2&&p.all{it>=0&&it<Long.MAX_VALUE-100000}
  require(valid(vector)&&valid(epoch)&&valid(policy)&&valid(sensitivePolicy)&&epoch[1]<=1&&policy[1]<=1&&sensitivePolicy[1]<=1&&rows.size<=1000);val seen=mutableSetOf<String>();var bytes=0L;for(r in rows){require(allowed(r.text)&&r.id==id(r.text)&&seen.add(r.id)&&valid(r.dots)&&r.dots[0]<=vector[0]&&r.dots[1]<=vector[1]&&r.dots.any{it!=0L}&&r.at>0&&r.at<=System.currentTimeMillis()+AGE&&r.source in 0..1);bytes+=r.estimatedStorageBytes()};require(bytes<=BYTE_LIMIT)}
 companion object {
  const val AGE=30L*24*60*60*1000;const val BYTE_LIMIT=20L*1024*1024
  fun storageCost(text:String):Long=(text.sumOf{c->if(c.code in 32..126&&c !in "\"\\<>&'+`")1L else 6L}+512)*4/3+16
  fun allowed(text:String)=text.isNotEmpty()&&text.length<=16384&&!text.contains('\u0000')
  fun id(text:String)=MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8)).joinToString(""){"%02x".format(it)}
  fun type(text:String)=MoriHistoryText.type(MoriHistoryText.inspect(text))
  fun compare(a:LongArray,b:LongArray)=if(a[0]!=b[0])a[0].compareTo(b[0])else a[1].compareTo(b[1])
  fun readHeader(o:JSONObject)=ClipboardHistoryState().apply{vector=pair(o.getJSONArray("vector"));epoch=pair(o.getJSONArray("epoch"));policy=pair(o.getJSONArray("policy"));sensitivePolicy=pair(o.getJSONArray("sensitivePolicy"));recording=o.getBoolean("recording");sensitive=o.getBoolean("sensitive")}
  fun read(o:JSONObject)=readHeader(o).apply{val a=o.optJSONArray("rows")?:JSONArray();rows=(0 until a.length()).map{ClipboardHistoryRow.read(a.getJSONObject(it))}.toMutableList()}
 }
}
