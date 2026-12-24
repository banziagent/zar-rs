package org.zar.manager.ui

import android.text.format.Formatter
import android.view.View
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import org.zar.manager.R
import org.zar.manager.core.*
import org.zar.manager.model.CommitInfo
import java.text.DateFormat
import java.util.Date

internal fun MainActivity.historyScreen(): View {
    val state = model.snapshot()
    val archive = state.archive ?: return emptyScreen("No archive open", "Open an archive to inspect its history.")
    val root = verticalContent(16)
    root.addView(sectionHeader(
        "Commit history",
        "${archive.commits.size} commits · Tap to browse a snapshot. Long-press for details.",
    ))
    val informationActions = actionRow(listOf(
        button(
            "Information", { model.archiveInformation() }, !model.isBusy(),
            ButtonEmphasis.OUTLINED, R.drawable.ic_info,
        ),
        button(
            "References", { model.crossCommitReferences() }, !model.isBusy(),
            ButtonEmphasis.TEXT, R.drawable.ic_history_flat,
        ),
        button(
            "Password",
            {
                showPasswordDialog(this, "Default archive password", required = false) {
                    model.setDefaultPassword(it)
                }
            },
            !model.isBusy(),
            ButtonEmphasis.TEXT,
            R.drawable.ic_lock,
        ),
    ))
    root.addMatch(informationActions, top = 12)

    if (archive.commits.isEmpty()) {
        root.addMatch(emptyState(
            "No commits available",
            "The archive does not contain a readable commit snapshot.",
            R.drawable.ic_history_flat,
        ), top = 12)
    } else {
        val list = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@historyScreen)
            clipToPadding = false
            setPadding(0, 0, 0, dp(8))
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
        root.addView(list, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ).apply { topMargin = dp(8) })
    }

    root.addMatch(sectionHeader(
        "Commit actions", "Range actions apply to the inclusive commits you choose.",
    ), top = 12)
    val remove = button(
        "Remove range", { showHistory(HistoryAction.REMOVE) }, !model.isBusy(),
        ButtonEmphasis.OUTLINED, R.drawable.ic_delete,
    ).apply { setTextColor(themeColor(android.R.attr.colorError)) }
    val actions = listOf(
        button("Join", { showHistory(HistoryAction.JOIN) }, !model.isBusy(), ButtonEmphasis.OUTLINED),
        remove,
        button("Undo", { showHistory(HistoryAction.UNDO) }, !model.isBusy(), ButtonEmphasis.TEXT),
        button("Encrypt", { showHistory(HistoryAction.ENCRYPT) }, !model.isBusy(), ButtonEmphasis.TEXT, R.drawable.ic_lock),
        button("Re-encrypt", { showHistory(HistoryAction.REENCRYPT) }, !model.isBusy(), ButtonEmphasis.TEXT, R.drawable.ic_lock),
        button("Decrypt", { showHistory(HistoryAction.DECRYPT) }, !model.isBusy(), ButtonEmphasis.TEXT, R.drawable.ic_lock),
        button("Compare commits", { showHistory(HistoryAction.DIFF) }, !model.isBusy(), ButtonEmphasis.TEXT),
    )
    root.addMatch(actionRow(actions), top = 8)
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
    content.addView(text(commit.title, 22f, bold = true))
    if (commit.locked) {
        content.addView(chip(
            "Locked",
            com.google.android.material.R.attr.colorErrorContainer,
            com.google.android.material.R.attr.colorOnErrorContainer,
        ), LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { topMargin = dp(8) })
    }
    content.addMatch(keyValueRow("Commit ID", commit.id, monospace = true), top = 12)
    content.addView(divider())
    content.addMatch(keyValueRow(
        "Created",
        commit.createdUnixMillis?.let { DateFormat.getDateTimeInstance().format(Date(it)) }
            ?: "Date unavailable",
    ))
    content.addView(divider())
    content.addMatch(keyValueRow(
        "Archive size",
        Formatter.formatFileSize(this, commit.size.coerceAtLeast(0L)),
    ))
    content.addView(divider())
    content.addMatch(keyValueRow("Encryption", commit.encryptionLabel))
    if (commit.referenceCount != null) {
        content.addView(divider())
        content.addMatch(keyValueRow("References", commit.referenceCount.toString()))
    }
    content.addMatch(sectionHeader(
        "Recorded details", "Select any text to copy it. Long-press the commit to reopen this dialog.",
    ), top = 16)
    content.addMatch(card(
        text(commit.detailsText, 13f, monospace = true).apply { setTextIsSelectable(true) },
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    ), top = 8)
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
