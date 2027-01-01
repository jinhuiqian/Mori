package dev.mori

import org.json.JSONObject

data class UpdateManifest(
    val packageName: String, val versionCode: Long, val versionName: String,
    val sha256: String, val sizeBytes: Long, val signerSha256: String? = null
) {
    // An older PC may omit the hint. Android checks the actual APK regardless.
    fun matchesSigner(installed: Set<String>) =
        signerSha256 == null || (installed.size == 1 && installed.contains(signerSha256))

    companion object {
        private val fingerprint = Regex("[0-9A-Fa-f]{64}")

        fun parse(j: JSONObject): UpdateManifest {
            val raw = j.opt("signerSha256")
            if ((raw != null && (raw !is String || !fingerprint.matches(raw))) || !MoriUpdates.valid(j)) {
                throw BridgeFailure("UPDATE_MANIFEST", "更新信息无效，已拒绝下载。")
            }
            return UpdateManifest(j.getString("packageName"), j.getLong("versionCode"),
                j.getString("versionName"), j.getString("sha256").uppercase(),
                j.getLong("sizeBytes"), (raw as? String)?.uppercase())
        }
    }
}
