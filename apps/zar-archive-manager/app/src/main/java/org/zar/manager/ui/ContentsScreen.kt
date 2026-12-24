package org.zar.manager.ui

import android.text.Editable
import android.text.TextUtils
import android.text.TextWatcher
import android.text.format.Formatter
import android.view.View
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import org.zar.manager.R
import org.zar.manager.core.*
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.ArchiveLogic
import java.text.DateFormat
import java.util.Date
import java.util.Locale

private var restoreSearchFocus = false

internal fun MainActivity.contentsScreen(): View {
    val state = model.snapshot()
    val archive = state.archive ?: return emptyScreen("No archive open", "Open an archive to browse its contents.")
    val root = verticalContent(16)
    root.addView(text(archive.displayName, 22f, bold = true).apply {
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
    })
    val chips = mutableListOf<View>()
    chips += chip("Commit ${archive.selectedCommit ?: "latest"}")
    chips += chip("${archive.entries.size} entries")
    if (archive.dirty) {
        chips += chip(
            "Unsaved changes",
            com.google.android.material.R.attr.colorTertiaryContainer,
            com.google.android.material.R.attr.colorOnTertiaryContainer,
        )
    }
    root.addMatch(actionRow(chips), top = 8)

    val (searchLayout, search) = input(
        "Filter entries",
        state.query,
        helper = "Filter by entry name or archive path",
    )
    searchLayout.setStartIconDrawable(R.drawable.ic_search)
    searchLayout.setStartIconContentDescription("Filter entries")
    search.addTextChangedListener(object : TextWatcher {
        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
        override fun afterTextChanged(s: Editable?) {
            restoreSearchFocus = true
            model.setQuery(s?.toString().orEmpty())
        }
    })
    root.addMatch(searchLayout, top = 12)
    root.addMatch(breadcrumbs(archive.displayName, state.currentDirectory), top = 4)

    val actions = mutableListOf<View>()
    actions += button(
        "Extract", { pickers.extract() }, !model.isBusy(), icon = R.drawable.ic_extract,
    )
    actions += button(
        "Add files", { pickers.addFiles() }, !model.isBusy(),
        ButtonEmphasis.TONAL, R.drawable.ic_add,
    )
    if (archive.dirty) {
        actions += button(
            "Save changes", { model.saveCurrent() }, !model.isBusy(), icon = R.drawable.ic_save,
        )
    }
    root.addMatch(actionRow(actions), top = 8)

    val hasSelection = state.selectedPaths.isNotEmpty()
    if (hasSelection) {
        val selection = verticalContent(0)
        val selectionHeader = rowContent()
        selectionHeader.addView(text("${state.selectedPaths.size} selected", 16f, bold = true),
            LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
        )
        selectionHeader.addView(iconButton(
            R.drawable.ic_close, "Clear selection", !model.isBusy(),
        ) { model.clearSelection() })
        selection.addView(selectionHeader)
        selection.addMatch(text(
            if (state.selectedPaths.size == 1) "Choose an action for this entry."
            else "Choose an action for these entries.",
            13f,
            muted = true,
        ), top = 2)
        val remove = button(
            "Remove",
            {
                val paths = state.selectedPaths.toList()
                showConfirmation(this, "Remove entries", "Remove ${paths.size} selected entries in a new commit?", "Remove", destructive = true) {
                    model.removeEntries(paths)
                }
            },
            !model.isBusy(),
            ButtonEmphasis.OUTLINED,
            R.drawable.ic_delete,
        ).apply { setTextColor(themeColor(android.R.attr.colorError)) }
        val rename = button(
            "Rename",
            {
                val path = state.selectedPaths.first()
                showRenameDialog(this, path) { model.renameEntry(path, it) }
            },
            !model.isBusy() && state.selectedPaths.size == 1,
            ButtonEmphasis.TEXT,
            R.drawable.ic_edit,
        )
        selection.addMatch(actionRow(listOf(remove, rename)), top = 8)
        root.addMatch(card(
            selection,
            containerAttribute = com.google.android.material.R.attr.colorSecondaryContainer,
        ), top = 8)
    }

    val visible = ArchiveLogic.entriesInDirectory(archive.entries, state.currentDirectory, state.query)
    if (visible.isEmpty()) {
        val filtering = state.query.isNotBlank()
        val emptyAction = if (filtering) {
            button("Clear filter", { model.setQuery("") }, emphasis = ButtonEmphasis.TEXT)
        } else {
            null
        }
        root.addMatch(emptyState(
            if (filtering) "No matching entries" else "This folder is empty",
            if (filtering) "Try a different name or path, or clear the current filter."
            else "Add files to this archive or choose another folder.",
            if (filtering) R.drawable.ic_search else R.drawable.ic_folder_flat,
            emptyAction,
        ), top = 12)
    } else {
        val list = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@contentsScreen)
            clipToPadding = false
            setPadding(0, 0, 0, dp(16))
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
        ).apply { topMargin = dp(8) })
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
    var first = true
    fun add(label: String, path: String, current: Boolean) {
        if (!first) {
            row.addView(text("›", 18f, muted = true).apply {
                setPadding(dp(4), 0, dp(4), 0)
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            })
        }
        val crumb = button(
            label,
            { if (!current) model.navigateTo(path) },
            !model.isBusy(),
            ButtonEmphasis.TEXT,
        ).apply {
            if (current) {
                isClickable = false
                setTextColor(themeColor(com.google.android.material.R.attr.colorOnSurface))
                typeface = android.graphics.Typeface.create(typeface, android.graphics.Typeface.BOLD)
                contentDescription = "Current location: $label"
            }
        }
        row.addView(crumb)
        first = false
    }
    val segments = directory.split('/').filter { it.isNotEmpty() }
    add(archiveName, "", segments.isEmpty())
    var path = ""
    segments.forEachIndexed { index, segment ->
        path = if (path.isEmpty()) segment else "$path/$segment"
        add(segment, path, index == segments.lastIndex)
    }
    return HorizontalScrollView(this).apply {
        isHorizontalScrollBarEnabled = false
        overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        addView(row)
    }
}

