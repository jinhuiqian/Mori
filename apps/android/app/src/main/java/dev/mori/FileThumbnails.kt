package dev.mori

import android.content.Context
import android.graphics.*
import android.graphics.pdf.PdfRenderer
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.CancellationSignal
import android.os.SystemClock
import android.provider.MediaStore
import android.util.LruCache
import android.util.Size
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

// Count allocation bytes, not gallery entries. Keep room for the active
// viewer, decoding and transfer jobs even on a small application heap.
internal fun thumbnailBudget(heap:Long):Int=
    (heap/16).coerceIn(6L*1024*1024,20L*1024*1024).toInt()

object FileThumbnails {
    private val images=setOf("jpg","jpeg","png","gif","webp","heic","bmp","avif","heif")
    private val videos=setOf("mp4","mov","mkv","webm","3gp","m4v")
    internal const val RETRY_MS=2500L
    internal fun isVideo(name:String)=name.substringAfterLast('.',"").lowercase() in videos
    private val slots=Semaphore(2)
    private val durations=LruCache<String,Long>(64)
    private val failures=LruCache<String,Long>(128)
    private val limitBytes=thumbnailBudget(Runtime.getRuntime().maxMemory())
    private const val MiB=1024*1024
    private val cache=object:LruCache<String,Bitmap>(limitBytes){
        override fun sizeOf(key:String,value:Bitmap)=value.allocationByteCount
    }
    @Volatile private var generation=0L

    private fun key(uri:String,size:Long,edge:Int,revision:String)=
        "$revision|$size|"+edge.coerceIn(128,2048)+"|$uri"
    fun peek(uri:String?,size:Long,edge:Int,revision:String=""):Bitmap?=
        if(uri==null)null else cache.get(key(uri,size,edge,revision))
    fun duration(uri:String?,size:Long):Long=
        if(uri.isNullOrEmpty())0 else durations.get("$uri|$size")?:0

    @Synchronized fun clear(){
        generation++
        cache.evictAll()
        durations.evictAll()
        failures.evictAll()
    }
    // Retain a few small recent icons during a brief app switch. Keep live
    // composables' references valid: an evicted bitmap is never recycled here.
    @Synchronized fun background(){
        generation++
        cache.trimToSize(512*1024)
        failures.evictAll()
    }
    @Synchronized fun pressure(){
        // Never invalidate an outstanding visible request. Composition owns
        // the displayed bitmaps and will release them as their rows leave.
        cache.evictAll()
        failures.evictAll()
        durations.evictAll()
    }

    private inline fun <T> read(block:()->T):T?=try{block()}
        catch(e:CancellationException){throw e}
        catch(_:Exception){null}

    private fun picture(c:Context,uri:Uri,edge:Int):Bitmap{
        return ImageDecoder.decodeBitmap(ImageDecoder.createSource(c.contentResolver,uri)){decoder,info,_->
            val scale=minOf(1f,edge.toFloat()/maxOf(info.size.width,info.size.height))
            decoder.setTargetSize(maxOf(1,(info.size.width*scale).toInt()),maxOf(1,(info.size.height*scale).toInt()))
            decoder.allocator=ImageDecoder.ALLOCATOR_SOFTWARE
        }
    }

    private fun pdf(c:Context,uri:Uri,edge:Int):Bitmap?{
        return c.contentResolver.openFileDescriptor(uri,"r")?.use{fd->
            PdfRenderer(fd).use{pdf->
                if(pdf.pageCount==0)return null
                pdf.openPage(0).use{page->
                    val scale=minOf(1f,edge.toFloat()/maxOf(page.width,page.height))
                    val b=Bitmap.createBitmap(maxOf(1,(page.width*scale).toInt()),maxOf(1,(page.height*scale).toInt()),Bitmap.Config.ARGB_8888)
                    b.eraseColor(Color.WHITE)
                    page.render(b,null,Matrix().apply{setScale(scale,scale)},PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                    b
                }
            }
        }
    }
    private fun bounded(raw:Bitmap,edge:Int):Bitmap{
        if(maxOf(raw.width,raw.height)<=edge)return raw
        val scale=edge.toFloat()/maxOf(raw.width,raw.height)
        val result=Bitmap.createScaledBitmap(raw,maxOf(1,(raw.width*scale).toInt()),maxOf(1,(raw.height*scale).toInt()),true)
        if(result!==raw)raw.recycle()
        return result
    }

    suspend fun load(c:Context,uri:Uri,name:String,size:Long,signal:CancellationSignal,
                     edge:Int=512,revision:String=""):Bitmap?{
        if(signal.isCanceled)return null
        val owner=generation
        val limit=edge.coerceIn(128,2048)
        val ext=name.substringAfterLast('.',"").lowercase()
        val video=ext in videos
        if(!video&&ext !in images&&ext!="pdf")return null
        val id=key(uri.toString(),size,limit,revision)
        cache.get(id)?.let{return it}
        return withContext(Dispatchers.IO){
            slots.withPermit{
                fun current()=owner==generation && !signal.isCanceled && isActive
                if(!current())return@withPermit null
                // A scrolled-off row can return while another request held the slot.
                cache.get(id)?.let{return@withPermit it}
                if((failures.get(id)?:0L)>SystemClock.elapsedRealtime())return@withPermit null
                var image=read{c.contentResolver.loadThumbnail(uri,Size(limit,limit),signal)}
                if(!current()){
                    image?.recycle()
                    return@withPermit null
                }
                if(image==null && ext in images)image=read{picture(c,uri,limit)}
                val durationKey="$uri|$size"
                var duration=if(video)durations.get(durationKey) else null
                if(video && image!=null && uri.scheme=="content" && duration==null){
                    duration=read{
                        c.contentResolver.query(uri,arrayOf(MediaStore.MediaColumns.DURATION),null,null,null,signal)?.use{
                            if(it.moveToFirst())it.getLong(0).takeIf{time->time>0} else null
                        }
                    }
                    if(!current()){
                        image?.recycle()
                        return@withPermit null
                    }
                }
                if(video && (image==null||duration==null))read{
                    MediaMetadataRetriever().use{reader->
                        if(uri.scheme=="file")reader.setDataSource(uri.path) else reader.setDataSource(c,uri)
                        duration=reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()?:0L
                        if(image!=null||!current())return@use
                        val w=reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull()?:limit
                        val h=reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull()?:limit
                        val scale=minOf(1f,limit.toFloat()/maxOf(w,h,1))
                        image=reader.getScaledFrameAtTime(0,MediaMetadataRetriever.OPTION_CLOSEST_SYNC,
                            maxOf(1,(w*scale).toInt()),maxOf(1,(h*scale).toInt()))
                    }
                }
                if(image==null&&ext=="pdf"&&size<=20L*MiB)image=read{pdf(c,uri,limit)}
                if(!current()){
                    image?.recycle()
                    return@withPermit null
                }
                val result=image?.let{raw->read{bounded(raw,limit)}?:run{raw.recycle();null}}
                synchronized(this@FileThumbnails){
                    // Only release images owned by this request. Cached and
                    // published bitmaps may still belong to another tile.
                    if(!current()){
                        result?.recycle()
                        return@withPermit null
                    }
                    cache.get(id)?.let{shared->
                        if(result!==shared)result?.recycle()
                        return@withPermit shared
                    }
                    duration?.let{durations.put(durationKey,it)}
                    if(result!=null){
                        cache.put(id,result)
                        failures.remove(id)
                    }else{
                        // A just-received object or a busy provider can recover.
                        failures.put(id,SystemClock.elapsedRealtime()+RETRY_MS)
                    }
                }
                result
            }
        }
    }
}
