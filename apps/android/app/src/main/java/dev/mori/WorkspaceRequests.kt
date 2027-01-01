package dev.mori

import android.Manifest
import android.app.KeyguardManager
import android.content.ClipData
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.core.content.FileProvider
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.*
import dev.mori.MoriMaintenance as Policy

internal data class WorkspaceTicket(
    val peer:String,val generation:Long,val action:Int,val release:String=""
){
    val page get()=when(action){
        Policy.INSTALL->HomePage.Updates
        Policy.BACKGROUND->HomePage.Settings
        else->HomePage.Library
    }
    fun sameDevice()=generation==Bridge.presentationGeneration.get()&&peer==RememberedComputers.active.value
    fun save(bundle:Bundle){
        bundle.putString("maintenancePeer",peer)
        bundle.putLong("maintenanceGeneration",generation)
        bundle.putInt("maintenanceAction",action)
        bundle.putString("maintenanceRelease",release)
    }
    companion object{
        fun restore(bundle:Bundle?):WorkspaceTicket?{
            if(bundle==null||!bundle.containsKey("maintenancePeer"))return null
            val op=bundle.getInt("maintenanceAction")
            if(op !in Policy.ENABLE_PHOTOS..Policy.BACKGROUND)return null
            return WorkspaceTicket(bundle.getString("maintenancePeer").orEmpty(),
                bundle.getLong("maintenanceGeneration"),op,bundle.getString("maintenanceRelease").orEmpty())
        }
    }
}

/** One outstanding system dialog. Results wait for a visible, unlocked
 * activity and are never rebound to the peer selected at callback time. */
