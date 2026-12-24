package org.zar.manager.ui

import android.app.Dialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.drawable.ColorDrawable
import android.text.TextUtils
import android.text.format.Formatter
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.card.MaterialCardView
import org.zar.manager.R
import org.zar.manager.model.ArchiveInformation
import org.zar.manager.model.ArchiveInformationParser
import org.zar.manager.model.InformationBlock
import org.zar.manager.model.InformationCommit
import org.zar.manager.model.IconTheme
import org.json.JSONArray
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date
import java.util.Locale

internal fun showArchiveInformationDialog(activity: MainActivity, payload: String) {
    val information = try {
        ArchiveInformationParser.parse(payload)
    } catch (_: Exception) {
        showTextDialog(activity, "Archive information", "The information response could not be displayed.", error = true)
        return
    }
    val dialog = Dialog(activity)
    dialog.requestWindowFeature(Window.FEATURE_NO_TITLE)
    val root = activity.verticalContent(0).apply {
        setBackgroundColor(activity.themeColor(android.R.attr.colorBackground))
    }
    val toolbar = MaterialToolbar(activity).apply {
        title = "Archive information"
        subtitle = information.archiveName
        navigationIcon = activity.getDrawable(R.drawable.ic_close)
        navigationContentDescription = "Close archive information"
        setNavigationOnClickListener { dialog.dismiss() }
        setBackgroundColor(activity.themeColor(com.google.android.material.R.attr.colorSurface))
        setTitleTextColor(activity.themeColor(com.google.android.material.R.attr.colorOnSurface))
        setSubtitleTextColor(activity.themeColor(com.google.android.material.R.attr.colorOnSurfaceVariant))
        setContentInsetsRelative(activity.dp(16), activity.dp(16))
        elevation = 0f
    }
    root.addView(toolbar, LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
    ))
    root.addView(activity.informationDivider())

    val content = activity.verticalContent(20)
    content.addView(activity.summaryCard(information))
    content.addMatch(activity.referencesCard(information), top = 16)
    content.addMatch(activity.metadataCard(information), top = 16)
    content.addMatch(activity.sectionHeader(
        "Commits", "The latest commit is expanded. Tap a commit to show or hide its details.",
    ), top = 20)
    val iconTheme = activity.model.snapshot().settings.iconTheme
    information.commits.forEachIndexed { index, commit ->
        content.addMatch(activity.commitCard(commit, index == information.commits.lastIndex, iconTheme), top = 8)
    }
    content.addMatch(View(activity).apply { minimumHeight = activity.dp(16) }, top = 8)
    val scroll = ScrollView(activity).apply {
        isFillViewport = true
        clipToPadding = false
        addView(content, ViewGroup.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ))
    }
    root.addView(scroll, LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
    ))
    root.addView(activity.informationDivider())
    val actions = activity.rowContent().apply {
        gravity = Gravity.END
        setPadding(activity.dp(16), activity.dp(8), activity.dp(16), activity.dp(8))
    }
    actions.addView(activity.button(
        "Close", { dialog.dismiss() }, emphasis = ButtonEmphasis.TONAL, icon = R.drawable.ic_close,
    ))
    root.addView(actions)

    dialog.setContentView(root)
    dialog.setCanceledOnTouchOutside(false)
    dialog.setOnKeyListener { _, keyCode, event ->
        if (shouldCloseInformationDialog(keyCode, event)) {
            dialog.dismiss()
            true
        } else {
            false
        }
    }
    activity.overlayDialog = dialog
    dialog.setOnDismissListener {
        if (activity.overlayDialog === dialog) activity.overlayDialog = null
    }
    dialog.show()
    dialog.window?.setLayout(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.MATCH_PARENT,
    )
    dialog.window?.setBackgroundDrawable(ColorDrawable(
        activity.themeColor(android.R.attr.colorBackground),
    ))
}

internal fun shouldCloseInformationDialog(keyCode: Int, event: KeyEvent): Boolean =
    event.action == KeyEvent.ACTION_UP && event.repeatCount == 0 &&
        keyCode == KeyEvent.KEYCODE_C && event.isAltPressed &&
        !event.isCtrlPressed && !event.isShiftPressed

internal fun Context.informationDivider(): View = View(this).apply {
    setBackgroundColor(themeColor(com.google.android.material.R.attr.colorOutlineVariant))
    layoutParams = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        dp(1),
    )
}

