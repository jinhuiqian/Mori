package dev.mori

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/** Small durable receipts, scoped to the paired computer. No URI or file content is stored here. */
internal object LibraryBatches {
 private fun prefs(c:Context)=c.getSharedPreferences("library_batches",0)
 private fun valid(id:String)=id.matches(Regex("[a-f0-9]{32}"))
 @Synchronized private fun get(c:Context,id:String):JSONObject?=if(valid(id))prefs(c).getString(id,null)?.let{runCatching{JSONObject(it)}.getOrNull()}else null
 @Synchronized fun exists(c:Context,id:String,peer:String)=get(c,id)?.optString("peer")==peer
 @Synchronized fun create(c:Context,id:String,peer:String,count:Int){if(id.isBlank())return;require(valid(id)&&count in 1..50);val p=prefs(c);val old=p.all.entries.sortedByDescending{runCatching{JSONObject(it.value.toString()).optLong("at")}.getOrDefault(0)};val edit=p.edit();old.drop(15).forEach{edit.remove(it.key)};edit.putString(id,JSONObject().put("peer",peer).put("total",count).put("at",System.currentTimeMillis()).put("preparing",true).put("jobs",JSONArray()).toString()).commit()}
 @Synchronized fun prepared(c:Context,id:String,job:String){val row=get(c,id)?:return;row.getJSONArray("jobs").put(job);prefs(c).edit().putString(id,row.toString()).commit()}
 @Synchronized fun finishPreparation(c:Context,id:String,cancelled:Boolean=false){val row=get(c,id)?:return;row.put("preparing",false);if(cancelled)row.put("preparationCancelled",true);prefs(c).edit().putString(id,row.toString()).commit()}
 fun status(c:Context,id:String,peer:String):JSONObject{val row=get(c,id)?:throw IllegalArgumentException("expired");check(row.getString("peer")==peer){"disconnected"};val all=OutgoingJobs.all(c).associateBy{it.id};val ids=row.getJSONArray("jobs");val jobs=(0 until ids.length()).mapNotNull{all[ids.getString(it)]};val total=row.getInt("total");val preparing=row.optBoolean("preparing")&&FileTransferService.preparingBatch==id;val missing=if(preparing)0 else total-jobs.size;val completed=jobs.count{it.phase=="sent"};val abandoned=row.optBoolean("preparationCancelled");val failed=jobs.count{it.phase=="failed"}+if(abandoned)0 else missing;val cancelled=jobs.count{it.phase=="cancelled"}+if(abandoned)missing else 0;val paused=jobs.any{it.phase=="paused"};val units=jobs.sumOf{if(it.phase=="sent")100 else if(it.phase=="sending")FileTransferService.progressFor(it.id).coerceIn(0,99)else 0};return JSONObject().put("total",total).put("completed",completed).put("failed",failed).put("cancelled",cancelled).put("missing",if(abandoned)0 else missing).put("preparing",preparing).put("paused",paused).put("progress",units/maxOf(1,total)).put("done",!preparing&&completed+failed+cancelled>=total)}
 fun retry(c:Context,id:String,peer:String){val row=get(c,id)?:throw IllegalArgumentException("expired");check(row.getString("peer")==peer);val ids=row.getJSONArray("jobs");val jobs=OutgoingJobs.all(c).associateBy{it.id};for(n in 0 until ids.length()){val job=jobs[ids.getString(n)]?:continue;if(job.phase=="failed")OutgoingJobs.retry(c,job.id)};FileTransferService.resumePending(c)}
}
