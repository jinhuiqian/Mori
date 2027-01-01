package dev.mori
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
class UpgradeReceiver:BroadcastReceiver(){override fun onReceive(c:Context,i:Intent){
 if(i.action!=Intent.ACTION_MY_PACKAGE_REPLACED)return
 TodoReminders.changed(c)
 c.getSystemService(android.app.NotificationManager::class.java).cancel(40)
 // The installer may still be using its source URI for its completion/Open screen.
 // Retire the installed package when MainActivity resumes, or when the next update replaces it.
 BackgroundSyncService.restore(c)
}}
