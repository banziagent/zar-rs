package org.zar.manager.ui

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.InputType
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import android.widget.CheckBox
import android.widget.HorizontalScrollView
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Spinner
import android.widget.TextView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.checkbox.MaterialCheckBox
import com.google.android.material.color.MaterialColors
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import androidx.core.content.ContextCompat
import androidx.core.view.isNotEmpty
import org.zar.manager.R
import org.zar.manager.core.ArchiveEvent

fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

fun Context.themeColor(attribute: Int): Int {
    val value = TypedValue()
    require(theme.resolveAttribute(attribute, value, true)) { "Missing theme color attribute: $attribute" }
    return if (value.resourceId != 0) ContextCompat.getColor(this, value.resourceId) else value.data
}

enum class ButtonEmphasis { FILLED, TONAL, OUTLINED, TEXT }

fun Context.text(
    value: String,
    size: Float = 16f,
    muted: Boolean = false,
    monospace: Boolean = false,
    bold: Boolean = false,
    colorAttribute: Int? = null,
): TextView = TextView(this).apply {
    text = value
    textSize = size
    val color = colorAttribute ?: if (muted) {
        com.google.android.material.R.attr.colorOnSurfaceVariant
    } else {
        com.google.android.material.R.attr.colorOnSurface
    }
    setTextColor(MaterialColors.getColor(this, color))
    typeface = when {
        monospace && bold -> Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
        monospace -> Typeface.MONOSPACE
        bold -> Typeface.create(typeface, Typeface.BOLD)
        else -> typeface
    }
    includeFontPadding = false
    setLineSpacing(dp(2).toFloat(), 1f)
    contentDescription = value.takeIf { it.isNotBlank() }
}

fun Context.button(
    label: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    emphasis: ButtonEmphasis = ButtonEmphasis.FILLED,
    icon: Int? = null,
): MaterialButton {
    val styleAttribute = when (emphasis) {
        ButtonEmphasis.FILLED -> com.google.android.material.R.attr.materialButtonStyle
        ButtonEmphasis.TONAL -> com.google.android.material.R.attr.materialButtonTonalStyle
        ButtonEmphasis.OUTLINED, ButtonEmphasis.TEXT ->
            com.google.android.material.R.attr.materialButtonOutlinedStyle
    }
    return MaterialButton(this, null, styleAttribute).apply {
        text = label
        isEnabled = enabled
        minHeight = this@button.dp(48)
        minWidth = this@button.dp(48)
        insetTop = 0
        insetBottom = 0
        iconPadding = this@button.dp(8)
        iconSize = this@button.dp(20)
        if (icon != null) setIconResource(icon)
        if (emphasis == ButtonEmphasis.TEXT) {
            backgroundTintList = ColorStateList.valueOf(Color.TRANSPARENT)
            strokeWidth = 0
            setTextColor(this@button.themeColor(androidx.appcompat.R.attr.colorPrimary))
            setIconTint(ColorStateList.valueOf(
                this@button.themeColor(androidx.appcompat.R.attr.colorPrimary),
            ))
            val primary = this@button.themeColor(androidx.appcompat.R.attr.colorPrimary)
            rippleColor = ColorStateList.valueOf(Color.argb(
                32, Color.red(primary), Color.green(primary), Color.blue(primary),
            ))
        }
        contentDescription = label
        setOnClickListener { if (isEnabled) onClick() }
    }
}

fun Context.iconButton(
    icon: Int,
    label: String,
    enabled: Boolean = true,
    onClick: () -> Unit,
): ImageButton = ImageButton(this).apply {
    setImageResource(icon)
    minimumWidth = this@iconButton.dp(48)
    minimumHeight = this@iconButton.dp(48)
    setPadding(this@iconButton.dp(12), this@iconButton.dp(12), this@iconButton.dp(12), this@iconButton.dp(12))
    val background = TypedValue()
    this@iconButton.theme.resolveAttribute(android.R.attr.selectableItemBackgroundBorderless, background, true)
    setBackgroundResource(background.resourceId)
    imageTintList = ColorStateList.valueOf(
        this@iconButton.themeColor(com.google.android.material.R.attr.colorOnSurfaceVariant),
    )
    contentDescription = label
    isEnabled = enabled
    setOnClickListener { if (isEnabled) onClick() }
}

