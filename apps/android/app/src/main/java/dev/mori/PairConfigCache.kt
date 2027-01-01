package dev.mori

/** Memoizes only the current encrypted preference record; never falls back on corrupt/new data. */
internal class PairConfigCache {
    private data class Entry(val record: String, val pair: PairConfig)
    @Volatile private var entry: Entry? = null
    internal var decryptions: Long = 0
        private set

    fun read(record: String, decrypt: (String) -> PairConfig): PairConfig {
        entry?.takeIf { it.record == record }?.let { return it.pair }
        return synchronized(this) {
            entry?.takeIf { it.record == record }?.pair ?: run {
                // Clear first: a failed decrypt must not revive the previous credentials.
                entry = null
                decryptions++
                decrypt(record).also { entry = Entry(record, it) }
            }
        }
    }

    @Synchronized fun clear() { entry = null }
}
