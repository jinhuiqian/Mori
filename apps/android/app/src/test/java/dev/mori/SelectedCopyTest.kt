package dev.mori
import org.junit.Assert.*
import org.junit.Test
class SelectedCopyTest {
 @Test fun selectedTextIsBoundToItsOriginal(){assertEquals("中文 😀",selectedCopyText("前缀 中文 😀 后缀","中文 😀",true));assertEquals("whole",selectedCopyText("whole",null,false));for(value in listOf("","outside",null,17)){var rejected=false;try{selectedCopyText("original",value,true)}catch(_:BridgeFailure){rejected=true};assertTrue(rejected)}}
 @Test fun mergeUsesAllRowsInSelectionOrderOrFailsAsAUnit(){
  val now=System.currentTimeMillis()
  val state=ClipboardHistoryState()
  state.add("A".repeat(246),false,0,now)
  state.add("B",false,0,now+1)
  state.configure(null,true,0)
  state.add("protected",true,0,now+2)
  val (secret,b,a)=state.rows
  assertEquals("B\n"+"A".repeat(246),mergedHistoryText(state.rows,listOf(b.id,a.id),"\n"))
  for(ids in listOf(listOf(b.id,secret.id),listOf(a.id,"missing"),listOf(a.id,a.id),emptyList())){
   assertThrows(BridgeFailure::class.java){mergedHistoryText(state.rows,ids," ")}
  }
 }
}
