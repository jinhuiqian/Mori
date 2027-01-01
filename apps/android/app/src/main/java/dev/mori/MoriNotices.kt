package dev.mori

/** Null means an invalid or stale message. A candidate receipt list is
 * committed only after Android accepted the notification. */
internal object MoriNotices{
    init{System.loadLibrary("mori_android")}
    private external fun plan(id:String,type:String,at:Long,now:Long,peer:String?,
                              enabled:Boolean,tap:Boolean,prior:String?):String?
    fun receive(id:String,type:String,at:Long,now:Long,peer:String,enabled:Boolean,prior:String)=
        plan(id,type,at,now,peer.ifEmpty{null},enabled,false,prior.ifEmpty{null})
    fun restore(id:String,type:String,at:Long,now:Long,peer:String)=
        plan(id,type,at,now,peer.ifEmpty{null},true,true,null)=="restore"
    fun legacyIds(receipts:String)=receipts.lineSequence().map{it.substringBefore(':')}.toSet()
}
