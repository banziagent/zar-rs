package org.zar.manager.ui

import android.content.Context
import android.app.AlertDialog
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import com.google.android.material.color.MaterialColors
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import java.lang.ref.WeakReference

class FormDialog(
    private val context: Context,
    title: String,
    positiveLabel: String = "Apply",
) {
    val form = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(context.dp(20), context.dp(8), context.dp(20), context.dp(4))
    }
    private val errorView = context.text("", 14f).apply {
        setTextColor(MaterialColors.getColor(this, android.R.attr.colorError))
        visibility = View.GONE
    }
    private val scroll = ScrollView(context).apply {
        isFillViewport = true
        val container = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        container.addView(form)
        container.addView(errorView)
        addView(container)
    }
    private val dialog = MaterialAlertDialogBuilder(context)
        .setTitle(title)
        .setView(scroll)
        .setNegativeButton("Cancel", null)
        .setPositiveButton(positiveLabel, null)
        .create()

    fun show(onSubmit: (LinearLayout) -> String?) {
        active = WeakReference(this)
        dialog.setOnDismissListener { if (active?.get() === this) active = null }
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val error = onSubmit(form)
                if (error == null) {
                    dialog.dismiss()
                } else {
                    errorView.text = error
                    errorView.contentDescription = error
                    errorView.visibility = View.VISIBLE
                }
            }
        }
        dialog.show()
    }

    companion object {
        private var active: WeakReference<FormDialog>? = null
        fun cancelActive() {
            active?.get()?.dialog?.dismiss()
            active = null
        }
    }

    fun setBusy(busy: Boolean) {
        active = WeakReference(this)
        dialog.setCancelable(!busy)
        dialog.setCanceledOnTouchOutside(!busy)
        dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.isEnabled = !busy
        dialog.getButton(AlertDialog.BUTTON_NEGATIVE)?.isEnabled = !busy
    }
}

fun showTextDialog(context: Context, title: String, message: String) {
    val content = context.verticalContent(20)
    content.addMatch(context.text(message, 14f, monospace = true).apply {
        setTextIsSelectable(true)
    })
    MaterialAlertDialogBuilder(context)
        .setTitle(title)
        .setView(context.scrollContent(content))
        .setPositiveButton("Close", null)
        .show()
}

fun showConfirmation(
    context: Context,
    title: String,
    message: String,
    confirmLabel: String = "Confirm",
    onConfirm: () -> Unit,
) {
    val content = context.verticalContent(20)
    content.addMatch(context.text(message, 16f))
    MaterialAlertDialogBuilder(context)
        .setTitle(title)
        .setView(content)
        .setNegativeButton("Cancel", null)
        .setPositiveButton(confirmLabel) { _, _ -> onConfirm() }
        .show()
}

fun showAbout(context: Context) {
    val content = context.verticalContent(24)
    content.addMatch(context.text("ZAR Archive Manager", 24f))
    content.addMatch(context.text("Version 1.0 · Android", 14f, muted = true))
    content.addMatch(context.text(
        "Create, inspect, modify, verify, and extract ZAR archives with history, deduplication, compression, and authenticated encryption.",
        16f,
    ))
    content.addMatch(context.text(
        "Built with the ZAR Android JNI binding. Archive data stays on your device; passwords are kept only for the current session.",
        14f,
        muted = true,
    ))
    MaterialAlertDialogBuilder(context)
        .setTitle("About")
        .setView(context.scrollContent(content))
        .setPositiveButton("Close", null)
        .show()
}
