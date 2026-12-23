package org.zar.manager.ui

import android.view.View
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import org.zar.manager.core.*
import org.zar.manager.model.CommitInfo

internal fun MainActivity.historyScreen(): View {
    val state = model.snapshot()
    val archive = state.archive ?: return emptyScreen("No archive open", "Open an archive to inspect its history.")
    val root = verticalContent(12)
    root.addMatch(text("Commit history", 24f))
    root.addMatch(text(
        "${archive.commits.size} commits · Select a commit to browse its snapshot. Long-press for details.",
        13f,
        muted = true,
    ))
    val informationActions = rowContent()
    informationActions.addRow(actionButton("Information", { model.archiveInformation() }))
    informationActions.addRow(actionButton("References", { model.crossCommitReferences() }))
    informationActions.addRow(actionButton("Password", {
        showPasswordDialog(this, "Default archive password", required = false) { model.setDefaultPassword(it) }
    }))
    root.addMatch(informationActions)
    val list = RecyclerView(this).apply {
        layoutManager = LinearLayoutManager(this@historyScreen)
        adapter = CommitAdapter(
            { commit -> model.selectCommit(commit.id) },
            { commit ->
                showPasswordDialog(this@historyScreen, "Unlock ${commit.id}") {
                    model.setCommitPassword(commit.id, it)
                }
            },
            { commit -> showCommitDetails(commit) },
        ).also {
            it.submit(
                archive.commits.asReversed(),
                archive.selectedCommit,
                state.settings.iconTheme,
                model.isBusy(),
            )
        }
    }
    root.addView(list, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
    val firstRow = rowContent()
    firstRow.addRow(actionButton("Join", { showHistory(HistoryAction.JOIN) }))
    firstRow.addRow(actionButton("Remove range", { showHistory(HistoryAction.REMOVE) }))
    firstRow.addRow(actionButton("Undo", { showHistory(HistoryAction.UNDO) }))
    root.addMatch(firstRow)
    val secondRow = rowContent()
    secondRow.addRow(actionButton("Encrypt", { showHistory(HistoryAction.ENCRYPT) }))
    secondRow.addRow(actionButton("Re-encrypt", { showHistory(HistoryAction.REENCRYPT) }))
    secondRow.addRow(actionButton("Decrypt", { showHistory(HistoryAction.DECRYPT) }))
    root.addMatch(secondRow)
    root.addMatch(actionButton("Compare commits", { showHistory(HistoryAction.DIFF) }))
    return root
}

private fun MainActivity.showHistory(action: HistoryAction) = withArchive {
    showHistoryDialog(this, action, model.snapshot().archive!!.commits) { input ->
        when (action) {
            HistoryAction.JOIN -> model.joinCommits(input.from, input.to, input.newPassword)
            HistoryAction.REMOVE -> model.removeCommits(input.from, input.to)
            HistoryAction.UNDO -> model.undoCommits(input.count)
            HistoryAction.ENCRYPT -> model.changeEncryption("encrypt", input.from, input.to, input.newPassword, input.strict)
            HistoryAction.REENCRYPT -> model.changeEncryption("reencrypt", input.from, input.to, input.newPassword, input.strict)
            HistoryAction.DECRYPT -> model.changeEncryption("decrypt", input.from, input.to, "", input.strict)
            HistoryAction.DIFF -> model.diffCommits(input.from, input.to)
        }
    }
}

private fun MainActivity.showCommitDetails(commit: CommitInfo) {
    val content = verticalContent(20)
    content.addMatch(text(commit.detailsText, 13f, monospace = true).apply { setTextIsSelectable(true) })
    MaterialAlertDialogBuilder(this)
        .setTitle("Commit ${commit.id}")
        .setView(scrollContent(content))
        .setNegativeButton("Close", null)
        .setPositiveButton("Edit details") { _, _ ->
            showCommitDetailsDialog(this, commit) { name, description ->
                model.updateCommitDetails(commit.id, name, description)
            }
        }
        .show()
}