fun Context.check(label: String, checked: Boolean, enabled: Boolean = true): CheckBox =
    MaterialCheckBox(this).apply {
        text = label
        textSize = 16f
        isChecked = checked
        isEnabled = enabled
        minHeight = this@check.dp(48)
        gravity = Gravity.TOP or Gravity.START
        setPadding(this@check.dp(4), this@check.dp(12), this@check.dp(4), this@check.dp(12))
        contentDescription = label
    }

fun Context.input(
    hint: String,
    value: String = "",
    password: Boolean = false,
    multiline: Boolean = false,
    helper: String? = null,
): Pair<TextInputLayout, TextInputEditText> {
    val layout = TextInputLayout(this).apply {
        this.hint = hint
        if (helper != null) this.helperText = helper
        if (password) endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
        setBoxCornerRadii(dp(12).toFloat(), dp(12).toFloat(), dp(12).toFloat(), dp(12).toFloat())
        minimumHeight = dp(56)
    }
    val input = TextInputEditText(layout.context).apply {
        setText(value)
        textSize = 16f
        minHeight = this@input.dp(48)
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
    val caption = text(label, 14f, bold = true, colorAttribute =
        com.google.android.material.R.attr.colorOnSurfaceVariant,
    )
    val spinner = Spinner(this).apply {
        contentDescription = label
        val adapter = ArrayAdapter(this@spinner, R.layout.spinner_item, items)
        adapter.setDropDownViewResource(R.layout.spinner_dropdown_item)
        this.adapter = adapter
        if (items.isNotEmpty()) setSelection(selected.coerceIn(0, items.lastIndex))
        minimumHeight = this@spinner.dp(56)
        setBackgroundResource(R.drawable.bg_spinner)
    }
    return caption to spinner
}

fun Context.card(
    content: View,
    padding: Int = 16,
    containerAttribute: Int = com.google.android.material.R.attr.colorSurface,
    stroke: Boolean = true,
): MaterialCardView = MaterialCardView(this).apply {
    radius = this@card.dp(16).toFloat()
    cardElevation = 0f
    setCardBackgroundColor(this@card.themeColor(containerAttribute))
    strokeWidth = if (stroke) this@card.dp(1) else 0
    strokeColor = this@card.themeColor(com.google.android.material.R.attr.colorOutlineVariant)
    setContentPadding(dp(padding), dp(padding), dp(padding), dp(padding))
    addView(content, ViewGroup.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ))
}

fun Context.listCard(content: View): MaterialCardView = card(content, padding = 0).apply {
    layoutParams = ViewGroup.MarginLayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ).apply { setMargins(0, this@listCard.dp(4), 0, this@listCard.dp(4)) }
}

fun Context.scrollContent(content: View): ScrollView = ScrollView(this).apply {
    isFillViewport = true
    clipToPadding = false
    overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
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
    isBaselineAligned = false
}

fun LinearLayout.addMatch(view: View, top: Int = 8) {
    addView(view, LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT,
    ).apply { topMargin = context.dp(top) })
}

fun LinearLayout.addRow(view: View, weight: Float = 1f) {
    addView(view, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, weight).apply {
        if (this@addRow.isNotEmpty()) marginStart = context.dp(8)
    })
}

fun Context.sectionHeader(title: String, description: String? = null): LinearLayout =
    verticalContent(0).apply {
        addView(text(title, 20f, bold = true))
        if (description != null) addMatch(text(description, 14f, muted = true), top = 4)
    }

fun Context.chip(
    label: String,
    containerAttribute: Int = com.google.android.material.R.attr.colorSecondaryContainer,
    contentAttribute: Int = com.google.android.material.R.attr.colorOnSecondaryContainer,
): TextView = text(label, 12f, bold = true, colorAttribute = contentAttribute).apply {
    background = GradientDrawable().apply {
        cornerRadius = this@chip.dp(32).toFloat()
        setColor(this@chip.themeColor(containerAttribute))
    }
    setPadding(this@chip.dp(10), this@chip.dp(4), this@chip.dp(10), this@chip.dp(4))
    minHeight = this@chip.dp(32)
    gravity = Gravity.CENTER
    maxLines = 1
    ellipsize = TextUtils.TruncateAt.END
}

