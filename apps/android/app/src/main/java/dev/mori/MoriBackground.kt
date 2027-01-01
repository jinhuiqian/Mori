package dev.mori

internal object MoriBackground{
    init {System.loadLibrary("mori_android")}

    const val STOP=0
    const val ENABLE=1
    const val RESTORE=2
    const val REFRESH=3
    const val STICKY=4
    const val DISABLE=1
    const val START=2
    const val NOTICE=3
    const val RESUME=4

    private external fun service(event:Int,facts:Int):Int
    private external fun delivery(event:Int,now:Long,created:Long,bits:Int):Int

    fun start(event:Int,running:Boolean,wanted:Boolean,paired:Boolean,permitted:Boolean,owner:Boolean)=
        service(event,(if(running)1 else 0) or (if(wanted)2 else 0) or (if(paired)4 else 0) or
            (if(permitted)8 else 0) or (if(owner)16 else 0))
    fun enabled(foreground:Boolean,background:Boolean)=
        delivery(4,0,0,(if(foreground)1 else 0) or (if(background)2 else 0))==1
    fun admit(now:Long,created:Long,count:Int)=delivery(0,now,created,count)==1
    fun recent(now:Long,seen:Long)=delivery(3,now,seen,0)==1
    fun valid(now:Long,created:Long)=delivery(1,now,created,7)==1
    fun retry(now:Long,created:Long,enabled:Boolean,peer:Boolean,current:Boolean)=
        delivery(2,now,created,(if(enabled)1 else 0) or (if(peer)2 else 0) or (if(current)4 else 0)).toLong()
}
