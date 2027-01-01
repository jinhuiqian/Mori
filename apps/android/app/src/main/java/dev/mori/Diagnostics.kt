package dev.mori

import android.content.Context
import android.os.PowerManager
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject

object Diagnostics {
    private val mutable=MutableStateFlow("尚无接收记录")
    val summary=mutable.asStateFlow()
    private const val LIMIT=30
    private val eventNames=setOf(
        "APP_OPENED", "CONNECTION_RECOVERY_RETRY", "DELIVERY_EXCEPTION", "NEARBY_PAIR_SAVED",
        "NETWORK_LOST", "NETWORK_READY", "NOTIFICATION_RECEIVED", "NOT_OTP", "OTP_EXPIRED",
        "OTP_MATCHED", "OTP_SENT", "OTP_WAITING_RETRY", "PC_REDISCOVERED", "SERVICE_NOTICE_BLOCKED",
        "SERVICE_REFRESHED", "SERVICE_RESTORED", "SERVICE_RESTORE_BLOCKED", "SERVICE_STARTED",
        "SERVICE_STOPPED", "SMS_PARSE_FAILED", "SMS_RECEIVED", "SYNC_DISABLED",
        "TODO_NEXT_REMINDER_FAILED", "TODO_REMINDER_REFRESH_FAILED", "TODO_WIDGET_REFRESH_FAILED",
        "WAKE_PERMISSION_MISSING"
    )
    private val sendFailures=setOf(
        "AUTH_REJECTED", "CLOCK_SKEW", "CONNECT_REFUSED", "CONNECTION_IO", "DEVICE_BUSY",
        "DEVICE_INACTIVE", "NETWORK_PERMISSION", "NOT_PAIRED", "NO_ROUTE", "PAIR_CHANGED",
        "PAIR_READ", "PC_CLOSED", "PC_NOT_FOUND", "PC_REJECTED", "TIMEOUT", "TLS_CERT",
        "UPDATE_PC", "VERSION_MISMATCH", "WIFI_REQUIRED"
    )
    private val flags=listOf("screenOn","idle","batteryExempt","deviceLocked","keyguardLocked",
        "serviceRunning","syncEnabled")

    private fun eventName(raw:String):String = when {
        raw in eventNames -> raw
        raw.startsWith("SEND_FAILED:") && raw.substringAfter(':') in sendFailures -> raw
        raw.startsWith("SEND_FAILED") -> "SEND_FAILED"
        else -> "UNKNOWN"
    }

    // Old installations can contain fields outside today's schema. Rebuild
    // each record instead of copying a raw JSON object into shared reports.
    internal fun events(raw:String?):JSONArray {
        val result=JSONArray()
        if(raw==null || raw.length>65536) return result
        val rows=runCatching { JSONArray(raw) }.getOrNull() ?: return result
        for(i in maxOf(0,rows.length()-LIMIT) until rows.length()) {
            val item=rows.optJSONObject(i) ?: continue
            val time=(item.opt("at") as? Number)?.toLong() ?: continue
            if(time !in 1..4102444800000L) continue
            val clean=JSONObject().put("at",time).put("event",eventName(item.optString("event")))
            for(key in flags) (item.opt(key) as? Boolean)?.let { clean.put(key,it) }
            result.put(clean)
        }
        return result
    }

    @Synchronized fun record(c:Context,event:String) {
        val p=c.getSharedPreferences("delivery_diagnostics",0)
        val pm=c.getSystemService(PowerManager::class.java)
        val list=events(p.getString("events",null))
        if(list.length()==LIMIT) list.remove(0)
        val lock=c.getSystemService(android.app.KeyguardManager::class.java)
        list.put(JSONObject().put("at",System.currentTimeMillis()).put("event",eventName(event))
            .put("screenOn",pm.isInteractive).put("idle",pm.isDeviceIdleMode)
            .put("batteryExempt",pm.isIgnoringBatteryOptimizations(c.packageName))
            .put("deviceLocked",lock.isDeviceLocked).put("keyguardLocked",lock.isKeyguardLocked)
            .put("serviceRunning",BackgroundSyncService.running.value).put("syncEnabled",BackgroundSyncService.wanted(c)))
        val edit=p.edit().putString("events",list.toString())
        if(event in listOf("SMS_RECEIVED","OTP_MATCHED","OTP_SENT"))edit.putInt(event,p.getInt(event,0)+1)
        edit.commit()
        refresh(c,list)
    }

    fun refresh(c:Context) {
        val p=c.getSharedPreferences("delivery_diagnostics",0)
        refresh(c, events(p.getString("events",null)))
    }
    private fun refresh(c:Context,rows:JSONArray) {
        val p=c.getSharedPreferences("delivery_diagnostics",0)
        val format=java.text.SimpleDateFormat("HH:mm:ss",java.util.Locale.ROOT)
        val lines=(maxOf(0,rows.length()-5) until rows.length()).map {
            val row=rows.getJSONObject(it)
            val time=format.format(java.util.Date(row.getLong("at")))
            "$time ${label(row.getString("event"))} · "+if(row.optBoolean("screenOn"))"亮屏" else "锁屏"
        }
        mutable.value="收到短信事件 ${p.getInt("SMS_RECEIVED",0)} · 识别验证码 ${p.getInt("OTP_MATCHED",0)} · 发送成功 ${p.getInt("OTP_SENT",0)}\n"+lines.joinToString("\n")
    }
    private fun label(e:String)=when(e){"PC_REDISCOVERED"->"已自动找回电脑";"OTP_WAITING_RETRY"->"等待连接后重试";"OTP_EXPIRED"->"验证码超过一分钟，已丢弃";"SYNC_DISABLED"->"同步已停止，未转发";"SMS_RECEIVED"->"应用收到短信事件";"OTP_MATCHED"->"已识别验证码";"NOT_OTP"->"未识别出验证码";"OTP_SENT"->"电脑已确认收到";"SERVICE_STARTED"->"后台同步已启动";"SERVICE_REFRESHED"->"后台状态通知已刷新";"APP_OPENED"->"应用进入前台";"SERVICE_STOPPED"->"后台同步已停止";"NOTIFICATION_RECEIVED"->"收到短信通知";else->e}
    @Synchronized fun report(c:Context):String {
        val list=events(c.getSharedPreferences("delivery_diagnostics",0).getString("events",null))
        refresh(c,list)
        return "当前同步服务 ${BackgroundSyncService.running.value} · 上次同步开关 ${BackgroundSyncService.wanted(c)}\n"+
            summary.value+"\n事件详情（无短信内容）\n"+list
    }
}