fun Context.actionRow(actions: List<View>): HorizontalScrollView = HorizontalScrollView(this).apply {
    isHorizontalScrollBarEnabled = false
    overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
    val row = rowContent()
    actions.forEachIndexed { index, action ->
        row.addView(action, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { if (index > 0) marginStart = this@actionRow.dp(8) })
    }
    addView(row)
}

fun Context.actionTile(
    title: String,
    description: String,
    icon: Int? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
): MaterialCardView {
    val labels = verticalContent(0).apply {
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }
    labels.addView(text(title, 16f, bold = true).apply {
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
    })
    labels.addMatch(text(description, 13f, muted = true).apply {
        maxLines = 3
        ellipsize = TextUtils.TruncateAt.END
    }, top = 2)
    val row = rowContent().apply {
        minimumHeight = this@actionTile.dp(72)
        setPadding(this@actionTile.dp(16), this@actionTile.dp(12), this@actionTile.dp(12), this@actionTile.dp(12))
    }
    if (icon != null) {
        row.addView(ImageView(this@actionTile).apply {
            setImageResource(icon)
            imageTintList = ColorStateList.valueOf(this@actionTile.themeColor(
                androidx.appcompat.R.attr.colorPrimary,
            ))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(this@actionTile.dp(40), this@actionTile.dp(40)).apply {
            marginEnd = this@actionTile.dp(12)
        })
    }
    row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
    row.addView(ImageView(this@actionTile).apply {
        setImageResource(R.drawable.ic_chevron_right)
        imageTintList = ColorStateList.valueOf(this@actionTile.themeColor(
            com.google.android.material.R.attr.colorOnSurfaceVariant,
        ))
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(this@actionTile.dp(24), this@actionTile.dp(24)).apply {
        marginStart = this@actionTile.dp(8)
    })
    return listCard(row).apply {
        isEnabled = enabled
        isClickable = enabled
        isFocusable = enabled
        contentDescription = "$title. $description"
        setOnClickListener { if (isEnabled) onClick() }
    }
}

fun Context.emptyState(
    title: String,
    message: String,
    icon: Int = R.drawable.ic_folder_flat,
    action: View? = null,
): MaterialCardView {
    val content = verticalContent(24).apply { gravity = Gravity.CENTER_HORIZONTAL }
    content.addView(ImageView(this@emptyState).apply {
        setImageResource(icon)
        imageTintList = ColorStateList.valueOf(this@emptyState.themeColor(
            androidx.appcompat.R.attr.colorPrimary,
        ))
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(this@emptyState.dp(56), this@emptyState.dp(56)))
    content.addMatch(text(title, 20f, bold = true).apply { gravity = Gravity.CENTER }, top = 16)
    content.addMatch(text(message, 15f, muted = true).apply { gravity = Gravity.CENTER }, top = 8)
    if (action != null) content.addMatch(action, top = 16)
    return card(
        content,
        padding = 8,
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    )
}

fun Context.keyValueRow(label: String, value: String, monospace: Boolean = false): LinearLayout =
    verticalContent(0).apply {
        setPadding(0, this@keyValueRow.dp(8), 0, this@keyValueRow.dp(8))
        addView(text(label, 12f, muted = true, bold = true))
        addMatch(text(value, 15f, monospace = monospace).apply {
            setTextIsSelectable(true)
        }, top = 2)
    }

fun Context.divider(): View = View(this).apply {
    layoutParams = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        this@divider.dp(1),
    ).apply {
        topMargin = this@divider.dp(8)
        bottomMargin = this@divider.dp(8)
    }
    setBackgroundColor(this@divider.themeColor(com.google.android.material.R.attr.colorOutlineVariant))
}

fun View.setEnabledDeep(enabled: Boolean) {
    isEnabled = enabled
    if (this is ViewGroup) {
        for (index in 0 until childCount) getChildAt(index).setEnabledDeep(enabled)
    }
}

fun ArchiveEvent.Kind.icon(): String = when (this) {
    ArchiveEvent.Kind.MESSAGE -> "✓"
    ArchiveEvent.Kind.RESULT -> "ℹ"
    ArchiveEvent.Kind.ERROR -> "⚠"
    ArchiveEvent.Kind.METADATA -> "ℹ"
    ArchiveEvent.Kind.INFORMATION -> "ℹ"
    ArchiveEvent.Kind.FIND_RESULTS -> "⌕"
}
