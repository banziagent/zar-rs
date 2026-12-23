package org.zar.manager.ui

import android.net.Uri
import androidx.activity.result.contract.ActivityResultContracts
import androidx.documentfile.provider.DocumentFile
import org.zar.manager.core.*
import org.zar.manager.model.CreateOptions
import org.zar.manager.model.ExtractOptions
import org.zar.manager.model.RecentArchive

class ArchivePickers(
    private val activity: MainActivity,
    private val model: ArchiveViewModel,
) {
    private data class PendingCreate(val input: ArchiveInput, val options: CreateOptions)
    private data class PendingExport(val method: String, val password: String)

    private var pendingCreate: PendingCreate? = null
    private var pendingExtract: ExtractOptions? = null
    private var pendingExport: PendingExport? = null
    private val io = SafIo(activity)

    private val openPicker = activity.registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) model.status("Open cancelled.") else {
            activity.persistUri(uri, write = true)
            openUri(uri)
        }
    }
    private val createFilesPicker = activity.registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty()) {
            model.status("Archive creation cancelled.")
        } else {
            val input = ArchiveInput.Files(uris.toList())
            showCreateDialog(activity, "New archive", defaultCreateOptions(model.snapshot().settings)) { options ->
                pendingCreate = PendingCreate(input, options)
                createOutputPicker.launch(defaultName(input))
            }
        }
    }
    private val createFolderPicker = activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri == null) {
            model.status("Archive creation cancelled.")
        } else {
            val input = ArchiveInput.Folder(uri)
            showCreateDialog(activity, "New archive", defaultCreateOptions(model.snapshot().settings)) { options ->
                activity.persistUri(uri, write = false)
                pendingCreate = PendingCreate(input, options)
                createOutputPicker.launch(defaultName(input))
            }
        }
    }
    private val addFilesPicker = activity.registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty()) {
            model.status("Add cancelled.")
        } else {
            val input = ArchiveInput.Files(uris.toList())
            showCreateDialog(activity, "Add to archive", defaultCreateOptions(model.snapshot().settings)) { options ->
                model.addToArchive(input, options)
            }
        }
    }
    private val addFolderPicker = activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri == null) {
            model.status("Add cancelled.")
        } else {
            val input = ArchiveInput.Folder(uri)
            showCreateDialog(activity, "Add to archive", defaultCreateOptions(model.snapshot().settings)) { options ->
                activity.persistUri(uri, write = false)
                model.addToArchive(input, options)
            }
        }
    }
    private val createOutputPicker = activity.registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        val pending = pendingCreate
        pendingCreate = null
        if (uri == null || pending == null) {
            model.status("Archive creation cancelled.")
        } else {
            activity.persistUri(uri, write = true)
            model.createArchive(pending.input, uri, pending.options)
        }
    }
    private val saveAsPicker = activity.registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        if (uri == null) model.status("Save as cancelled.") else {
            activity.persistUri(uri, write = true)
            model.saveCurrent(uri)
        }
    }
    private val extractDestinationPicker = activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        val options = pendingExtract
        pendingExtract = null
        if (uri == null || options == null) {
            model.status("Extraction cancelled.")
        } else {
            activity.persistUri(uri, write = true)
            model.extractToFolder(uri, options)
        }
    }
    private val exportDestinationPicker = activity.registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        val pending = pendingExport
        pendingExport = null
        if (uri == null || pending == null) {
            model.status("Export cancelled.")
        } else {
            model.exportArchive(uri, pending.method, pending.password)
        }
    }

    fun open() = openPicker.launch(arrayOf("*/*"))
    fun newFiles() = createFilesPicker.launch(arrayOf("*/*"))
    fun newFolder() = createFolderPicker.launch(null)

    fun openRecent(recent: RecentArchive) {
        val uri = Uri.parse(recent.uri)
        activity.persistUri(uri, write = true)
        openUri(uri)
    }

    private fun openUri(uri: Uri) {
        showPasswordDialog(
            activity,
            "Open ${io.displayName(uri)}",
            label = "Archive password (optional)",
            required = false,
        ) { password -> model.openArchive(uri, password) }
    }

    fun addFiles() {
        if (requireArchive()) addFilesPicker.launch(arrayOf("*/*"))
    }

    fun addFolder() {
        if (requireArchive()) addFolderPicker.launch(null)
    }

    fun saveAs() {
        val archive = model.snapshot().archive
        if (archive == null) model.status("No archive is open.") else saveAsPicker.launch(archive.displayName)
    }

    fun extract() {
        val archive = model.snapshot().archive
        if (archive == null) {
            model.status("No archive is open.")
            return
        }
        showExtractDialog(activity, defaultExtractOptions(model.snapshot().settings), archive.commits) { options ->
            pendingExtract = options
            extractDestinationPicker.launch(null)
        }
    }

    fun export() {
        if (!requireArchive()) return
        showExportDialog(activity) { method, password ->
            pendingExport = PendingExport(method, password)
            exportDestinationPicker.launch("export.${extension(method)}")
        }
    }

    private fun requireArchive(): Boolean {
        if (model.snapshot().archive != null) return true
        model.status("Open an archive first.")
        return false
    }

    private fun defaultName(input: ArchiveInput): String = when (input) {
        is ArchiveInput.Files -> if (input.uris.size == 1) {
            io.displayName(input.uris.first()).substringBeforeLast('.', "archive") + ".zar"
        } else "archive.zar"
        is ArchiveInput.Folder -> {
            val name = DocumentFile.fromTreeUri(activity, input.uri)?.name ?: "archive"
            "$name.zar"
        }
    }

    private fun extension(method: String): String = when (method) {
        "rar" -> "rar"
        "bzip2" -> "tar.bz2"
        "xz", "lzma", "lzma2" -> "tar.xz"
        "zstandard" -> "tar.zst"
        "gzip" -> "tar.gz"
        "ppmd" -> "7z"
        "brotli" -> "tar.br"
        "lz4" -> "tar.lz4"
        else -> "zip"
    }
}

