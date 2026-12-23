package org.zar.manager.model

import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction

private const val MAX_RESULT_LINE_CHARS = 250

data class FindQuery(
    val archiveName: String,
    val fileFilter: String,
    val pattern: String,
    val before: Int,
    val after: Int,
    val commit: String,
)

data class FindLine(
    val lineNumber: Long,
    val text: String,
    val isMatch: Boolean,
)

data class FindFile(
    val path: String,
    val lines: List<FindLine>,
) {
    val matchCount: Int get() = lines.count { it.isMatch }
}

data class FindResults(
    val query: FindQuery,
    val files: List<FindFile>,
    val invalidUtf8: Boolean,
) {
    val matchCount: Int get() = files.sumOf { it.matchCount }
}

object FindResultsParser {
    fun parse(payload: String): FindResults {
        val root = JSONObject(payload)
        val query = FindQuery(
            archiveName = root.optString("archive", "Archive"),
            fileFilter = root.optString("fileFilter", "*"),
            pattern = root.optString("pattern", ""),
            before = root.optInt("before"),
            after = root.optInt("after"),
            commit = root.optString("commit", ""),
        )
        var invalidUtf8 = false
        val filesArray = root.getJSONArray("files")
        val files = (0 until filesArray.length()).map { fileIndex ->
            val file = filesArray.getJSONObject(fileIndex)
            val linesArray = file.getJSONArray("lines")
            val lines = (0 until linesArray.length()).map { lineIndex ->
                val line = linesArray.getJSONObject(lineIndex)
                val (text, invalid) = decodeLine(line.getJSONArray("bytes"))
                invalidUtf8 = invalidUtf8 || invalid
                FindLine(
                    lineNumber = line.getLong("line_number"),
                    text = text.truncateResultLine(),
                    isMatch = line.optBoolean("is_match"),
                )
            }
            FindFile(path = file.getString("path"), lines = lines)
        }
        return FindResults(query = query, files = files, invalidUtf8 = invalidUtf8)
    }

    private fun decodeLine(array: JSONArray): Pair<String, Boolean> {
        val bytes = ByteArray(array.length()) { array.getInt(it).toByte() }
        return try {
            val decoder = Charsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
            decoder.decode(ByteBuffer.wrap(bytes)).toString() to false
        } catch (_: CharacterCodingException) {
            String(bytes, Charsets.UTF_8) to true
        }
    }

    private fun String.truncateResultLine(): String {
        val count = codePointCount(0, length)
        if (count <= MAX_RESULT_LINE_CHARS) return this
        return substring(0, offsetByCodePoints(0, MAX_RESULT_LINE_CHARS - 1)) + "…"
    }
}
