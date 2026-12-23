package org.zar.manager.ui

import android.content.res.ColorStateList
import android.text.TextUtils
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import org.zar.manager.R
import org.zar.manager.model.RecentArchive
import java.text.DateFormat
import java.util.Date

class RecentAdapter(
    private val onOpen: (RecentArchive) -> Unit,
    private val onRemove: (RecentArchive) -> Unit,
) : RecyclerView.Adapter<RecentAdapter.Holder>() {
    private var recents: List<RecentArchive> = emptyList()
    private var busy = false

    fun submit(recents: List<RecentArchive>, busy: Boolean) {
        this.recents = recents
        this.busy = busy
        notifyDataSetChanged()
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
        val context = parent.context
        if (context.resources.configuration.fontScale >= 1.5f) {
            val content = context.verticalContent(0).apply {
                setPadding(context.dp(16), context.dp(16), context.dp(16), context.dp(12))
            }
            val title = context.text("", 16f, bold = true).apply {
                maxLines = 2
                ellipsize = TextUtils.TruncateAt.END
            }
            val detail = context.text("", 13f, muted = true).apply {
                maxLines = 3
                ellipsize = TextUtils.TruncateAt.END
            }
            content.addView(title)
            content.addMatch(detail, top = 8)
            val open = context.button("Open", { }, emphasis = ButtonEmphasis.TONAL)
            val remove = context.button(
                "Remove", { }, emphasis = ButtonEmphasis.TEXT, icon = R.drawable.ic_close,
            ).apply { setTextColor(context.themeColor(android.R.attr.colorError)) }
            content.addMatch(context.actionRow(listOf(open, remove)), top = 12)
            return Holder(context.listCard(content), title, detail, remove, open)
        }

        val row = context.rowContent().apply {
            minimumHeight = context.dp(80)
            setPadding(context.dp(16), context.dp(12), context.dp(8), context.dp(12))
        }
        val icon = ImageView(context).apply {
            setImageResource(R.drawable.ic_folder_flat)
            imageTintList = ColorStateList.valueOf(context.themeColor(androidx.appcompat.R.attr.colorPrimary))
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
        labels.addView(title)
        labels.addMatch(detail, top = 4)
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        val remove = context.iconButton(R.drawable.ic_close, "Remove recent archive") { }
        row.addView(remove)
        row.addView(ImageView(context).apply {
            setImageResource(R.drawable.ic_chevron_right)
            imageTintList = ColorStateList.valueOf(context.themeColor(
                com.google.android.material.R.attr.colorOnSurfaceVariant,
            ))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(context.dp(24), context.dp(24)).apply {
            marginStart = context.dp(4)
        })
        return Holder(context.listCard(row), title, detail, remove, null)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val recent = recents[position]
        val opened = DateFormat.getDateTimeInstance().format(Date(recent.lastOpened))
        holder.title.text = recent.displayName
        holder.detail.text = holder.card.context.getString(R.string.recent_opened, opened, recent.uri)
        holder.card.isEnabled = !busy
        holder.card.contentDescription = "${recent.displayName}. Opened $opened. Double tap to open."
        holder.card.setOnClickListener { if (!busy) onOpen(recent) }
        holder.open?.let { open ->
            open.isEnabled = !busy
            open.setOnClickListener { if (!busy) onOpen(recent) }
        }
        holder.remove.isEnabled = !busy
        holder.remove.contentDescription = "Remove ${recent.displayName} from recents"
        holder.remove.setOnClickListener { if (!busy) onRemove(recent) }
    }

    override fun getItemCount(): Int = recents.size

    class Holder(
        val card: MaterialCardView,
        val title: TextView,
        val detail: TextView,
        val remove: View,
        val open: View?,
    ) : RecyclerView.ViewHolder(card)
}
