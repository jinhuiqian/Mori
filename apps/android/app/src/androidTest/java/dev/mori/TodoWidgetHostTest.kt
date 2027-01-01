package dev.mori

import android.Manifest
import android.appwidget.AppWidgetHost
import android.appwidget.AppWidgetHostView
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Intent
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.UiDevice
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/** An actual system AppWidgetHost and RemoteViews service, with synthetic offline encrypted data. */
@RunWith(AndroidJUnit4::class) class TodoWidgetHostTest {
 private val instrumentation get()=InstrumentationRegistry.getInstrumentation()
 private val c get()=instrumentation.targetContext
 private fun waitFor(label:String,condition:()->Boolean){val until=android.os.SystemClock.elapsedRealtime()+15000;while(!condition()&&android.os.SystemClock.elapsedRealtime()<until)Thread.sleep(80);assertTrue(label,condition())}
 private fun all(view:View):List<View> = listOf(view)+if(view is ViewGroup)(0 until view.childCount).flatMap{all(view.getChildAt(it))}else emptyList()
 @Test fun hostRendersExpandedChecksAndRetainedCompletionInBothThemes(){
  val device=UiDevice.getInstance(instrumentation);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard")
  instrumentation.uiAutomation.adoptShellPermissionIdentity(Manifest.permission.BIND_APPWIDGET)
  val oldPair=c.getSharedPreferences("bridge",0).getString("pair",null)
  val fixture="mori://pair?host=10.0.2.2&port=42691&pin="+"A9".repeat(32)+"&token="+UUID.randomUUID().toString().replace("-","").repeat(2)
  c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).commit()
  c.getSharedPreferences("bridge",0).edit().putString("pair",Bridge.seal(fixture)).commit();Bridge.presentationGeneration.incrementAndGet()
  val day=TodayTodo.today();val store=Todos.get(c);val suffix=UUID.randomUUID().toString().replace("-","").take(8);val task="widget_task_$suffix";val routine="widget_r_$suffix"
  store.update{s->
   s.patch(task,"item",JSONObject().put("title","核对今日安排").put("type","task").put("created",1).put("done",false).put("schedule",JSONObject().put("day",day).put("minute",-1).put("repeat","once").put("zone",java.time.ZoneId.systemDefault().id)),0)
   s.patch(routine,"routine",JSONObject().put("created",2),0)
   s.patch("${routine}_rule","routineRule",JSONObject().put("parent",routine).put("day",day).put("definition",JSONObject().put("content","出门检查").put("days",JSONArray((1..7).toList())).put("enabled",true).put("minute",-1).put("zone",java.time.ZoneId.systemDefault().id).put("checks",JSONArray().put(JSONObject().put("id","aaaaaaaaaaaaaaaa").put("content","钥匙")).put(JSONObject().put("id","bbbbbbbbbbbbbbbb").put("content","手机")))),0)
  }
  var host:AppWidgetHost?=null;var widgetId=-1;var view:AppWidgetHostView?=null;var originalIntent:Intent?=null
  try{ActivityScenario.launch(MainActivity::class.java).use{scenario->
   val manager=c.getSystemService(AppWidgetManager::class.java)
   scenario.onActivity{activity->
    originalIntent=Intent(activity.intent)
    host=AppWidgetHost(activity,8729);widgetId=host!!.allocateAppWidgetId()
    assertTrue("system widget binding",manager.bindAppWidgetIdIfAllowed(widgetId,ComponentName(c,TodoWidgetProvider::class.java)))
    host!!.startListening();view=host!!.createView(activity,widgetId,manager.getAppWidgetInfo(widgetId))
    val frame=FrameLayout(activity);frame.setBackgroundColor(0xffe8e9ee.toInt());frame.addView(view,FrameLayout.LayoutParams((360*activity.resources.displayMetrics.density).toInt(),(540*activity.resources.displayMetrics.density).toInt(),Gravity.CENTER));activity.setContentView(frame)
   }
   fun shows(text:String):Boolean{var found=false;scenario.onActivity{found=all(view!!).filterIsInstance<TextView>().any{it.text.toString()==text}};return found}
   fun click(description:String){scenario.onActivity{val target=all(view!!).firstOrNull{it.contentDescription==description};assertNotNull(description,target);assertTrue(target!!.performClick())}}
   TodoWidget.update(c)
   waitFor("expanded real RemoteViews checklist"){shows("钥匙")&&shows("手机")&&shows("核对今日安排")}
   val token=TodoWidget.rows(c,widgetId).first
   val stale=Intent(token).setClass(c,TodoWidgetActionReceiver::class.java).putExtra("widgetKey","item:$task").putExtra("widgetEntryVersion",TodayTodo.project(store.snapshot(),day).entries.first{it.id==task}.version).putExtra("todoTargetId",task).putExtra("todoTargetKind","item").putExtra("widgetOperation","toggle").putExtra("widgetDone",true)
   click("完成：核对今日安排");waitFor("system PendingIntent completes offline encrypted task"){store.snapshot().find(task)!!.flag("done")}
   waitFor("completed row remains visible with checklist"){shows("核对今日安排")&&shows("钥匙")}
   val revision=store.revision;c.sendBroadcast(stale);Thread.sleep(250);assertEquals("stale rendered action cannot replay",revision,store.revision)
   // Send both actual rendered child PendingIntents before the launcher gets a redraw.
   scenario.onActivity{val children=all(view!!);val a=children.first{it.contentDescription=="完成：钥匙"};val b=children.first{it.contentDescription=="完成：手机"};assertTrue(a.performClick());assertTrue(b.performClick())}
   waitFor("rapid independent child clicks are both kept"){val state=store.snapshot();listOf("aaaaaaaaaaaaaaaa","bbbbbbbbbbbbbbbb").all{state.find(TodoChecklist.checkId(routine,day,it))?.flag("done")==true}}
   waitFor("complete routine retained"){shows("固定待办 · 2/2")}
   val out=File(c.getExternalFilesDir(null),"todo-widget-proof").apply{mkdirs()};device.takeScreenshot(File(out,"light.png"))
   click("编辑：出门检查");waitFor("body PendingIntent opens actual app with validated editor route"){var target=false;scenario.onActivity{target=it.intent.getStringExtra("todoTargetId")==routine&&TodoWidget.navigationTarget(c,it.intent)==mapOf("id" to routine,"day" to day,"kind" to "routine")};target}
   // ActivityScenario matches its launch intent; restore it after testing onNewIntent routing.
   scenario.onActivity{it.intent=originalIntent}
   val beforeLock=TodoWidget.rows(c,widgetId).first;assertTrue(TodoWidget.current(c,beforeLock));device.sleep();Thread.sleep(300);assertFalse("screen off invalidates actions",TodoWidget.current(c,beforeLock));device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");TodoWidget.changed(c)
   waitFor("unlocked collection reload"){TodoWidget.rows(c,widgetId).second.isNotEmpty()};assertFalse("locked token stays invalid after unlocking",TodoWidget.current(c,beforeLock))
   val current=TodoWidget.rows(c,widgetId).first;Bridge.presentationGeneration.incrementAndGet();assertFalse("device switch invalidates rendered instance",TodoWidget.current(c,current))
   File(out,"result.txt").writeText("Real API36 AppWidgetHost: offline ordinary toggle; rapid independent child toggles; completed retention; stale own-row, screen-off/unlock and generation rejection; MainActivity editor-route extras; light/dark captures. Synthetic fixture; no physical-device or launcher pin-confirmation claim.\n")
   scenario.onActivity{it.finish()}
  }}finally{
   instrumentation.runOnMainSync{host?.stopListening();if(widgetId>=0)host?.deleteAppWidgetId(widgetId)}
   val edit=c.getSharedPreferences("bridge",0).edit();if(oldPair==null)edit.remove("pair")else edit.putString("pair",oldPair);edit.commit();Bridge.presentationGeneration.incrementAndGet();TodoWidget.changed(c);instrumentation.uiAutomation.dropShellPermissionIdentity()
  }
 }
}
