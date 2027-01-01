package dev.mori
import kotlinx.coroutines.*
import org.json.JSONObject
import org.junit.Test
import org.junit.Assert.*
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.CopyOnWriteArrayList
class LibraryWorkQueueTest {
 @Test(timeout=8000) fun cancelledCellsFreeCapacityAndAnOpenedPhotoGoesFirst(){
  val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
  val busy=CountDownLatch(2)
  val first=CountDownLatch(1)
  val second=CountDownLatch(1)
  val done=CountDownLatch(8)
  val results=CopyOnWriteArrayList<Int>()
  val q=LibraryWorkQueue(scope,{req,ct->
   val i=req.getString("id").toInt(16)
   if(i in 1..2){
    val latch=if(i==1)first else second
    ct.onCancel{latch.countDown()}
    busy.countDown()
    latch.await()
    throw CancellationException("cancel only this thumbnail")
   }
   req
  },{results.add(it.getString("id").toInt(16));done.countDown()})
  try{
   assertTrue(q.submit(request(1)))
   assertTrue(q.submit(request(2)))
   assertTrue(busy.await(2,TimeUnit.SECONDS))
   for(i in 3..10)assertTrue(q.submit(request(i)))
   q.cancel(request(5).getString("id"))
   assertTrue(q.submit(request(11).put("op","preview")))
   assertFalse(q.submit(request(11)))
   q.cancel(request(1).getString("id"))
   assertTrue(done.await(2,TimeUnit.SECONDS))
   assertEquals(listOf(11,3,4,6,7,8,9,10),results.toList())
  }finally{
   q.close()
   first.countDown()
   second.countDown()
   scope.cancel()
  }
 }

 private fun request(id:Int)=JSONObject().put("id","%032x".format(id)).put("op","thumbnail")
 @Test(timeout=8000) fun blockedImageWorkDoesNotBlockSubmissionAndIsBounded(){val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);val started=CountDownLatch(2);val release=CountDownLatch(1);val delivered=CopyOnWriteArrayList<String>();val queue=LibraryWorkQueue(scope,{req,ct->ct.onCancel{release.countDown()};started.countDown();release.await();JSONObject().put("id",req.getString("id"))},{delivered.add(it.getString("id"))})
  try{assertTrue(queue.submit(request(1)));assertTrue(queue.submit(request(2)));assertTrue(started.await(2,TimeUnit.SECONDS));for(id in 3..10)assertTrue(queue.submit(request(id)));assertFalse(queue.submit(request(11)));queue.close();assertFalse(queue.submit(request(12)));Thread.sleep(100);assertTrue(delivered.isEmpty())}finally{release.countDown();queue.close();scope.cancel()}}
 @Test(timeout=8000) fun cancellingOneRequestLeavesOtherWorkUsable(){val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);val entered=CountDownLatch(1);val stopped=CountDownLatch(1);val done=CountDownLatch(1);val delivered=CopyOnWriteArrayList<String>();val queue=LibraryWorkQueue(scope,{req,ct->if(req.getString("id")==request(1).getString("id")){ct.onCancel{stopped.countDown()};entered.countDown();stopped.await()};JSONObject().put("id",req.getString("id"))},{delivered.add(it.getString("id"));done.countDown()})
  try{queue.submit(request(1));assertTrue(entered.await(2,TimeUnit.SECONDS));queue.cancel(request(1).getString("id"));assertTrue(stopped.await(2,TimeUnit.SECONDS));assertTrue(queue.submit(request(2)));assertTrue(done.await(2,TimeUnit.SECONDS));assertEquals(listOf(request(2).getString("id")),delivered.toList())}finally{queue.close();scope.cancel()}}
}