private fun MainActivity.showEntryDetails(entry: ArchiveEntry) {
    val content = verticalContent(20)
    content.addView(sectionHeader("Entry details", "Metadata recorded in the selected commit."))
    fun addRow(label: String, value: String, monospace: Boolean = false) {
        content.addMatch(keyValueRow(label, value, monospace), top = 4)
        content.addView(divider())
    }
    addRow("Path", entry.path, monospace = true)
    addRow("Type", entry.type.replaceFirstChar { it.uppercase(Locale.getDefault()) })
    val size = if (entry.isDirectory) {
        model.snapshot().archive?.let { archive ->
            ArchiveLogic.summarizeDirectories(archive.entries)[entry.path]?.size
        } ?: entry.size
    } else {
        entry.size
    }
    val formattedSize = Formatter.formatFileSize(this, size.coerceAtLeast(0L))
    addRow("Size", "$formattedSize ($size bytes)")
    entry.details?.let { details ->
        addRow("Compressed size", details.compressedSize?.let {
            "${Formatter.formatFileSize(this, it.coerceAtLeast(0L))} ($it bytes)"
        } ?: "Unknown")
        addRow("Compression ratio", details.compressionRatio?.let {
            String.format(Locale.getDefault(), "%.2f", it)
        } ?: "Unknown")
        addRow("Owner", details.owner ?: "Unknown")
        addRow("Group", details.group ?: "Unknown")
        addRow("Permissions", details.permissions ?: "Unknown", monospace = true)
        addRow("Modified", details.modifiedUnixMillis?.let {
            DateFormat.getDateTimeInstance().format(Date(it))
        } ?: "Unknown")
        addRow("Source commit", details.sourceCommit ?: "Unknown", monospace = true)
    }
    MaterialAlertDialogBuilder(this)
        .setTitle(entry.name)
        .setView(scrollContent(content))
        .setPositiveButton("Close", null)
        .show()
}
