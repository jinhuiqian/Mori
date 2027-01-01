package dev.mori

/** One instance per watched peer. The selected peer can change between replies. */
internal class MoriPresence {
    companion object {
        const val ONLINE=1
        const val SAVE=2
        const val INACTIVE=4
        const val WAKE=8
        const val SELECT=16
        private const val CONSUMED_RETRY=32
        private fun ticket(value:String)=value.length==32 && value.all{it in '0'..'9'||it in 'a'..'f'}
    }
    private var lastRetry=""
    fun reply(owner:Boolean,expected:Long,current:Long,first:Boolean,active:Boolean,selected:Boolean,
              retry:String,request:String,previous:String?,newName:Boolean,newEndpoint:Boolean):Int{
        var flags=if(owner)1 else 0
        if(first)flags=flags or 2
        if(active)flags=flags or 4
        if(selected)flags=flags or 8
        if(ticket(retry)&&retry!=lastRetry)flags=flags or 16
        if(ticket(request)&&request!=previous)flags=flags or 32
        if(newName)flags=flags or 64
        if(newEndpoint)flags=flags or 128
        val actions=MoriLink.presence(flags,expected,current)
        if(actions and CONSUMED_RETRY!=0)lastRetry=retry
        return actions
    }
}
