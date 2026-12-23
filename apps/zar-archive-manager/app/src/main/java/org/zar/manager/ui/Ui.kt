package org.zar.manager.ui

import android.content.Context
import android.graphics.Typeface
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import android.widget.CheckBox
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Spinner
import android.widget.TextView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.color.MaterialColors
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import org.zar.manager.core.ArchiveEvent

fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

fun Context.text(
    value: String,
    size: Float = 16f,
    muted: Boolean = false,
    monospace: Boolean = false,
): TextView = TextView(this).apply {
    text = value
    textSize = size
    setTextColor(MaterialColors.getColor(
        this,
        if (muted) com.google.android.material.R.attr.colorOnSurfaceVariant
        else com.google.android.material.R.attr.colorOnSurface,
    ))
    if (monospace) typeface = Typeface.MONOSPACE
    contentDescription = value
}

fun Context.button(
    label: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
): MaterialButton = MaterialButton(this).apply {
    text = label
    isEnabled = enabled
    minHeight = dp(48)
    contentDescription = label
    setOnClickListener { if (isEnabled) onClick() }
}

fun Context.check(label: String, checked: Boolean, enabled: Boolean = true): CheckBox =
    CheckBox(this).apply {
        text = label
        isChecked = checked
        isEnabled = enabled
        minHeight = dp(48)
        contentDescription = label
    }

fun Context.input(
    hint: String,
    value: String = "",
    password: Boolean = false,
    multiline: Boolean = false,
): Pair<TextInputLayout, TextInputEditText> {
    val layout = TextInputLayout(this).apply {
        this.hint = hint
        if (password) endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
    }
    val input = TextInputEditText(layout.context).apply {
        setText(value)
        contentDescription = hint
        if (password) {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            setSingleLine(true)
        } else if (multiline) {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            minLines = 3
            gravity = Gravity.TOP or Gravity.START
        } else {
            inputType = InputType.TYPE_CLASS_TEXT
            setSingleLine(true)
        }
    }
    layout.addView(input)
    return layout to input
}

fun Context.spinner(
    label: String,
    items: List<String>,
    selected: Int = 0,
): Pair<TextView, Spinner> {
    val caption = text(label, 14f, muted = true)
    val spinner = Spinner(this).apply {
        contentDescription = label
        adapter = ArrayAdapter(this@spinner, android.R.layout.simple_spinner_dropdown_item, items)
        setSelection(selected.coerceIn(0, items.lastIndex))
        minimumHeight = dp(48)
    }
    return caption to spinner
}

fun Context.card(content: View): MaterialCardView = MaterialCardView(this).apply {
    radius = dp(3).toFloat()
    cardElevation = 0f
    setContentPadding(dp(12), dp(12), dp(12), dp(12))
    addView(content)
}

fun Context.scrollContent(content: View): ScrollView = ScrollView(this).apply {
    isFillViewport = true
    addView(content, ViewGroup.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ))
}

fun Context.verticalContent(padding: Int = 16): LinearLayout = LinearLayout(this).apply {
    orientation = LinearLayout.VERTICAL
    setPadding(dp(padding), dp(padding), dp(padding), dp(padding))
}

fun Context.rowContent(): LinearLayout = LinearLayout(this).apply {
    orientation = LinearLayout.HORIZONTAL
    gravity = Gravity.CENTER_VERTICAL
}

fun LinearLayout.addMatch(view: View, top: Int = 6) {
    addView(view, LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT,
    ).apply { topMargin = context.dp(top) })
}

fun LinearLayout.addRow(view: View, weight: Float = 1f) {
    addView(view, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, weight))
}

fun ArchiveEvent.Kind.icon(): String = when (this) {
    ArchiveEvent.Kind.MESSAGE -> "✓"
    ArchiveEvent.Kind.RESULT -> "ℹ"
    ArchiveEvent.Kind.ERROR -> "⚠"
    ArchiveEvent.Kind.METADATA -> "ℹ"
}
