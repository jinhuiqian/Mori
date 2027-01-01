package dev.mori

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SyncNotificationPresentationTest {
 @Test fun standbyUsesDefaultTitleForCompatibility(){
  val state=SyncNotificationPresentation.build(
   connected=false,
   peerName="",
   clipboardEnabled=true,
   todoPending=0,
   locked=false,
  )
  assertFalse(state.online)
  assertEquals("设备同步已开启",state.title)
  assertEquals("待命",state.badge)
  assertEquals("局域网待命 · 点击打开",state.subtitle)
  assertEquals("待办",state.todoActionLabel)
 }

 @Test fun connectedShowsPeerNameAndPendingTodoCount(){
  val state=SyncNotificationPresentation.build(
   connected=true,
   peerName="QJH-PC",
   clipboardEnabled=true,
   todoPending=3,
   locked=false,
  )
  assertTrue(state.online)
  assertEquals("已连 QJH-PC",state.title)
  assertEquals("在线",state.badge)
  assertEquals("剪贴板互通 · 今日待办 3 项",state.subtitle)
  assertEquals("待办 · 3",state.todoActionLabel)
 }

 @Test fun lockscreenRedactsPrivateTodoCounts(){
  val state=SyncNotificationPresentation.build(
   connected=true,
   peerName="QJH-PC",
   clipboardEnabled=true,
   todoPending=4,
   locked=true,
  )
  assertTrue(state.online)
  assertEquals("锁屏保护中 · 后台同步就绪",state.subtitle)
  assertEquals("待办",state.todoActionLabel)
 }
}
