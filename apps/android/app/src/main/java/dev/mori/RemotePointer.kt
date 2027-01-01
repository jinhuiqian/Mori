package dev.mori

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.WindowManager
import org.json.JSONObject

/** One live finger. Movement is coalesced, never replayed as an old FIFO of gestures. */
internal class RemotePointer(private val service: MoriAccessibilityService) {
    private val main = Handler(Looper.getMainLooper())
    internal val isIdle:Boolean get()=id==0L
    private var id = 0L
    private var generation = 0
    private var sequence = -1L
    private var lastMessage = 0L
    private var stroke: GestureDescription.StrokeDescription? = null
    private var inFlight = false
    private var ending = false
    private var x = 0f
    private var y = 0f
    private var targetX = 0f
    private var targetY = 0f
    private var width = 1
    private var height = 1
    private var serial = 0L
    private var pendingDown: JSONObject? = null
    private var pendingTail: JSONObject? = null
    private var pendingAt = 0L
    private val watchdog = object : Runnable {
        override fun run() {
            if (id == 0L) return
            if (!allowed() || SystemClock.elapsedRealtime() - lastMessage > 700) cancel()
            else main.postDelayed(this, 120)
        }
    }

    private fun allowed() = MirrorService.current?.pointerAllowed(generation) == true &&
        CompanionLink.control(service) && MoriAccessibilityService.current === service

    fun accept(data: JSONObject): Boolean {
        val nextId = data.optLong("pointerId", 0)
        val nextSequence = data.optLong("sequence", -1)
        val phase = data.optString("phase")
        if (nextId <= 0 || nextSequence < 0) return false
        if (phase == "cancel") { if (id == nextId) cancel() else if(pendingDown?.optLong("pointerId")==nextId){pendingDown=null;pendingTail=null}; return true }
        val nx = data.optDouble("x", Double.NaN)
        val ny = data.optDouble("y", Double.NaN)
        if (!nx.isFinite() || !ny.isFinite() || nx !in 0.0..1.0 || ny !in 0.0..1.0) return false
        if (phase == "down") {
            if (id != 0L) {
                if (ending && nextId != id) { pendingDown = JSONObject(data.toString()); pendingTail=null; pendingAt = SystemClock.elapsedRealtime() }
                return false
            }
            generation = data.optInt("generation", -1)
            if (!allowed()) return false
            val bounds = if(android.os.Build.VERSION.SDK_INT>=30)service.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds else android.graphics.Rect(0,0,service.resources.displayMetrics.widthPixels,service.resources.displayMetrics.heightPixels)
            width = bounds.width(); height = bounds.height()
            id = nextId; sequence = nextSequence; serial++
            x = screenPixel(nx,width); y = screenPixel(ny,height)
            targetX = x; targetY = y; ending = false
            lastMessage = SystemClock.elapsedRealtime()
            main.removeCallbacks(watchdog); main.postDelayed(watchdog, 120)
            dispatch(first = true)
            return true
        }
        val pending=pendingDown
        if(pending!=null&&nextId==pending.optLong("pointerId")&&phase in listOf("move","up")){
            val previous=pendingTail?:pending
            if(nextSequence<=previous.optLong("sequence")||previous.optString("phase")=="up")return false
            pendingTail=JSONObject(data.toString());return true
        }
        if (nextId != id || nextSequence <= sequence || ending || !allowed()) return false
        if (phase !in listOf("move", "up")) return false
        sequence = nextSequence; lastMessage = SystemClock.elapsedRealtime()
        targetX = screenPixel(nx,width); targetY = screenPixel(ny,height)
        ending = phase == "up"
        pump()
        return true
    }

    private fun pump() {
        if (id == 0L || inFlight) return
        if (!allowed()) { cancel(); return }
        if (ending || kotlin.math.abs(targetX-x)+kotlin.math.abs(targetY-y) >= .5f) dispatch(false)
    }

    private fun dispatch(first: Boolean, releaseOnly: Boolean = false) {
        if (!releaseOnly && !allowed()) { cancel(); return }
        val finish = ending || releaseOnly
        val path = Path().apply { moveTo(x,y); if (!releaseOnly && (x != targetX || y != targetY)) lineTo(targetX,targetY) }
        val duration = if (first || releaseOnly || (x == targetX && y == targetY)) 1L else 12L
        val next = try {
            if (first) GestureDescription.StrokeDescription(path,0,duration,!finish)
            else stroke?.continueStroke(path,0,duration,!finish) ?: return clear()
        } catch (_: Exception) { clear(); return }
        if (!releaseOnly) { x=targetX; y=targetY }
        stroke=next; inFlight=true
        val run = serial
        val callback = object : AccessibilityService.GestureResultCallback() {
            override fun onCompleted(gesture: GestureDescription) {
                if (run != serial) return
                inFlight=false
                if (finish) {
                    val pending = pendingDown?.takeIf { SystemClock.elapsedRealtime()-pendingAt < 300 }
                    val tail=pendingTail
                    clear()
                    if (pending != null) {accept(pending);if(tail!=null)accept(tail)}
                } else if (ending && !allowed()) dispatch(false,true) else pump()
            }
            override fun onCancelled(gesture: GestureDescription) { if (run == serial) clear() }
        }
        try {
            if (!service.dispatchGesture(GestureDescription.Builder().addStroke(next).build(),callback,main)) clear()
        } catch (_: Exception) { clear() }
    }

    /** Release only the finger we already injected; never introduce a new down on cancellation. */
    fun cancel() {
        pendingDown=null;pendingTail=null
        main.removeCallbacks(watchdog)
        if (id == 0L) return
        ending=true; targetX=x; targetY=y
        if (!inFlight) { if (stroke != null) dispatch(false,true) else clear() }
    }

    private fun clear() {
        main.removeCallbacks(watchdog)
        serial++; id=0; sequence=-1; stroke=null; inFlight=false; ending=false; pendingDown=null; pendingTail=null
    }
}