private fun Context.summaryCard(information: ArchiveInformation): MaterialCardView {
    val content = verticalContent(0)
    content.addView(text("Summary", 20f, bold = true))
    addInfoRow(content, "Archive", information.archiveName)
    addInfoRow(content, "Commits", information.commits.size.toString())
    addInfoRow(
        content,
        "Cross-commit references",
        information.referenceCount?.toString() ?: "Unavailable (locked header)",
    )
    addInfoRow(content, "Stored size", formatSize(information.storedSize))
    val uncompressed = information.uncompressedSize
    if (uncompressed == null) {
        addInfoRow(content, "Uncompressed size", "Unavailable (locked header)")
    } else {
        addInfoRow(content, "Uncompressed size", formatSize(uncompressed))
        if (uncompressed > 0L) {
            addRatioRow(content, "Ratio", information.storedSize.toDouble() / uncompressed * 100.0)
        }
    }
    return card(content)
}

private fun Context.referencesCard(information: ArchiveInformation): MaterialCardView {
    val count = information.referenceCount?.toString() ?: "?"
    return informationCollapsibleCard("$count Cross-commit references", defaultExpanded = false) {
        val content = verticalContent(0)
        var visible = 0
        information.commits.forEach { commit ->
            if (!commit.locked) {
                commit.references?.forEach { reference ->
                    addInfoRow(
                        content,
                        "${reference.referencingCommit} → ${reference.sourceCommit}",
                        reference.path,
                        monospace = true,
                    )
                    visible++
                }
            }
        }
        if (information.referenceCount == null) {
            content.addView(text("Unavailable (locked header)", 14f, muted = true))
        } else if (visible == 0) {
            content.addView(text("None visible", 14f, muted = true))
        }
        content
    }
}

private fun Context.metadataCard(information: ArchiveInformation): MaterialCardView {
    val content = verticalContent(0)
    content.addView(text("Custom metadata", 20f, bold = true))
    val metadata = information.metadata
    if (metadata.length() == 0) {
        content.addMatch(text("None", 14f, muted = true), top = 8)
    } else {
        metadata.keys().asSequence().toList().sorted().forEach { key ->
            addInfoRow(content, key, formatMetadataValue(metadata.get(key)))
        }
    }
    return card(content)
}

private fun addInfoRow(
    content: LinearLayout,
    label: String,
    value: String,
    monospace: Boolean = false,
) {
    content.addMatch(content.context.keyValueRow(label, value, monospace), top = 4)
    content.addView(content.context.divider())
}

private fun Context.addRatioRow(content: LinearLayout, label: String, percent: Double) {
    val bounded = percent.coerceIn(0.0, 100.0)
    content.addMatch(text(label, 12f, muted = true, bold = true), top = 8)
    val row = rowContent()
    val progress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
        max = 1000
        this.progress = (bounded * 10.0).toInt()
        progressTintList = ColorStateList.valueOf(themeColor(androidx.appcompat.R.attr.colorPrimary))
        progressBackgroundTintList = ColorStateList.valueOf(themeColor(
            com.google.android.material.R.attr.colorOutlineVariant,
        ))
    }
    row.addView(progress, LinearLayout.LayoutParams(0, dp(8), 1f).apply { marginEnd = dp(12) })
    row.addView(text(formatPercent(bounded), 13f, bold = true))
    content.addMatch(row, top = 4)
    content.addView(divider())
}

private fun Context.formatSize(value: Long): String =
    Formatter.formatFileSize(this, value.coerceAtLeast(0L))

private fun formatPercent(value: Double): String =
    String.format(Locale.getDefault(), "%.1f%%", value)

private fun formatMetadataValue(value: Any?): String = when (value) {
    null, JSONObject.NULL -> "null"
    is JSONObject -> value.toString(2)
    is JSONArray -> value.toString(2)
    else -> value.toString()
}


