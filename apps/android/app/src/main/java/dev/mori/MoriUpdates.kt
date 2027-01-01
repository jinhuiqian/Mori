package dev.mori

import java.io.File
import org.json.JSONObject

internal object MoriUpdates{
    init { System.loadLibrary("mori_android") }

    private external fun cache(base:String?,operation:Int,text:String?,installed:Long):String?
    private external fun offer(installed:Long,local:Long,remote:Long,bits:Int):Int
    external fun publicLatest(location:String,version:String):String?
    external fun publicOffer(json:String,version:String):String?

    fun valid(info:JSONObject)=cache(null,4,info.toString(),0)=="ok"
    fun decision(installed:Long,state:UpdateState,remote:UpdateManifest?):Int{
        val local=state.available
        val flags=(if(state.downloading)1 else 0) or
            (if(remote!=null&&remote==local)2 else 0) or (if(state.ready)4 else 0)
        return offer(installed,local?.versionCode?:0L,remote?.versionCode?:0L,flags)
    }

    @Synchronized fun prepare(base:File):File{
        if(cache(base.absolutePath,1,null,0)!="ok")throw BridgeFailure("UPDATE_SAVE","无法创建更新文件。")
        return File(base,"updates/latest.apk.part")
    }

    @Synchronized fun read(base:File):UpdateManifest?{
        val content=cache(base.absolutePath,0,null,0)?:return null
        return UpdateManifest.parse(JSONObject(content))
    }

    @Synchronized fun commit(base:File,m:UpdateManifest,installed:Long){
        val json=JSONObject().put("packageName",m.packageName).put("versionCode",m.versionCode)
            .put("versionName",m.versionName).put("sha256",m.sha256).put("sizeBytes",m.sizeBytes)
        m.signerSha256?.let { json.put("signerSha256", it) }
        if(cache(base.absolutePath,2,json.toString(),installed)!="ok")
            throw BridgeFailure("UPDATE_SAVE","无法保存更新包。")
    }

    @Synchronized fun cleanup(base:File,installed:Long){
        cache(base.absolutePath,3,null,installed)
    }
}
