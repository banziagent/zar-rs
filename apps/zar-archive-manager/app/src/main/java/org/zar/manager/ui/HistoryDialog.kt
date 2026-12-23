package org.zar.manager.ui

import android.content.Context
import android.text.InputType
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CommitInfo

enum class HistoryAction { JOIN, REMOVE, UNDO, ENCRYPT, REENCRYPT, DECRYPT, DIFF }

data class HistoryInput(
    val action: HistoryAction,
    val from: String = "",
    val to: String = "",
    val count: Int = 1,
    val newPassword: String = "",
    val strict: Boolean = true,
)

fun showHistoryDialog(
    context: Context,
    action: HistoryAction,
    commits: List<CommitInfo>,
    onSubmit: (HistoryInput) -> Unit,
) {
    val titles = mapOf(
        HistoryAction.JOIN to "Join commits",
        HistoryAction.REMOVE to "Remove commits",
        HistoryAction.UNDO to "Undo trailing commits",
        HistoryAction.ENCRYPT to "Encrypt commits",
        HistoryAction.REENCRYPT to "Re-encrypt commits",
        HistoryAction.DECRYPT to "Decrypt commits",
        HistoryAction.DIFF to "Compare commits",
    )
    val positiveLabels = mapOf(
        HistoryAction.JOIN to "Join",
        HistoryAction.REMOVE to "Remove",
        HistoryAction.UNDO to "Undo",
        HistoryAction.ENCRYPT to "Encrypt",
        HistoryAction.REENCRYPT to "Re-encrypt",
        HistoryAction.DECRYPT to "Decrypt",
        HistoryAction.DIFF to "Compare",
    )
    val dialog = FormDialog(
        context,
        titles.getValue(action),
        positiveLabels.getValue(action),
        destructive = action == HistoryAction.REMOVE || action == HistoryAction.UNDO,
    )
    val form = dialog.form
    form.addMatch(context.text(
        if (action == HistoryAction.UNDO) "Choose how many trailing commits to remove. The first commit is always kept."
        else "Choose the inclusive commit range and review the options before applying.",
        14f,
        muted = true,
    ), top = 0)
    val ids = commits.map { it.id }
    val labels = commits.map { "${it.title} · ${it.id}" }
    val fromField = if (action != HistoryAction.UNDO) context.spinner("From commit (inclusive)", labels, 0) else null
    val toField = if (action != HistoryAction.UNDO) context.spinner(
        "To commit (inclusive)", labels, labels.lastIndex,
    ) else null
    if (fromField != null) {
        form.addMatch(fromField.first); form.addMatch(fromField.second)
        form.addMatch(toField!!.first); form.addMatch(toField.second)
    }
    val countField = if (action == HistoryAction.UNDO) {
        context.input("Number of trailing commits", "1").also {
            it.second.inputType = InputType.TYPE_CLASS_NUMBER
            form.addMatch(it.first)
        }
    } else null
    val needsPassword = action == HistoryAction.JOIN || action == HistoryAction.ENCRYPT || action == HistoryAction.REENCRYPT
    val passwordField = if (needsPassword) {
        context.input(
            if (action == HistoryAction.JOIN) "New password (optional)" else "New password",
            password = true,
        ).also { form.addMatch(it.first) }
    } else null
    val confirmationField = if (needsPassword) {
        context.input("Confirm new password", password = true).also { form.addMatch(it.first) }
    } else null
    val strict = if (action in setOf(HistoryAction.ENCRYPT, HistoryAction.REENCRYPT, HistoryAction.DECRYPT)) {
        context.check("Strict mode (fail when a commit is locked)", true).also { form.addMatch(it) }
    } else null
    if (action == HistoryAction.REMOVE) {
        form.addMatch(context.text("At least one commit must remain.", 13f, muted = true))
    }
    dialog.show {
        val from = fromField?.second?.selectedItemPosition?.let { ids[it] }.orEmpty()
        val to = toField?.second?.selectedItemPosition?.let { ids[it] }.orEmpty()
        val count = countField?.second?.text?.toString()?.toIntOrNull() ?: 1
        val newPassword = passwordField?.second?.text?.toString().orEmpty()
        val error = when {
            action == HistoryAction.UNDO && (count <= 0 || count >= commits.size) ->
                "Enter a positive count and leave the first commit intact."
            action != HistoryAction.UNDO && ArchiveLogic.commitRange(commits, from, to) == null ->
                "Choose a valid inclusive commit range."
            action == HistoryAction.REMOVE && ArchiveLogic.commitRange(commits, from, to)!!.size >= commits.size ->
                "At least one commit must remain."
            action in setOf(HistoryAction.ENCRYPT, HistoryAction.REENCRYPT) && newPassword.isEmpty() ->
                "Enter a new password."
            needsPassword && newPassword != confirmationField?.second?.text?.toString() ->
                "Passwords do not match."
            else -> null
        }
        if (error == null) {
            onSubmit(HistoryInput(
                action = action,
                from = from,
                to = to,
                count = count,
                newPassword = newPassword,
                strict = strict?.isChecked ?: true,
            ))
        }
        error
    }
}
