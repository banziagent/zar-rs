package org.zar.manager.ui

import android.text.Editable
import android.text.TextWatcher
import android.view.View
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import org.zar.manager.core.*
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.ArchiveLogic

private var restoreSearchFocus = false

internal fun MainActivity.contentsScreen(): View {
    val state = model.snapshot()
    val archive = state.archive ?: return emptyScreen("No archive open", "Open an archive to browse its contents.")
    val root = verticalContent(12)
    root.addMatch(text(archive.displayName, 22f))
    root.addMatch(text(
        "Commit ${archive.selectedCommit ?: "latest"} · ${archive.entries.size} entries" +
            if (archive.dirty) " · Unsaved changes" else "",
        13f,
        muted = true,
    ))
    val (searchLayout, search) = input("Filter visible entries", state.query)
    search.addTextChangedListener(object : TextWatcher {
        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
        override fun afterTextChanged(s: Editable?) {
            restoreSearchFocus = true
            model.setQuery(s?.toString().orEmpty())
        }
    })
    root.addMatch(searchLayout)
    root.addMatch(breadcrumbs(archive.displayName, state.currentDirectory))
    val actions = rowContent()
    actions.addRow(actionButton("Extract", { pickers.extract() }))
    actions.addRow(actionButton("Add files", { pickers.addFiles() }))
    root.addMatch(actions)
    val selectionActions = rowContent()
    val hasSelection = state.selectedPaths.isNotEmpty()
    selectionActions.addRow(actionButton("Remove selected", hasSelection) {
        val paths = state.selectedPaths.toList()
        showConfirmation(this, "Remove entries", "Remove ${paths.size} selected entries in a new commit?", "Remove") {
            model.removeEntries(paths)
        }
    })
    selectionActions.addRow(actionButton("Rename", hasSelection && state.selectedPaths.size == 1) {
        val path = state.selectedPaths.first()
        showRenameDialog(this, path) { model.renameEntry(path, it) }
    })
    selectionActions.addRow(actionButton("Clear", hasSelection) { model.clearSelection() })
    root.addMatch(selectionActions)
    val visible = ArchiveLogic.entriesInDirectory(archive.entries, state.currentDirectory, state.query)
    if (visible.isEmpty()) {
        root.addMatch(text("No entries match this folder and filter.", 14f, muted = true))
    } else {
        val list = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@contentsScreen)
            adapter = EntryAdapter(
                { entry -> model.navigateTo(entry.path) },
                { entry, selected -> model.toggleSelection(entry.path, selected) },
                { entry -> showEntryDetails(entry) },
            ).also {
                it.submit(
                    visible,
                    ArchiveLogic.summarizeDirectories(archive.entries),
                    state.selectedPaths,
                    state.settings.iconTheme,
                    model.isBusy(),
                )
            }
        }
        root.addView(list, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ))
    }
    if (restoreSearchFocus) {
        restoreSearchFocus = false
        search.requestFocus()
        search.setSelection(search.text?.length ?: 0)
    }
    return root
}

private fun MainActivity.breadcrumbs(archiveName: String, directory: String): View {
    val row = rowContent()
    fun add(label: String, path: String, current: Boolean) {
        val button = button(label, { if (!current) model.navigateTo(path) }, !model.isBusy() && !current)
        row.addView(button)
    }
    add(archiveName, "", directory.isEmpty())
    var path = ""
    directory.split('/').filter { it.isNotEmpty() }.forEachIndexed { index, segment ->
        path = if (path.isEmpty()) segment else "$path/$segment"
        add("› $segment", path, index == directory.split('/').lastIndex)
    }
    return HorizontalScrollView(this).apply {
        isHorizontalScrollBarEnabled = false
        addView(row)
    }
}

private fun MainActivity.showEntryDetails(entry: ArchiveEntry) {
    val details = buildString {
        appendLine("Path: ${entry.path}")
        appendLine("Type: ${entry.type}")
        appendLine("Size: ${entry.size} bytes")
        entry.details?.let {
            appendLine("Compressed size: ${it.compressedSize ?: "unknown"}")
            appendLine("Compression ratio: ${it.compressionRatio ?: "unknown"}")
            appendLine("Owner: ${it.owner ?: "unknown"}")
            appendLine("Group: ${it.group ?: "unknown"}")
            appendLine("Permissions: ${it.permissions ?: "unknown"}")
            appendLine("Source commit: ${it.sourceCommit ?: "unknown"}")
        }
    }
    showTextDialog(this, entry.name, details)
}
