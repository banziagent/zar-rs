package org.zar.manager.core

import android.content.Intent
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import org.json.JSONObject
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.ArchiveJson
import org.zar.manager.model.ExtractOptions
import java.io.File
import java.io.IOException
import java.util.UUID

fun ArchiveViewModel.extractToFolder(destination: Uri, options: ExtractOptions) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    val selected = snapshot().selectedPaths.map { path ->
        archive.entries.firstOrNull { it.path == path } ?: ArchiveEntry(path, "directory", 0L)
    }
    runOperation(if (options.dryRun) "Validate extraction" else "Extract archive") { cancelled ->
        val output = File(context.cacheDir, "zar-extract-${UUID.randomUUID()}")
        try {
            if (!output.mkdir()) throw IOException("Could not create temporary extraction folder")
            val request = Requests.extract(archive.file, output, selected, options, passwords)
            val response = runner.execute("extract_archive", request, cancelled, callbacksSupported = true)
            if (options.dryRun) {
                runner.event(ArchiveEvent.Kind.RESULT, ArchiveJson.formatted(response))
                status("Extraction validation completed; no files were written.")
            } else {
                val root = DocumentFile.fromTreeUri(context, destination)
                    ?: throw IOException("Could not open the selected destination folder")
                if (!root.isDirectory) throw IOException("The selected destination is not a folder")
                val writer = SafTreeWriter(context) { prompt -> runner.confirmOverwrite(prompt) }
                writer.copyDirectoryToTree(
                    output,
                    root,
                    output.canonicalFile,
                    cancelled,
                    SafCopyPolicy(options.existing),
                )
                status(
                    if (selected.isEmpty()) "Archive extracted."
                    else "Extracted ${selected.size} selected items.",
                )
            }
        } finally {
            output.deleteRecursively()
            io.releasePermission(
                destination,
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
        }
    }
}

fun ArchiveViewModel.exportArchive(
    destination: Uri,
    compressionMethod: String,
    outputPassword: String = "",
) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    if (compressionMethod.isBlank()) {
        error("Choose an export format.")
        return
    }
    runOperation("Export archive") { cancelled ->
        val staged = File.createTempFile("zar-export-", ".archive", context.cacheDir)
        try {
            val settings = snapshot().settings
            val request = JSONObject()
                .put("archive", archive.file.absolutePath)
                .put("output", staged.absolutePath)
                .put("compression_method", compressionMethod)
                .put("compression_level", settings.compressionLevel.coerceIn(0, 9))
                .put("overwrite", true)
                .apply {
                    passwords.applyTo(this)
                    if (outputPassword.isNotEmpty()) put("output_password", outputPassword)
                    val selectedCommit = archive.selectedCommit
                    if (selectedCommit != null) put("to", selectedCommit)
                }
            runner.execute("export_archive", request, cancelled, callbacksSupported = true)
            io.copyFileToUri(staged, destination, cancelled)
            status("Archive exported.")
        } finally {
            staged.delete()
        }
    }
}
