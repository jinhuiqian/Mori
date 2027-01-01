package dev.mori

import android.graphics.Bitmap
import android.os.CancellationSignal

/** Bounded in-memory JPEG; favor clean pixels over severe compression artifacts. */
internal object PhoneThumbnail {
 const val MAX_BYTES = 80000
 fun encode(source:Bitmap,edge:Int,signal:CancellationSignal?=null)=render(source,edge,signal,false)
 fun compatiblePreview(source:Bitmap,signal:CancellationSignal?)=render(source,0,signal,true)

 private fun render(source:Bitmap,edge:Int,signal:CancellationSignal?,compatible:Boolean):PreviewByteBuffer {
  var current=source
  var attempt=0
  signal?.throwIfCanceled()
  val output=PreviewByteBuffer(MAX_BYTES)
  try {
   while(true){
    signal?.throwIfCanceled()
    val plan=MoriMedia.preview(current.width,current.height,edge,attempt++,compatible)
    if(current.width!=plan.width||current.height!=plan.height){
     val next=Bitmap.createScaledBitmap(current,plan.width,plan.height,true)
     if(current!==source && current!==next)current.recycle()
     current=next
     signal?.throwIfCanceled()
    }
    output.reset()
    check(current.compress(Bitmap.CompressFormat.JPEG,plan.quality,output)){"preview_large"}
    if(!output.overflow)return output
   }
  } finally { if(current!==source)current.recycle() }
 }
}

internal fun PreviewByteBuffer.base64():String {
 check(!overflow)
 return android.util.Base64.encodeToString(bytes,0,length,android.util.Base64.NO_WRAP)
}
