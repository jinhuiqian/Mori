package dev.mori

import java.text.BreakIterator
import java.util.Locale

private val windowsInvalid = Regex("""[<>:"/\\|?*\p{Cc}\p{Cf}]""")
private val windowsDevice = Regex(
    """^(?:CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|COM[0-9¹²³]|LPT[0-9¹²³]) *(?:\.|$)""",
    RegexOption.IGNORE_CASE,
)

/** Apply only to the transfer copy. Keep the provider's URI and source untouched. */
internal fun transferCopyName(displayName: String): String {
    var name = displayName.replace(windowsInvalid, "_").trimEnd(' ', '.')
    if (name.isBlank()) return "附件.bin"
    if (windowsDevice.containsMatchIn(name) || name.startsWith(".mori-", true)) {
        name = "_$name"
    }

    // The wire name uses UTF-16 units, while the private Android copy has
    // a byte limit. Preserve the suffix and revision with either constraint.
    if (name.length <= 180 && name.toByteArray().size <= 255) return name
    var dot = name.lastIndexOf('.')
    if (dot > 4 && name.regionMatches(dot - 4, ".tar", 0, 4, ignoreCase = true)) dot -= 4
    val extension = if (dot > 0 && name.length - dot <= 24) name.substring(dot) else ""
    val stem = name.dropLast(extension.length)
    val iterator = BreakIterator.getCharacterInstance(Locale.ROOT).apply { setText(stem) }
    var tail = iterator.last()
    val availableBytes = 255 - extension.toByteArray().size - 3
    for (i in 1..12) {
        val start = iterator.previous()
        if (start <= 0 || stem.length - start > (179 - extension.length) / 3 ||
            stem.substring(start).toByteArray().size > availableBytes / 3) break
        tail = start
    }
    val suffix = "…" + stem.substring(tail) + extension
    var bytes = suffix.toByteArray().size
    var head = iterator.first()
    while (head < tail) {
        val end = iterator.next()
        if (end == BreakIterator.DONE || end > tail || end + suffix.length > 180) break
        bytes += stem.substring(head, end).toByteArray().size
        if (bytes > 255) break
        head = end
    }
    return stem.substring(0, head) + suffix
}
