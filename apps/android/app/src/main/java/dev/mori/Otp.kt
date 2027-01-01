package dev.mori
object Otp {
 private val keyword=Regex("验证码|校验码|动态码|动态密码|verification\\s+code|security\\s+code|one.time\\s+(?:code|password)|\\botp\\b",RegexOption.IGNORE_CASE)
 private val digits=Regex("(?<![0-9])[0-9]{4,8}(?![0-9])")
 fun extract(text:String):String? {
  val k=keyword.find(text)?:return null
  val candidates=digits.findAll(text).filter { it.range.first <= k.range.last+48 && it.range.last>=k.range.first-24 }.map { it.value }.distinct().toList()
  return candidates.singleOrNull()
 }
 private val label = Regex("[【\\[]([^】\\]]{1,24})[】\\]]")
 private val allowedLabel = Regex("[\\p{L}\\p{N} ._·&+()（）-]{1,24}")
 internal fun source(text:String, code:String):String {
  val name = label.find(text)?.groupValues?.get(1)?.trim().orEmpty()
  // Never use a bracketed code, a phone number or a whole message as a label.
  if (!allowedLabel.matches(name) || keyword.containsMatchIn(name) ||
      name.contains(code) || name.count(Char::isDigit) >= 7) return "短信验证码"
  return name
 }

 internal fun fromDefaultApp(sender:String, current:String?, sameUser:Boolean) =
  sameUser && !current.isNullOrBlank() && current == sender
}
