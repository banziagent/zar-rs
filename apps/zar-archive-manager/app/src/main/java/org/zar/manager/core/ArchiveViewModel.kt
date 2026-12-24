package org.zar.manager.core

import android.annotation.SuppressLint
import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.LiveData
import androidx.lifecycle.MutableLiveData
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import org.json.JSONObject
import org.zar.manager.model.*
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

sealed interface ArchiveInput {
    data class Files(val uris: List<Uri>) : ArchiveInput
    data class Folder(val uri: Uri) : ArchiveInput
}

class ArchiveViewModel(application: Application) : AndroidViewModel(application) {
    // Application context is process-safe; no Activity reference is retained.
    @SuppressLint("StaticFieldLeak")
    internal val context = application.applicationContext
    internal val settingsStore = SettingsStore(context)
    internal val io = SafIo(context)
    internal var passwords = PasswordStore()
    internal val runner = OperationRunner()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val stateLock = Any()
    private var currentState = ArchiveUiState(
        recents = settingsStore.recents(),
        settings = settingsStore.load(),
    )
    private val _state = MutableLiveData(currentState)
    val state: LiveData<ArchiveUiState> = _state
    val progress = runner.progress
    val events = runner.events
    val overwriteRequests = runner.overwriteRequests

    fun snapshot(): ArchiveUiState = synchronized(stateLock) { currentState }
    fun isBusy(): Boolean = runner.busy

    internal fun update(transform: (ArchiveUiState) -> ArchiveUiState) {
        val updated = synchronized(stateLock) {
            currentState = transform(currentState)
            currentState
        }
        _state.postValue(updated)
    }

    fun status(message: String) = update { it.copy(status = message, error = null) }
    fun error(message: String) = update { it.copy(status = message, error = message) }
    fun navigate(screen: Screen) = update { it.copy(screen = screen, error = null) }
    fun navigateTo(directory: String) = update {
        it.copy(currentDirectory = directory, selectedPaths = emptySet(), error = null)
    }
    fun setQuery(query: String) = update { it.copy(query = query) }
    fun toggleSelection(path: String, selected: Boolean) = update {
        val paths = it.selectedPaths.toMutableSet()
        if (selected) paths.add(path) else paths.remove(path)
        it.copy(selectedPaths = paths)
    }
    fun clearSelection() = update { it.copy(selectedPaths = emptySet()) }

    fun updateSettings(settings: AppSettings) {
        settingsStore.save(settings)
        update { it.copy(settings = settings) }
    }

    internal fun addRecent(uri: Uri, name: String) {
        val recent = RecentArchive(uri.toString(), name, System.currentTimeMillis())
        val recents = (snapshot().recents.filter { it.uri != recent.uri } + recent)
            .sortedByDescending { it.lastOpened }.take(20)
        settingsStore.saveRecents(recents)
        update { it.copy(recents = recents) }
    }

