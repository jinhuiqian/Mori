package dev.mori
import org.junit.Test
import org.junit.Assert.*
import java.io.Closeable
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.*
class ReconnectTest {
 @Test fun concurrentLookupsShareWorkButCannotSurviveANetworkChange() {
  val requests=PeerLookups()
  val pair=PairConfig("192.168.8.9",32641,"a".repeat(64),"b".repeat(64))
  val route=pair.copy(host="192.168.8.10")
  val began=CountDownLatch(1)
  val finish=CountDownLatch(1)
  val old=java.util.concurrent.FutureTask{
   runCatching {requests.find(pair){
    began.countDown()
    check(finish.await(3,TimeUnit.SECONDS))
    listOf(pair)
   }}.exceptionOrNull()
  }
  Thread(old).start()
  try{
   assertTrue(began.await(3,TimeUnit.SECONDS))
   requests.invalidate()
   assertEquals(listOf(route),requests.find(pair){listOf(route,route.copy(token="d".repeat(64)))})
  }finally{finish.countDown()}
  assertTrue(old.get(3,TimeUnit.SECONDS) is java.io.IOException)
  assertTrue(requests.find(pair){emptyList()}.isEmpty())
 }
 @Test fun discoveryCoalescesOnlyWhileRunning() {
  val lookups=PeerLookups()
  val pair=PairConfig("192.168.4.1",32641,"a".repeat(64),"b".repeat(64))
  val count=java.util.concurrent.atomic.AtomicInteger()
  val entered=CountDownLatch(1)
  val release=CountDownLatch(1)
  val work={
   lookups.find(pair){
    count.incrementAndGet()
    entered.countDown()
    check(release.await(4,TimeUnit.SECONDS))
    listOf(pair)
   }
  }
  val first=java.util.concurrent.FutureTask{work()}
  val second=java.util.concurrent.FutureTask{work()}
  Thread(first).start()
  assertTrue(entered.await(3,TimeUnit.SECONDS))
  val waiter=Thread(second)
  waiter.start()
  val until=System.nanoTime()+TimeUnit.SECONDS.toNanos(2)
  while(waiter.state!=Thread.State.TIMED_WAITING&&System.nanoTime()<until) Thread.sleep(2)
  release.countDown()
  assertEquals(first.get(),second.get())
  assertEquals(1,count.get())
  assertEquals(listOf(pair),work())
  assertEquals(2,count.get())
 }
 @Test fun retryIsBoundedAndResetsAfterAuthenticatedReply(){val p=ReconnectBackoff();assertEquals(listOf(1000L,2000L,4000L,8000L,15000L,15000L),(1..6).map{p.take()});p.reset();assertEquals(1000L,p.take())}
 @Test fun lateConnectingSocketCannotEscapeCancellation(){val s=ReconnectSession();var closed=false;s.close();try{s.track(Closeable{closed=true});fail()}catch(_:CancellationException){};assertTrue(closed)}
 @Test fun cancellationClosesConnectingSocket(){val s=ReconnectSession();var closes=0;s.track(Closeable{closes++});s.close();s.close();assertEquals(1,closes)}
 @Test fun successfulAttemptCanReleaseThenRetry(){val s=ReconnectSession();var closes=0;s.track(Closeable{closes++});s.release();s.track(Closeable{closes++});s.close();assertEquals(2,closes)}
 @Test fun authenticationDuringFailedAttemptIsNotLost()=runBlocking{val stamp=ReconnectWake.snapshot();ReconnectWake.signal();withTimeout(100){ReconnectWake.await(stamp,15000)}}
 @Test fun cancelledWaitDoesNotReviveSession()=runBlocking{val gate=CompletableDeferred<Unit>();var ran=false;val job=launch{gate.complete(Unit);ReconnectWake.await(ReconnectWake.snapshot(),15000);ran=true};gate.await();job.cancelAndJoin();ReconnectWake.signal();assertFalse(ran)}
 @Test fun lateOldCloseDoesNotCloseNewSession(){val old=ReconnectSession();val fresh=ReconnectSession();var closed=false;fresh.track(Closeable{closed=true});old.close();assertFalse(closed);fresh.close()}
}