private fun Context.informationCollapsibleCard(
    title: String,
    defaultExpanded: Boolean,
    badge: View? = null,
    icon: Int? = null,
    bodyProvider: () -> View,
): MaterialCardView {
    val container = verticalContent(0)
    val header = rowContent().apply {
        minimumHeight = dp(56)
        setPadding(dp(16), dp(12), dp(16), dp(12))
        isClickable = true
        isFocusable = true
    }
    if (icon != null) {
        header.addView(ImageView(this).apply {
            setImageResource(icon)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(dp(32), dp(32)).apply { marginEnd = dp(12) })
    }
    header.addView(text(title, 16f, bold = true).apply {
        maxLines = 3
        ellipsize = TextUtils.TruncateAt.END
    }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
    if (badge != null) {
        header.addView(badge, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { marginStart = dp(8) })
    }
    val chevron = ImageView(this).apply {
        setImageResource(R.drawable.ic_chevron_right)
        imageTintList = ColorStateList.valueOf(themeColor(
            com.google.android.material.R.attr.colorOnSurfaceVariant,
        ))
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        rotation = if (defaultExpanded) 90f else 0f
    }
    header.addView(chevron, LinearLayout.LayoutParams(dp(24), dp(24)).apply {
        marginStart = dp(8)
    })
    container.addView(header)
    val bodyContainer = verticalContent(0).apply {
        setPadding(dp(16), 0, dp(16), dp(16))
        visibility = View.GONE
    }
    container.addView(bodyContainer)
    var bodyCreated = false

    fun setExpanded(expanded: Boolean) {
        if (expanded && !bodyCreated) {
            bodyContainer.addView(bodyProvider())
            bodyCreated = true
        }
        bodyContainer.visibility = if (expanded) View.VISIBLE else View.GONE
        chevron.animate().rotation(if (expanded) 90f else 0f).setDuration(150).start()
        header.contentDescription = "$title. ${if (expanded) "Collapse" else "Expand"}"
    }

    header.setOnClickListener { setExpanded(bodyContainer.visibility != View.VISIBLE) }
    if (defaultExpanded) {
        setExpanded(true)
    } else {
        header.contentDescription = "$title. Expand"
    }
    return listCard(container)
}


private fun Context.commitCard(
    commit: InformationCommit,
    defaultExpanded: Boolean,
    iconTheme: IconTheme,
): MaterialCardView {
    val title = "Commit ${commit.id}${commit.name?.let { " - $it" }.orEmpty()} - ${formatSize(commit.size)}"
    val badge = if (commit.locked) {
        chip(
            "Locked",
            com.google.android.material.R.attr.colorErrorContainer,
            com.google.android.material.R.attr.colorOnErrorContainer,
        )
    } else if (commit.headerEncrypted || commit.dataEncrypted) {
        chip("Encrypted")
    } else {
        null
    }
    val icon = if (iconTheme == IconTheme.CRYSTAL) {
        R.drawable.ic_history_crystal
    } else {
        R.drawable.ic_history_flat
    }
    return informationCollapsibleCard(title, defaultExpanded, badge, icon) {
        commitBody(commit)
    }
}

private fun Context.commitBody(commit: InformationCommit): View {
    val content = verticalContent(0)
    if (!commit.locked) {
        commit.description?.let { addInfoRow(content, "Description", it) }
        addInfoRow(
            content,
            "Uncompressed",
            commit.uncompressedSize?.let { formatSize(it) } ?: "Unavailable (encrypted header)",
        )
        commit.createdUnixMillis?.let {
            addInfoRow(content, "Created", DateFormat.getDateTimeInstance().format(Date(it)))
        }
        commit.user?.let { addInfoRow(content, "User", it) }
    }
    addInfoRow(content, "Header", formatSize(commit.headerSize))
    addInfoRow(content, "Data", formatSize(commit.dataSize))
    if (!commit.locked) {
        commit.ratioPercent?.let { addRatioRow(content, "Ratio", it) }
        addInfoRow(
            content,
            "Cross-commit references",
            commit.references?.size?.toString() ?: "Unavailable",
        )
        commit.headerCompression?.let { header ->
            val uncompressed = header.uncompressedSize?.let { formatSize(it) } ?: "?"
            val ratio = header.ratioPercent?.let { " (${formatPercent(it)})" }.orEmpty()
            addInfoRow(
                content,
                "Header compression",
                "$uncompressed → ${formatSize(header.compressedSize)}$ratio",
            )
        }
    }
    addInfoRow(content, "Encryption", commit.encryptionLabel)

    if (commit.locked) {
        content.addMatch(text(
            "Commit contents are locked. Unlock it from History to view file details.",
            14f,
            muted = true,
        ), top = 8)
        content.addMatch(blocksCard(commit.blocks), top = 12)
        return content
    }
    val details = commit.details
    if (details == null) {
        if (commit.headerEncrypted) {
            content.addMatch(text("File statistics unavailable (encrypted header)", 14f, muted = true), top = 8)
        }
        content.addMatch(blocksCard(commit.blocks), top = 12)
        return content
    }
    content.addMatch(commitDetailsContent(commit, details), top = 12)
    content.addMatch(blocksCard(commit.blocks), top = 12)
    return content
}


private fun Context.commitDetailsContent(
    commit: InformationCommit,
    details: JSONObject,
): View {
    val content = verticalContent(0)
    content.addView(text("Header content changes", 16f, bold = true))
    val changes = commit.headerChanges ?: details.optJSONObject("header_changes")
    val rows = listOf(
        "Files added or updated" to "files_added_or_updated",
        "Directories added or updated" to "directories_added_or_updated",
        "Symlinks added or updated" to "symlinks_added_or_updated",
        "Named pipes added or updated" to "named_pipes_added_or_updated",
        "Unix sockets added or updated" to "unix_sockets_added_or_updated",
        "Devices added or updated" to "devices_added_or_updated",
        "File entries removed" to "files_removed",
        "Directories removed" to "directories_removed",
    )
    var hasChanges = false
    rows.forEach { (label, key) ->
        val count = changes?.optLong(key) ?: 0L
        if (count != 0L) {
            addInfoRow(content, label, count.toString())
            hasChanges = true
        }
    }
    if (!hasChanges) addInfoRow(content, "Content changes", "none")

    content.addMatch(text("File groups", 16f, bold = true), top = 12)
    val groups = details.optJSONObject("groups")
    val groupNames = listOf(
        "empty files",
        "tiny files",
        "small files",
        "big files",
        "files (block size unknown)",
    )
    var hasGroups = false
    groupNames.forEach { name ->
        val group = groups?.optJSONObject(name) ?: return@forEach
        addInfoRow(content, name, fileGroupSummary(group))
        hasGroups = true
    }
    if (!hasGroups) content.addView(text("None", 14f, muted = true))

    val deduplicated = details.optLong("deduplicated_files")
    if (deduplicated > 0L) {
        addInfoRow(
            content,
            "Deduplicated files",
            "$deduplicated (saved ${formatSize(details.optLong("deduplicated_uncompressed_size"))})",
        )
    }
    val symlinks = details.optLong("symlinks")
    val pipes = details.optLong("named_pipes")
    val sockets = details.optLong("unix_sockets")
    val devices = details.optLong("devices")
    if (symlinks + pipes + sockets + devices > 0L) {
        addInfoRow(
            content,
            "Special entries",
            "$symlinks symlinks, $pipes pipes, $sockets Unix sockets, $devices devices",
        )
    }
    val metadata = details.optJSONObject("entry_metadata")
    val saved = listOf(
        "owner" to "owner",
        "group" to "group",
        "permissions" to "permissions",
        "modification time" to "modification_times",
        "creation time" to "creation_times",
        "access time" to "access_times",
    ).mapNotNull { (label, key) ->
        val count = metadata?.optLong(key) ?: 0L
        if (count > 0L) "$label ($count)" else null
    }
    addInfoRow(content, "Saved metadata", if (saved.isEmpty()) "none" else saved.joinToString(", "))
    return content
}

private fun Context.fileGroupSummary(group: JSONObject): String {
    val files = group.optLong("files")
    val compressed = group.optLong("compressed_size")
    val uncompressed = group.optLong("uncompressed_size")
    val ratio = if (uncompressed > 0L) {
        " · ${formatPercent(compressed.toDouble() / uncompressed * 100.0)}"
    } else {
        ""
    }
    return "$files files · ${formatSize(compressed)} stored · ${formatSize(uncompressed)} uncompressed$ratio"
}


private fun Context.blocksCard(blocks: List<InformationBlock>): MaterialCardView =
    informationCollapsibleCard("Blocks (${blocks.size})", defaultExpanded = false) {
        val content = verticalContent(0)
        if (blocks.isEmpty()) {
            content.addView(text("No data blocks.", 14f, muted = true))
        } else {
            blocks.forEach { block ->
                val index = block.index.toString(16).padStart(8, '0')
                val files = block.fileCount?.let { "$it files" } ?: "Files unavailable"
                val ratio = block.ratioPercent?.let { " · ${formatPercent(it)}" }.orEmpty()
                val groups = block.fileGroups?.takeIf { it.isNotEmpty() }?.joinToString(", ")
                    ?: "File group unavailable"
                addInfoRow(
                    content,
                    "Block $index",
                    "$files · ${formatSize(block.compressedSize)}$ratio · $groups",
                    monospace = true,
                )
            }
        }
        content
    }

