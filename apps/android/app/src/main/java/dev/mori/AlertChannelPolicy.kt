package dev.mori

/** Upgrade an app's old default channel, but retain explicit system choices. */
internal object AlertChannelPolicy {
    fun importance(previous:Int?, userSet:Boolean, high:Int=4):Int =
        if(previous!=null&&(previous==0||userSet))previous else high
}
