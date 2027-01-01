package dev.mori
import org.junit.Assert.*
import org.junit.Test
import org.json.JSONObject
class UpdateManifestTest {
 @Test fun publicLatestOnlyAcceptsMoriReleaseTags(){
  val location="https://github.com/jinhuiqian/Mori/releases/tag/v1.0.2"
  val upgrade=JSONObject(checkNotNull(MoriUpdates.publicLatest(location,"1.0.1")))
  assertEquals("1.0.2",upgrade.getString("version"))
  assertEquals(location,upgrade.getString("page"))
  assertFalse(JSONObject(checkNotNull(MoriUpdates.publicLatest(location,"1.0.2"))).has("page"))
  assertNull(MoriUpdates.publicLatest(location+"-beta","1.0.1"))
  assertNull(MoriUpdates.publicLatest(location.replace("github.com","example.org"),"1.0.1"))
 }
 @Test fun publicReleasesCompareVersionsAndExcludePreviews(){
  val feed="""[{"tag_name":"v1.0.2","draft":false,"prerelease":false,"assets":[
   {"state":"uploaded","size":4000000,"name":"Mori-1.0.2-android.apk"},
   {"state":"uploaded","size":4000000,"name":"Mori-1.0.2-windows-x64.zip"}]}]"""
  fun check(json:String,version:String)=JSONObject(checkNotNull(MoriUpdates.publicOffer(json,version)))
  assertEquals("https://github.com/jinhuiqian/Mori/releases/tag/v1.0.2",check(feed,"1.0.1").getString("page"))
  assertFalse(check(feed,"1.0.2").has("page"))
  assertFalse(check(feed.replace("\"prerelease\":false","\"prerelease\":true"),"1.0.0").has("page"))
  assertFalse(check(feed.replace("-android.apk","-android-unsigned.apk"),"1.0.0").has("page"))
 }
 private fun valid()=JSONObject().put("packageName","dev.mori").put("versionCode",6).put("versionName","0.5.1-qa").put("sha256","AB".repeat(32)).put("sizeBytes",25000000)
 @Test fun validManifest(){assertEquals(6L,UpdateManifest.parse(valid()).versionCode)}
 @Test fun rejectsOtherPackage(){reject(valid().put("packageName","another.app"))}
 @Test fun rejectsOversizedDownload(){reject(valid().put("sizeBytes",Long.MAX_VALUE))}
 @Test fun rejectsHash(){reject(valid().put("sha256","invalid"))}
 @Test fun rejectsControlText(){reject(valid().put("versionName","1.0\ntext"))}
 @Test fun signerIsOptionalButNeverSilentlyIgnored(){
  val signed=UpdateManifest.parse(valid().put("signerSha256","ab".repeat(32)))
  assertTrue(signed.matchesSigner(setOf("AB".repeat(32))))
  assertFalse(signed.matchesSigner(setOf("CD".repeat(32))))
  assertFalse(signed.matchesSigner(emptySet()))
  assertTrue(UpdateManifest.parse(valid()).matchesSigner(setOf("CD".repeat(32))))
  reject(valid().put("signerSha256",JSONObject.NULL))
  reject(valid().put("signerSha256","xx".repeat(32)))
 }
 private fun reject(j:JSONObject){try{UpdateManifest.parse(j);fail("accepted invalid metadata")}catch(_:BridgeFailure){}}
}
