package org.zar.manager.model

import org.json.JSONArray
import org.json.JSONObject

object ArchiveJson {
    fun entries(response: String): List<ArchiveEntry> {
        val array = JSONArray(response)
        return buildList(array.length()) {
            for (index in 0 until array.length()) {
                val item = array.getJSONObject(index)
                val details = item.optJSONObject("details")?.let { detail ->
                    val nested = detail.optJSONObject("details") ?: detail
                    EntryDetails(
                        compressedSize = nested.nullableLong("compressed_size"),
                        compressionRatio = nested.nullableDouble("compression_ratio"),
                        owner = nested.nullableString("owner"),
                        group = nested.nullableString("group"),
                        permissions = nested.nullableString("permissions"),
                        modifiedUnixMillis = nested.nullableLong("modified_unix_millis"),
                        sourceCommit = nested.nullableString("source_commit"),
                    )
                }
                add(
                    ArchiveEntry(
                        path = item.getString("path"),
                        type = item.getString("type"),
                        size = item.optLong("size", 0L),
                        details = details,
                    ),
                )
            }
        }
    }

    fun commits(response: String): List<CommitInfo> {
        val array = JSONArray(response)
        return buildList(array.length()) {
            for (index in 0 until array.length()) {
                val item = array.getJSONObject(index)
                val headerEncrypted = item.optBoolean("header_encrypted", false)
                val locked = headerEncrypted && item.isNull("header_changes")
                add(
                    CommitInfo(
                        id = item.getString("id"),
                        name = item.nullableString("name"),
                        description = item.nullableString("description"),
                        createdUnixMillis = item.nullableLong("created_unix_millis"),
                        size = item.optLong("size", 0L),
                        uncompressedSize = item.nullableLong("uncompressed_size"),
                        headerEncrypted = headerEncrypted,
                        dataEncrypted = item.optBoolean("data_encrypted", false),
                        encryptionAlgorithm = item.nullableString("encryption_algorithm"),
                        locked = locked,
                        referenceCount = item.nullableInt("cross_commit_reference_count"),
                        detailsText = item.toString(2),
                    ),
                )
            }
        }
    }

    fun formatted(response: String): String = try {
        when (val trimmed = response.trim()) {
            "null" -> "No additional information."
            else -> when (trimmed.firstOrNull()) {
                '{' -> JSONObject(trimmed).toString(2)
                '[' -> JSONArray(trimmed).toString(2)
                else -> trimmed
            }
        }
    } catch (_: Exception) {
        response
    }

    fun JSONObject.nullableString(key: String): String? =
        if (isNull(key) || !has(key)) null else optString(key).takeIf { it.isNotEmpty() }

    fun JSONObject.nullableLong(key: String): Long? =
        if (isNull(key) || !has(key)) null else optLong(key, Long.MIN_VALUE).takeIf { it != Long.MIN_VALUE }

    fun JSONObject.nullableDouble(key: String): Double? =
        if (isNull(key) || !has(key)) null else optDouble(key, Double.NaN).takeIf { !it.isNaN() }

    fun JSONObject.nullableInt(key: String): Int? =
        if (isNull(key) || !has(key)) null else optInt(key, Int.MIN_VALUE).takeIf { it != Int.MIN_VALUE }
}
