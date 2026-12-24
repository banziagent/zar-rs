package org.zar.manager.ui

import android.text.TextUtils
import android.text.format.Formatter
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import org.zar.manager.R
import org.zar.manager.model.CommitInfo
import org.zar.manager.model.IconTheme
import java.text.DateFormat
import java.util.Date

class CommitAdapter(
    private val onOpen: (CommitInfo) -> Unit,
    private val onUnlock: (CommitInfo) -> Unit,
    private val onDetails: (CommitInfo) -> Unit,
) : RecyclerView.Adapter<CommitAdapter.Holder>() {
    private var commits: List<CommitInfo> = emptyList()
    private var selectedId: String? = null
    private var icons = IconTheme.CRYSTAL
    private var busy = false

    fun submit(commits: List<CommitInfo>, selectedId: String?, icons: IconTheme, busy: Boolean) {
        this.commits = commits
        this.selectedId = selectedId
        this.icons = icons
        this.busy = busy
        notifyDataSetChanged()
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
        val context = parent.context
        val content = context.verticalContent(0).apply {
            setPadding(context.dp(16), context.dp(12), context.dp(16), context.dp(12))
        }
        val row = context.rowContent()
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
        val id = context.text("", 12f, muted = true, monospace = true).apply { maxLines = 1 }
        labels.addView(title)
        labels.addMatch(id, top = 2)
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        content.addView(row)
        val current = context.chip(
            "Viewing",
            com.google.android.material.R.attr.colorSecondaryContainer,
            com.google.android.material.R.attr.colorOnSecondaryContainer,
        ).apply { visibility = View.GONE }
        content.addView(current, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { topMargin = context.dp(8) })
        val detail = context.text("", 13f, muted = true).apply {
            maxLines = 3
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        content.addMatch(detail, top = 8)
        val unlock = context.button(
            "Unlock commit", { }, emphasis = ButtonEmphasis.TONAL, icon = R.drawable.ic_lock,
        ).apply { visibility = View.GONE }
        content.addMatch(unlock, top = 8)
        val card = context.listCard(content)
        return Holder(card, icon, title, id, detail, unlock, current)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val commit = commits[position]
        val selected = commit.id == selectedId
        holder.title.text = commit.title
        holder.id.text = holder.context.getString(R.string.commit_id, commit.id)
        val date = commit.createdUnixMillis?.let {
            DateFormat.getDateTimeInstance().format(Date(it))
        } ?: "Date unavailable"
        val size = Formatter.formatShortFileSize(holder.context, commit.size.coerceAtLeast(0L))
        holder.detail.text = holder.context.getString(
            R.string.commit_metadata, date, commit.encryptionLabel, size,
        )
        holder.icon.setImageResource(
            if (icons == IconTheme.CRYSTAL) R.drawable.ic_history_crystal else R.drawable.ic_history_flat,
        )
        holder.current.visibility = if (selected) View.VISIBLE else View.GONE
        holder.unlock.visibility = if (commit.locked) View.VISIBLE else View.GONE
        holder.unlock.isEnabled = !busy
        holder.unlock.contentDescription = "Unlock commit ${commit.id}"
        holder.unlock.setOnClickListener { if (!busy) onUnlock(commit) }
        holder.card.isEnabled = !busy
        holder.card.isSelected = selected
        holder.card.setCardBackgroundColor(holder.context.themeColor(
            if (selected) com.google.android.material.R.attr.colorPrimaryContainer
            else com.google.android.material.R.attr.colorSurface,
        ))
        holder.card.strokeWidth = holder.context.dp(if (selected) 2 else 1)
        holder.card.strokeColor = holder.context.themeColor(
            if (selected) androidx.appcompat.R.attr.colorPrimary
            else com.google.android.material.R.attr.colorOutlineVariant,
        )
        holder.title.setTextColor(holder.context.themeColor(
            if (selected) com.google.android.material.R.attr.colorOnPrimaryContainer
            else com.google.android.material.R.attr.colorOnSurface,
        ))
        val secondaryColor = holder.context.themeColor(
            if (selected) com.google.android.material.R.attr.colorOnPrimaryContainer
            else com.google.android.material.R.attr.colorOnSurfaceVariant,
        )
        holder.id.setTextColor(secondaryColor)
        holder.detail.setTextColor(secondaryColor)
        holder.card.contentDescription = "${commit.title}, commit ${commit.id}, ${commit.encryptionLabel}" +
            if (selected) ". Currently viewing. Long press for details." else ". Long press for details."
        holder.card.setOnClickListener { if (!busy) onOpen(commit) }
        holder.card.setOnLongClickListener {
            if (!busy) onDetails(commit)
            true
        }
    }

    override fun getItemCount(): Int = commits.size

    class Holder(
        val card: MaterialCardView,
        val icon: ImageView,
        val title: TextView,
        val id: TextView,
        val detail: TextView,
        val unlock: com.google.android.material.button.MaterialButton,
        val current: TextView,
    ) : RecyclerView.ViewHolder(card) {
        val context get() = card.context
    }
}
