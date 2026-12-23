package org.zar.manager.ui

import android.content.Context
import android.text.InputType
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CommitInfo
import org.zar.manager.model.FindQuery

fun showFindDialog(
    context: MainActivity,
    commits: List<CommitInfo>,
    onSubmit: (String, String, Int, Int, String) -> Unit,
) {
    val dialog = FormDialog(context, "Find in archive", "Find")
    dialog.form.addMatch(context.sectionHeader(
        "Search files", "Filter by path, then enter text or a regular expression.",
    ), top = 0)
    val (filterLayout, filter) = context.input("File filter (fnmatch)", "*")
    val (patternLayout, pattern) = context.input(
        "Text or regular expression", helper = "Matching is performed on file contents",
    )
    val (beforeLayout, before) = context.input("Context lines before", "0").also {
        it.second.inputType = InputType.TYPE_CLASS_NUMBER
    }
    val (afterLayout, after) = context.input("Context lines after", "0").also {
        it.second.inputType = InputType.TYPE_CLASS_NUMBER
    }
    val ids = listOf("") + commits.map { it.id }
    val labels = listOf("Latest readable commit") + commits.map { "${it.title} · ${it.id}" }
    val (commitLabel, commit) = context.spinner("Commit", labels)
    listOf(filterLayout, patternLayout, beforeLayout, afterLayout, commitLabel, commit).forEach { dialog.form.addMatch(it) }
    dialog.show {
        val beforeCount = before.text.toString().toIntOrNull()
        val afterCount = after.text.toString().toIntOrNull()
        val error = when {
            context.model.isBusy() -> "Wait for the current operation to finish."
            filter.text.isNullOrBlank() -> "Enter a file filter."
            pattern.text.isNullOrBlank() -> "Enter a search pattern."
            beforeCount == null || beforeCount < 0 -> "Context before must be a non-negative integer."
            afterCount == null || afterCount < 0 -> "Context after must be a non-negative integer."
            else -> null
        }
        if (error == null) {
            val selectedCommit = ids[commit.selectedItemPosition]
            showFindResultsDialog(context, FindQuery(
                archiveName = context.model.snapshot().archive?.displayName ?: "Archive",
                fileFilter = filter.text.toString(),
                pattern = pattern.text.toString(),
                before = beforeCount!!,
                after = afterCount!!,
                commit = selectedCommit,
            ))
            onSubmit(
                filter.text.toString(), pattern.text.toString(),
                beforeCount!!, afterCount!!, selectedCommit,
            )
        }
        error
    }
}

fun showExportDialog(context: Context, onSubmit: (String, String) -> Unit) {
    val dialog = FormDialog(context, "Export archive", "Continue")
    dialog.form.addMatch(context.sectionHeader(
        "Export options", "Choose an output method and optional password before selecting a destination.",
    ), top = 0)
    val methods = listOf(
        "deflate", "deflate64", "bzip2", "zstandard", "xz", "ppmd", "lzma",
        "lzma2", "rar", "brotli", "lz4", "copy", "gzip",
    )
    val (methodLabel, method) = context.spinner("Compression method", methods, 0)
    val (passwordLayout, password) = context.input("Output password (optional)", password = true)
    val (confirmationLayout, confirmation) = context.input("Confirm output password", password = true)
    dialog.form.addMatch(methodLabel); dialog.form.addMatch(method)
    dialog.form.addMatch(passwordLayout); dialog.form.addMatch(confirmationLayout)
    dialog.form.addMatch(context.text(
        "ZIP and RAR output passwords are supported by the selected export method. Other methods may ignore or reject encryption.",
        13f,
        muted = true,
    ))
    dialog.show {
        val value = password.text.toString()
        val error = if (value != confirmation.text.toString()) "Passwords do not match." else null
        if (error == null) onSubmit(methods[method.selectedItemPosition], value)
        error
    }
}

fun showRenameDialog(context: Context, currentPath: String, onSubmit: (String) -> Unit) {
    val dialog = FormDialog(context, "Rename entry", "Rename")
    val (pathLayout, path) = context.input(
        "New archive-relative path",
        currentPath,
        helper = "Use forward slashes and avoid empty, '.' or '..' segments",
    )
    dialog.form.addMatch(pathLayout)
    dialog.show {
        val value = path.text.toString().trim()
        val error = if (!ArchiveLogic.validArchivePath(value)) {
            "Enter a canonical relative path without empty, '.' or '..' segments."
        } else null
        if (error == null) onSubmit(value)
        error
    }
}

fun showCommitDetailsDialog(
    context: Context,
    commit: CommitInfo,
    onSubmit: (String, String) -> Unit,
) {
    val dialog = FormDialog(context, "Edit commit ${commit.id}", "Apply")
    dialog.form.addMatch(context.sectionHeader(
        "Commit details", "Leave either field blank to remove its current value.",
    ), top = 0)
    val (nameLayout, name) = context.input("Name (blank removes)", commit.name.orEmpty())
    val (descriptionLayout, description) = context.input(
        "Description (blank removes)", commit.description.orEmpty(), multiline = true,
    )
    dialog.form.addMatch(nameLayout); dialog.form.addMatch(descriptionLayout)
    dialog.show {
        val nameValue = name.text.toString().trim()
        val descriptionValue = description.text.toString()
        val error = ArchiveLogic.validateCommitName(nameValue)
            ?: ArchiveLogic.validateDescription(descriptionValue)
        if (error == null) onSubmit(nameValue, descriptionValue)
        error
    }
}
