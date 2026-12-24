package org.zar.manager.ui

import android.content.Context

fun showPasswordDialog(
    context: Context,
    title: String,
    label: String = "Password",
    confirm: Boolean = false,
    required: Boolean = true,
    onSubmit: (String) -> Unit,
) {
    val dialog = FormDialog(context, title, "Continue")
    val (passwordLayout, password) = context.input(
        label,
        password = true,
        helper = if (required) "Required to continue" else "Leave blank if no password is needed",
    )
    val confirmationField = if (confirm) {
        context.input("Confirm password", password = true, helper = "Must match the password above")
    } else {
        null
    }
    val confirmationLayout = confirmationField?.first
    val confirmation = confirmationField?.second
    dialog.form.addMatch(passwordLayout)
    if (confirmationLayout != null) dialog.form.addMatch(confirmationLayout)
    dialog.form.addMatch(context.card(
        context.text(
            "Passwords are used only for this session and are never saved in preferences or recents.",
            13f,
            colorAttribute = com.google.android.material.R.attr.colorOnPrimaryContainer,
        ),
        containerAttribute = com.google.android.material.R.attr.colorPrimaryContainer,
        stroke = false,
    ), top = 12)
    dialog.show {
        val value = password.text.toString()
        when {
            required && value.isEmpty() -> "Enter a password."
            confirm && value != confirmation?.text?.toString() -> "Passwords do not match."
            else -> {
                onSubmit(value)
                null
            }
        }
    }
}
