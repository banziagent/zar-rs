package org.zar.manager.ui

import android.view.View
import org.zar.manager.core.*
import org.zar.manager.model.Screen

internal fun MainActivity.toolsScreen(): View {
    val state = model.snapshot()
    if (state.archive == null) return emptyScreen("No archive open", "Open an archive to use archive tools.")
    val content = verticalContent(20)
    content.addMatch(text("Archive tools", 26f))
    content.addMatch(text("Modify", 20f))
    content.addMatch(actionButton("Add files", { pickers.addFiles() }))
    content.addMatch(actionButton("Add folder", { pickers.addFolder() }))
    content.addMatch(actionButton("Extract", { pickers.extract() }))
    content.addMatch(actionButton("Save", { model.saveCurrent() }))
    content.addMatch(actionButton("Save as", { pickers.saveAs() }))
    content.addMatch(text("Inspect and search", 20f))
    content.addMatch(actionButton("Test archive", { showTestDialog() }))
    content.addMatch(actionButton("Benchmark archive", {
        showBenchmarkDialog(this, defaultCreateOptions(model.snapshot().settings)) { options ->
            model.benchmarkArchive(options)
        }
    }))
    content.addMatch(actionButton("Find in files", {
        showFindDialog(this, state.archive!!.commits) { filter, pattern, before, after, commit ->
            model.grepArchive(filter, pattern, before, after, commit)
        }
    }))
    content.addMatch(actionButton("Archive information", { model.archiveInformation() }))
    content.addMatch(actionButton("Information with blocks", { model.archiveInformation(includeBlocks = true) }))
    content.addMatch(actionButton("Cross-commit references", { model.crossCommitReferences() }))
    content.addMatch(actionButton("Compare commits", { showHistoryDialog(this, HistoryAction.DIFF, state.archive!!.commits) { input ->
        model.diffCommits(input.from, input.to)
    } }))
    content.addMatch(text("Metadata and conversion", 20f))
    content.addMatch(actionButton("Read custom metadata", { model.readMetadata() }))
    content.addMatch(actionButton("Edit custom metadata", { model.editMetadata() }))
    content.addMatch(actionButton("Export archive", { pickers.export() }))
    content.addMatch(actionButton("History actions", { model.navigate(Screen.HISTORY) }))
    return scrollContent(content)
}

private fun MainActivity.showTestDialog() = withArchive {
    val dialog = FormDialog(this, "Test archive", "Test")
    val recover = check("Attempt recovery of readable data", false)
    dialog.form.addMatch(recover)
    dialog.form.addMatch(text(
        "Testing validates commits and blocks. Recovery can mark recoverable data but does not guarantee a complete archive.",
        13f,
        muted = true,
    ))
    dialog.show {
        model.checkArchive(recover.isChecked)
        null
    }
}
