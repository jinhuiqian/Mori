package dev.mori

/** Keep only attempt identities for the lifetime of the active sender.
 * A late camera shot or retry must not be swept up by an earlier cancel. */
internal class SendMembers(private val peer:String) {
    private data class Attempt(val wire:String,val queuedAt:Long?)
    private val admitted=mutableMapOf<String,Attempt>()
    @Synchronized fun include(job:OutgoingJob){
        if(job.peer==peer)admitted[job.id]=Attempt(job.wire,job.updated.takeIf{job.phase=="queued"})
    }
    @Synchronized fun finished(job:OutgoingJob){
        if(admitted[job.id]?.wire==job.wire)admitted.remove(job.id)
    }
    @Synchronized fun owns(job:OutgoingJob):Boolean{
        val attempt=admitted[job.id]?:return false
        if(job.peer!=peer||attempt.wire!=job.wire)return false
        // A retry may reuse a resume wire. A newly queued revision has
        // not yet been admitted by this sender.
        return when(job.phase){
            "queued" -> attempt.queuedAt==job.updated
            "sending","paused" -> true
            else -> false
        }
    }
}

/** The JVM holds transfer IDs and retry history. Rust selects the next
 * eligible job from its size, age and deadline after each send or wakeup. */
internal class BatchSendSchedule {
    private data class Retry(val attempts: Int, val after: Long, val link: Boolean,val step:SendingStep)
    private var route = 0L
    private var giveFilesTurn = false

    @Synchronized fun ticket() = route
    @Synchronized fun begin(){route++;giveFilesTurn=false;retries.clear();networkAfter=0L;offlineUntil=0L;networkStep=SendingStep.Disconnected}
    private val retries = mutableMapOf<String, Retry>()
    private var networkAfter = 0L
    private var offlineUntil=0L
    private var networkStep=SendingStep.Disconnected
    private var buffer = LongArray(3 * 16)

    private fun freshPhoto(job:OutgoingJob) =
        job.camera && job.phase == "queued" && job.id !in retries

    // Only the ordering key changes. The native selector still enforces
    // network and per-file deadlines. Fresh shots keep shutter order, with
    // a turn for ordinary files between shots; never interrupt an upload.
    private fun orderKey(job:OutgoingJob):Long = when {
        !freshPhoto(job) -> job.size
        giveFilesTurn -> Long.MAX_VALUE
        else -> 0L
    }

    private fun choose(jobs: List<OutgoingJob>, now: Long): Long {
        val needed = Math.multiplyExact(jobs.size, 3)
        val rows = if (needed <= buffer.size) buffer else LongArray(needed).also {
            // Do not keep a single unusually large queue alive after a burst.
            if (jobs.size <= 128) buffer = it
        }
        var pos = 0
        for (job in jobs) {
            rows[pos++] = orderKey(job)
            rows[pos++] = job.updated
            rows[pos++] = retries[job.id]?.after ?: 0L
        }
        return MoriTransfer.select(rows, jobs.size, maxOf(networkAfter,offlineUntil), now).also { check(it >= 0) }
    }

    @Synchronized
    fun next(jobs: List<OutgoingJob>, now: Long): OutgoingJob? {
        if (jobs.isEmpty()) return null
        val result = choose(jobs, now).toInt()
        val index = (result and Int.MAX_VALUE) - 1
        if (index < 0) return null
        var best = jobs[index]
        if (result < 0) {
            // Ties retain the original UTF-16 ID ordering without passing
            // identifiers through JNI for every pending transfer.
            val bestKey=orderKey(best)
            for (job in jobs) {
                if (orderKey(job)==bestKey && job.updated == best.updated &&
                    (retries[job.id]?.after ?: 0L) <= now && job.id < best.id) best = job
            }
        }
        giveFilesTurn=freshPhoto(best)
        return best
    }

    @Synchronized fun waitingStep(jobs:List<OutgoingJob>,now:Long):SendingStep{
        if(offlineUntil>now)return SendingStep.Disconnected
        if(networkAfter>now)return networkStep
        return jobs.asSequence().mapNotNull{retries[it.id]}.minByOrNull{it.after}?.step?:SendingStep.Retry
    }
    @Synchronized fun failed(id:String,now:Long,network:Boolean,started:Long=route,code:String?=null) {
        val step=retryStep(code,network)
        val wakeOnLink=step==SendingStep.Disconnected||step==SendingStep.Inactive
        // The authenticated watch can recover before the previous socket's
        // final callback. Do not impose an old timeout on the new route.
        if (wakeOnLink && started != route) { retries.remove(id); return }
        val attempts = ((retries[id]?.attempts ?: 0) + 1).coerceAtMost(6)
        val after = now + MoriTransfer.backoff(attempts)
        retries[id] = Retry(attempts,after,wakeOnLink,step)
        if(network){networkAfter=after;networkStep=step}
    }

    @Synchronized fun done(id: String) { retries.remove(id) }
    @Synchronized fun retryNow(id: String) { retries.remove(id); networkAfter = 0L;offlineUntil=0L }
    @Synchronized fun peerReady(): Boolean {
        route++
        val waiting=offlineUntil!=0L || (networkAfter!=0L && networkStep!=SendingStep.ComputerBusy)
        offlineUntil=0L
        if(networkStep!=SendingStep.ComputerBusy)networkAfter=0L
        // Only transport failures are resolved by the computer returning.
        // A busy destination or an individual file error keeps its backoff.
        return retries.entries.removeAll { it.value.link } || waiting
    }
    @Synchronized fun networkChanged(available:Boolean=true,now:Long=0L) {
        route++
        // Stop probing a known-dead path. A new route or authenticated
        // watch wakes us immediately. Bound the wait if Android misses it.
        offlineUntil=if(available)0L else now+30_000L
        if(networkStep!=SendingStep.ComputerBusy)networkAfter=0L
        retries.entries.removeAll{it.value.link}
    }
    @Synchronized fun waitMillis(jobs: List<OutgoingJob>, now: Long): Long =
        if (jobs.isEmpty()) 60_000L else choose(jobs, now) ushr 32
}
