package dev.mori
import org.junit.Test
import org.junit.Assert.*
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class VideoOutputWorkerTest {
 @Test fun outputContinuesWhileCoordinatorIsWaiting(){
  val progress=CountDownLatch(8);val cleanup=AtomicInteger()
  val w=VideoOutputWorker(cleanup={cleanup.incrementAndGet()},read={progress.countDown();Thread.sleep(2);true}).start()
  try{assertTrue("independent output progresses while caller blocks",progress.await(2,TimeUnit.SECONDS))}finally{assertTrue(w.stop())}
  assertEquals(1,cleanup.get());assertFalse(w.isAlive)
 }
 @Test fun stopDoesNotAcknowledgeUntilReadAndCleanupHaveExited(){
  val entered=CountDownLatch(1);val release=CountDownLatch(1);val cleaned=AtomicInteger();val reads=AtomicInteger()
  val w=VideoOutputWorker(cleanup={cleaned.incrementAndGet()},read={reads.incrementAndGet();entered.countDown();release.await(2,TimeUnit.SECONDS);true}).start()
  try{assertTrue(entered.await(1,TimeUnit.SECONDS));assertFalse(w.stop(5));assertEquals(0,cleaned.get())}finally{release.countDown();assertTrue(w.stop())}
  assertEquals(1,reads.get());assertEquals(1,cleaned.get())
 }
 @Test fun outputFailureIsReportedAndReleasesExactlyOnce(){
  val exited=CountDownLatch(1);val count=AtomicInteger()
  val w=VideoOutputWorker(cleanup={count.incrementAndGet();exited.countDown()},read={throw IllegalStateException("codec test failure")}).start()
  assertTrue(exited.await(2,TimeUnit.SECONDS));assertTrue(w.stop());assertTrue(w.failure is IllegalStateException);assertEquals(1,count.get())
 }
 @Test fun stopWaitsForNativeCleanupBeforeNextGeneration(){
  val entered=CountDownLatch(1);val release=CountDownLatch(1)
  val w=VideoOutputWorker(cleanup={entered.countDown();release.await(2,TimeUnit.SECONDS)},read={false}).start()
  try{assertTrue(entered.await(1,TimeUnit.SECONDS));assertFalse(w.stop(5))}finally{release.countDown();assertTrue(w.stop())}
 }
}
