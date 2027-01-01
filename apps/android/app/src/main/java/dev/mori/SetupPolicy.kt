package dev.mori
enum class SetupStep { PAIR, SMS, NOTIFICATIONS, BATTERY, BACKGROUND, READY }
data class SetupFacts(val paired:Boolean,val sms:Boolean,val notifications:Boolean,val battery:Boolean,val background:Boolean)
object SetupPolicy {
 // Basic connectivity works without granting access to SMS.
 fun connectionStep(f:SetupFacts):SetupStep=next(f,includeSms=false)
 fun next(f:SetupFacts,includeSms:Boolean=true):SetupStep {
  var flags=if(f.paired)1 else 0
  if(f.sms)flags=flags or 2
  if(f.notifications)flags=flags or 4
  if(f.battery)flags=flags or 8
  if(f.background)flags=flags or 16
  if(!includeSms)flags=flags or 32
  return SetupStep.entries[MoriSetup.next(flags)]
 }
}

internal object MoriSetup {
 init { System.loadLibrary("mori_android") }
 external fun next(facts:Int):Int
 external fun transition(event:Int,flags:Int,waiting:Int):Int
 external fun controls(flags:Int):Int
 external fun layout(values:IntArray):Boolean

 const val START=1
 const val PAUSE_REQUEST=2
 const val ADVANCE=3
 const val RESULT=4
 const val STOP=5
 const val RESTORE=6

 const val NONE=0
 const val CONTINUE=1
 const val CLEAR=2
 const val PAUSE=3
 const val DIFFERENT_DEVICE=4
 const val DENIED=5
 const val ALREADY_WAITING=6
 const val OLD_RUN=7
}
