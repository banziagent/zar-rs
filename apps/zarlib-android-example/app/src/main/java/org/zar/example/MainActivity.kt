package org.zar.example

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.documentfile.provider.DocumentFile
import com.google.android.material.button.MaterialButton
import com.google.android.material.color.MaterialColors
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import org.json.JSONArray
import org.json.JSONObject
import org.zar.jarlib.jni.ZarLibrary
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.UUID
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

private data class ArchiveEntry(
    val path: String,
    val type: String,
    val size: Long,
)

private data class LoadedArchive(
    val file: File,
    val displayName: String,
    val entries: List<ArchiveEntry>,
)

class MainActivity : AppCompatActivity() {
    private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())

    private lateinit var openArchivePicker: ActivityResultLauncher<Array<String>>
    private lateinit var createSourcePicker: ActivityResultLauncher<Array<String>>
    private lateinit var createFolderPicker: ActivityResultLauncher<Uri?>
    private lateinit var createOutputPicker: ActivityResultLauncher<String>
    private lateinit var extractOutputPicker: ActivityResultLauncher<String>
    private lateinit var passwordField: TextInputEditText
    private lateinit var archiveLabel: TextView
    private lateinit var statusLabel: TextView
    private lateinit var progress: ProgressBar
    private lateinit var entriesList: LinearLayout
    private lateinit var extractButton: MaterialButton
    private lateinit var cancelButton: MaterialButton
    private lateinit var openButton: MaterialButton
    private lateinit var createButton: MaterialButton
    private lateinit var createFolderButton: MaterialButton

    private var currentArchive: LoadedArchive? = null
    private var selectedEntry: ArchiveEntry? = null
    private var pendingCreateSource: Uri? = null
    private var pendingCreateSourceIsTree = false
    private var busy = false
    private var cancellation = AtomicBoolean(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        openArchivePicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) openArchive(uri) else showStatus("Open cancelled.")
        }
        createSourcePicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                pendingCreateSource = uri
                pendingCreateSourceIsTree = false
                val sourceName = displayName(uri)
                createOutputPicker.launch(sourceName.substringBeforeLast('.', sourceName) + ".zar")
            } else showStatus("Archive creation cancelled.")
        }
        createFolderPicker = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            if (uri != null) {
                try {
                    contentResolver.takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION,
                    )
                    pendingCreateSource = uri
                    pendingCreateSourceIsTree = true
                    val folderName = DocumentFile.fromTreeUri(this, uri)?.name ?: "archive"
                    createOutputPicker.launch("$folderName.zar")
                } catch (exception: SecurityException) {
                    showError(exception.message ?: "Could not access the selected folder.")
                }
            } else showStatus("Archive creation cancelled.")
        }
        createOutputPicker = registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            val source = pendingCreateSource
            val sourceIsTree = pendingCreateSourceIsTree
            pendingCreateSource = null
            pendingCreateSourceIsTree = false
            if (uri != null && source != null) createArchive(source, uri, sourceIsTree)
            else {
                if (source != null && sourceIsTree) releaseTreePermission(source)
                if (uri == null) showStatus("Archive creation cancelled.")
            }
        }
        extractOutputPicker = registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            val archive = currentArchive
            val entry = selectedEntry
            if (uri != null && archive != null && entry != null) extractEntry(archive, entry, uri)
            else if (uri == null) showStatus("Extraction cancelled.")
        }

        setContentView(createContent())
        renderArchive()
        showStatus("Open a ZAR archive or create one from a file.")
    }

    override fun onDestroy() {
        cancellation.set(true)
        worker.shutdownNow()
        super.onDestroy()
    }

    private fun createContent(): View {
        val scroll = ScrollView(this)
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(24), dp(20), dp(24))
        }
        scroll.addView(content)

        content.addView(TextView(this).apply {
            text = "ZAR archive"
            textSize = 26f
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurface))
        }, matchWidth())
        content.addView(TextView(this).apply {
            text = "Open and browse an archive, extract a file, or create an archive from a file or folder."
            textSize = 15f
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
            setPadding(0, dp(4), 0, dp(12))
        }, matchWidth())

        openButton = MaterialButton(this).apply {
            text = "Open ZAR archive"
            setOnClickListener {
                openArchivePicker.launch(arrayOf("*/*"))
            }
        }
        content.addView(openButton, verticalButtonParams())

        createButton = MaterialButton(this).apply {
            text = "Create archive from a file"
            setOnClickListener {
                createSourcePicker.launch(arrayOf("*/*"))
            }
        }
        content.addView(createButton, verticalButtonParams())

        createFolderButton = MaterialButton(this).apply {
            text = "Create archive from a folder"
            setOnClickListener {
                createFolderPicker.launch(null)
            }
        }
        content.addView(createFolderButton, verticalButtonParams())

        val passwordLayout = TextInputLayout(this).apply {
            hint = "Archive password (optional)"
            endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
        }
        passwordField = TextInputEditText(passwordLayout.context).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            setSingleLine(true)
        }
        passwordLayout.addView(passwordField)
        content.addView(passwordLayout, verticalSpacing())

        archiveLabel = TextView(this).apply {
            textSize = 16f
            setPadding(0, dp(12), 0, dp(8))
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurface))
        }
        content.addView(archiveLabel, matchWidth())

        progress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = true
            visibility = View.GONE
        }
        content.addView(progress, verticalSpacing())

        statusLabel = TextView(this).apply {
            textSize = 14f
            setPadding(0, dp(4), 0, dp(8))
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
        }
        content.addView(statusLabel, matchWidth())

        content.addView(TextView(this).apply {
            text = "Contents"
            textSize = 20f
            setPadding(0, dp(12), 0, dp(8))
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurface))
        }, matchWidth())

        entriesList = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        content.addView(entriesList, matchWidth())

        extractButton = MaterialButton(this).apply {
            text = "Extract selected file"
            setOnClickListener {
                val archive = currentArchive
                val entry = selectedEntry
                if (archive != null && entry?.type == "file") {
                    extractOutputPicker.launch(entry.path.substringAfterLast('/'))
                }
            }
        }
        content.addView(extractButton, verticalButtonParams(top = 12))

        cancelButton = MaterialButton(this).apply {
            text = "Cancel operation"
            visibility = View.GONE
            setOnClickListener {
                cancellation.set(true)
                isEnabled = false
                text = "Cancelling…"
                showStatus("Cancelling operation…")
            }
        }
        content.addView(cancelButton, verticalButtonParams())

        return scroll
    }

    private fun openArchive(uri: Uri) {
        val password = passwordField.text?.toString().orEmpty()
        showStatus("Opening archive…")
        runOperation(
            work = { cancelled ->
                val staged = File.createTempFile("zar-open-", ".zar", cacheDir)
                try {
                    copyUriToFile(uri, staged, cancelled)
                    loadArchive(staged, displayName(uri), password)
                } catch (exception: Exception) {
                    staged.delete()
                    throw exception
                }
            },
            onSuccess = { loaded ->
                replaceArchive(loaded)
                showStatus("${loaded.entries.size} entries loaded.")
            },
        )
    }

    private fun createArchive(source: Uri, destination: Uri, sourceIsTree: Boolean) {
        showStatus("Creating archive…")
        runOperation(
            work = { cancelled ->
                val stagedDirectory = File(cacheDir, "zar-input-${UUID.randomUUID()}")
                if (!stagedDirectory.mkdir()) throw IOException("Could not create temporary input folder")
                val sourceName = if (sourceIsTree) {
                    DocumentFile.fromTreeUri(this, source)?.name ?: "input"
                } else {
                    displayName(source)
                }
                    .substringAfterLast('/')
                    .substringAfterLast('\\')
                    .takeIf { it.isNotBlank() && it != "." && it != ".." }
                    ?: "input"
                val stagedInput = File(stagedDirectory, sourceName)
                val stagedArchive = File(cacheDir, "zar-create-${UUID.randomUUID()}.zar")
                try {
                    if (sourceIsTree) copyTreeToDirectory(source, stagedInput, cancelled)
                    else copyUriToFile(source, stagedInput, cancelled)
                    val request = JSONObject()
                        .put("archive", stagedArchive.absolutePath)
                        .put("paths", JSONArray().put(stagedInput.absolutePath))
                    ZarLibrary.executeJson("create_archive", request.toString(), callbacks(cancelled))
                    checkNotCancelled(cancelled)
                    copyFileToUri(stagedArchive, destination, cancelled)
                    loadArchive(stagedArchive, displayName(destination), "")
                } catch (exception: Exception) {
                    stagedArchive.delete()
                    throw exception
                } finally {
                    stagedDirectory.deleteRecursively()
                    if (sourceIsTree) releaseTreePermission(source)
                }
            },
            onSuccess = { loaded ->
                replaceArchive(loaded)
                showStatus("Archive created with ${loaded.entries.size} entries.")
            },
        )
    }

    private fun extractEntry(archive: LoadedArchive, entry: ArchiveEntry, destination: Uri) {
        showStatus("Extracting ${entry.path}…")
        val password = passwordField.text?.toString().orEmpty()
        runOperation(
            work = { cancelled ->
                val outputDirectory = File(cacheDir, "zar-extract-${UUID.randomUUID()}")
                if (!outputDirectory.mkdir()) throw IOException("Could not create temporary extraction folder")
                try {
                    val request = JSONObject()
                        .put("archive", archive.file.absolutePath)
                        .put("destination", outputDirectory.absolutePath)
                        .put("include_files", JSONArray().put(escapeFilterPath(entry.path)))
                    addPassword(request, password)
                    ZarLibrary.executeJson("extract_archive", request.toString(), callbacks(cancelled))
                    checkNotCancelled(cancelled)

                    val outputRoot = outputDirectory.canonicalFile.toPath()
                    val extracted = outputRoot.resolve(entry.path).normalize()
                    if (!extracted.startsWith(outputRoot) || !extracted.toFile().isFile) {
                        throw IOException("The selected file was not extracted")
                    }
                    copyFileToUri(extracted.toFile(), destination, cancelled)
                    entry.path
                } finally {
                    outputDirectory.deleteRecursively()
                }
            },
            onSuccess = { path -> showStatus("Extracted $path.") },
        )
    }

    private fun loadArchive(file: File, name: String, password: String): LoadedArchive {
        val request = JSONObject().put("archive", file.absolutePath)
        addPassword(request, password)
        val response = JSONArray(ZarLibrary.listArchive(request.toString()))
        val entries = buildList(response.length()) {
            for (index in 0 until response.length()) {
                val item = response.getJSONObject(index)
                add(
                    ArchiveEntry(
                        path = item.getString("path"),
                        type = item.getString("type"),
                        size = item.optLong("size", 0L),
                    ),
                )
            }
        }
        return LoadedArchive(file, name, entries)
    }

    private fun callbacks(cancelled: AtomicBoolean): ZarLibrary.ArchiveCallbacks =
        ZarLibrary.ArchiveCallbacks(
            { _, message, _ ->
                if (message.isNotBlank()) mainHandler.post {
                    if (!isFinishing && !isDestroyed) showStatus(message)
                }
            },
            { cancelled.get() },
            null,
        )

    private fun <T> runOperation(work: (AtomicBoolean) -> T, onSuccess: (T) -> Unit) {
        if (busy) return
        cancellation = AtomicBoolean(false)
        setBusy(true)
        worker.execute {
            try {
                val result = work(cancellation)
                mainHandler.post {
                    if (!isFinishing && !isDestroyed) {
                        onSuccess(result)
                        setBusy(false)
                    }
                }
            } catch (exception: Exception) {
                mainHandler.post {
                    if (!isFinishing && !isDestroyed) {
                        setBusy(false)
                        if (cancellation.get()) {
                            showStatus("Operation cancelled.")
                        } else {
                            showError(exception.message ?: "The operation failed.")
                        }
                    }
                }
            }
        }
    }

    private fun replaceArchive(loaded: LoadedArchive) {
        val previous = currentArchive?.file
        currentArchive = loaded
        selectedEntry = null
        renderArchive()
        if (previous != null && previous != loaded.file) previous.delete()
    }

    private fun renderArchive() {
        val archive = currentArchive
        archiveLabel.text = archive?.let { "Archive: ${it.displayName}" } ?: "No archive open"
        entriesList.removeAllViews()
        if (archive == null || archive.entries.isEmpty()) {
            entriesList.addView(TextView(this).apply {
                text = if (archive == null) "Choose an archive to view its contents."
                else "This archive contains no entries."
                setPadding(0, dp(4), 0, dp(8))
                setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
            }, matchWidth())
        } else {
            archive.entries.forEach { entry ->
                val label = when (entry.type) {
                    "file" -> "${entry.path}  ·  ${formatSize(entry.size)}"
                    else -> "${entry.path}  ·  ${entry.type}"
                }
                val item = MaterialButton(this).apply {
                    text = label
                    gravity = Gravity.START or Gravity.CENTER_VERTICAL
                    isEnabled = entry.type == "file" && !busy
                    isCheckable = true
                    isChecked = selectedEntry?.path == entry.path
                    setOnClickListener {
                        selectedEntry = entry
                        statusLabel.setTextColor(MaterialColors.getColor(
                            statusLabel,
                            com.google.android.material.R.attr.colorOnSurfaceVariant,
                        ))
                        showStatus(if (entry.type == "file") "Selected ${entry.path}." else "Only regular files can be extracted.")
                        renderArchive()
                    }
                }
                entriesList.addView(item, verticalSpacing())
            }
        }
        syncControls()
    }

    private fun setBusy(value: Boolean) {
        busy = value
        progress.visibility = if (value) View.VISIBLE else View.GONE
        cancelButton.visibility = if (value) View.VISIBLE else View.GONE
        cancelButton.isEnabled = value
        cancelButton.text = "Cancel operation"
        passwordField.isEnabled = !value
        syncControls()
        if (value) statusLabel.setTextColor(
            MaterialColors.getColor(statusLabel, com.google.android.material.R.attr.colorOnSurfaceVariant),
        )
    }

    private fun syncControls() {
        openButton.isEnabled = !busy
        createButton.isEnabled = !busy
        createFolderButton.isEnabled = !busy
        extractButton.isEnabled = !busy && selectedEntry?.type == "file"
    }

    private fun showStatus(message: String) {
        statusLabel.text = message
        statusLabel.setTextColor(MaterialColors.getColor(
            statusLabel,
            com.google.android.material.R.attr.colorOnSurfaceVariant,
        ))
    }

    private fun showError(message: String) {
        statusLabel.text = message
        statusLabel.setTextColor(MaterialColors.getColor(
            statusLabel,
            android.R.attr.colorError,
        ))
    }

    private fun copyUriToFile(uri: Uri, destination: File, cancelled: AtomicBoolean) {
        val input = contentResolver.openInputStream(uri)
            ?: throw IOException("Could not read the selected document")
        input.use { source ->
            FileOutputStream(destination).use { output ->
                copyCancellable(source, output, cancelled)
            }
        }
    }

    private fun copyTreeToDirectory(uri: Uri, destination: File, cancelled: AtomicBoolean) {
        val root = DocumentFile.fromTreeUri(this, uri)
            ?: throw IOException("Could not open the selected folder")
        if (!root.isDirectory || !destination.mkdir()) {
            throw IOException("Could not create the temporary input folder")
        }
        copyDirectoryContents(root, destination, cancelled)
    }

    private fun copyDirectoryContents(
        source: DocumentFile,
        destination: File,
        cancelled: AtomicBoolean,
    ) {
        for (child in source.listFiles()) {
            checkNotCancelled(cancelled)
            val name = child.name?.takeIf {
                it.isNotBlank() && it != "." && it != ".." && '/' !in it && '\\' !in it
            } ?: throw IOException("The selected folder contains an invalid file name")
            val target = File(destination, name)
            when {
                child.isDirectory -> {
                    if (!target.mkdir()) throw IOException("Could not create folder $name")
                    copyDirectoryContents(child, target, cancelled)
                }
                child.isFile -> copyUriToFile(child.uri, target, cancelled)
                else -> throw IOException("The selected folder contains an unsupported item: $name")
            }
        }
    }

    private fun releaseTreePermission(uri: Uri) {
        contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }

    private fun copyFileToUri(source: File, destination: Uri, cancelled: AtomicBoolean) {
        val output = contentResolver.openOutputStream(destination, "wt")
            ?: throw IOException("Could not write the selected document")
        source.inputStream().use { input ->
            output.use { target -> copyCancellable(input, target, cancelled) }
        }
    }

    private fun copyCancellable(
        input: java.io.InputStream,
        output: java.io.OutputStream,
        cancelled: AtomicBoolean,
    ) {
        val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
        while (true) {
            checkNotCancelled(cancelled)
            val count = input.read(buffer)
            if (count < 0) return
            output.write(buffer, 0, count)
        }
    }

    private fun checkNotCancelled(cancelled: AtomicBoolean) {
        if (cancelled.get()) throw IOException("Operation cancelled")
    }

    private fun addPassword(request: JSONObject, password: String) {
        if (password.isNotEmpty()) request.put("password", password)
    }

    private fun escapeFilterPath(path: String): String = buildString(path.length) {
        for (character in path) {
            if (character in "*?[{") {
                append('[').append(character).append(']')
            } else {
                append(character)
            }
        }
    }

    private fun displayName(uri: Uri): String {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) {
                val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (column >= 0) cursor.getString(column)?.let { return it }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "archive.zar"
    }

    private fun formatSize(size: Long): String = when {
        size < 1024 -> "$size B"
        size < 1024 * 1024 -> "%.1f KiB".format(size / 1024.0)
        else -> "%.1f MiB".format(size / (1024.0 * 1024.0))
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun matchWidth() = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT,
    )

    private fun verticalSpacing() = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT,
    ).apply {
        topMargin = dp(6)
        bottomMargin = dp(6)
    }

    private fun verticalButtonParams(top: Int = 0) = verticalSpacing().apply {
        topMargin = dp(top)
    }
}
