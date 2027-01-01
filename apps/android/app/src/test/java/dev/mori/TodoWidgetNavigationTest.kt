package dev.mori

import org.junit.Assert.*
import org.junit.Test

class TodoWidgetNavigationTest {
 private val expected=TodoWidgetNavigation.Scope("computer","2026-10-27",7)
 private fun readiness(peer:String="computer",day:String="2026-10-27",generation:Long=7,restored:Boolean=true,foreground:Boolean=true,locked:Boolean=false,selected:String="computer",devices:Set<String> = setOf("computer"))=
  TodoWidgetNavigation.readiness(expected,peer,day,generation,restored,foreground,locked,selected,devices)
 @Test fun privateFirstSnapshotDefersWholeEventUntilReadyAtOriginalSequence(){
  val sequence=12L
  fun event(ready:TodoWidgetNavigation.Readiness)=if(ready==TodoWidgetNavigation.Readiness.READY)mapOf("sequence" to sequence,"todoTarget" to "task")else null
  assertNull(event(readiness(foreground=false)))
  assertNull(event(readiness(locked=true)))
  assertEquals(mapOf("sequence" to 12L,"todoTarget" to "task"),event(readiness()))
 }
 @Test fun emptySelectedPeerAndDeviceListWaitForRestore(){
  assertEquals(TodoWidgetNavigation.Readiness.WAIT,readiness(restored=false,selected="",devices=emptySet()))
  assertEquals(TodoWidgetNavigation.Readiness.WAIT,readiness(selected="",devices=emptySet()))
  assertEquals(TodoWidgetNavigation.Readiness.WAIT,readiness(devices=emptySet()))
  assertEquals(TodoWidgetNavigation.Readiness.READY,readiness())
 }
 @Test fun restoredPeerCannotPublishUntilAsyncRestoreFinishes(){assertEquals(TodoWidgetNavigation.Readiness.WAIT,readiness(restored=false));assertEquals(TodoWidgetNavigation.Readiness.READY,readiness())}
 @Test fun mismatchedPresentationPeerWaitsWithoutRetargeting(){assertEquals(TodoWidgetNavigation.Readiness.WAIT,readiness(selected="other"));assertEquals(TodoWidgetNavigation.Readiness.READY,readiness())}
 @Test fun realPeerGenerationOrDayChangesInvalidateEvenWhilePrivate(){
  assertEquals(TodoWidgetNavigation.Readiness.STALE,readiness(peer="other",foreground=false,restored=false))
  assertEquals(TodoWidgetNavigation.Readiness.STALE,readiness(generation=8,locked=true))
  assertEquals(TodoWidgetNavigation.Readiness.STALE,readiness(day="2026-10-28",restored=false))
  assertEquals(TodoWidgetNavigation.Readiness.STALE,readiness(peer=""))
 }
 @Test fun samePeerNewIntentCannotStampOldTargetWithNewSequenceOrMarkNewRouteDelivered(){
  assertTrue(TodoWidgetNavigation.sameRequest(12,12,12,12))
  assertFalse(TodoWidgetNavigation.sameRequest(12,12,13,13))
  assertFalse(TodoWidgetNavigation.sameRequest(12,12,13,12))
  assertFalse(TodoWidgetNavigation.sameRequest(13,12,13,13))
  assertFalse(TodoWidgetNavigation.sameRequest(13,12,13,12))
  assertFalse(TodoWidgetNavigation.sameRequest(12,null,13,13))
  assertFalse(TodoWidgetNavigation.sameRequest(12,12,12,null))
  assertTrue(TodoWidgetNavigation.sameRequest(13,13,13,13))
  assertTrue(TodoWidgetNavigation.sameRequest(12,null,12,null))
 }
}
