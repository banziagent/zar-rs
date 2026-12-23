package org.zar.manager.ui

import android.content.Context
import android.content.res.ColorStateList
import android.app.AlertDialog
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import org.zar.manager.R
import java.lang.ref.WeakReference

class FormDialog(
    private val context: Context,
    title: String,
    positiveLabel: String = "Apply",
    private val destructive: Boolean = false,
) {
    val form = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(context.dp(24), context.dp(4), context.dp(24), context.dp(8))
    }
    private val errorView = context.text(
        "",
        14f,
        colorAttribute = com.google.android.material.R.attr.colorOnErrorContainer,
    ).apply {
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
    }
    private val errorCard = context.card(
        errorView,
        padding = 12,
        containerAttribute = com.google.android.material.R.attr.colorErrorContainer,
        stroke = false,
    ).apply {
        visibility = View.GONE
        layoutParams = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { setMargins(context.dp(20), context.dp(8), context.dp(20), context.dp(12)) }
    }
    private val scroll = ScrollView(context).apply {
        isFillViewport = true
        clipToPadding = false
        val container = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        container.addView(form)
        container.addView(errorCard)
        addView(container)
    }
    private val enabledStates = mutableMapOf<View, Boolean>()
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
            if (destructive) {
                dialog.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(
                    context.themeColor(android.R.attr.colorError),
                )
            }
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                errorCard.visibility = View.GONE
                val error = onSubmit(form)
                if (error == null) {
                    dialog.dismiss()
                } else {
                    errorView.text = error
                    errorView.contentDescription = error
                    errorCard.visibility = View.VISIBLE
                    errorView.announceForAccessibility(error)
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

    private fun rememberEnabledStates(view: View) {
        enabledStates[view] = view.isEnabled
        if (view is ViewGroup) {
            for (index in 0 until view.childCount) rememberEnabledStates(view.getChildAt(index))
        }
    }

    private fun restoreEnabledStates(view: View) {
        enabledStates[view]?.let { view.isEnabled = it }
        if (view is ViewGroup) {
            for (index in 0 until view.childCount) restoreEnabledStates(view.getChildAt(index))
        }
    }

    fun setBusy(busy: Boolean) {
        active = WeakReference(this)
        dialog.setCancelable(!busy)
        dialog.setCanceledOnTouchOutside(!busy)
        if (busy) {
            if (enabledStates.isEmpty()) rememberEnabledStates(form)
            form.setEnabledDeep(false)
        } else {
            restoreEnabledStates(form)
            enabledStates.clear()
        }
        dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.isEnabled = !busy
        dialog.getButton(AlertDialog.BUTTON_NEGATIVE)?.isEnabled = !busy
    }
}

fun showTextDialog(context: Context, title: String, message: String, error: Boolean = false) {
    val content = context.verticalContent(20)
    val contentAttribute = if (error) {
        com.google.android.material.R.attr.colorOnErrorContainer
    } else {
        androidx.appcompat.R.attr.colorPrimary
    }
    content.addView(ImageView(context).apply {
        setImageResource(if (error) R.drawable.ic_error else R.drawable.ic_info)
        imageTintList = ColorStateList.valueOf(context.themeColor(contentAttribute))
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(context.dp(48), context.dp(48)).apply {
        gravity = Gravity.CENTER_HORIZONTAL
    })
    val messageView = context.text(
        message,
        14f,
        monospace = !error,
        colorAttribute = if (error) {
            com.google.android.material.R.attr.colorOnErrorContainer
        } else {
            com.google.android.material.R.attr.colorOnSurface
        },
    ).apply { setTextIsSelectable(true) }
    content.addMatch(context.card(
        messageView,
        containerAttribute = if (error) {
            com.google.android.material.R.attr.colorErrorContainer
        } else {
            com.google.android.material.R.attr.colorSurfaceVariant
        },
        stroke = false,
    ), top = 16)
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
    destructive: Boolean = false,
    onConfirm: () -> Unit,
) {
    val content = context.verticalContent(20)
    content.addMatch(context.text(message, 16f))
    val dialog = MaterialAlertDialogBuilder(context)
        .setTitle(title)
        .setView(content)
        .setNegativeButton("Cancel", null)
        .setPositiveButton(confirmLabel) { _, _ -> onConfirm() }
        .create()
    dialog.setOnShowListener {
        if (destructive) {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(
                context.themeColor(android.R.attr.colorError),
            )
        }
    }
    dialog.show()
}

fun showAbout(context: Context) {
    val content = context.verticalContent(24)
    content.addView(ImageView(context).apply {
        setImageResource(R.mipmap.ic_launcher)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(context.dp(88), context.dp(88)).apply {
        gravity = Gravity.CENTER_HORIZONTAL
    })
    content.addMatch(context.text("ZAR Archive Manager", 24f, bold = true).apply {
        gravity = Gravity.CENTER
    }, top = 16)
    content.addMatch(context.text("Version 1.0 · Android", 14f, muted = true).apply {
        gravity = Gravity.CENTER
    }, top = 4)
    content.addMatch(context.text(
        "Create, inspect, modify, verify, and extract ZAR archives with history, deduplication, compression, and authenticated encryption.",
        16f,
    ), top = 20)
    content.addMatch(context.card(
        context.text(
            "Built with the ZAR Android JNI binding. Archive data stays on your device; passwords are kept only for the current session.",
            14f,
            colorAttribute = com.google.android.material.R.attr.colorOnPrimaryContainer,
        ),
        containerAttribute = com.google.android.material.R.attr.colorPrimaryContainer,
        stroke = false,
    ), top = 16)
    MaterialAlertDialogBuilder(context)
        .setTitle("About")
        .setView(context.scrollContent(content))
        .setPositiveButton("Close", null)
        .show()
}
