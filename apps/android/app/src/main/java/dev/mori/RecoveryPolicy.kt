package dev.mori
object RecoveryPolicy {
 fun shouldRestore(wanted:Boolean,paired:Boolean,notificationAllowed:Boolean)=LinkService.restore(wanted,paired,notificationAllowed,false)
 fun canDeliverOtp(foreground:Boolean,backgroundEnabled:Boolean)=MoriBackground.enabled(foreground,backgroundEnabled)
}
