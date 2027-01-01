package dev.mori

import android.app.AlarmManager
import android.app.KeyguardManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.View
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import kotlinx.coroutines.*
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.UUID

/** Stores only widget instance guard metadata. Task text lives in the encrypted store and RemoteViews. */
internal object TodoWidget {
 private const val MIDNIGHT="dev.mori.todo.widget.MIDNIGHT"
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private val main=Handler(Looper.getMainLooper())
 private val session=UUID.randomUUID().toString()
 private val updateGate=Any()
 private var pending:Runnable?=null
 private var listening=false
 private fun prefs(c:Context)=c.getSharedPreferences("todo-widget-instances",0)
 fun ids(c:Context)=c.getSystemService(AppWidgetManager::class.java).getAppWidgetIds(ComponentName(c,TodoWidgetProvider::class.java))
 private fun locked(c:Context)=!c.getSystemService(android.os.PowerManager::class.java).isInteractive||c.getSystemService(KeyguardManager::class.java).isDeviceLocked
 @Synchronized private fun listen(c:Context){
  if(listening)return;listening=true
  val filter=IntentFilter().apply{addAction(Intent.ACTION_SCREEN_OFF);addAction(Intent.ACTION_USER_PRESENT);addAction(Intent.ACTION_DATE_CHANGED);addAction(Intent.ACTION_TIME_CHANGED);addAction(Intent.ACTION_TIMEZONE_CHANGED);addAction(Intent.ACTION_CONFIGURATION_CHANGED)}
  val receiver=object:BroadcastReceiver(){override fun onReceive(context:Context,intent:Intent){if(intent.action==Intent.ACTION_SCREEN_OFF)clear(context);changed(context)}}
  if(Build.VERSION.SDK_INT>=33)c.registerReceiver(receiver,filter,Context.RECEIVER_NOT_EXPORTED)else c.registerReceiver(receiver,filter)
 }
 fun changed(context:Context){val c=context.applicationContext;BackgroundSyncService.refreshNotification(c);main.post{if(ids(c).isEmpty())return@post;listen(c);pending?.let{main.removeCallbacks(it)};pending=Runnable{scope.launch{runCatching{update(c)}.onFailure{Diagnostics.record(c,"TODO_WIDGET_REFRESH_FAILED")}}}.also{main.postDelayed(it,120)}}}
 fun clear(c:Context){
  // Invalidate first, before any launcher receives the redacted content.
  val edit=prefs(c).edit();ids(c).forEach{edit.remove("nonce-$it")};edit.commit()
  val manager=c.getSystemService(AppWidgetManager::class.java)
  ids(c).forEach{manager.updateAppWidget(it,root(c,it,MoriToday.Summary(TodayTodo.today(),paired=Bridge.paired(c),locked=true),""))}
 }
 fun update(c:Context){synchronized(updateGate){
  listen(c);val manager=c.getSystemService(AppWidgetManager::class.java);val widgets=ids(c)
  val updates=if(widgets.isEmpty())emptyList() else synchronized(Bridge){
   // The selected computer, civil day and store revision are common to every
   // instance. Share the counts, but retain individual nonces and intents.
   var peer="";val day=TodayTodo.today()
   val projection=try{if(locked(c))MoriToday.Summary(day,paired=Bridge.paired(c),locked=true)else if(!Bridge.paired(c))MoriToday.Summary(day,paired=false)else{
    peer=transferPeer(c);Todos.get(c,peer).todaySummary(day)
   }}catch(_:Exception){MoriToday.Summary(day,paired=Bridge.paired(c),error="待办暂时无法读取，请打开 Mori 重试。")}
   widgets.map{id->
   val saved=prefs(c);val sameScope=saved.getString("peer-$id","")==peer&&saved.getString("day-$id","")==day&&saved.getLong("generation-$id",-1)==Bridge.presentationGeneration.get()
   val nonce=saved.getString("nonce-$id",null)?.takeIf{sameScope&&it.startsWith("$session:")}?:"$session:${UUID.randomUUID()}"
   prefs(c).edit().putString("nonce-$id",nonce).putString("peer-$id",peer).putString("day-$id",day).putLong("revision-$id",projection.revision).putLong("generation-$id",Bridge.presentationGeneration.get()).commit()
   Triple(id,root(c,id,projection,nonce),nonce)
  }}
  // Android may synchronously bind/prefetch the collection during updateAppWidget.
  // The service reads Bridge too, so never call the widget manager while holding it.
  updates.forEach{(id,views,nonce)->
   val saved=prefs(c)
   val scopeCurrent=saved.getLong("generation-$id",-1)==Bridge.presentationGeneration.get()&&saved.getString("day-$id","")==TodayTodo.today()
   if(!scopeCurrent){changed(c);return@forEach}
   val safe=if(locked(c)||saved.getString("nonce-$id","")!=nonce)root(c,id,MoriToday.Summary(TodayTodo.today(),paired=Bridge.paired(c),locked=true),"")else views
   manager.updateAppWidget(id,safe);@Suppress("DEPRECATION") manager.notifyAppWidgetViewDataChanged(id,R.id.todo_widget_list)
  }
  val alarm=c.getSystemService(AlarmManager::class.java);val operation=PendingIntent.getBroadcast(c,8709,Intent(c,TodoWidgetProvider::class.java).setAction(MIDNIGHT),PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
  alarm.cancel(operation)
  if(widgets.isNotEmpty()){
   val midnight=LocalDate.now().plusDays(1).atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
   if(Build.VERSION.SDK_INT<31||alarm.canScheduleExactAlarms())alarm.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP,midnight,operation)else alarm.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP,midnight,operation)
  }
 }}
 private fun isDark(c:Context):Boolean=when(c.getSharedPreferences("appearance",0).getString("themeMode","light")){
  "dark"->true
  "system"->(c.resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK)==android.content.res.Configuration.UI_MODE_NIGHT_YES
  else->false
 }
 private fun openApp(c:Context,id:Int)=PendingIntent.getActivity(c,id,Intent(c,MainActivity::class.java).setData(Uri.parse("mori-widget://open/$id")).putExtra("openTodos",true).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
 private fun root(c:Context,id:Int,p:MoriToday.Summary,nonce:String):RemoteViews {
  val dark=isDark(c)
  val ink=if(dark)0xFFF4F4F6.toInt()else 0xFF1D2A42.toInt()
  val muted=if(dark)0xFF9E9EA8.toInt()else 0xFF606D81.toInt()
  val accent=if(dark)0xFF6DA3FF.toInt()else 0xFF2D68DF.toInt()
  return RemoteViews(c.packageName,R.layout.todo_widget).apply{
   setInt(R.id.todo_widget_root,"setBackgroundResource",if(dark)R.drawable.todo_widget_surface_dark else R.drawable.todo_widget_surface)
   setTextColor(R.id.todo_widget_title,ink)
   setTextColor(R.id.todo_widget_date,muted)
   setTextColor(R.id.todo_widget_open,accent)
   setTextColor(R.id.todo_widget_progress,muted)
   setTextColor(R.id.todo_widget_empty,muted)
   setTextViewText(R.id.todo_widget_date,LocalDate.parse(p.day).format(DateTimeFormatter.ofPattern("M月d日 EEEE",java.util.Locale.CHINA)))
   setTextViewText(R.id.todo_widget_progress,if(p.paired&&!p.locked&&p.error==null)"${p.completed} / ${p.total} 已完成"else "")
   val message=when{p.locked->"解锁手机后查看今日待办";!p.paired->"打开 Mori，选择已配对的电脑";p.error!=null->p.error;else->"今天没有安排待办"}
   setTextViewText(R.id.todo_widget_empty,message)
   setViewVisibility(R.id.todo_widget_list,if(p.total>0)View.VISIBLE else View.GONE)
   setViewVisibility(R.id.todo_widget_empty,if(p.total==0)View.VISIBLE else View.GONE)
   setOnClickPendingIntent(R.id.todo_widget_header,openApp(c,id));setOnClickPendingIntent(R.id.todo_widget_empty,openApp(c,id))
   val service=Intent(c,TodoWidgetService::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID,id).setData(Uri.parse("mori-widget://list/$id"))
   @Suppress("DEPRECATION") setRemoteAdapter(R.id.todo_widget_list,service)
   val template=Intent(c,TodoWidgetActionReceiver::class.java).setAction("dev.mori.todo.widget.ENTRY").setData(Uri.parse("mori-widget://action/$id/$nonce"))
   val flags=PendingIntent.FLAG_UPDATE_CURRENT or (if(Build.VERSION.SDK_INT>=31)PendingIntent.FLAG_MUTABLE else 0)
   setPendingIntentTemplate(R.id.todo_widget_list,PendingIntent.getBroadcast(c,id,template,flags))
  }
 }
 fun remove(c:Context,ids:IntArray){val edit=prefs(c).edit();ids.forEach{id->listOf("nonce","peer","day","revision","generation").forEach{edit.remove("$it-$id")}};edit.commit()}
 private fun guard(c:Context,intent:Intent,requireNonce:Boolean=true,requireRevision:Boolean=true):Boolean {
  val id=intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID,-1);val p=prefs(c);val nonce=intent.getStringExtra("widgetNonce").orEmpty()
  val peer=if(Bridge.paired(c))transferPeer(c)else ""
  return nonce.startsWith("$session:")&&TodayTodo.accepts(id,ids(c).toSet(),nonce,if(requireNonce)p.getString("nonce-$id","").orEmpty()else nonce,intent.getStringExtra("widgetPeer").orEmpty(),peer,intent.getStringExtra("todoTargetDay").orEmpty(),TodayTodo.today(),intent.getLongExtra("widgetRevision",-1),if(!requireRevision)intent.getLongExtra("widgetRevision",-2)else if(peer.isEmpty())-2 else Todos.get(c,peer).revision,intent.getLongExtra("widgetGeneration",-1),Bridge.presentationGeneration.get(),locked(c))
 }
 private fun entry(c:Context,intent:Intent,requireNonce:Boolean=true):TodayTodo.Entry? {
  if(!guard(c,intent,requireNonce,requireRevision=false))return null
  val key=intent.getStringExtra("widgetKey")?:return null
  return Todos.get(c).todayEntry(TodayTodo.today(),key)?.takeIf{it.id==intent.getStringExtra("todoTargetId")&&it.kind==intent.getStringExtra("todoTargetKind")&&it.version==intent.getStringExtra("widgetEntryVersion")}
 }
 fun navigationTarget(c:Context,intent:Intent,verified:Boolean=false):Map<String,String>? = runCatching{synchronized(Bridge){val e=entry(c,intent,!verified)?:return@synchronized null;mapOf("id" to e.id,"day" to TodayTodo.today(),"kind" to if(e.kind=="check")"routine"else e.kind)}}.getOrNull()
 fun act(c:Context,intent:Intent){
  var opened=false
  runCatching{synchronized(Bridge){if(!Bridge.paired(c))return@synchronized;val store=Todos.get(c);synchronized(store){val e=entry(c,intent)?:return@synchronized
   when(intent.getStringExtra("widgetOperation")){
    "toggle"->{check(e.canToggle&&intent.hasExtra("widgetDone"));store.update{TodayTodo.apply(it,TodayTodo.today(),e.key,intent.getBooleanExtra("widgetDone",false),expectedVersion=e.version)}}
    "open"->{c.startActivity(Intent(intent).setClass(c,MainActivity::class.java).setAction(null).putExtra("openTodos",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP));opened=true}
   }
  }}};if(!opened)changed(c)
 }
 fun rows(c:Context,id:Int):Triple<Intent,List<RemoteViews>,List<Long>> = synchronized(Bridge){
  val p=prefs(c);val token=Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID,id).putExtra("widgetNonce",p.getString("nonce-$id","")).putExtra("widgetPeer",p.getString("peer-$id","")).putExtra("todoTargetDay",p.getString("day-$id","")).putExtra("widgetRevision",p.getLong("revision-$id",-1)).putExtra("widgetGeneration",p.getLong("generation-$id",-1))
  if(!runCatching{guard(c,token)}.getOrDefault(false))return@synchronized Triple(token,emptyList(),emptyList())
  collection(c,token,Todos.get(c).todayRows(TodayTodo.today()),isDark(c))
 }
 internal fun collection(c:Context,token:Intent,projection:TodayTodo.Projection,dark:Boolean):Triple<Intent,List<RemoteViews>,List<Long>> {
  val ink=if(dark)0xFFF4F4F6.toInt()else 0xFF1D2A42.toInt()
  val doneInk=if(dark)0xFF7B7B86.toInt()else 0xFF7E8A9C.toInt()
  val muted=if(dark)0xFF9E9EA8.toInt()else 0xFF606D81.toInt()
  // The collection host requests only its current viewport. Do not keep a
  // RemoteViews object, click intents and drawable actions for every task.
  val packageName=c.packageName
  val indent=(24*c.resources.displayMetrics.density).toInt()
  val entries=projection.entries
  val views=object:AbstractList<RemoteViews>(){
   override val size=entries.size
   override fun get(index:Int):RemoteViews{
    val e=entries[index]
    return RemoteViews(packageName,R.layout.todo_widget_row).apply{
     setTextViewText(R.id.todo_widget_text,e.text)
     setTextColor(R.id.todo_widget_text,if(e.done)doneInk else ink)
     setTextColor(R.id.todo_widget_detail,muted)
     setInt(R.id.todo_widget_text,"setPaintFlags",android.graphics.Paint.ANTI_ALIAS_FLAG or if(e.done)android.graphics.Paint.STRIKE_THRU_TEXT_FLAG else 0)
     setViewPadding(R.id.todo_widget_row,if(e.depth>0)indent else 0,0,0,0)
     setImageViewResource(R.id.todo_widget_check,if(e.done)(if(dark)R.drawable.todo_widget_checked_dark else R.drawable.todo_widget_checked)else(if(dark)R.drawable.todo_widget_unchecked_dark else R.drawable.todo_widget_unchecked))
     setViewVisibility(R.id.todo_widget_check,if(e.canToggle||e.done)View.VISIBLE else View.INVISIBLE)
     setContentDescription(R.id.todo_widget_check,if(e.done)"已完成"else "未完成")
     setTextViewText(R.id.todo_widget_detail,if(e.kind=="routine")if(e.skipped)"当天已跳过"else if(e.checksTotal>0)"固定待办 · ${e.checksDone}/${e.checksTotal}"else"固定待办"else if(!e.canToggle&&e.kind=="item")"笔记"else "")
     setViewVisibility(R.id.todo_widget_detail,if(e.kind=="routine"||!e.canToggle&&e.kind=="item")View.VISIBLE else View.GONE)
     val base=Intent(token).putExtra("widgetKey",e.key).putExtra("widgetEntryVersion",e.version).putExtra("todoTargetId",e.id).putExtra("todoTargetKind",e.kind)
     setOnClickFillInIntent(R.id.todo_widget_body,Intent(base).putExtra("widgetOperation","open"))
     setContentDescription(R.id.todo_widget_body,"编辑：${e.text}")
     if(e.canToggle){setOnClickFillInIntent(R.id.todo_widget_check,Intent(base).putExtra("widgetOperation","toggle").putExtra("widgetDone",!e.done));setContentDescription(R.id.todo_widget_check,(if(e.done)"取消完成："else"完成：")+e.text)}
    }
   }
  }
  val ids=object:AbstractList<Long>(){
   override val size=entries.size
   override fun get(index:Int)=TodayTodo.stableId(projection.day,entries[index].key)
  }
  return Triple(token,views,ids)
 }
 fun current(c:Context,token:Intent)=runCatching{synchronized(Bridge){guard(c,token)}}.getOrDefault(false)
 fun isRefresh(action:String?)=action in setOf(MIDNIGHT,Intent.ACTION_BOOT_COMPLETED,Intent.ACTION_MY_PACKAGE_REPLACED,Intent.ACTION_DATE_CHANGED,Intent.ACTION_TIME_CHANGED,Intent.ACTION_TIMEZONE_CHANGED,Intent.ACTION_USER_PRESENT)
}

