package org.zar.manager.core

import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveJson
import org.zar.manager.model.ArchiveLogic
import java.io.IOException

fun ArchiveViewModel.readMetadata() {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Read metadata") { cancelled ->
        val request = JSONObject().put("archive", archive.file.absolutePath)
        val response = runner.execute("read_custom_metadata", request, cancelled, callbacksSupported = false)
        runner.event(ArchiveEvent.Kind.RESULT, ArchiveJson.formatted(response))
    }
}

fun ArchiveViewModel.editMetadata() {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Read metadata for editing") { cancelled ->
        val request = JSONObject().put("archive", archive.file.absolutePath)
        val response = runner.execute("read_custom_metadata", request, cancelled, callbacksSupported = false)
        runner.event(ArchiveEvent.Kind.METADATA, response)
    }
}

fun ArchiveViewModel.updateMetadata(set: JSONObject, remove: List<String>) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Update metadata") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("set", set)
            .put("remove", JSONArray(remove))
        runner.execute("update_custom_metadata", request, cancelled, callbacksSupported = false)
        reloadAfterMutation("Metadata updated. Save the archive to persist this commit.", archive.selectedCommit, cancelled)
    }
}

fun ArchiveViewModel.updateCommitDetails(commit: String, name: String?, description: String?) {
    if (name == null && description == null) {
        status("No commit-detail changes were supplied.")
        return
    }
    if (name != null) ArchiveLogic.validateCommitName(name)?.let { error(it); return }
    if (description != null) ArchiveLogic.validateDescription(description)?.let { error(it); return }
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Update commit details") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("commit", commit)
            .apply {
                passwords.applyTo(this)
                if (name != null) put("name", if (name.isEmpty()) JSONObject.NULL else name)
                if (description != null) {
                    put("description", if (description.isEmpty()) JSONObject.NULL else description)
                }
            }
        runner.execute("update_commit_details", request, cancelled, callbacksSupported = false)
        reloadAfterMutation("Commit details updated.", commit, cancelled)
    }
}

fun ArchiveViewModel.crossCommitReferences() {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Cross-commit references") { cancelled ->
        val request = JSONObject().put("archive", archive.file.absolutePath).apply { passwords.applyTo(this) }
        val response = runner.execute("cross_commit_references", request, cancelled, callbacksSupported = false)
        runner.event(ArchiveEvent.Kind.RESULT, ArchiveJson.formatted(response))
    }
}
