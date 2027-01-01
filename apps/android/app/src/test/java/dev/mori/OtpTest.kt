package dev.mori
import org.junit.Assert.*
import org.junit.Test
class OtpTest {
 @Test fun repeatedCodesStayScopedToSenderAndPeer(){
  val box=OtpOutbox()
  val item=PendingOtp("123456","示例","event",5000,1000,"first")
  assertTrue(box.add(item,1000))
  box.remove(item)
  assertFalse(box.add(item.copy(id="repeat"),1100))
  assertTrue(box.add(item.copy(source="其他服务"),1100))
  assertTrue(box.add(item.copy(identity="second"),1100))
 }
 @Test fun sourceRequiresCurrentDefaultInSameProfile(){
  assertTrue(Otp.fromDefaultApp("messages","messages",true))
  assertFalse(Otp.fromDefaultApp("messages","other",true))
  assertFalse(Otp.fromDefaultApp("messages",null,true))
  assertFalse(Otp.fromDefaultApp("messages","messages",false))
 }
 @Test fun labelsDoNotRevealCodesOrMessageText(){
  assertEquals("示例 123",Otp.source("【示例 123】验证码 123456","123456"))
  for(label in listOf("123456","验证码 123456","13812345678","name@example.org","a\u200bb")){
   assertEquals("短信验证码",Otp.source("【$label】","123456"))
  }
 }
 @Test fun extracts(){assertEquals("123456",Otp.extract("【示例】您的验证码为123456，5分钟内有效"));assertEquals("593821",Otp.extract("Your verification code is 593821"))}
 @Test fun rejects(){assertNull(Otp.extract("您的余额123456元"));assertNull(Otp.extract("验证码已发送至13812345678"));assertNull(Otp.extract("验证码123456，订单编号654321"));assertNull(Otp.extract("验证码 ******"))}
}
