package dev.mori

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import java.io.File
import java.io.Reader
import java.io.InputStreamReader
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import org.json.JSONArray
import kotlinx.coroutines.ensureActive
import kotlin.math.sqrt

internal enum class AttachmentType {
    Image, Pdf, Text, External;
    companion object {
        fun of(name:String) = when(name.substringAfterLast('.', "").lowercase()){
            "png","jpg","jpeg","webp","gif","bmp","heic","heif","avif" -> Image
            "pdf" -> Pdf
            "txt","md","markdown","csv","json","log","yaml","yml","xml" -> Text
            else -> External
        }
    }
}

internal data class AttachmentText(val text:String,val truncated:Boolean,val rows:List<List<String>>?)

internal fun attachmentText(reader:Reader, csv:Boolean):AttachmentText {
    val chars=CharArray(16385)
    var used=0
    while(used<chars.size){
        val n=reader.read(chars,used,chars.size-used)
        if(n<=0)break
        used+=n
    }
    for(i in 0 until used)require(chars[i]!='\u0000')
    var end=used.coerceAtMost(16384)
    if(end>0&&chars[end-1].isHighSurrogate())end--
    val text=String(chars,0,end).removePrefix("\uFEFF").replace("\r\n","\n").replace('\r','\n')
    val truncated=used>end
    val table=if(csv&&!truncated)MoriEditor.previewTable(text)?.let{encoded->
        val source=JSONArray(encoded)
        List(source.length()){i->
            val row=source.getJSONArray(i)
            List(row.length()){row.getString(it)}
        }
    }else null
    return AttachmentText(text,truncated,table)
}

/** BOMs win. Only try the legacy Windows Chinese export on plain text or CSV,
 * after strict UTF-8 decoding fails. Never rewrite the source file. */
internal fun attachmentDocument(file:File,name:String):AttachmentText{
    val csv=name.endsWith(".csv",true)
    val charset=file.inputStream().use{
        val a=it.read()
        val b=it.read()
        when{
            a==255&&b==254 -> Charsets.UTF_16LE
            a==254&&b==255 -> Charsets.UTF_16BE
            a==239&&b==187&&it.read()==191 -> Charsets.UTF_8
            else -> null
        }
    }
    fun read(encoding:Charset)=file.inputStream().use{
        InputStreamReader(it,encoding.newDecoder()).use{input->attachmentText(input,csv)}
    }
    return try{read(charset?:Charsets.UTF_8)}catch(e:CharacterCodingException){
        if(charset!=null||!(csv||name.endsWith(".txt",true)))throw e
        val fallback=read(Charset.forName("GB18030"))
        if(fallback.text.none{it in '\u3400'..'\u9fff'}||
            fallback.text.any{it.isISOControl()&&it!='\n'&&it!='\t'})throw e
        fallback
    }
}

internal data class AttachmentContent(val picture:Bitmap?=null,val text:AttachmentText?=null,val pages:Int=1)

// Only one large, short-lived decoder can own memory at a time. No full
// bitmap or extracted text is stored in the home view model.
private val decoderSlot=Semaphore(1)
internal class AttachmentPreviewTooLarge:Exception()
private fun decodePicture(file:File):Bitmap {
    if(file.length()>64L*1024*1024)throw AttachmentPreviewTooLarge()
    require(file.length()>0)
    return ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)){decoder,info,_->
        val (width,height)=info.size.width to info.size.height
        val area=width.toLong()*height
        if(area>200_000_000L)throw AttachmentPreviewTooLarge()
        require(area>0)
        val scale=minOf(1.0,16384.0/maxOf(width,height),sqrt(8_000_000.0/area))
        decoder.setTargetSize(maxOf(1,(width*scale).toInt()),maxOf(1,(height*scale).toInt()))
        decoder.allocator=ImageDecoder.ALLOCATOR_SOFTWARE
    }
}

internal fun attachmentPdf(file:File,index:Int,displayWidth:Int):AttachmentContent{
    if(file.length()>20L*1024*1024)throw AttachmentPreviewTooLarge()
    require(file.length()>0)
    return ParcelFileDescriptor.open(file,ParcelFileDescriptor.MODE_READ_ONLY).use{handle->
        PdfRenderer(handle).use{renderer->
            require(index in 0 until renderer.pageCount)
            renderer.openPage(index).use{page->
                require(page.width>0&&page.height>0)
                val area=page.width.toDouble()*page.height
                // Do not magnify a 2x thumbnail on high-density phones.
                // A page costs at most 8.4 MiB, including in tablet mode.
                val readable=displayWidth.coerceIn(480,1600)*1.14f/page.width
                val factor=minOf(maxOf(2f,readable),1840f/maxOf(page.width,page.height),sqrt(2_200_000.0/area).toFloat())
                val out=Bitmap.createBitmap(maxOf(1,(page.width*factor).toInt()),
                    maxOf(1,(page.height*factor).toInt()),Bitmap.Config.ARGB_8888)
                out.eraseColor(android.graphics.Color.WHITE)
                page.render(out,null,Matrix().apply{setScale(factor,factor)},PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                AttachmentContent(picture=out,pages=renderer.pageCount)
            }
        }
    }
}

internal fun TodoState.removeCheckedAttachment(asset:TaskAsset) {
    val row=checkNotNull(find(asset.id))
    check(live(row)&&row.kind=="attachment"&&row.text("sha")==asset.sha&&
        row.number("size")==asset.size&&row.text("name")==asset.name)
    delete(asset.id)
}

internal data class StoredAttachment(
    val file:File,val modified:Long,val status:String,val local:Boolean
)

internal fun HomeScope.storedAttachment(asset:TaskAsset):StoredAttachment{
    checkCurrent()
    val store=Todos.get(context,peer)
    val row=checkNotNull(store.attachment(asset.id,asset.sha))
    check(row.number("size")==asset.size&&row.text("name")==asset.name)
    val file=store.blob(asset.id)
    return StoredAttachment(file,file.lastModified(),store.attachmentStatus(row),store.has(row))
}

internal suspend fun HomeScope.readAttachment(asset:TaskAsset,expected:StoredAttachment,index:Int):AttachmentContent=decoderSlot.withPermit{
    val before=storedAttachment(asset)
    check(before.local&&before.file==expected.file&&before.modified==expected.modified)
    kotlinx.coroutines.currentCoroutineContext().ensureActive()
    val preview=when(AttachmentType.of(asset.name)){
        AttachmentType.Image -> AttachmentContent(picture=decodePicture(before.file))
        AttachmentType.Pdf -> attachmentPdf(before.file,index,context.resources.displayMetrics.widthPixels)
        AttachmentType.Text -> AttachmentContent(text=attachmentDocument(before.file,asset.name))
        AttachmentType.External -> error("unsupported")
    }
    kotlinx.coroutines.currentCoroutineContext().ensureActive()
    val after=storedAttachment(asset)
    check(after.local&&after.modified==before.modified&&after.file==before.file)
    preview
}
