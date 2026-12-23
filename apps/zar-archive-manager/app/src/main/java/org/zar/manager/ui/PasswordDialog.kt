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
    val (passwordLayout, password) = context.input(label, password = true)
    val confirmationField = if (confirm) context.input("Confirm password", password = true) else null
    val confirmationLayout = confirmationField?.first
    val confirmation = confirmationField?.second
    dialog.form.addMatch(passwordLayout)
    if (confirmationLayout != null) dialog.form.addMatch(confirmationLayout)
    dialog.form.addMatch(context.text(
        "Passwords are used only for this session and are never saved in preferences or recents.",
        13f,
        muted = true,
    ))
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
