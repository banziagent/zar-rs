package org.zar.manager.ui

import android.content.Context
import android.widget.LinearLayout
import org.json.JSONObject
import org.zar.manager.model.ArchiveJson.nullableString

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

    fun addRow(key: String = "", value: String = "", type: Int = 0, existing: Boolean = false) {
        val row = context.rowContent()
        val keyField = context.input("Key", key)
        val valueField = context.input("Value", value)
        keyField.first.layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        valueField.first.layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        keyField.second.isEnabled = !existing
        val typeSpinner = android.widget.Spinner(context).apply {
            adapter = android.widget.ArrayAdapter(context, android.R.layout.simple_spinner_dropdown_item, types)
            setSelection(type)
            contentDescription = "Metadata value type"
        }
        val remove = if (existing) context.check("Remove", false) else null
        row.addView(keyField.first)
        row.addView(valueField.first)
        row.addView(typeSpinner)
        if (remove != null) row.addView(remove)
        dialog.form.addMatch(row, top = 4)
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
    dialog.form.addMatch(context.button("Add metadata entry", { addRow() }))
    dialog.form.addMatch(context.text(
        "Values can be strings, signed 64-bit integers, or finite numbers. Updates append a commit and require an unencrypted archive.",
        13f,
        muted = true,
    ))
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
