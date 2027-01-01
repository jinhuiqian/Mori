package dev.mori
import org.junit.Assert.*
import org.junit.Test
class SetupPolicyTest {
 private val ready=SetupFacts(true,true,true,true,true)
 @Test fun allGrantsSkipped(){assertEquals(SetupStep.READY,SetupPolicy.next(ready))}
 @Test fun pairingFirst(){assertEquals(SetupStep.PAIR,SetupPolicy.next(ready.copy(paired=false,sms=false)))}
 @Test fun smsBeforeNotifications(){assertEquals(SetupStep.SMS,SetupPolicy.next(ready.copy(sms=false,notifications=false)))}
 @Test fun backgroundGuideNeverAsksForMessages(){
  for(paired in listOf(false,true))for(notifications in listOf(false,true))
   for(battery in listOf(false,true))for(background in listOf(false,true)){
    val denied=SetupFacts(paired,false,notifications,battery,background)
    assertEquals(SetupPolicy.next(denied.copy(sms=true)),SetupPolicy.connectionStep(denied))
    assertNotEquals(SetupStep.SMS,SetupPolicy.connectionStep(denied))
   }
 }
 @Test fun missedSmsDoesNotBlockBackground(){
  assertEquals(SetupStep.READY,SetupPolicy.connectionStep(ready.copy(sms=false)))
 }
 @Test fun notificationsBeforeBattery(){assertEquals(SetupStep.NOTIFICATIONS,SetupPolicy.next(ready.copy(notifications=false,battery=false)))}
 @Test fun batteryBeforeService(){assertEquals(SetupStep.BATTERY,SetupPolicy.next(ready.copy(battery=false,background=false)))}
 @Test fun manualAndNotificationGuidesSkipOnlyGrantedOrOmittedSteps(){
  for(mask in 0..63){
   val facts=SetupFacts(mask and 1!=0,mask and 2!=0,mask and 4!=0,mask and 8!=0,mask and 16!=0)
   val sms=mask and 32==0
   val expected=when{
    !facts.paired->SetupStep.PAIR
    sms&&!facts.sms->SetupStep.SMS
    !facts.notifications->SetupStep.NOTIFICATIONS
    !facts.battery->SetupStep.BATTERY
    !facts.background->SetupStep.BACKGROUND
    else->SetupStep.READY
   }
   assertEquals(expected,SetupPolicy.next(facts,sms))
  }
 }
 @Test fun serviceLast(){assertEquals(SetupStep.BACKGROUND,SetupPolicy.next(ready.copy(background=false)))}
}
