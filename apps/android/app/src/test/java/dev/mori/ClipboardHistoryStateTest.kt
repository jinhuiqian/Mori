package dev.mori
import org.junit.Assert.*
import org.junit.Test
import org.json.JSONObject
import java.io.File

class ClipboardHistoryStateTest {
 private val now=System.currentTimeMillis()
 @Test fun clearRemovesOnlyObservedRowsAndKeepsNewOfflineCopies(){
  val a=ClipboardHistoryState()
  a.add("已同步",false,0,now)
  val b=a.copy()
  a.delete(a.rows.single().id)
  b.merge(a,now)
  assertTrue(b.rows.isEmpty())
  a.add("old",false,0,now)
  b.merge(a,now)
  val stale=b.copy()
  a.clear(0)
  b.add("offline",false,1,now+1)
  b.merge(a,now+1)
  a.merge(b,now+1)
  a.merge(stale,now+1)
  assertEquals("offline",a.rows.single().text)
  assertEquals("offline",b.rows.single().text)
  a.clear(0)
  b.merge(a,now+2)
  assertTrue(b.rows.isEmpty())
 }
 @Test fun independentOfflinePolicies(){
  val a=ClipboardHistoryState()
  val b=a.copy()
  a.configure(false,null,0)
  b.configure(null,true,1)
  val before=a.copy()
  a.merge(b,now)
  b.merge(before,now)
  assertFalse(a.recording)
  assertFalse(a.sensitive)
  assertTrue(b.recording)
  assertTrue(b.sensitive)
  a.add("paused",false,0,now)
  assertTrue(a.rows.isEmpty())
 }
 @Test fun previewKeepsPairsAndHidesProtectedKinds(){
  val row=ClipboardHistoryRow("test","甲".repeat(239)+"🪴",longArrayOf(1,0),now,0,false)
  assertEquals("甲".repeat(239),row.preview()["text"])
  val link=row.copy(text="https://example.org")
  assertEquals("link",link.preview()["type"])
  val masked=link.merged(longArrayOf(1,1),true)
  assertEquals("",masked.preview()["text"])
  assertEquals("text",masked.preview()["type"])
  assertFalse(masked.matches("example","all"))
 }
 @Test fun smartFiltersCheckAllRows(){
  for(color in listOf("#abc","#803388aa","rgba(50, 90, 255, .5)"))
    assertEquals("color",ClipboardHistoryState.type(color))
  assertEquals("text",ClipboardHistoryState.type("rgb(0, 42, 371)"))
  for(path in listOf("C:\\Reports\\合同.docx","\\\\server\\reports\\plan.pdf","/storage/emulated/0/sample.txt"))
    assertEquals("path",ClipboardHistoryState.type(path))
  assertEquals("code",ClipboardHistoryState.type("git status"))
 }
 @Test fun protectedHistoryRequiresOptIn(){
  val fresh=ClipboardHistoryState()
  fresh.add("not recorded",true,0,now)
  assertFalse(fresh.sensitive)
  assertTrue(fresh.rows.isEmpty())
  val legacy=ClipboardHistoryState().also{it.sensitive=true}
  val old=legacy.copy()
  legacy.applyLocalConsent()
  legacy.merge(fresh,now)
  fresh.merge(old,now)
  assertFalse(legacy.sensitive)
  assertFalse(fresh.sensitive)
  legacy.configure(null,true,0)
  fresh.merge(legacy,now)
  assertFalse(ClipboardHistoryState.read(fresh.json()).sensitive)
  fresh.configure(null,true,0)
  fresh.add("explicit",true,0,now)
  assertTrue(fresh.rows.single().secret)
  assertEquals("",fresh.rows.single().preview()["text"])
  assertFalse(fresh.rows.single().matches("exp","all"))
  assertTrue(fresh.rows.single().matches("","all"))
  fresh.add("ordinary",false,0,now+1)
  val projection=fresh.forSync()
  assertFalse(projection.json().toString().contains("explicit"))
  assertFalse(projection.sensitive)
  assertEquals("ordinary",projection.rows.single().text)
  projection.clear(1)
  fresh.merge(projection,now+1)
  assertEquals("explicit",fresh.rows.single().text)
  assertTrue(fresh.sensitive)
  val fromDesktop=fresh.copy()
  fromDesktop.configure(null,true,1)
  fromDesktop.applyLocalConsent()
  assertFalse(fromDesktop.sensitive)
  assertEquals("explicit",fromDesktop.rows.single().text)
 }
 @Test fun dedupTypesAndLimits(){val a=ClipboardHistoryState();a.configure(null,true,0);a.add("same",false,0,now);a.add("same",true,0,now+1);assertEquals(1,a.rows.size);assertTrue(a.rows.single().secret);assertEquals("link",ClipboardHistoryState.type("https://example.com"));assertEquals("code",ClipboardHistoryState.type("const a = 1;"));assertEquals("text",ClipboardHistoryState.type("普通文本"));for(i in 0..1009)a.add("line $i",false,0,now+i);assertEquals(1000,a.rows.size);assertFalse(a.rows.any{it.text=="line 0"});val cap=ClipboardHistoryState();for(i in 0..189)cap.add("汉".repeat(16000)+i,false,0,now+i);assertTrue(cap.rows.size<190);cap.validate();val stale=cap.copy();cap.prune(now+ClipboardHistoryState.AGE+1000);stale.merge(cap,now+ClipboardHistoryState.AGE+1000);assertTrue(stale.rows.isEmpty())}
 @Test fun convergence(){val random=java.util.Random(42);val a=ClipboardHistoryState();val b=ClipboardHistoryState();for(round in 0..249){val actor=random.nextInt(2);val target=if(actor==0)a else b;when(random.nextInt(5)){0->target.clear(actor);1->target.rows.firstOrNull()?.let{target.delete(it.id)};else->target.add("random ${random.nextInt(12)}",false,actor,now+round)};if(round%7==0){val first=a.copy();a.merge(b,now);b.merge(first,now);assertEquals(a.json().toString(),b.json().toString())}}}
 @Test fun windowsInterop(){val root=generateSequence(File(System.getProperty("user.dir")!!)){it.parentFile}.first{File(it,"release-versions.json").exists()};val folder=File(root,"artifacts/qa/clipboard-history");val generated=File(folder,"windows.json");val source=if(generated.exists())generated else File(root,"tests/fixtures/clipboard-history-windows.json");folder.mkdirs();assertTrue("Windows-produced interop fixture is required",source.exists());val s=ClipboardHistoryState.read(JSONObject(source.readText()));s.validate();assertTrue(s.rows.any{it.text=="跨端互测 😀"});assertFalse(s.sensitive);s.add("Kotlin → Windows 😀",false,0,now+2);File(folder,"kotlin.json").writeText(s.json().toString())}
}
