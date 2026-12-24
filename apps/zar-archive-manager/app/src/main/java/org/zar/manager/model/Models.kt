package org.zar.manager.model

import java.io.File

data class EntryDetails(
    val compressedSize: Long? = null,
    val compressionRatio: Double? = null,
    val owner: String? = null,
    val group: String? = null,
    val permissions: String? = null,
    val modifiedUnixMillis: Long? = null,
    val sourceCommit: String? = null,
)

data class ArchiveEntry(
    val path: String,
    val type: String,
    val size: Long,
    val details: EntryDetails? = null,
) {
    val name: String get() = path.substringAfterLast('/')
    val isDirectory: Boolean get() = type == "directory"
    val isFile: Boolean get() = type == "file"
}

data class DirectorySummary(val itemCount: Int, val size: Long)

data class CommitInfo(
    val id: String,
    val name: String?,
    val description: String?,
    val createdUnixMillis: Long?,
    val size: Long,
    val uncompressedSize: Long?,
    val headerEncrypted: Boolean,
    val dataEncrypted: Boolean,
    val encryptionAlgorithm: String?,
    val locked: Boolean,
    val referenceCount: Int?,
    val detailsText: String,
) {
    val title: String get() = name?.takeIf { it.isNotBlank() } ?: id
    val encryptionLabel: String
        get() = when {
            headerEncrypted && dataEncrypted -> "Header + data encrypted"
            headerEncrypted -> "Header encrypted"
            dataEncrypted -> "Data encrypted"
            else -> "Not encrypted"
        }
}

data class ArchiveSnapshot(
    val file: File,
    val sourceUri: String?,
    val displayName: String,
    val entries: List<ArchiveEntry>,
    val commits: List<CommitInfo>,
    val selectedCommit: String? = null,
    val dirty: Boolean = false,
)

data class RecentArchive(val uri: String, val displayName: String, val lastOpened: Long)

data class OperationProgress(
    val label: String = "",
    val message: String = "",
    val active: Boolean = false,
    val cancellable: Boolean = true,
    val progress: Long? = null,
    val total: Long? = null,
) {
    val percentage: Int?
        get() = if (progress != null && total != null && total > 0L) {
            (progress * 100L / total).coerceIn(0L, 100L).toInt()
        } else null
}

data class ArchiveUiState(
    val screen: Screen = Screen.HOME,
    val recents: List<RecentArchive> = emptyList(),
    val archive: ArchiveSnapshot? = null,
    val currentDirectory: String = "",
    val selectedPaths: Set<String> = emptySet(),
    val query: String = "",
    val settings: AppSettings = AppSettings(),
    val status: String = "Open a ZAR archive or create one from files or a folder.",
    val error: String? = null,
)

data class CreateOptions(
    val commitName: String = "",
    val commitDescription: String = "",
    val compressionLevel: Int = 6,
    val blockSize: Long = 0L,
    val saveMetadata: Boolean = true,
    val saveModificationTime: Boolean = true,
    val saveCreationTime: Boolean = false,
    val saveAccessTime: Boolean = false,
    val includeSpecialFiles: Boolean = false,
    val strict: Boolean = false,
    val includeFiles: String = "",
    val excludeFiles: String = "",
    val includeFolders: String = "",
    val excludeFolders: String = "",
    val encrypt: Boolean = false,
    val password: String = "",
    val passwordConfirmation: String = "",
    val aead: String = "aes-256-gcm",
    val encryptionScope: String = "header-and-data",
)

data class ExtractOptions(
    val commit: String = "",
    val dryRun: Boolean = false,
    val collision: String = "rename",
    val existing: String = "error",
    val restoreMetadata: Boolean = false,
    val validateOnRead: Boolean = true,
    val skipUnselectedValidation: Boolean = false,
    val stripTopLevel: Boolean = false,
    val includeFiles: String = "",
    val excludeFiles: String = "",
    val includeFolders: String = "",
    val excludeFolders: String = "",
)