class TodoWidgetProvider:AppWidgetProvider(){
 private fun refresh(c:Context){val pending=goAsync();CoroutineScope(Dispatchers.IO).launch{try{runCatching{TodoWidget.update(c.applicationContext)}.onFailure{Diagnostics.record(c,"TODO_WIDGET_REFRESH_FAILED")}}finally{pending.finish()}}}
 override fun onUpdate(c:Context,m:AppWidgetManager,ids:IntArray){refresh(c)}
 override fun onAppWidgetOptionsChanged(c:Context,m:AppWidgetManager,id:Int,options:android.os.Bundle){refresh(c)}
 override fun onRestored(c:Context,old:IntArray,new:IntArray){TodoWidget.remove(c,old);TodoWidget.changed(c)}
 override fun onDisabled(c:Context){refresh(c)}
 override fun onDeleted(c:Context,ids:IntArray){TodoWidget.remove(c,ids)}
 override fun onReceive(c:Context,intent:Intent){super.onReceive(c,intent);if(TodoWidget.isRefresh(intent.action))refresh(c)}
}
class TodoWidgetActionReceiver:BroadcastReceiver(){override fun onReceive(c:Context,intent:Intent){val pending=goAsync();CoroutineScope(Dispatchers.IO).launch{try{TodoWidget.act(c,intent)}finally{pending.finish()}}}}
class TodoWidgetService:RemoteViewsService(){
 override fun onCreate(){super.onCreate();TodoWidget.changed(applicationContext)}
 override fun onGetViewFactory(intent:Intent):RemoteViewsFactory=object:RemoteViewsFactory{
  private val id=intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID,-1)
  @Volatile private var rendered=Triple(Intent(),emptyList<RemoteViews>(),emptyList<Long>())
  override fun onCreate(){}
  override fun onDataSetChanged(){rendered=runCatching{TodoWidget.rows(applicationContext,id)}.getOrNull()?:Triple(Intent(),emptyList(),emptyList())}
  override fun onDestroy(){rendered=Triple(Intent(),emptyList(),emptyList())}
  override fun getCount():Int{val rows=rendered;return if(TodoWidget.current(applicationContext,rows.first))rows.second.size else 0}
  override fun getViewAt(position:Int):RemoteViews{val rows=rendered;return if(TodoWidget.current(applicationContext,rows.first))rows.second.getOrNull(position)?:getLoadingView() else getLoadingView()}
  override fun getLoadingView()=RemoteViews(packageName,R.layout.todo_widget_loading)
  override fun getViewTypeCount()=2
  override fun getItemId(position:Int)=rendered.third.getOrNull(position)?:android.widget.AdapterView.INVALID_ROW_ID
  override fun hasStableIds()=true
 }
}
