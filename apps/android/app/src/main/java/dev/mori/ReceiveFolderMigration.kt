package dev.mori

import android.content.Context
import android.os.Environment

/** Keeps the Mori download destination stable across receipts and resumable jobs. */
internal object ReceiveFolderMigration {
 const val folderName = "Mori"
 val destination = "${Environment.DIRECTORY_DOWNLOADS}/$folderName"
 data class Result(val names: Map<String, String>, val failures: Int)

 fun migrate(c: Context, knownUris: Collection<String>): Result = Result(emptyMap(), 0)
}
