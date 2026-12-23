package org.zar.manager.ui

import android.text.format.Formatter
import android.view.View
import android.view.ViewGroup
import android.widget.CheckBox
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import com.google.android.material.color.MaterialColors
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
        val card = MaterialCardView(context).apply {
            layoutParams = ViewGroup.MarginLayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply {
                setMargins(context.dp(8), context.dp(4), context.dp(8), context.dp(4))
            }
            radius = context.dp(3).toFloat()
            cardElevation = 0f
        }
        val row = context.rowContent().apply {
            minimumHeight = context.dp(68)
            setPadding(context.dp(12), context.dp(8), context.dp(12), context.dp(8))
        }
        val icon = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(36), context.dp(36))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val labels = context.verticalContent(0).apply {
            setPadding(context.dp(8), 0, context.dp(8), 0)
        }
        val title = context.text("", 17f).apply { maxLines = 1 }
        val detail = context.text("", 13f, muted = true).apply { maxLines = 2 }
        labels.addView(title)
        labels.addView(detail)
        val checkbox = CheckBox(context).apply { minHeight = context.dp(48) }
        val size = context.text("", 13f, muted = true)
        row.addView(icon)
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(checkbox)
        row.addView(size)
        card.addView(row)
        return Holder(card, icon, title, detail, checkbox, size)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val entry = entries[position]
        val summary = summaries[entry.path]
        val selected = entry.path in selected
        val size = if (entry.isDirectory) summary?.size ?: 0L else entry.size
        holder.title.text = entry.name
        holder.detail.text = when {
            entry.isDirectory -> "${summary?.itemCount ?: 0} items · ${entry.path}"
            entry.isFile -> entry.path.substringBeforeLast('/', "").ifEmpty { "File" }
            else -> entry.type
        }
        holder.size.text = Formatter.formatShortFileSize(holder.itemView.context, size.coerceAtLeast(0L))
        holder.icon.setImageResource(
            when {
                entry.isDirectory && icons == IconTheme.CRYSTAL -> R.drawable.ic_folder_crystal
                entry.isDirectory -> R.drawable.ic_folder_flat
                icons == IconTheme.CRYSTAL -> R.drawable.ic_file_crystal
                else -> R.drawable.ic_file_flat
            },
        )
        holder.checkbox.setOnCheckedChangeListener(null)
        holder.checkbox.isChecked = selected
        holder.checkbox.isEnabled = !busy && (entry.isFile || entry.isDirectory)
        holder.checkbox.contentDescription = "Select ${entry.name}"
        holder.checkbox.setOnCheckedChangeListener { _, checked -> onToggle(entry, checked) }
        holder.card.isEnabled = !busy
        holder.card.setCardBackgroundColor(MaterialColors.getColor(
            holder.card,
            if (selected) com.google.android.material.R.attr.colorSecondaryContainer
            else com.google.android.material.R.attr.colorSurface,
        ))
        holder.card.strokeWidth = if (selected) holder.context.dp(1) else 0
        holder.card.contentDescription = if (entry.isDirectory) {
            "${entry.name}, folder, ${summary?.itemCount ?: 0} items"
        } else {
            "${entry.path}, ${holder.size.text}"
        }
        holder.card.setOnClickListener {
            if (!busy) {
                if (entry.isDirectory) onOpen(entry) else onToggle(entry, !selected)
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
