package org.zar.manager.ui

import android.content.Context
import org.json.JSONObject
import org.zar.manager.R

private data class MetadataRow(
    val key: org.zar.manager.ui.MetadataKey,
    val value: org.zar.manager.ui.MetadataValue,
    val type: android.widget.Spinner,
    val remove: android.widget.CheckBox?,
)

private data class MetadataKey(val layout: com.google.android.material.textfield.TextInputLayout, val edit: com.google.android.material.textfield.TextInputEditText)
private data class MetadataValue(val layout: com.google.android.material.textfield.TextInputLayout, val edit: com.google.android.material.textfield.TextInputEditText)

fun showMetadataDialog(
    context: Context,
    initial: JSONObject,
    onSubmit: (JSONObject, List<String>) -> Unit,
) {
    val dialog = FormDialog(context, "Custom metadata", "Apply")
    val rows = mutableListOf<MetadataRow>()
    val types = listOf("String", "Integer", "Number")
    dialog.form.addMatch(context.sectionHeader(
        "Metadata entries", "Existing keys are read-only. Add a new entry or mark an existing entry for removal.",
    ), top = 0)

    fun addRow(key: String = "", value: String = "", type: Int = 0, existing: Boolean = false) {
        val row = context.verticalContent(0)
        val keyField = context.input("Key", key)
        val valueField = context.input("Value", value)
        keyField.first.isEnabled = !existing
        keyField.second.isEnabled = !existing
        row.addMatch(keyField.first, top = 0)
        row.addMatch(valueField.first, top = 8)
        val (typeLabel, typeSpinner) = context.spinner("Value type", types, type)
        row.addMatch(typeLabel, top = 12)
        row.addMatch(typeSpinner, top = 4)
        val remove = if (existing) context.check("Remove this metadata entry", false) else null
        if (remove != null) row.addMatch(remove, top = 4)
        dialog.form.addMatch(context.card(row, padding = 12), top = 8)
        rows.add(MetadataRow(MetadataKey(keyField.first, keyField.second), MetadataValue(valueField.first, valueField.second), typeSpinner, remove))
    }

    initial.keys().forEach { key ->
        val value = initial.get(key)
        val type = when (value) {
            is Int, is Long -> 1
            is Float, is Double -> 2
            else -> 0
        }
        addRow(key, value.toString(), type, existing = true)
    }
    dialog.form.addMatch(context.button(
        "Add metadata entry", { addRow() }, emphasis = ButtonEmphasis.TONAL, icon = R.drawable.ic_add,
    ), top = 12)
    dialog.form.addMatch(context.card(
        context.text(
            "Values can be strings, signed 64-bit integers, or finite numbers. Updates append a commit and require an unencrypted archive.",
            13f,
            colorAttribute = com.google.android.material.R.attr.colorOnSurfaceVariant,
        ),
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    ), top = 12)
    dialog.show {
        val set = JSONObject()
        val remove = mutableListOf<String>()
        val keys = mutableSetOf<String>()
        var error: String? = null
        for (row in rows) {
            val key = row.key.edit.text.toString().trim()
            if (key.isEmpty()) {
                error = "Metadata keys must not be empty."; break
            }
            if (!keys.add(key)) {
                error = "Duplicate metadata key: $key"; break
            }
            if (row.remove?.isChecked == true) {
                remove.add(key)
                continue
            }
            val value = row.value.edit.text.toString()
            try {
                when (row.type.selectedItemPosition) {
                    1 -> set.put(key, value.toLong())
                    2 -> {
                        val number = value.toDouble()
                        if (!number.isFinite()) throw NumberFormatException("not finite")
                        set.put(key, number)
                    }
                    else -> set.put(key, value)
                }
            } catch (_: NumberFormatException) {
                error = "Invalid numeric value for $key."; break
            }
        }
        if (error == null) onSubmit(set, remove)
        error
    }
}