    fun removeRecent(recent: RecentArchive) {
        val recents = snapshot().recents.filter { it.uri != recent.uri }
        settingsStore.saveRecents(recents)
        update { it.copy(recents = recents) }
        try {
            context.contentResolver.releasePersistableUriPermission(
                Uri.parse(recent.uri),
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
        } catch (_: SecurityException) {
        }
    }

    internal fun runOperation(
        label: String,
        work: (java.util.concurrent.atomic.AtomicBoolean) -> Unit,
    ) {
        if (isBusy()) {
            status("Another operation is already running.")
            return
        }
        runner.run(label, work, { }, { message, cancelled ->
            if (cancelled) status("Operation cancelled: $label")
            else {
                error(message)
                runner.event(ArchiveEvent.Kind.ERROR, message)
            }
        })
    }

    internal fun loadSnapshot(
        file: File,
        displayName: String,
        sourceUri: String?,
        dirty: Boolean,
        selectedCommit: String? = null,
        cancelled: AtomicBoolean = AtomicBoolean(false),
    ): ArchiveSnapshot {
        val info = runner.execute(
            "info_archive", Requests.read(file, passwords), cancelled, callbacksSupported = false,
        )
        val commits = ArchiveJson.commits(info)
        val selected = selectedCommit ?: commits.lastOrNull()?.id
        val listing = runner.execute(
            "list_archive",
            Requests.read(file, passwords, selected, details = true),
            cancelled,
            callbacksSupported = false,
        )
        return ArchiveSnapshot(
            file = file,
            sourceUri = sourceUri,
            displayName = displayName,
            entries = ArchiveJson.entries(listing),
            commits = commits,
            selectedCommit = selected,
            dirty = dirty,
        )
    }

    fun openArchive(uri: Uri, password: String = "") {
        val previousPasswords = passwords.copy()
        runOperation("Open archive") { cancelled ->
            val staged = File.createTempFile("zar-open-", ".zar", context.cacheDir)
            try {
                io.copyUriToFile(uri, staged, cancelled)
                passwords = PasswordStore()
                if (password.isNotEmpty()) passwords.setDefault(password)
                val name = io.displayName(uri)
                val loaded = loadSnapshot(staged, name, uri.toString(), dirty = false, cancelled = cancelled)
                addRecent(uri, name)
                update {
                    it.copy(
                        archive = loaded,
                        screen = Screen.CONTENTS,
                        currentDirectory = "",
                        selectedPaths = emptySet(),
                        query = "",
                        status = "${loaded.entries.size} entries loaded.",
                        error = null,
                    )
                }
            } catch (exception: Exception) {
                staged.delete()
                passwords = previousPasswords
                throw exception
            }
        }
    }

    fun createArchive(input: ArchiveInput, destination: Uri, options: CreateOptions) {
        val previousPasswords = passwords.copy()
        runOperation("Create archive") { cancelled ->
            val staged = stageInput(input, cancelled)
            val archive = File(context.cacheDir, "zar-create-${UUID.randomUUID()}.zar")
            var keepArchive = false
            try {
                val request = Requests.create(archive, staged.paths, options)
                runner.execute("create_archive", request, cancelled, callbacksSupported = true)
                io.copyFileToUri(archive, destination, cancelled)
                passwords = PasswordStore()
                if (options.encrypt) passwords.setDefault(options.password)
                val name = io.displayName(destination)
                val loaded = loadSnapshot(
                    archive, name, destination.toString(), dirty = false, cancelled = cancelled,
                )
                addRecent(destination, name)
                keepArchive = true
                update {
                    it.copy(
                        archive = loaded,
                        screen = Screen.CONTENTS,
                        currentDirectory = "",
                        selectedPaths = emptySet(),
                        status = "Archive created with ${loaded.entries.size} entries.",
                        error = null,
                    )
                }
            } finally {
                staged.directory.deleteRecursively()
                if (staged.releaseUri != null) {
                    io.releasePermission(staged.releaseUri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                if (!keepArchive) {
                    archive.delete()
                    passwords = previousPasswords
                }
            }
        }
    }

    internal data class StagedInput(
        val directory: File,
        val paths: List<String>,
        val releaseUri: Uri? = null,
    )

    internal fun stageInput(input: ArchiveInput, cancelled: AtomicBoolean): StagedInput {
        val directory = File(context.cacheDir, "zar-input-${UUID.randomUUID()}")
        if (!directory.mkdir()) throw IOException("Could not create temporary input folder")
        return try {
            when (input) {
                is ArchiveInput.Files -> {
                    val names = mutableSetOf<String>()
                    val paths = input.uris.map { uri ->
                        val name = SafIo.uniqueStagedInputName(io.displayName(uri), names)
                        val staged = File(directory, name)
                        io.copyUriToFile(uri, staged, cancelled)
                        staged.absolutePath
                    }
                    StagedInput(directory, paths)
                }
                is ArchiveInput.Folder -> {
                    val folder = androidx.documentfile.provider.DocumentFile.fromTreeUri(context, input.uri)
                    val name = SafIo.uniqueStagedInputName(folder?.name ?: "input", mutableSetOf())
                    val staged = File(directory, name)
                    io.copyTreeToDirectory(input.uri, staged, cancelled)
                    StagedInput(directory, listOf(staged.absolutePath), input.uri)
                }
            }
        } catch (exception: Exception) {
            directory.deleteRecursively()
            throw exception
        }
    }


    fun cancelOperation() = runner.cancel()

    fun saveCurrent(destination: Uri? = null, onComplete: () -> Unit = { }) {
        val archive = snapshot().archive
        if (archive == null) {
            status("No archive is open.")
            return
        }
        val target = destination ?: archive.sourceUri?.let { Uri.parse(it) }
        if (target == null) {
            status("Choose Save as to select a destination.")
            return
        }
        runOperation("Save archive") { cancelled ->
            io.copyFileToUri(archive.file, target, cancelled)
            val name = io.displayName(target)
            if (destination != null) addRecent(target, name)
            update {
                it.copy(
                    archive = archive.copy(
                        sourceUri = target.toString(),
                        displayName = name,
                        dirty = false,
                    ),
                    status = "Archive saved.",
                    error = null,
                )
            }
            mainHandler.post(onComplete)
        }
    }

    fun closeArchive() {
        if (isBusy()) return
        val archive = snapshot().archive
        archive?.file?.delete()
        passwords.clear()
        update {
            it.copy(
                archive = null,
                screen = Screen.HOME,
                currentDirectory = "",
                selectedPaths = emptySet(),
                query = "",
                status = "Archive closed.",
                error = null,
            )
        }
    }

    fun refresh() {
        val archive = snapshot().archive ?: return
        runOperation("Refresh archive") { cancelled ->
            val loaded = loadSnapshot(
                archive.file,
                archive.displayName,
                archive.sourceUri,
                archive.dirty,
                archive.selectedCommit,
                cancelled,
            )
            update { it.copy(archive = loaded, status = "Archive refreshed.", error = null) }
        }
    }

    fun selectCommit(commit: String) {
        val archive = snapshot().archive ?: return
        runOperation("Open commit") { cancelled ->
            val loaded = loadSnapshot(
                archive.file,
                archive.displayName,
                archive.sourceUri,
                archive.dirty,
                commit,
                cancelled,
            )
            update {
                it.copy(
                    archive = loaded,
                    screen = Screen.CONTENTS,
                    currentDirectory = "",
                    selectedPaths = emptySet(),
                    status = "Showing commit ${loaded.selectedCommit}.",
                    error = null,
                )
            }
        }
    }

    fun setDefaultPassword(password: String) {
        passwords.setDefault(password)
        refresh()
    }

    fun setCommitPassword(commit: String, password: String) {
        passwords.setCommitPassword(commit, password)
        refresh()
    }

    override fun onCleared() {
        runner.close()
        snapshot().archive?.file?.delete()
        passwords.clear()
        super.onCleared()
    }

    companion object {
        fun factory(application: Application): ViewModelProvider.Factory =
            object : ViewModelProvider.Factory {
                @Suppress("UNCHECKED_CAST")
                override fun <T : ViewModel> create(modelClass: Class<T>): T {
                    require(modelClass.isAssignableFrom(ArchiveViewModel::class.java))
                    return ArchiveViewModel(application) as T
                }
            }
    }
}

