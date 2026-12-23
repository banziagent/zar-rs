package org.zar.manager.ui

import android.text.TextUtils
import android.text.format.Formatter
import android.view.View
import android.view.ViewGroup
import android.widget.CheckBox
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import org.zar.manager.R
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.DirectorySummary
import org.zar.manager.model.IconTheme

class EntryAdapter(
    private val onOpen: (ArchiveEntry) -> Unit,
    private val onToggle: (ArchiveEntry, Boolean) -> Unit,
    private val onDetails: (ArchiveEntry) -> Unit,
) : RecyclerView.Adapter<EntryAdapter.Holder>() {
    private var entries: List<ArchiveEntry> = emptyList()
    private var summaries: Map<String, DirectorySummary> = emptyMap()
    private var selected: Set<String> = emptySet()
    private var icons = IconTheme.CRYSTAL
    private var busy = false

    fun submit(
        entries: List<ArchiveEntry>,
        summaries: Map<String, DirectorySummary>,
        selected: Set<String>,
        icons: IconTheme,
        busy: Boolean,
    ) {
        this.entries = entries
        this.summaries = summaries
        this.selected = selected
        this.icons = icons
        this.busy = busy
        notifyDataSetChanged()
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
        val context = parent.context
        val row = context.rowContent().apply {
            minimumHeight = context.dp(80)
            setPadding(context.dp(16), context.dp(12), context.dp(8), context.dp(12))
        }
        val icon = ImageView(context).apply {
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        row.addView(icon, LinearLayout.LayoutParams(context.dp(40), context.dp(40)).apply {
            marginEnd = context.dp(12)
        })
        val labels = context.verticalContent(0).apply {
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val title = context.text("", 16f, bold = true).apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        val detail = context.text("", 13f, muted = true).apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        }
        val size = context.text("", 12f, muted = true).apply { maxLines = 1 }
        labels.addView(title)
        labels.addMatch(detail, top = 2)
        labels.addMatch(size, top = 2)
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        val checkbox = context.check("", false).apply {
            minWidth = context.dp(48)
            setPadding(0, 0, 0, 0)
        }
        row.addView(checkbox)
        val card = context.listCard(row)
        return Holder(card, icon, title, detail, checkbox, size)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val entry = entries[position]
        val summary = summaries[entry.path]
        val isSelected = entry.path in selected
        val size = if (entry.isDirectory) summary?.size ?: 0L else entry.size
        holder.title.text = entry.name
        holder.detail.text = when {
            entry.isDirectory -> "${summary?.itemCount ?: 0} items · ${entry.path}"
            entry.isFile -> entry.path.substringBeforeLast('/', "").ifEmpty { "Archive root" }
            else -> entry.type
        }
        val formattedSize = Formatter.formatShortFileSize(holder.itemView.context, size.coerceAtLeast(0L))
        holder.size.text = if (entry.isDirectory) "$formattedSize total" else formattedSize
        holder.icon.setImageResource(
            when {
                entry.isDirectory && icons == IconTheme.CRYSTAL -> R.drawable.ic_folder_crystal
                entry.isDirectory -> R.drawable.ic_folder_flat
                icons == IconTheme.CRYSTAL -> R.drawable.ic_file_crystal
                else -> R.drawable.ic_file_flat
            },
        )
        holder.checkbox.setOnCheckedChangeListener(null)
        holder.checkbox.isChecked = isSelected
        holder.checkbox.isEnabled = !busy && (entry.isFile || entry.isDirectory)
        holder.checkbox.contentDescription = "${if (isSelected) "Deselect" else "Select"} ${entry.name}"
        holder.checkbox.setOnCheckedChangeListener { _, checked ->
            if (!busy) onToggle(entry, checked)
        }
        holder.card.isEnabled = !busy
        holder.card.isSelected = isSelected
        holder.card.setCardBackgroundColor(holder.context.themeColor(
            if (isSelected) com.google.android.material.R.attr.colorPrimaryContainer
            else com.google.android.material.R.attr.colorSurface,
        ))
        holder.card.strokeWidth = holder.context.dp(if (isSelected) 2 else 1)
        holder.card.strokeColor = holder.context.themeColor(
            if (isSelected) androidx.appcompat.R.attr.colorPrimary
            else com.google.android.material.R.attr.colorOutlineVariant,
        )
        holder.title.setTextColor(holder.context.themeColor(
            if (isSelected) com.google.android.material.R.attr.colorOnPrimaryContainer
            else com.google.android.material.R.attr.colorOnSurface,
        ))
        val secondaryColor = holder.context.themeColor(
            if (isSelected) com.google.android.material.R.attr.colorOnPrimaryContainer
            else com.google.android.material.R.attr.colorOnSurfaceVariant,
        )
        holder.detail.setTextColor(secondaryColor)
        holder.size.setTextColor(secondaryColor)
        holder.card.contentDescription = if (entry.isDirectory) {
            "${entry.name}, folder, ${summary?.itemCount ?: 0} items. Double tap to open. Long press for details."
        } else {
            "${entry.path}, $formattedSize. Double tap to select. Long press for details."
        }
        holder.card.setOnClickListener {
            if (!busy) {
                if (entry.isDirectory) onOpen(entry) else onToggle(entry, !isSelected)
            }
        }
        holder.card.setOnLongClickListener {
            if (!busy) onDetails(entry)
            true
        }
    }

    override fun getItemCount(): Int = entries.size

    class Holder(
        val card: MaterialCardView,
        val icon: ImageView,
        val title: TextView,
        val detail: TextView,
        val checkbox: CheckBox,
        val size: TextView,
    ) : RecyclerView.ViewHolder(card) {
        val context get() = card.context
    }
}
