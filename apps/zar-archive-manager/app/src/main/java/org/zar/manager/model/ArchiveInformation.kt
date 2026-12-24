package org.zar.manager.model

import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveJson.nullableDouble
import org.zar.manager.model.ArchiveJson.nullableLong
import org.zar.manager.model.ArchiveJson.nullableString

data class ArchiveInformation(
    val archiveName: String,
    val commits: List<InformationCommit>,
    val metadata: JSONObject,
) {
    val storedSize: Long get() = commits.sumOf { it.size }
    val uncompressedSize: Long?
        get() = if (commits.any { it.locked || it.uncompressedSize == null }) {
            null
        } else {
            commits.sumOf { it.uncompressedSize ?: 0L }
        }
    val referenceCount: Int?
        get() = if (commits.any { it.locked || it.references == null }) {
            null
        } else {
            commits.sumOf { it.references?.size ?: 0 }
        }
}

data class InformationCommit(
    val id: String,
    val name: String?,
    val description: String?,
    val size: Long,
    val headerSize: Long,
    val dataSize: Long,
    val createdUnixMillis: Long?,
    val user: String?,
    val uncompressedSize: Long?,
    val ratioPercent: Double?,
    val headerEncrypted: Boolean,
    val dataEncrypted: Boolean,
    val encryptionAlgorithm: String?,
    val headerCompression: InformationHeaderCompression?,
    val references: List<InformationReference>?,
    val headerChanges: JSONObject?,
    val details: JSONObject?,
    val blocks: List<InformationBlock>,
) {
    val locked: Boolean get() = headerEncrypted && headerChanges == null
    val encryptionLabel: String
        get() {
            val scope = when {
                headerEncrypted && dataEncrypted -> "header and data"
                headerEncrypted -> "header"
                dataEncrypted -> "data"
                else -> "none"
            }
            val algorithm = when (encryptionAlgorithm) {
                "aes-256-gcm" -> "AES-256-GCM"
                "chacha20-poly1305" -> "ChaCha20-Poly1305"
                else -> encryptionAlgorithm
            }
            return if (algorithm == null) scope else "$scope ($algorithm)"
        }
}

data class InformationHeaderCompression(
    val compressedSize: Long,
    val uncompressedSize: Long?,
    val ratioPercent: Double?,
)

data class InformationReference(
    val referencingCommit: String,
    val sourceCommit: String,
    val path: String,
)

data class InformationBlock(
    val index: Long,
    val compressedSize: Long,
    val ratioPercent: Double?,
    val fileCount: Long?,
    val fileGroups: List<String>?,
)

object ArchiveInformationParser {
    fun parse(payload: String): ArchiveInformation {
        val root = JSONObject(payload)
        val commits = root.getJSONArray("commits")
        return ArchiveInformation(
            archiveName = root.optString("archive", "Archive").ifBlank { "Archive" },
            commits = (0 until commits.length()).map { commits.getJSONObject(it).parseCommit() },
            metadata = root.optJSONObject("metadata") ?: JSONObject(),
        )
    }

    private fun JSONObject.parseCommit(): InformationCommit {
        val details = optJSONObject("details")
        val headerChanges = optJSONObject("header_changes") ?: details?.optJSONObject("header_changes")
        return InformationCommit(
            id = getString("id"),
            name = nullableString("name"),
            description = nullableString("description"),
            size = optLong("size"),
            headerSize = optLong("header_size"),
            dataSize = optLong("data_size"),
            createdUnixMillis = nullableLong("created_unix_millis"),
            user = nullableString("user"),
            uncompressedSize = nullableLong("uncompressed_size"),
            ratioPercent = nullableDouble("ratio_percent"),
            headerEncrypted = optBoolean("header_encrypted"),
            dataEncrypted = optBoolean("data_encrypted"),
            encryptionAlgorithm = nullableString("encryption_algorithm"),
            headerCompression = optJSONObject("header_compression")?.let { header ->
                InformationHeaderCompression(
                    compressedSize = header.optLong("compressed_size"),
                    uncompressedSize = header.nullableLong("uncompressed_size"),
                    ratioPercent = header.nullableDouble("ratio_percent"),
                )
            },
            references = optJSONArray("cross_commit_references")?.let { references ->
                (0 until references.length()).map { index ->
                    val reference = references.getJSONObject(index)
                    InformationReference(
                        referencingCommit = reference.getString("referencing_commit"),
                        sourceCommit = reference.getString("source_commit"),
                        path = reference.getString("path"),
                    )
                }
            },
            headerChanges = headerChanges,
            details = details,
            blocks = optJSONArray("blocks")?.let { blocks ->
                (0 until blocks.length()).map { index ->
                    val block = blocks.getJSONObject(index)
                    InformationBlock(
                        index = block.optLong("index"),
                        compressedSize = block.optLong("compressed_size"),
                        ratioPercent = block.nullableDouble("ratio_percent"),
                        fileCount = block.nullableLong("file_count"),
                        fileGroups = block.optJSONArray("file_groups")?.let { groups ->
                            (0 until groups.length()).map { groups.getString(it) }
                        },
                    )
                }
            } ?: emptyList(),
        )
    }
}
