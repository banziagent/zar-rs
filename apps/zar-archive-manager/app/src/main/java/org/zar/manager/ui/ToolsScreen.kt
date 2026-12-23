package org.zar.manager.ui

import android.view.View
import org.zar.manager.R
import org.zar.manager.core.*
import org.zar.manager.model.Screen

internal fun MainActivity.toolsScreen(): View {
    val state = model.snapshot()
    val archive = state.archive ?: return emptyScreen("No archive open", "Open an archive to use archive tools.")
    val busy = model.isBusy()
    val content = verticalContent(20)
    content.addView(sectionHeader(
        "Archive tools", "${archive.displayName} · Inspect, modify, verify, and export the open archive.",
    ))

    content.addMatch(sectionHeader(
        "Modify archive", "Add content, extract files, or write your changes.",
    ), top = 20)
    content.addMatch(actionTile(
        "Add files", "Choose documents to append in a new commit.",
        R.drawable.ic_add, !busy,
    ) { pickers.addFiles() }, top = 8)
    content.addMatch(actionTile(
        "Add folder", "Choose a folder tree to append in a new commit.",
        R.drawable.ic_folder_flat, !busy,
    ) { pickers.addFolder() }, top = 4)
    content.addMatch(actionTile(
        "Extract archive", "Choose a commit, destination, filters, and collision policies.",
        R.drawable.ic_extract, !busy,
    ) { pickers.extract() }, top = 4)
    content.addMatch(actionTile(
        if (archive.dirty) "Save changes" else "Save archive",
        if (archive.dirty) "Write the current unsaved changes to ${archive.displayName}."
        else "Write the current archive to its existing destination.",
        R.drawable.ic_save, !busy,
    ) { model.saveCurrent() }, top = 4)
    content.addMatch(actionTile(
        "Save as", "Choose a new destination for the current archive.",
        R.drawable.ic_save, !busy,
    ) { pickers.saveAs() }, top = 4)

    content.addMatch(sectionHeader(
        "Inspect and search", "Validate, measure, search, and compare archive data.",
    ), top = 20)
    content.addMatch(actionTile(
        "Test archive", "Validate commits and blocks, with optional recovery.",
        R.drawable.ic_info, !busy,
    ) { showTestDialog() }, top = 8)
    content.addMatch(actionTile(
        "Benchmark archive", "Time creation and extraction in private scratch space.",
        R.drawable.ic_tools, !busy,
    ) {
        showBenchmarkDialog(this, defaultCreateOptions(model.snapshot().settings)) { options ->
            model.benchmarkArchive(options)
        }
    }, top = 4)
    content.addMatch(actionTile(
        "Find in files", "Search text or regular expressions with context lines.",
        R.drawable.ic_search, !busy,
    ) {
        showFindDialog(this, archive.commits) { filter, pattern, before, after, commit ->
            model.grepArchive(filter, pattern, before, after, commit)
        }
    }, top = 4)
    content.addMatch(actionTile(
        "Archive information", "Read a concise summary of the open archive.",
        R.drawable.ic_info, !busy,
    ) { model.archiveInformation() }, top = 4)
    content.addMatch(actionTile(
        "Information with blocks", "Include low-level block details in the report.",
        R.drawable.ic_info, !busy,
    ) { model.archiveInformation(includeBlocks = true) }, top = 4)
    content.addMatch(actionTile(
        "Cross-commit references", "Inspect references shared between commits.",
        R.drawable.ic_history_flat, !busy,
    ) { model.crossCommitReferences() }, top = 4)
    content.addMatch(actionTile(
        "Compare commits", "Choose an inclusive range to compare.",
        R.drawable.ic_history_flat, !busy,
    ) {
        showHistoryDialog(this, HistoryAction.DIFF, archive.commits) { input ->
            model.diffCommits(input.from, input.to)
        }
    }, top = 4)

    content.addMatch(sectionHeader(
        "Metadata and conversion", "Read or edit custom values, export, and manage history.",
    ), top = 20)
    content.addMatch(actionTile(
        "Read custom metadata", "Inspect typed custom values stored in the archive.",
        R.drawable.ic_info, !busy,
    ) { model.readMetadata() }, top = 8)
    content.addMatch(actionTile(
        "Edit custom metadata", "Add, update, or remove values in a new commit.",
        R.drawable.ic_edit, !busy,
    ) { model.editMetadata() }, top = 4)
    content.addMatch(actionTile(
        "Export archive", "Choose an output format, destination, and optional password.",
        R.drawable.ic_extract, !busy,
    ) { pickers.export() }, top = 4)
    content.addMatch(actionTile(
        "History actions", "Join, remove, encrypt, decrypt, and compare commits.",
        R.drawable.ic_history_flat, !busy,
    ) { model.navigate(Screen.HISTORY) }, top = 4)
    content.addMatch(View(this).apply { minimumHeight = dp(16) }, top = 8)
    return scrollContent(content)
}

private fun MainActivity.showTestDialog() = withArchive {
    val dialog = FormDialog(this, "Test archive", "Test")
    dialog.form.addMatch(sectionHeader(
        "Validation options", "Check archive integrity before deciding whether recovery is needed.",
    ), top = 0)
    val recover = check("Attempt recovery of readable data", false)
    dialog.form.addMatch(recover)
    dialog.form.addMatch(card(
        text(
            "Testing validates commits and blocks. Recovery can mark recoverable data but does not guarantee a complete archive.",
            13f,
            colorAttribute = com.google.android.material.R.attr.colorOnSurfaceVariant,
        ),
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    ), top = 8)
    dialog.show {
        model.checkArchive(recover.isChecked)
        null
    }
}
