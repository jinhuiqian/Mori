package dev.mori

import android.Manifest
import android.content.*
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.DocumentsContract as Documents
import android.provider.MediaStore
import android.util.Size
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/** Read-only, session-scoped capabilities. The desktop never supplies a path or content URI. */
object PhoneLibrary {
 private const val PAGE=40
 private data class Grant(val uri:Uri,val root:String,val directory:Boolean,val mime:String,val expiresAt:Long=android.os.SystemClock.elapsedRealtime()+300000)
 private val grants=linkedMapOf<String,Grant>()
 private val albumCache=MediaAlbumCache()
 private var mediaSecret=ByteArray(32).also{java.security.SecureRandom().nextBytes(it)}
 private val revision=java.util.concurrent.atomic.AtomicLong(1)
 private val accessRevision=java.util.concurrent.atomic.AtomicLong(1)
 fun mediaRevision()=revision.get()
 fun mediaChanged(){revision.incrementAndGet()}
 @Synchronized private fun mediaToken(uri:Uri,video:Boolean):String{val payload=(if(video)"v" else "i")+"."+ContentUris.parseId(uri);return payload+"."+mediaMac(payload)}
 private fun mediaMac(payload:String):String{val mac=javax.crypto.Mac.getInstance("HmacSHA256");mac.init(javax.crypto.spec.SecretKeySpec(mediaSecret,"HmacSHA256"));return android.util.Base64.encodeToString(mac.doFinal(payload.toByteArray()),android.util.Base64.URL_SAFE or android.util.Base64.NO_WRAP or android.util.Base64.NO_PADDING)}
 private fun mediaGrant(id:String):Grant?{if(!id.matches(Regex("[iv]\\.[0-9]{1,19}\\.[A-Za-z0-9_-]{43}")))return null;val payload=id.substringBeforeLast('.');check(java.security.MessageDigest.isEqual(mediaMac(payload).toByteArray(),id.substringAfterLast('.').toByteArray())){"expired"};val video=payload[0]=='v';val uri=ContentUris.withAppendedId(if(video)MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)else MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL),payload.substringAfter('.').toLong());return Grant(uri,"",false,if(video)"video/*" else "image/*")}

 private fun prefs(c:Context)=c.getSharedPreferences("phone_library",0)
 fun enabled(c: Context) = ComputerAccess.allowed(c,ComputerAccess.LIBRARY)
 fun mediaShared(c: Context) = ComputerAccess.allowed(c,ComputerAccess.MEDIA)
 fun setEnabled(c: Context, value: Boolean) {
  check(ComputerAccess.set(c,ComputerAccess.LIBRARY,value)) { "disconnected" }
  invalidate()
 }
 fun setMediaShared(c: Context, value: Boolean) {
  if (value) check(enabled(c) && (mediaPermission(c) || mediaPermission(c,true))) { "permission" }
  check(ComputerAccess.set(c,ComputerAccess.MEDIA,value)) { "disconnected" }
  invalidate()
 }
 fun invalidate(){CompanionLink.cancelLibraryWork();reset();CompanionLink.libraryChanged()}
 private val streamSlots=java.util.concurrent.Semaphore(3)
 private val streams=java.util.concurrent.ConcurrentHashMap<String,javax.net.ssl.SSLSocket>()
 @Synchronized fun reset(){accessRevision.incrementAndGet();mediaSecret=ByteArray(32).also{java.security.SecureRandom().nextBytes(it)};revision.incrementAndGet();grants.clear();albumCache.clear();streams.values.forEach{runCatching{it.close()}};streams.clear()}
 private fun folders(c: Context, peer: String) =
  prefs(c).getStringSet(ComputerAccess.rootsKey(peer),emptySet()).orEmpty().toSet()

 private fun readable(c:Context)=c.contentResolver.persistedUriPermissions.asSequence()
  .filter{it.isReadPermission}.mapTo(HashSet()){it.uri.toString()}

 fun roots(c:Context,peer:String=ComputerAccess.peer(c)):List<String>{
  if(peer.isEmpty())return emptyList()
  val owned=folders(c,peer)
  return if(owned.isEmpty())emptyList() else MoriFolders.visible(owned,readable(c))
 }

 fun bindLegacyFolders(c:Context)=synchronized(Bridge){
  val prefs=prefs(c)
  if(!prefs.contains("roots"))return@synchronized
  val legacy=prefs.getStringSet("roots",emptySet()).orEmpty()
  val owner=ComputerAccess.legacyOwner(ComputerAccess.peer(c),RememberedComputers.rows.value.map{it.id})
  val change=MoriFolders.change(MoriFolders.MIGRATE,owner?.let{folders(c,it)}.orEmpty(),emptySet(),
   unassigned=prefs.getStringSet("unassigned",emptySet()).orEmpty(),legacy=legacy,unique=owner!=null)
  val edit=prefs.edit().remove("roots").remove("enabled").putStringSet("unassigned",change.unassigned)
  if(owner!=null){
   edit.putStringSet(ComputerAccess.rootsKey(owner),change.assigned)
   for(root in change.aliases){
    val key=ComputerAccess.aliasKey(owner,root)
    if(!prefs.contains(key))prefs.getString("name:$root",null)?.let{edit.putString(key,it)}
    edit.remove("name:$root")
   }
  }
  check(edit.commit())
 }

 fun addRoot(c:Context,uri:Uri)=synchronized(Bridge){
  val peer=ComputerAccess.peer(c)
  require(peer.isNotEmpty()&&uri.scheme=="content"&&Documents.isTreeUri(uri))
  val root=uri.toString()
  val prefs=prefs(c)
  val key=ComputerAccess.rootsKey(peer)
  val change=MoriFolders.change(MoriFolders.ADD,folders(c,peer),readable(c),
   unassigned=prefs.getStringSet("unassigned",emptySet()).orEmpty(),selected=root)
  val edit=prefs.edit().putStringSet(key,change.assigned).putStringSet("unassigned",change.unassigned)
  if(change.forgetStale){
   for((other,items) in prefs.all){
    if(other==key||!other.startsWith("roots:")||items !is Set<*>||root !in items)continue
    edit.putStringSet(other,items.filterIsInstance<String>().toSet()-root)
     .remove(ComputerAccess.aliasKey(other.removePrefix("roots:"),root))
   }
  }
  if(change.take)c.contentResolver.takePersistableUriPermission(uri,Intent.FLAG_GRANT_READ_URI_PERMISSION)
  try{check(edit.commit())}
  catch(e:Exception){
   if(change.take)runCatching{c.contentResolver.releasePersistableUriPermission(uri,Intent.FLAG_GRANT_READ_URI_PERMISSION)}
   throw e
  }
  invalidate()
 }

 fun removeRoot(c:Context,root:String)=synchronized(Bridge){
  val peer=ComputerAccess.peer(c)
  check(peer.isNotEmpty()){"folder_changed"}
  val prefs=prefs(c)
  val key=ComputerAccess.rootsKey(peer)
  val change=MoriFolders.change(MoriFolders.REMOVE,folders(c,peer),readable(c),
   other=ComputerAccess.stillUsed(root,prefs.all-key),
   unassigned=prefs.getStringSet("unassigned",emptySet()).orEmpty(),selected=root)
  check(prefs.edit().putStringSet(key,change.assigned).remove(ComputerAccess.aliasKey(peer,root)).commit())
  if(change.release)runCatching{
   c.contentResolver.releasePersistableUriPermission(Uri.parse(root),Intent.FLAG_GRANT_READ_URI_PERMISSION)
  }
  invalidate()
 }
 fun renameRoot(c: Context, root: String, name: String) = synchronized(Bridge) {
  val peer=ComputerAccess.peer(c)
  check(root in roots(c,peer)) { "folder_changed" }
  val label = name.trim()
  require(label.isNotEmpty() && label.length <= 80 && label.none { it.isISOControl() }) { "folder_name" }
  check(prefs(c).edit().putString(ComputerAccess.aliasKey(peer,root),label).commit())
  invalidate()
 }
 fun rootName(c:Context,root:String,signal:android.os.CancellationSignal?=null,peer:String=ComputerAccess.peer(c)):String=prefs(c).getString(ComputerAccess.aliasKey(peer,root),null)?:runCatching{val tree=Uri.parse(root);val doc=Documents.buildDocumentUriUsingTree(tree,Documents.getTreeDocumentId(tree));c.contentResolver.query(doc,arrayOf(Documents.Document.COLUMN_DISPLAY_NAME),null,null,null,signal)?.use{if(it.moveToFirst())it.getString(0)else null}?:"文件夹"}.getOrDefault("文件夹不可用")
 internal fun fullMediaPermission(c:Context,video:Boolean):Boolean {
  val permission=if(Build.VERSION.SDK_INT<33)Manifest.permission.READ_EXTERNAL_STORAGE
   else if(video)Manifest.permission.READ_MEDIA_VIDEO else Manifest.permission.READ_MEDIA_IMAGES
  return c.checkSelfPermission(permission)==PackageManager.PERMISSION_GRANTED
 }
 fun mediaPermission(c:Context,video:Boolean=false)=fullMediaPermission(c,video)||
  (Build.VERSION.SDK_INT>=34&&c.checkSelfPermission(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)==PackageManager.PERMISSION_GRANTED)
 fun permissionBits(c:Context):Int{
    var bits=0
    if(fullMediaPermission(c,false))bits=bits or MoriMaintenance.IMAGES
    if(fullMediaPermission(c,true))bits=bits or MoriMaintenance.VIDEO
    if(Build.VERSION.SDK_INT>=34&&c.checkSelfPermission(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)==PackageManager.PERMISSION_GRANTED)
        bits=bits or MoriMaintenance.SELECTED
    return bits
 }
 fun mediaStatus(c:Context):String=when{
  fullMediaPermission(c,false)&&fullMediaPermission(c,true)->"全部照片与视频"
  mediaPermission(c)||mediaPermission(c,true)->"部分照片或视频"
  else->"未授权"
 }
 @Synchronized private fun issue(g:Grant):String{while(grants.size>=2000){val ordinary=grants.entries.firstOrNull{it.value.expiresAt<=android.os.SystemClock.elapsedRealtime()+300000}?.key;grants.remove(ordinary?:grants.keys.first())};val id=UUID.randomUUID().toString();grants[id]=g;return id}
 @Synchronized private fun resolve(c:Context,id:String):Grant{val signed=mediaGrant(id);val g=signed?:grants[id]?:throw IllegalArgumentException("expired");check(android.os.SystemClock.elapsedRealtime()<g.expiresAt){"expired"};check(enabled(c)){"disabled"};if(g.root.isNotEmpty())check(g.root in roots(c)){"permission"}else check(mediaShared(c)&&mediaPermission(c,g.mime.startsWith("video/"))){"permission"};if(signed==null)grants[id]=g.copy(expiresAt=maxOf(g.expiresAt,android.os.SystemClock.elapsedRealtime()+300000));return g}
 private fun row(g:Grant,name:String,size:Long,at:Long,media:Boolean=false,modified:Long=0)=JSONObject().put("id",if(media)mediaToken(g.uri,g.mime.startsWith("video/"))else issue(g)).put("modified",modified).put("name",name.take(240)).put("size",size.coerceAtLeast(0)).put("sizeKnown",size>=0).put("at",at).put("directory",g.directory).put("mime",g.mime)
 private fun information(c:Context,g:Grant,signal:android.os.CancellationSignal?=null):JSONObject=c.contentResolver.query(g.uri,arrayOf(android.provider.OpenableColumns.DISPLAY_NAME,android.provider.OpenableColumns.SIZE),null,null,null,signal)?.use{cursor->check(cursor.moveToFirst());var length=if(cursor.isNull(1))-1L else cursor.getLong(1);if(length<0)length=runCatching{c.contentResolver.openAssetFileDescriptor(g.uri,"r")?.use{it.length}?:-1L}.getOrDefault(-1L);JSONObject().put("name",cursor.getString(0).take(240)).put("size",length).put("sizeKnown",length>=0).put("mime",g.mime)}?:throw IllegalArgumentException("unavailable")
 private fun albums(c:Context,video:Boolean,expectedRevision:Long,signal:android.os.CancellationSignal?,alive:()->Boolean):JSONArray {
  check(mediaShared(c)&&mediaPermission(c,video)){"permission"}
  val full=fullMediaPermission(c,video)
  fun guard(){
   check(alive()&&enabled(c)){"disconnected"};signal?.throwIfCanceled()
   check(if(full)fullMediaPermission(c,video)else mediaPermission(c,video)){"permission"}
   check(expectedRevision==mediaRevision()){"changed"}
  }
  val clock=android.os.SystemClock::elapsedRealtime
  // Partial photo access can change the visible selection without a media edit.
  val cached=albumCache.read(video,expectedRevision,clock(),full)
  val rows=cached?:run{
   val uri=if(video)MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)else MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)
   val index=MediaAlbumIndex()
   val scanned=c.contentResolver.query(uri,arrayOf("bucket_id","bucket_display_name"),null,null,"date_added DESC, _id DESC",signal)?.use{cursor->
    index.scan(cursor,::guard)
    index.snapshot()
   }
   guard()
   if(full&&scanned!=null)albumCache.remember(video,expectedRevision,clock(),scanned)
   scanned.orEmpty()
  }
  guard()
  return JSONArray().also{out->rows.forEach{out.put(JSONObject().put("id",it.id).put("name",it.name).put("count",it.count))}}
 }
 fun handle(c:Context,request:JSONObject,peer:String,signal:android.os.CancellationSignal?=null,alive:()->Boolean):JSONObject {
  val initialRevision=mediaRevision()
  val access = accessRevision.get()
  val result=JSONObject().put("kind","library_result").put("id",request.optString("id")).put("ok",false)
  try{
   check(alive()&&transferPeer(c)==peer){"disconnected"};check(enabled(c)){"disabled"}
   when(request.optString("op")){
    "info"->{val g=resolve(c,request.optString("item"));check(!g.directory);val info=information(c,g,signal);info.keys().forEach{key->result.put(key,info.get(key))}}
    "handoff"->{val ids=request.optJSONArray("items")?:throw IllegalArgumentException();require(ids.length() in 1..50);val entries=JSONArray();for(n in 0 until ids.length()){val source=ids.getString(n);val g=resolve(c,source);check(!g.directory);val info=information(c,g,signal);check(info.getBoolean("sizeKnown")&&info.getLong("size") in 0..FileTransferService.MAX_SIZE){"size_unknown"};entries.put(info.put("source",source).put("id",issue(g.copy(expiresAt=android.os.SystemClock.elapsedRealtime()+3600000))))};result.put("entries",entries)}
    "batch"->{result.put("batch",LibraryBatches.status(c,request.optString("batch"),peer))}
    "batch_retry"->{LibraryBatches.retry(c,request.optString("batch"),peer)}
    "albums"->result.put("albums",albums(c,request.optString("section")=="videos",initialRevision,signal,alive))
    "list"->{check(!request.has("revision")||request.optLong("revision")==initialRevision){"changed"};val section=request.optString("section");val offset=request.optInt("offset").coerceIn(0,100000);val folder=request.optString("folder");val entries=JSONArray();var more=false
     if(section=="folders"&&folder.isEmpty()){roots(c).forEach{root->val tree=Uri.parse(root);entries.put(row(Grant(Documents.buildDocumentUriUsingTree(tree,Documents.getTreeDocumentId(tree)),root,true,Documents.Document.MIME_TYPE_DIR),rootName(c,root,signal),0,0))}}
     else if(section=="folders") {val parent=resolve(c,folder);check(parent.directory&&parent.root.isNotEmpty());val tree=Uri.parse(parent.root);val children=Documents.buildChildDocumentsUriUsingTree(tree,Documents.getDocumentId(parent.uri));val cols=arrayOf(Documents.Document.COLUMN_DOCUMENT_ID,Documents.Document.COLUMN_DISPLAY_NAME,Documents.Document.COLUMN_MIME_TYPE,Documents.Document.COLUMN_SIZE,Documents.Document.COLUMN_LAST_MODIFIED)
      c.contentResolver.query(children,cols,null,null,null,signal)?.use{cursor->if(offset>0)cursor.moveToPosition(offset-1);while(cursor.moveToNext()){check(alive()&&enabled(c)){"disconnected"};signal?.throwIfCanceled();if(entries.length()==PAGE){more=true;break};val mime=cursor.getString(2)?:"application/octet-stream";entries.put(row(Grant(Documents.buildDocumentUriUsingTree(tree,cursor.getString(0)),parent.root,mime==Documents.Document.MIME_TYPE_DIR,mime),cursor.getString(1)?:"文件",if(cursor.isNull(3))-1 else cursor.getLong(3),cursor.getLong(4)))}}
     }else{check(section=="images"||section=="videos");val video=section=="videos";check(mediaShared(c)&&mediaPermission(c,video)){"permission"};val uri=if(video)MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)else MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL);val album=request.optString("album");require(album.isEmpty()||album.matches(Regex("-?[0-9]{1,20}")));val args=Bundle().apply{if(album.isNotEmpty()){putString(ContentResolver.QUERY_ARG_SQL_SELECTION,"bucket_id=?");putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS,arrayOf(album))};putInt(ContentResolver.QUERY_ARG_LIMIT,PAGE+1);putInt(ContentResolver.QUERY_ARG_OFFSET,offset);putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER,"${MediaStore.MediaColumns.DATE_ADDED} DESC, ${MediaStore.MediaColumns._ID} DESC")};val cols=arrayOf(MediaStore.MediaColumns._ID,MediaStore.MediaColumns.DISPLAY_NAME,MediaStore.MediaColumns.SIZE,MediaStore.MediaColumns.MIME_TYPE,MediaStore.MediaColumns.DATE_ADDED,MediaStore.MediaColumns.DATE_MODIFIED)
      var cursorPage=c.contentResolver.query(uri,cols,args,signal);val honored=cursorPage?.extras?.getStringArray(ContentResolver.EXTRA_HONORED_ARGS)?.contains(ContentResolver.QUERY_ARG_OFFSET)==true;if(!honored){cursorPage?.close();cursorPage=c.contentResolver.query(uri,cols,if(album.isNotEmpty())"bucket_id=?"else null,if(album.isNotEmpty())arrayOf(album)else null,"${MediaStore.MediaColumns.DATE_ADDED} DESC, ${MediaStore.MediaColumns._ID} DESC",signal)};cursorPage?.use{cursor->if(!honored&&offset>0)cursor.moveToPosition(offset-1);while(cursor.moveToNext()){check(alive()&&enabled(c)){"disconnected"};signal?.throwIfCanceled();if(entries.length()==PAGE){more=true;break};val mime=cursor.getString(3)?:if(video)"video/mp4"else"image/jpeg";entries.put(row(Grant(ContentUris.withAppendedId(uri,cursor.getLong(0)),"",false,mime),cursor.getString(1)?:"照片",if(cursor.isNull(2))-1 else cursor.getLong(2),cursor.getLong(4)*1000,true,cursor.getLong(5)))}}
     }
     check(initialRevision==mediaRevision()){"changed"};result.put("revision",initialRevision).put("entries",entries).put("more",more).put("next",offset+entries.length()).put("access",if(mediaShared(c))mediaStatus(c)else "未授权")
    }
    "thumbnail","preview"->{val g=resolve(c,request.optString("item"));check(!g.directory&&(g.mime.startsWith("image/")||g.mime.startsWith("video/")));val preview=request.optString("op")=="preview";val edge=if(preview)1024 else request.optInt("edge",320).coerceIn(160,640);val bitmap=c.contentResolver.loadThumbnail(g.uri,Size(edge,edge),signal);try{val encoded=if(preview)PhoneThumbnail.compatiblePreview(bitmap,signal)else PhoneThumbnail.encode(bitmap,edge,signal);result.put("image",encoded.base64())}finally{bitmap.recycle()}}
    "save"->{val batch=request.optString("batch");require(batch.isEmpty()||batch.matches(Regex("[a-f0-9]{32}")));if(batch.isNotEmpty()&&LibraryBatches.exists(c,batch,peer))return result.put("ok",true).put("batch",batch);val ids=request.optJSONArray("items")?:throw IllegalArgumentException();require(ids.length() in 1..50);check(!FileTransferService.state.value.busy){"busy"};val uris=arrayListOf<Uri>();for(n in 0 until ids.length()){val g=resolve(c,ids.getString(n));check(!g.directory);uris.add(g.uri)};check(alive()&&transferPeer(c)==peer){"disconnected"};check(FileTransferService.startRemote(c,uris,peer,batch)){"busy"};result.put("queued",uris.size).put("batch",batch)}
    else->throw IllegalArgumentException("unsupported")
   }
   check(access==accessRevision.get()&&alive()&&enabled(c)&&transferPeer(c)==peer){"disconnected"};result.put("ok",true)
  }catch(e:Exception){val reason=when{e is SecurityException->"permission";e.message in setOf("disabled","permission","expired","busy","disconnected","preview_large","size_unknown","changed")->e.message;else->"unavailable"};return JSONObject().put("kind","library_result").put("id",request.optString("id")).put("ok",false).put("reason",reason)}
  return result
 }
 fun stream(c:Context,request:JSONObject,peer:String,alive:()->Boolean){
  val access=accessRevision.get()
  val id=request.optString("id");if(!id.matches(Regex("[a-f0-9]{32}"))||!streamSlots.tryAcquire())return
  var opened:javax.net.ssl.SSLSocket?=null;var wake:android.os.PowerManager.WakeLock?=null
  try{check(alive()&&enabled(c)&&transferPeer(c)==peer);val grant=resolve(c,request.optString("item"));check(!grant.directory);val(pair,tls)=PeerConnector.open(c,20000);opened=tls;streams[id]=tls;tls.use{
    check(alive()&&transferPeer(pair)==peer&&enabled(c));Transport.write(tls,Transport.request(pair,"library_media").put("id",id));val range=Transport.read(tls);Transport.requireOk(range);val offset=range.getLong("offset");val count=range.getLong("count");val expected=range.getLong("size");require(MoriMaintenance.range(offset,count,expected));wake=c.getSystemService(android.os.PowerManager::class.java).newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK,"Mori:media-read").apply{acquire(600000)}
    val workspace=Bridge.presentationGeneration.get()
    fun valid(){
     check(access==accessRevision.get()&&workspace==Bridge.presentationGeneration.get()&&alive()){"disconnected"}
    }
    fun permission(){
     valid()
     check(enabled(c)&&transferPeer(c)==peer){"disconnected"}
     if(grant.root.isNotEmpty())check(grant.root in roots(c)){"permission"}
     else check(mediaShared(c)&&mediaPermission(c,grant.mime.startsWith("video/"))){"permission"}
    }
    permission()
    c.contentResolver.openAssetFileDescriptor(grant.uri,"r")!!.use{asset->
     check(asset.length<0||asset.length==expected)
     asset.createInputStream().use{input->
      var announced=false
      MoriStream.copy(input,tls.outputStream,count,offset=offset,guard=::valid,writing={
       permission()
       if(!announced){
        Transport.write(tls,JSONObject().put("ok",true).put("count",count))
        announced=true
       }
      })
     }
    }
   }
  }catch(_:Exception){}finally{streams.remove(id);runCatching{opened?.close()};if(wake?.isHeld==true)wake?.release();streamSlots.release()}
 }
}
