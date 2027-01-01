package dev.mori

import androidx.core.content.FileProvider

// Android registers provider instances by component class, not only authority.
// Distinct classes keep update APKs and owned originals on separate scoped roots.
class OriginalFileProvider : FileProvider()
class UpdateFileProvider : FileProvider()
