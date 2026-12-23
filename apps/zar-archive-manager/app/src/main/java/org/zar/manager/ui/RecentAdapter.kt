package org.zar.manager.ui

import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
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
        val card = MaterialCardView(context).apply {
            layoutParams = ViewGroup.MarginLayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(context.dp(8), context.dp(4), context.dp(8), context.dp(4)) }
            radius = context.dp(3).toFloat()
            cardElevation = 0f
        }
        val row = context.rowContent().apply {
            minimumHeight = context.dp(72)
            setPadding(context.dp(12), context.dp(8), context.dp(12), context.dp(8))
        }
        val labels = context.verticalContent(0)
        val title = context.text("", 16f)
        val detail = context.text("", 12f, muted = true).apply { maxLines = 2 }
        labels.addView(title)
        labels.addView(detail)
        val open = context.button("Open", { })
        val remove = context.button("Remove", { })
        row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(open)
        row.addView(remove)
        card.addView(row)
        return Holder(card, title, detail, open, remove)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val recent = recents[position]
        holder.title.text = recent.displayName
        holder.detail.text = "${recent.uri}\n${DateFormat.getDateTimeInstance().format(Date(recent.lastOpened))}"
        holder.open.isEnabled = !busy
        holder.remove.isEnabled = !busy
        holder.open.setOnClickListener { onOpen(recent) }
        holder.remove.setOnClickListener { onRemove(recent) }
        holder.card.contentDescription = "${recent.displayName}, ${recent.uri}"
    }

    override fun getItemCount(): Int = recents.size

    class Holder(
        val card: MaterialCardView,
        val title: TextView,
        val detail: TextView,
        val open: MaterialButton,
        val remove: MaterialButton,
    ) : RecyclerView.ViewHolder(card)
}
