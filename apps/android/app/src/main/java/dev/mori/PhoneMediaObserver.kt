package dev.mori

import android.content.Context
import android.database.ContentObserver
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import java.util.concurrent.atomic.AtomicBoolean

/** Connection-owned observation: no polling, file decoding or wake lock. */
internal class PhoneMediaObserver(private val c:Context,private val changed:(Long)->Unit):AutoCloseable {
 private val handler=Handler(Looper.getMainLooper());private val closed=AtomicBoolean();@Volatile private var watching=false
 private val send=Runnable{if(!closed.get()&&watching&&PhoneLibrary.enabled(c)&&PhoneLibrary.mediaShared(c))changed(PhoneLibrary.mediaRevision())}
 private val observer=object:ContentObserver(handler){override fun onChange(selfChange:Boolean,uri:Uri?){if(closed.get()||!PhoneLibrary.enabled(c)||!PhoneLibrary.mediaShared(c))return;PhoneLibrary.mediaChanged();handler.removeCallbacks(send);if(watching)handler.postDelayed(send,650)}}
 init{try{c.contentResolver.registerContentObserver(MediaStore.Images.Media.EXTERNAL_CONTENT_URI,true,observer);c.contentResolver.registerContentObserver(MediaStore.Video.Media.EXTERNAL_CONTENT_URI,true,observer)}catch(_:Exception){c.contentResolver.unregisterContentObserver(observer)}}
 fun watch(value:Boolean){watching=value;handler.removeCallbacks(send);if(value&&!closed.get())handler.post(send)}
 override fun close(){if(!closed.compareAndSet(false,true))return;watching=false;handler.removeCallbacks(send);runCatching{c.contentResolver.unregisterContentObserver(observer)}}
}
