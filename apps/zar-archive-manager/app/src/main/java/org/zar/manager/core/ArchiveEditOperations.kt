package org.zar.manager.core

import android.content.Intent
import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveJson
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.ArchiveSnapshot
import org.zar.manager.model.CreateOptions
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean

internal fun ArchiveViewModel.requireArchive(): ArchiveSnapshot =
    snapshot().archive ?: throw IOException("No archive is open")

internal fun ArchiveViewModel.reloadAfterMutation(
    message: String,
    selectedCommit: String?,
    cancelled: AtomicBoolean,
) {
    val archive = requireArchive()
    val loaded = loadSnapshot(
        archive.file, archive.displayName, archive.sourceUri, dirty = true,
        selectedCommit = selectedCommit, cancelled = cancelled,
    )
    update { it.copy(archive = loaded, status = message, error = null) }
}

fun ArchiveViewModel.addToArchive(input: ArchiveInput, options: CreateOptions) {
    val validation = ArchiveLogic.validateCreateOptions(options)
    if (validation != null) {
        error(validation)
        return
    }
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Add to archive") { cancelled ->
        val staged = stageInput(input, cancelled)
        try {
            val request = Requests.add(
                archive.file,
                staged.paths,
                options,
                passwords,
                archive.commits.map { it.id },
            )
            runner.execute("add_archive", request, cancelled, callbacksSupported = true)
            if (options.encrypt) passwords.setDefault(options.password)
            reloadAfterMutation("Files added. Save the archive to persist this commit.", archive.selectedCommit, cancelled)
        } finally {
            staged.directory.deleteRecursively()
            if (staged.releaseUri != null) {
                io.releasePermission(staged.releaseUri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }
    }
}

fun ArchiveViewModel.removeEntries(paths: List<String>) {
    if (paths.isEmpty()) {
        status("Select one or more entries to remove.")
        return
    }
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Remove entries") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("paths", JSONArray(paths))
            .apply { passwords.applyTo(this) }
        runner.execute("remove_archive", request, cancelled, callbacksSupported = true)
        reloadAfterMutation("Entries removed. Save the archive to persist this commit.", archive.selectedCommit, cancelled)
    }
}

fun ArchiveViewModel.renameEntry(from: String, to: String) {
    if (!ArchiveLogic.validArchivePath(to)) {
        error("Enter a valid archive-relative destination path.")
        return
    }
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Rename entry") { cancelled ->
        val rename = JSONObject().put("from", from).put("to", to)
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("renames", JSONArray().put(rename))
            .apply { passwords.applyTo(this) }
        runner.execute("rename_archive_entries", request, cancelled, callbacksSupported = false)
        reloadAfterMutation("Entry renamed. Save the archive to persist this commit.", archive.selectedCommit, cancelled)
    }
}

fun ArchiveViewModel.checkArchive(recover: Boolean) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Test archive") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("recover", recover)
            .apply { passwords.applyTo(this) }
        val response = runner.execute("check_archive", request, cancelled, callbacksSupported = true)
        runner.event(ArchiveEvent.Kind.RESULT, ArchiveJson.formatted(response))
        status("Archive check completed.")
    }
}
