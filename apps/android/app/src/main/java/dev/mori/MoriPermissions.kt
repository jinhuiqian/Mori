package dev.mori

internal object MoriPermissions {
    init{System.loadLibrary("mori_android")}
    const val DEVICE_CHANGED=-2
    const val CANCEL=-1
    const val WAIT=0
    const val APPLY=1
    const val READY=0
    const val PROMPT=1
    const val SETTINGS=2

    private external fun resume(flags:Int,expected:Long,current:Long):Int
    private external fun route(bits:Int):Int
    private external fun settings(bits:Int):Int
    fun settingsPlan(facts:SetupFacts,wanted:Boolean,runningGuide:Boolean,waiting:Boolean,listener:Boolean):Int{
        val bits=(if(facts.paired)1 else 0) or (if(facts.notifications)2 else 0) or
            (if(facts.battery)4 else 0) or (if(wanted)8 else 0) or (if(facts.background)16 else 0) or
            (if(runningGuide)32 else 0) or (if(waiting)64 else 0) or (if(facts.sms)128 else 0) or
            (if(listener)256 else 0)
        return settings(bits)
    }

    fun result(ready:Boolean,visible:Boolean,unlocked:Boolean,samePeer:Boolean,
               samePage:Boolean,disposed:Boolean,returned:Boolean,expected:Long,current:Long):Int{
        val flags=(if(ready)1 else 0) or (if(visible)2 else 0) or (if(unlocked)4 else 0) or
            (if(samePeer)8 else 0) or (if(samePage)16 else 0) or (if(disposed)32 else 0) or
            (if(returned)64 else 0)
        return resume(flags,expected,current)
    }
    fun destination(runtime:Boolean,granted:Boolean,enabled:Boolean,asked:Boolean,rationale:Boolean)=
        route((if(runtime)1 else 0) or (if(granted)2 else 0) or (if(enabled)4 else 0) or
            (if(asked)8 else 0) or (if(rationale)16 else 0))
}

/** Outstanding dialogs remain reserved until their result arrives. In
 * particular, a cancelled run cannot donate its callback to the next one. */
internal class NativeSetup {
    var peer=""
        private set
    var generation=0L
        private set
    var connectionOnly=false
        private set
    var run=0L
        private set
    var waiting:SetupStep?=null
        private set
    var active=false
        private set
    private var returned=false

    fun begin(id:String,epoch:Long,connection:Boolean,busy:Boolean):Boolean{
        val flags=2 or (if(active)1 else 0) or (if(busy)32 else 0)
        if(MoriSetup.transition(MoriSetup.START,flags,waiting?.ordinal?:-1)!=MoriSetup.CONTINUE)return false
        peer=id;generation=epoch;connectionOnly=connection;active=true;returned=false;run++
        return true
    }
    fun restore(id:String,epoch:Long,connection:Boolean,pending:SetupStep?){
        if(epoch<=0)return
        peer=id;generation=epoch;connectionOnly=connection;active=true;run++
        val result=MoriSetup.transition(MoriSetup.RESTORE,1,pending?.ordinal?:-1)
        waiting=if(result==MoriSetup.CLEAR)null else pending
        returned=result==MoriSetup.CONTINUE
    }
    fun pause(){
        run++
        active=false
        if(waiting==SetupStep.BACKGROUND||returned)waiting=null
        returned=false
    }
    fun await(step:SetupStep){
        check(active&&waiting==null)
        waiting=step
        returned=false
    }
    fun delivered(step:SetupStep){
        if(waiting!=step)return
        if(!active){waiting=null;return}
        returned=true
    }
    fun backgroundFinished(ticket:Long):Boolean{
        if(!active||ticket!=run||waiting!=SetupStep.BACKGROUND)return false
        waiting=null
        return true
    }

    fun advance(id:String,epoch:Long,ready:Boolean,visible:Boolean,unlocked:Boolean,
                onPage:Boolean,disposed:Boolean,facts:()->SetupFacts):Int{
        if(!active)return MoriSetup.NONE
        val pending=waiting
        when(MoriPermissions.result(ready,visible,unlocked,id==peer,onPage,disposed,
            pending==null||returned,generation,epoch)){
            MoriPermissions.WAIT->return MoriSetup.NONE
            MoriPermissions.DEVICE_CHANGED->return MoriSetup.DIFFERENT_DEVICE
            MoriPermissions.CANCEL->return MoriSetup.PAUSE
        }
        if(pending==null)return MoriSetup.transition(MoriSetup.ADVANCE,1 or 2 or 4 or 8,-1)
        val grants=facts()
        val granted=when(pending){
            SetupStep.SMS->grants.sms
            SetupStep.NOTIFICATIONS->grants.notifications
            SetupStep.BATTERY->grants.battery
            else->false
        }
        val outcome=MoriSetup.transition(MoriSetup.RESULT,1 or 4 or (if(granted)16 else 0),pending.ordinal)
        if(outcome!=MoriSetup.NONE){waiting=null;returned=false}
        return outcome
    }
}
