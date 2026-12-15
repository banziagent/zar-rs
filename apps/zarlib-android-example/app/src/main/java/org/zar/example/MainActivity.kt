package org.zar.example

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.text.InputType
import android.text.TextUtils
import android.text.format.Formatter
import android.view.Gravity
import android.view.View
import android.webkit.MimeTypeMap
import android.widget.CheckBox
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.HorizontalScrollView
import android.widget.FrameLayout
import android.widget.TextView
import android.util.TypedValue
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.activity.OnBackPressedCallback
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
import java.nio.file.Files
import java.util.UUID
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

private data class ArchiveEntry(
    val path: String,
    val type: String,
    val size: Long,
)

private data class DirectorySummary(
    val itemCount: Int,
    val size: Long,
)

private data class LoadedArchive(
    val file: File,
    val displayName: String,
    val entries: List<ArchiveEntry>,
)

private data class PendingExtraction(
    val archive: LoadedArchive,
    val selectedEntries: List<ArchiveEntry>,
)

private sealed interface ArchiveInput {
    data class Files(val uris: List<Uri>) : ArchiveInput
    data class Folder(val uri: Uri) : ArchiveInput
}

class MainActivity : AppCompatActivity() {
    private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())

    private lateinit var openArchivePicker: ActivityResultLauncher<Array<String>>
    private lateinit var createSourcePicker: ActivityResultLauncher<Array<String>>
    private lateinit var createFolderPicker: ActivityResultLauncher<Uri?>
    private lateinit var createOutputPicker: ActivityResultLauncher<String>
    private lateinit var extractDestinationPicker: ActivityResultLauncher<Uri?>
    private lateinit var passwordField: TextInputEditText
    private lateinit var archiveLabel: TextView
    private lateinit var statusLabel: TextView
    private lateinit var progress: ProgressBar
    private lateinit var entriesList: LinearLayout
    private lateinit var breadcrumbScroll: HorizontalScrollView
    private lateinit var breadcrumbs: LinearLayout
    private lateinit var archiveBackCallback: OnBackPressedCallback
    private lateinit var extractButton: MaterialButton
    private lateinit var cancelButton: MaterialButton
    private lateinit var openButton: MaterialButton
    private lateinit var createButton: MaterialButton
    private lateinit var createFolderButton: MaterialButton

    private var currentArchive: LoadedArchive? = null
    private var currentDirectory = ""
    private val selectedEntries = linkedMapOf<String, ArchiveEntry>()
    private var pendingExtraction: PendingExtraction? = null
    private var pendingArchiveInput: ArchiveInput? = null
    private var busy = false
    private var cancellation = AtomicBoolean(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        archiveBackCallback = object : OnBackPressedCallback(false) {
            override fun handleOnBackPressed() {
                if (!busy) navigateTo(currentDirectory.substringBeforeLast('/', ""))
            }
        }
        onBackPressedDispatcher.addCallback(this, archiveBackCallback)

        openArchivePicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) openArchive(uri) else showStatus("Open cancelled.")
        }
        createSourcePicker = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            if (uris.isNotEmpty()) {
                pendingArchiveInput = ArchiveInput.Files(uris.toList())
                val defaultName = if (uris.size == 1) {
                    val sourceName = displayName(uris.first())
                    sourceName.substringBeforeLast('.', sourceName) + ".zar"
                } else {
                    "archive.zar"
                }
                createOutputPicker.launch(defaultName)
            } else showStatus("Archive creation cancelled.")
        }
        createFolderPicker = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            if (uri != null) {
                try {
                    contentResolver.takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION,
                    )
                    pendingArchiveInput = ArchiveInput.Folder(uri)
                    val folderName = DocumentFile.fromTreeUri(this, uri)?.name ?: "archive"
                    createOutputPicker.launch("$folderName.zar")
                } catch (exception: SecurityException) {
                    showError(exception.message ?: "Could not access the selected folder.")
                }
            } else showStatus("Archive creation cancelled.")
        }
        createOutputPicker = registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            val input = pendingArchiveInput
            pendingArchiveInput = null
            if (uri != null && input != null) createArchive(input, uri)
            else {
                if (input is ArchiveInput.Folder) releaseTreePermission(input.uri)
                if (uri == null) showStatus("Archive creation cancelled.")
            }
        }
        extractDestinationPicker = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            val pending = pendingExtraction
            pendingExtraction = null
            if (uri == null) {
                showStatus("Extraction cancelled.")
            } else if (pending == null) {
                showError("No archive extraction is pending.")
            } else {
                try {
                    val permissionFlags =
                        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                    contentResolver.takePersistableUriPermission(uri, permissionFlags)
                    extractToFolder(pending.archive, pending.selectedEntries, uri, permissionFlags)
                } catch (exception: SecurityException) {
                    showError(exception.message ?: "Could not access the selected folder.")
                }
            }
        }

        setContentView(createContent())
        renderArchive()
        showStatus("Open a ZAR archive or create one from files or a folder.")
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
            text = "Open and browse an archive, extract a file, or create an archive from files or a folder."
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
            text = "Create archive from files"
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

        breadcrumbs = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        breadcrumbScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            visibility = View.GONE
            addView(breadcrumbs, FrameLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ))
        }
        content.addView(breadcrumbScroll, matchWidth())

        entriesList = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        content.addView(entriesList, matchWidth())

        extractButton = MaterialButton(this).apply {
            text = "Extract archive"
            setOnClickListener {
                val archive = currentArchive
                if (archive != null && !busy) {
                    pendingExtraction = PendingExtraction(archive, selectedEntries.values.toList())
                    extractDestinationPicker.launch(null)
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

    private fun createArchive(input: ArchiveInput, destination: Uri) {
        showStatus("Creating archive…")
        runOperation(
            work = { cancelled ->
                val stagedDirectory = File(cacheDir, "zar-input-${UUID.randomUUID()}")
                if (!stagedDirectory.mkdir()) throw IOException("Could not create temporary input folder")
                val stagedArchive = File(cacheDir, "zar-create-${UUID.randomUUID()}.zar")
                try {
                    val inputPaths = when (input) {
                        is ArchiveInput.Files -> {
                            val names = mutableSetOf<String>()
                            input.uris.map { source ->
                                val name = uniqueStagedInputName(displayName(source), names)
                                val stagedInput = File(stagedDirectory, name)
                                copyUriToFile(source, stagedInput, cancelled)
                                stagedInput.absolutePath
                            }
                        }
                        is ArchiveInput.Folder -> {
                            val folderName = DocumentFile.fromTreeUri(this, input.uri)?.name ?: "input"
                            val stagedName = uniqueStagedInputName(folderName, mutableSetOf())
                            val stagedInput = File(stagedDirectory, stagedName)
                            copyTreeToDirectory(input.uri, stagedInput, cancelled)
                            listOf(stagedInput.absolutePath)
                        }
                    }
                    val request = JSONObject()
                        .put("archive", stagedArchive.absolutePath)
                        .put("paths", JSONArray(inputPaths))
                    ZarLibrary.executeJson("create_archive", request.toString(), callbacks(cancelled))
                    checkNotCancelled(cancelled)
                    copyFileToUri(stagedArchive, destination, cancelled)
                    loadArchive(stagedArchive, displayName(destination), "")
                } catch (exception: Exception) {
                    stagedArchive.delete()
                    throw exception
                } finally {
                    stagedDirectory.deleteRecursively()
                    if (input is ArchiveInput.Folder) releaseTreePermission(input.uri)
                }
            },
            onSuccess = { loaded ->
                replaceArchive(loaded)
                showStatus("Archive created with ${loaded.entries.size} entries.")
            },
        )
    }

    private fun extractToFolder(
        archive: LoadedArchive,
        selected: List<ArchiveEntry>,
        destination: Uri,
        permissionFlags: Int,
    ) {
        showStatus(if (selected.isEmpty()) "Extracting archive…" else "Extracting selected items…")
        val password = passwordField.text?.toString().orEmpty()
        runOperation(
            work = { cancelled ->
                val outputDirectory = File(cacheDir, "zar-extract-${UUID.randomUUID()}")
                try {
                    if (!outputDirectory.mkdir()) throw IOException("Could not create temporary extraction folder")
                    val includeFiles = JSONArray()
                    val includeFolders = JSONArray()
                    selected.forEach { entry ->
                        when (entry.type) {
                            "file" -> includeFiles.put(escapeFilterPath(entry.path))
                            "directory" -> includeFolders.put(escapeFilterPath(entry.path))
                            else -> throw IOException("Unsupported selection: ${entry.path}")
                        }
                    }
                    val request = JSONObject()
                        .put("archive", archive.file.absolutePath)
                        .put("destination", outputDirectory.absolutePath)
                    if (selected.isNotEmpty()) {
                        request.put("include_files", includeFiles)
                        request.put("include_folders", includeFolders)
                    }
                    addPassword(request, password)
                    ZarLibrary.executeJson("extract_archive", request.toString(), callbacks(cancelled))
                    checkNotCancelled(cancelled)

                    val root = DocumentFile.fromTreeUri(this, destination)
                        ?: throw IOException("Could not open the selected destination folder")
                    if (!root.isDirectory) throw IOException("The selected destination is not a folder")
                    val extractionRoot = outputDirectory.canonicalFile
                    copyDirectoryToTree(extractionRoot, root, extractionRoot, cancelled)
                    if (selected.isEmpty()) "archive" else "${selected.size} selected items"
                } finally {
                    outputDirectory.deleteRecursively()
                    releaseTreePermission(destination, permissionFlags)
                }
            },
            onSuccess = { label -> showStatus("Extracted $label.") },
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
        currentDirectory = ""
        selectedEntries.clear()
        renderArchive()
        if (previous != null && previous != loaded.file) previous.delete()
    }

    private fun renderArchive() {
        val archive = currentArchive
        archiveLabel.text = archive?.let { "Archive: ${it.displayName}" } ?: "No archive open"
        renderBreadcrumbs(archive)
        entriesList.removeAllViews()
        archiveBackCallback.isEnabled = archive != null && currentDirectory.isNotEmpty()
        if (archive == null || archive.entries.isEmpty()) {
            entriesList.addView(TextView(this).apply {
                text = if (archive == null) "Choose an archive to view its contents."
                else if (currentDirectory.isNotEmpty()) "This folder contains no entries."
                else "This archive contains no entries."
                setPadding(0, dp(4), 0, dp(8))
                setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
            }, matchWidth())
        } else {
            val summaries = summarizeDirectories(archive.entries)
            val visibleEntries = entriesInDirectory(archive.entries, currentDirectory)
            visibleEntries.forEachIndexed { index, entry ->
                entriesList.addView(createEntryRow(entry, summaries), matchWidth())
                if (index < visibleEntries.lastIndex) {
                    entriesList.addView(View(this).apply {
                        setBackgroundColor(MaterialColors.getColor(
                            this,
                            com.google.android.material.R.attr.colorOutlineVariant,
                        ))
                    }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)))
                }
            }
            if (visibleEntries.isEmpty()) {
                entriesList.addView(TextView(this).apply {
                    text = "This folder contains no entries."
                    setPadding(0, dp(4), 0, dp(8))
                    setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
                }, matchWidth())
            }
        }
        syncControls()
    }

    private fun renderBreadcrumbs(archive: LoadedArchive?) {
        breadcrumbs.removeAllViews()
        if (archive == null) {
            breadcrumbScroll.visibility = View.GONE
            return
        }
        breadcrumbScroll.visibility = View.VISIBLE

        val segments = currentDirectory.split('/').filter { it.isNotEmpty() }
        addBreadcrumb(archive.displayName, "", segments.isEmpty())
        var path = ""
        segments.forEachIndexed { index, segment ->
            breadcrumbs.addView(TextView(this).apply {
                text = "›"
                textSize = 16f
                setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ))
            path = if (path.isEmpty()) segment else "$path/$segment"
            addBreadcrumb(segment, path, index == segments.lastIndex)
        }
        breadcrumbScroll.post { breadcrumbScroll.fullScroll(View.FOCUS_RIGHT) }
    }

    private fun addBreadcrumb(label: String, path: String, isCurrent: Boolean) {
        breadcrumbs.addView(TextView(this).apply {
            text = label
            textSize = 14f
            setPadding(dp(6), dp(8), dp(6), dp(8))
            setTextColor(MaterialColors.getColor(
                this,
                if (isCurrent) com.google.android.material.R.attr.colorOnSurface
                else android.R.attr.colorAccent,
            ))
            isClickable = !isCurrent && !busy
            isFocusable = isClickable
            if (isClickable) {
                val selectableBackground = TypedValue()
                if (theme.resolveAttribute(android.R.attr.selectableItemBackground, selectableBackground, true)) {
                    setBackgroundResource(selectableBackground.resourceId)
                }
                setOnClickListener { navigateTo(path) }
            }
            contentDescription = if (isCurrent) label else "Navigate to $label"
        }, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ))
    }

    private fun entriesInDirectory(entries: List<ArchiveEntry>, directory: String): List<ArchiveEntry> {
        val prefix = if (directory.isEmpty()) "" else "$directory/"
        val visible = linkedMapOf<String, ArchiveEntry>()
        entries.forEach { entry ->
            val normalizedPath = entry.path.trimEnd('/')
            if (!normalizedPath.startsWith(prefix)) return@forEach
            val relativePath = normalizedPath.removePrefix(prefix)
            if (relativePath.isEmpty()) return@forEach

            val separator = relativePath.indexOf('/')
            if (separator >= 0) {
                val childDirectory = prefix + relativePath.substring(0, separator)
                visible.putIfAbsent(childDirectory, ArchiveEntry(childDirectory, "directory", 0L))
            } else {
                visible[normalizedPath] = entry.copy(path = normalizedPath)
            }
        }
        return visible.values.sortedWith(
            compareBy<ArchiveEntry>({ it.type != "directory" }, { it.path.substringAfterLast('/').lowercase() }),
        )
    }

    private fun navigateTo(directory: String) {
        if (busy || currentArchive == null || directory == currentDirectory) return
        currentDirectory = directory
        renderArchive()
        showStatus(if (directory.isEmpty()) "Showing archive contents." else "Opened $directory.")
    }

    private fun createEntryRow(
        entry: ArchiveEntry,
        summaries: Map<String, DirectorySummary>,
    ): View {
        val isDirectory = entry.type == "directory"
        val selected = selectedEntries.containsKey(entry.path)
        val summary = summaries[entry.path]
        val size = if (isDirectory) summary?.size ?: 0L else entry.size
        val displayName = entry.path.substringAfterLast('/')
        val detail = when {
            isDirectory -> "${summary?.itemCount ?: 0} items"
            entry.type == "file" -> entry.path.substringBeforeLast('/', "").ifEmpty { "File" }
            else -> entry.type
        }

        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(68)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setBackgroundColor(
                if (selected) {
                    MaterialColors.getColor(this, com.google.android.material.R.attr.colorSecondaryContainer)
                } else {
                    MaterialColors.getColor(this, com.google.android.material.R.attr.colorSurface)
                },
            )
            val selectableBackground = TypedValue()
            if (theme.resolveAttribute(android.R.attr.selectableItemBackground, selectableBackground, true)) {
                foreground = getDrawable(selectableBackground.resourceId)
            }
            isEnabled = !busy && (entry.type == "file" || isDirectory)
            isClickable = isEnabled
            isFocusable = isEnabled
            isSelected = selected
            contentDescription = if (isDirectory) {
                "$displayName, folder, ${summary?.itemCount ?: 0} items, ${formatSize(size)}"
            } else {
                "${entry.path}, ${formatSize(size)}"
            }
            setOnClickListener {
                if (!busy) {
                    if (isDirectory) {
                        navigateTo(entry.path)
                    } else if (entry.type == "file") {
                        updateEntrySelection(entry, !selected)
                    }
                }
            }
        }

        val icon = TextView(this).apply {
            text = if (isDirectory) "📁" else "📄"
            textSize = 26f
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        row.addView(icon, LinearLayout.LayoutParams(dp(42), LinearLayout.LayoutParams.WRAP_CONTENT))

        val labels = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_VERTICAL
        }
        labels.addView(TextView(this).apply {
            text = displayName
            textSize = 17f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurface))
        }, matchWidth())
        labels.addView(TextView(this).apply {
            text = detail
            textSize = 14f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
        }, matchWidth())
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))

        row.addView(CheckBox(this).apply {
            isChecked = selected
            isEnabled = !busy && (entry.type == "file" || isDirectory)
            contentDescription = "Select $displayName"
            setOnCheckedChangeListener { _, isChecked ->
                updateEntrySelection(entry, isChecked)
            }
        }, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ))

        row.addView(TextView(this).apply {
            text = formatSize(size)
            textSize = 14f
            maxLines = 1
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            setTextColor(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant))
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
            marginStart = dp(12)
        })

        return row
    }

    private fun summarizeDirectories(entries: List<ArchiveEntry>): Map<String, DirectorySummary> {
        val childNames = mutableMapOf<String, MutableSet<String>>()
        val directorySizes = mutableMapOf<String, Long>()

        entries.forEach { entry ->
            val segments = entry.path.split('/')
            for (index in 1 until segments.size) {
                val directory = segments.take(index).joinToString("/")
                childNames.getOrPut(directory) { mutableSetOf() }.add(segments[index])
                if (entry.type == "file") {
                    val current = directorySizes[directory] ?: 0L
                    directorySizes[directory] =
                        if (entry.size > Long.MAX_VALUE - current) Long.MAX_VALUE else current + entry.size
                }
            }
            if (entry.type == "directory") {
                childNames.getOrPut(entry.path) { mutableSetOf() }
            }
        }

        return childNames.mapValues { (path, names) ->
            DirectorySummary(names.size, directorySizes[path] ?: 0L)
        }
    }

    private fun setBusy(value: Boolean) {
        busy = value
        progress.visibility = if (value) View.VISIBLE else View.GONE
        cancelButton.visibility = if (value) View.VISIBLE else View.GONE
        cancelButton.isEnabled = value
        cancelButton.text = "Cancel operation"
        passwordField.isEnabled = !value
        renderArchive()
        syncControls()
        if (value) statusLabel.setTextColor(
            MaterialColors.getColor(statusLabel, com.google.android.material.R.attr.colorOnSurfaceVariant),
        )
    }

    private fun updateEntrySelection(entry: ArchiveEntry, selected: Boolean) {
        if (busy) return
        if (selected) selectedEntries[entry.path] = entry else selectedEntries.remove(entry.path)
        showStatus(if (selectedEntries.isEmpty()) "No items selected." else "${selectedEntries.size} items selected.")
        renderArchive()
    }

    private fun syncControls() {
        openButton.isEnabled = !busy
        createButton.isEnabled = !busy
        createFolderButton.isEnabled = !busy
        extractButton.text = if (selectedEntries.isEmpty()) {
            "Extract archive"
        } else {
            "Extract selected items (${selectedEntries.size})"
        }
        extractButton.isEnabled = !busy && currentArchive != null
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

    private fun uniqueStagedInputName(name: String, usedNames: MutableSet<String>): String {
        val baseName = name.substringAfterLast('/').substringAfterLast('\\')
            .takeIf { it.isNotBlank() && it != "." && it != ".." }
            ?: "input"
        if (usedNames.add(baseName)) return baseName

        val extensionStart = baseName.lastIndexOf('.').takeIf { it > 0 } ?: baseName.length
        val stem = baseName.substring(0, extensionStart)
        val extension = baseName.substring(extensionStart)
        var suffix = 2
        while (true) {
            val candidate = "$stem ($suffix)$extension"
            if (usedNames.add(candidate)) return candidate
            suffix++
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

    private fun releaseTreePermission(
        uri: Uri,
        flags: Int = Intent.FLAG_GRANT_READ_URI_PERMISSION,
    ) {
        contentResolver.releasePersistableUriPermission(uri, flags)
    }

    private fun copyDirectoryToTree(
        source: File,
        destination: DocumentFile,
        extractionRoot: File,
        cancelled: AtomicBoolean,
    ) {
        val children = source.listFiles()
            ?: throw IOException("Could not list extracted files")
        for (child in children) {
            checkNotCancelled(cancelled)
            if (Files.isSymbolicLink(child.toPath()) ||
                !child.canonicalFile.toPath().startsWith(extractionRoot.toPath())
            ) {
                throw IOException("Unsupported extracted path: ${child.name}")
            }
            val name = child.name
            when {
                child.isDirectory -> {
                    val existing = destination.findFile(name)
                    if (existing != null && !existing.isDirectory) {
                        throw IOException("A file already exists at $name")
                    }
                    val target = existing ?: destination.createDirectory(name)
                        ?: throw IOException("Could not create destination folder $name")
                    copyDirectoryToTree(child, target, extractionRoot, cancelled)
                }
                child.isFile -> {
                    if (destination.findFile(name) != null) {
                        throw IOException("A file already exists at $name")
                    }
                    val extension = name.substringAfterLast('.', "").lowercase()
                    val mimeType = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                        ?: "application/octet-stream"
                    val target = destination.createFile(mimeType, name)
                        ?: throw IOException("Could not create destination file $name")
                    copyFileToUri(child, target.uri, cancelled)
                }
                else -> throw IOException("Unsupported extracted item: $name")
            }
        }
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

    private fun formatSize(size: Long): String = Formatter.formatShortFileSize(this, size.coerceAtLeast(0L))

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
