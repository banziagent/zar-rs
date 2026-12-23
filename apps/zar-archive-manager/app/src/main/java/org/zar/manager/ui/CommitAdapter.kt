package org.zar.manager.ui

import android.text.format.Formatter
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import com.google.android.material.color.MaterialColors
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
        val card = MaterialCardView(context).apply {
            layoutParams = ViewGroup.MarginLayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(context.dp(8), context.dp(4), context.dp(8), context.dp(4)) }
            radius = context.dp(3).toFloat()
            cardElevation = 0f
        }
        val row = context.rowContent().apply {
            minimumHeight = context.dp(76)
            setPadding(context.dp(12), context.dp(8), context.dp(12), context.dp(8))
        }
        val icon = ImageView(context).apply {
            layoutParams = LinearLayout.LayoutParams(context.dp(36), context.dp(36))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val labels = context.verticalContent(0).apply { setPadding(context.dp(8), 0, context.dp(8), 0) }
        val title = context.text("", 16f)
        val detail = context.text("", 13f, muted = true)
        labels.addView(title)
        labels.addView(detail)
        val unlock = context.button("Unlock", { })
        row.addView(icon)
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(unlock)
        card.addView(row)
        return Holder(card, icon, title, detail, unlock)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val commit = commits[position]
        val selected = commit.id == selectedId
        holder.title.text = "${commit.title} · ${commit.id}"
        val date = commit.createdUnixMillis?.let {
            DateFormat.getDateTimeInstance().format(Date(it))
        } ?: "Date unavailable"
        val size = Formatter.formatShortFileSize(holder.context, commit.size.coerceAtLeast(0L))
        holder.detail.text = "$date\n${commit.encryptionLabel} · $size"
        holder.icon.setImageResource(
            if (icons == IconTheme.CRYSTAL) R.drawable.ic_history_crystal else R.drawable.ic_history_flat,
        )
        holder.unlock.visibility = if (commit.locked) View.VISIBLE else View.GONE
        holder.unlock.isEnabled = !busy
        holder.unlock.setOnClickListener { onUnlock(commit) }
        holder.card.isEnabled = !busy
        holder.card.setCardBackgroundColor(MaterialColors.getColor(
            holder.card,
            if (selected) com.google.android.material.R.attr.colorSecondaryContainer
            else com.google.android.material.R.attr.colorSurface,
        ))
        holder.card.strokeWidth = if (selected) holder.context.dp(1) else 0
        holder.card.contentDescription = "${commit.title}, ${commit.encryptionLabel}"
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
        val detail: TextView,
        val unlock: com.google.android.material.button.MaterialButton,
    ) : RecyclerView.ViewHolder(card) {
        val context get() = card.context
    }
}
