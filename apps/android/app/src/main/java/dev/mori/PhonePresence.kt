package dev.mori

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import org.json.JSONObject

/** A small status sample carried by the existing authenticated companion link. */
internal object PhonePresence {
 fun describe(context: Context): JSONObject {
  val result = JSONObject()
   .put("manufacturer", Build.MANUFACTURER.trim().take(48))
   .put("model", Build.MODEL.trim().take(64))
  val battery = runCatching {
   context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
  }.getOrNull() ?: return result
  val level = battery.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
  val scale = battery.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
  if (scale > 0 && level in 0..scale) {
   result.put("batteryPercent", ((level.toLong() * 100 + scale / 2) / scale).toInt())
  }
  when (battery.getIntExtra(BatteryManager.EXTRA_STATUS, BatteryManager.BATTERY_STATUS_UNKNOWN)) {
   BatteryManager.BATTERY_STATUS_CHARGING, BatteryManager.BATTERY_STATUS_FULL ->
    result.put("charging", battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0)
   BatteryManager.BATTERY_STATUS_DISCHARGING, BatteryManager.BATTERY_STATUS_NOT_CHARGING ->
    result.put("charging", false)
  }
  return result
 }
}
