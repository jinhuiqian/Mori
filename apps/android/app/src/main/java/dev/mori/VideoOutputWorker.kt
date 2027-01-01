package dev.mori

/** Owns codec output and its final release. stop succeeds only after cleanup has finished. */
internal class VideoOutputWorker(
 private val prepare: () -> Unit = {},
 private val cleanup: () -> Unit = {},
 private val read: () -> Boolean
) {
 @Volatile private var enabled = true
 @Volatile var failure: Exception? = null; private set
 private val thread = Thread({
  try { prepare(); while(enabled && read()) {} }
  catch(e: Exception) { if(enabled) failure=e }
  finally { enabled=false; try { cleanup() } catch(e: Exception) { if(failure==null)failure=e } }
 }, "Mori.CodecOutput").apply { isDaemon=true }
 val isAlive get()=thread.isAlive
 fun start():VideoOutputWorker { thread.start(); return this }
 fun stop(timeoutMs:Long=2000):Boolean {
  enabled=false
  if(thread.state!=Thread.State.NEW)thread.join(timeoutMs)
  return !thread.isAlive
 }
}
