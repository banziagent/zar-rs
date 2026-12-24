package org.zar.manager.core

import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveJson
import java.io.IOException

fun ArchiveViewModel.diffCommits(start: String, end: String) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    if (archive.commits.none { it.id == start } || archive.commits.none { it.id == end }) {
        error("Choose two valid commit IDs."); return
    }
    runOperation("Compare commits") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("start", start)
            .put("end", end)
            .apply { passwords.applyTo(this) }
        val response = runner.execute("diff_archive", request, cancelled, callbacksSupported = false)
        runner.event(ArchiveEvent.Kind.RESULT, ArchiveJson.formatted(response))
    }
}

fun ArchiveViewModel.grepArchive(
    fileFilter: String,
    pattern: String,
    before: Int,
    after: Int,
    commit: String = "",
) {
    if (fileFilter.isBlank() || pattern.isBlank() || before < 0 || after < 0) {
        val message = "Enter a file filter and search pattern with non-negative context lines."
        error(message)
        runner.event(ArchiveEvent.Kind.ERROR, message)
        return
    }
    val archive = try { requireArchive() } catch (exception: IOException) {
        val message = exception.message ?: "The archive could not be opened."
        error(message)
        runner.event(ArchiveEvent.Kind.ERROR, message)
        return
    }
    runOperation("Find in archive") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("file_filter", fileFilter)
            .put("pattern", pattern)
            .put("before", before)
            .put("after", after)
            .apply {
                passwords.applyTo(this)
                if (commit.isNotBlank()) put("to", commit)
            }
        val response = runner.execute("grep_archive", request, cancelled, callbacksSupported = true)
        val payload = JSONObject()
            .put("archive", archive.displayName)
            .put("fileFilter", fileFilter)
            .put("pattern", pattern)
            .put("before", before)
            .put("after", after)
            .put("commit", commit)
            .put("files", JSONArray(response))
        runner.event(ArchiveEvent.Kind.FIND_RESULTS, payload.toString())
    }
}

fun ArchiveViewModel.archiveInformation() {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Archive information") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("verbose", true)
            .put("include_blocks", true)
            .apply { passwords.applyTo(this) }
        val response = runner.execute("info_archive", request, cancelled, callbacksSupported = false)
        val metadata = try {
            val metadataRequest = JSONObject().put("archive", archive.file.absolutePath)
            val metadataResponse = runner.execute(
                "read_custom_metadata", metadataRequest, cancelled, callbacksSupported = false,
            )
            if (metadataResponse.trim() == "null") JSONObject() else JSONObject(metadataResponse)
        } catch (_: Exception) {
            SafIo.checkNotCancelled(cancelled)
            JSONObject()
        }
        val payload = JSONObject()
            .put("archive", archive.displayName)
            .put("commits", JSONArray(response))
            .put("metadata", metadata)
        runner.event(ArchiveEvent.Kind.INFORMATION, payload.toString())
    }
}