internal class WorkspaceRequests(private val activity:MainActivity,private val home:HomeState){
    private var request by mutableStateOf<WorkspaceTicket?>(null)
    private var returned=false
    private var tree:Uri?=null
    private var working by mutableStateOf(false)
    private var messageOwner:WorkspaceTicket?=null
    private var message by mutableStateOf("")
    var revision by mutableIntStateOf(0)
        private set
    val busy get()=working||request!=null
    private val media=activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()){
        delivered(Policy.ENABLE_PHOTOS,Policy.ADJUST_PHOTOS)
    }
    private val folder=activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()){uri->
        if(request?.action==Policy.PICK_FOLDER){
            tree=uri
            delivered(Policy.PICK_FOLDER)
        }
    }
    private val mediaSettings=activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()){
        delivered(Policy.ADJUST_PHOTOS)
    }
    private val installer=activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()){
        delivered(Policy.INSTALL)
    }
    private val backgroundSettings=activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()){
        backgroundReturned()
    }
    fun backgroundReturned()=delivered(Policy.BACKGROUND)

    fun enableBackground(owner:HomeScope,route:Int,prompt:()->Unit){
        val t=ticket(owner,Policy.BACKGROUND)
        if(busy||!owner.current()||!visible(t))return
        if(route==MoriPermissions.READY){
            activity.finishBackgroundRequest(t)
            return
        }
        request(t){
            if(route==MoriPermissions.PROMPT)prompt()
            else try{
                backgroundSettings.launch(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE,activity.packageName))
            }catch(_:Exception){
                backgroundSettings.launch(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.parse("package:"+activity.packageName)))
            }
        }
    }

    private fun delivered(vararg kinds:Int){
        val action=request?.action?:return
        if(action !in kinds)return
        returned=true
        consume()
    }
    fun save(state:Bundle){
        val t=request?:return
        t.save(state)
        state.putBoolean("maintenanceReturned",returned)
        if(returned&&t.action==Policy.PICK_FOLDER)state.putString("maintenanceTree",tree?.toString())
    }
    fun restore(state:Bundle?){
        request=WorkspaceTicket.restore(state)
        returned=request!=null&&state?.getBoolean("maintenanceReturned")==true
        if(returned&&request?.action==Policy.PICK_FOLDER){
            tree=state?.getString("maintenanceTree")?.let{Uri.parse(it)}
        }
    }
    private fun visible(t:WorkspaceTicket)=t.sameDevice()&&home.ready&&home.visible&&!home.failure&&home.page==t.page&&
        !activity.isDestroyed&&!activity.isFinishing&&!activity.getSystemService(KeyguardManager::class.java).isDeviceLocked
    private fun note(t:WorkspaceTicket,value:String){messageOwner=t;message=value}
    fun notice(page:HomePage):String{
        val value=message
        return if(messageOwner?.let{it.page==page&&it.sameDevice()}==true)value else ""
    }
    private fun ticket(owner:HomeScope,action:Int,release:String="")=WorkspaceTicket(owner.peer,owner.generation,action,release)
    private fun launch(t:WorkspaceTicket,work:suspend ()->Unit){
        if(busy||!visible(t))return
        working=true
        note(t,"")
        activity.lifecycleScope.launch{
            try{work()}
            catch(e:CancellationException){throw e}
            catch(e:Exception){
                note(t,(e as? BridgeFailure)?.message?:if(t.page==HomePage.Library)"共享范围未能保存，请重新选择。"else"更新操作未完成，请重试。")
            }finally{working=false;revision++}
        }
    }
    fun consume(){
        val t=request?:return
        if(!returned)return
        val action=MoriPermissions.result(home.ready,home.visible&&activity.lifecycle.currentState.isAtLeast(
            androidx.lifecycle.Lifecycle.State.RESUMED),
            !activity.getSystemService(KeyguardManager::class.java).isKeyguardLocked,
            t.peer==RememberedComputers.active.value,home.page==t.page&&home.pending==null,
            home.failure||activity.isDestroyed||activity.isFinishing,true,t.generation,Bridge.presentationGeneration.get())
        if(action==MoriPermissions.WAIT)return
        val uri=tree
        request=null
        tree=null
        returned=false
        revision++
        if(t.action==Policy.ENABLE_PHOTOS||t.action==Policy.ADJUST_PHOTOS)PhoneLibrary.invalidate()
        if(action!=MoriPermissions.APPLY||!visible(t)){
            if(action==MoriPermissions.DEVICE_CHANGED&&home.page==t.page&&t.page!=HomePage.Settings)
                note(t.copy(peer=RememberedComputers.active.value,generation=Bridge.presentationGeneration.get()),
                    "设备已变化，本次操作已取消。")
            return
        }
        if(t.action==Policy.BACKGROUND){
            activity.finishBackgroundRequest(t)
            return
        }
        launch(t){
            if(t.action==Policy.INSTALL){
                verifyAndInstall(t,true)
                return@launch
            }
            withContext(Dispatchers.IO){
                synchronized(Bridge){
                    val bits=accessBits(t)
                    when(Policy.result(t.action,bits,t.generation,Bridge.presentationGeneration.get())){
                        1->{
                            if(PhoneLibrary.mediaShared(activity))PhoneLibrary.setMediaShared(activity,false)
                            note(t,"未获得相册权限，可重新选择或打开系统设置。")
                        }
                        2->PhoneLibrary.setMediaShared(activity,true)
                        3->Unit
                        4->if(uri!=null)PhoneLibrary.addRoot(activity,uri)
                        else->note(t,"设备已变化，本次未授权。")
                    }
                }
            }
        }
    }
    private fun accessBits(t:WorkspaceTicket):Int{
        var bits=PhoneLibrary.permissionBits(activity)
        if(t.peer.isNotEmpty()&&t.peer==ComputerAccess.peer(activity)&&t.sameDevice())bits=bits or Policy.CURRENT
        if(visible(t))bits=bits or Policy.VISIBLE
        if(ComputerAccess.allowed(activity,ComputerAccess.LIBRARY,t.peer))bits=bits or Policy.BROWSE
        if(ComputerAccess.allowed(activity,ComputerAccess.MEDIA,t.peer))bits=bits or Policy.SHARING
        return bits
    }
    fun library(owner:HomeScope,roots:Int):Int{
        val bits=accessBits(ticket(owner,Policy.PICK_FOLDER)) or if(busy)Policy.BUSY else 0
        return Policy.library(bits,roots)
    }
    private fun request(t:WorkspaceTicket,start:()->Unit){
        if(request!=null||!visible(t))return
        request=t
        try{start()}catch(_:Exception){
            request=null
            if(t.action==Policy.BACKGROUND)activity.backgroundUnavailable()
            else note(t,"无法打开系统授权页面，请检查系统设置。")
        }
    }
    fun pick(owner:HomeScope,action:Int){
        if(busy||!owner.current())return
        val t=ticket(owner,action)
        note(t,"")
        when(action){
            Policy.PICK_FOLDER->request(t){folder.launch(null)}
            Policy.ENABLE_PHOTOS,Policy.ADJUST_PHOTOS->if(PhoneLibrary.enabled(activity)){
                val permissions=when{
                    Build.VERSION.SDK_INT>=34->arrayOf(Manifest.permission.READ_MEDIA_IMAGES,Manifest.permission.READ_MEDIA_VIDEO,Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
                    Build.VERSION.SDK_INT>=33->arrayOf(Manifest.permission.READ_MEDIA_IMAGES,Manifest.permission.READ_MEDIA_VIDEO)
                    else->arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
                }
                request(t){media.launch(permissions)}
            }
        }
    }
    fun change(owner:HomeScope,done:()->Unit={},apply:()->Unit){
        val t=ticket(owner,Policy.PICK_FOLDER)
        launch(t){
            owner.guarded{check(visible(t));apply()}
            if(visible(t))done()
        }
    }
    fun systemSettings(owner:HomeScope){
        if(!owner.current()||busy)return
        request(ticket(owner,Policy.ADJUST_PHOTOS)){
            mediaSettings.launch(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:"+activity.packageName)))
        }
    }

    fun checkUpdates(owner:HomeScope){
        if(busy||UpdateManager.state.value.downloading||!owner.current())return
        val t=ticket(owner,Policy.INSTALL)
        launch(t){
            withContext(Dispatchers.IO){UpdateManager.restoreReady(activity){t.sameDevice()}}
            if(visible(t)&&owner.current())UpdateManager.check(activity){t.sameDevice()}
        }
    }
    private fun updatePlan(t:WorkspaceTicket,returning:Boolean):Int{
        val state=UpdateManager.state.value
        val release=state.available
        val flags=(if(release!=null&&release.versionCode>UpdateManager.installed(activity))1 else 0) or
            (if(state.ready)2 else 0) or (if(state.downloading)4 else 0) or
            (if(visible(t))8 else 0) or (if(t.sameDevice())16 else 0) or
            (if(t.release.isNotBlank()&&release?.sha256==t.release)32 else 0) or
            (if(activity.packageManager.canRequestPackageInstalls())64 else 0) or (if(returning)128 else 0)
        return Policy.updateAction(flags,t.generation,Bridge.presentationGeneration.get())
    }
    fun update(owner:HomeScope,hash:String){
        val t=ticket(owner,Policy.INSTALL,hash)
        launch(t){
            when(updatePlan(t,false)){
                2->{
                    if(!owner.current()||!UpdateManager.download(activity,hash){t.sameDevice()}){
                        note(t,UpdateManager.state.value.status)
                        return@launch
                    }
                    if(!visible(t)){note(t,"已完成校验，请回到更新页继续安装。");return@launch}
                }
                3,4->Unit
                else->{note(t,"更新状态已变化，请重新检查。");return@launch}
            }
            verifyAndInstall(t,false)
        }
    }
    private suspend fun verifyAndInstall(t:WorkspaceTicket,returning:Boolean){
        if(updatePlan(t,returning) !in 3..4){
            note(t,if(returning&&!activity.packageManager.canRequestPackageInstalls())"尚未允许安装更新，可点击继续安装重试。"else"更新状态已变化，请重新检查。")
            return
        }
        val release=checkNotNull(UpdateManager.state.value.available).also{check(it.sha256==t.release)}
        val file=UpdateManager.file(activity)
        withContext(Dispatchers.IO){
            val job=currentCoroutineContext()
            UpdateManager.verify(activity,file,release){
                job.ensureActive()
                check(t.sameDevice())
            }
        }
        when(updatePlan(t,returning)){
            3->{
                note(t,"请在系统设置中允许安装更新，返回后自动继续。")
                request(t){installer.launch(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,Uri.parse("package:"+activity.packageName)))}
            }
            4->{
                val uri=FileProvider.getUriForFile(activity,activity.packageName+".updates",file)
                val intent=Intent(Intent.ACTION_VIEW).setDataAndType(uri,"application/vnd.android.package-archive")
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION).apply{clipData=ClipData.newRawUri("Mori update",uri)}
                activity.startActivity(intent)
                note(t,"已打开系统安装确认页。")
            }
            else->note(t,"更新状态已变化，请重新检查。")
        }
    }
}
