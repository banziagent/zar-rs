package org.zar.manager.ui

import android.annotation.SuppressLint
import android.text.TextUtils
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.card.MaterialCardView
import org.zar.manager.R
import org.zar.manager.model.FindFile
import org.zar.manager.model.FindLine
import org.zar.manager.model.FindResults
import org.zar.manager.model.IconTheme

class FindResultsAdapter(
    private val iconTheme: IconTheme,
) : RecyclerView.Adapter<RecyclerView.ViewHolder>() {
    private sealed interface Row {
        data class Header(val file: FindFile) : Row
        data class Line(val path: String, val line: FindLine) : Row
    }

    private val rows = mutableListOf<Row>()

    @SuppressLint("NotifyDataSetChanged") // A new search replaces the complete result hierarchy.
    fun submit(results: FindResults) {
        rows.clear()
        results.files.forEach { file ->
            rows += Row.Header(file)
            file.lines.forEach { line -> rows += Row.Line(file.path, line) }
        }
        notifyDataSetChanged()
    }

    override fun getItemViewType(position: Int): Int = when (rows[position]) {
        is Row.Header -> VIEW_HEADER
        is Row.Line -> VIEW_LINE
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): RecyclerView.ViewHolder {
        val context = parent.context
        return if (viewType == VIEW_HEADER) {
            val row = context.rowContent().apply {
                minimumHeight = context.dp(72)
                setPadding(context.dp(16), context.dp(12), context.dp(16), context.dp(12))
            }
            val icon = ImageView(context).apply {
                setImageResource(
                    if (iconTheme == IconTheme.CRYSTAL) R.drawable.ic_file_crystal
                    else R.drawable.ic_file_flat,
                )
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
            val detail = context.text("", 13f, muted = true).apply { maxLines = 1 }
            labels.addView(title)
            labels.addMatch(detail, top = 4)
            row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            HeaderHolder(context.listCard(row), title, detail)
        } else {
            val row = context.rowContent().apply {
                minimumHeight = context.dp(56)
                gravity = android.view.Gravity.TOP
                setPadding(context.dp(12), context.dp(10), context.dp(12), context.dp(10))
            }
            val number = context.text("", 13f, monospace = true, bold = true).apply {
                width = context.dp(56)
                maxLines = 1
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
            row.addView(number)
            val labels = context.verticalContent(0)
            val match = context.chip(
                "Match",
                androidx.appcompat.R.attr.colorPrimary,
                com.google.android.material.R.attr.colorOnPrimary,
            )
            labels.addView(match, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = context.dp(6) })
            val text = context.text("", 14f, monospace = true).apply {
                maxLines = 5
                ellipsize = TextUtils.TruncateAt.END
                setTextIsSelectable(true)
            }
            labels.addView(text)
            row.addView(labels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            LineHolder(context.listCard(row), number, match, text)
        }
    }

    override fun onBindViewHolder(holder: RecyclerView.ViewHolder, position: Int) {
        when (val row = rows[position]) {
            is Row.Header -> {
                val header = holder as HeaderHolder
                header.title.text = row.file.path
                val lineLabel = if (row.file.matchCount == 1) "matching line" else "matching lines"
                header.detail.text = "${row.file.matchCount} $lineLabel"
                header.card.contentDescription = "${row.file.path}, ${row.file.matchCount} $lineLabel"
            }
            is Row.Line -> {
                val line = holder as LineHolder
                val isMatch = row.line.isMatch
                line.number.text = row.line.lineNumber.toString()
                line.number.setTextColor(line.card.context.themeColor(
                    if (isMatch) androidx.appcompat.R.attr.colorPrimary
                    else com.google.android.material.R.attr.colorOnSurfaceVariant,
                ))
                line.match.visibility = if (isMatch) View.VISIBLE else View.GONE
                line.text.text = row.line.text
                line.text.setTextColor(line.card.context.themeColor(
                    if (isMatch) com.google.android.material.R.attr.colorOnPrimaryContainer
                    else com.google.android.material.R.attr.colorOnSurfaceVariant,
                ))
                line.card.setCardBackgroundColor(line.card.context.themeColor(
                    if (isMatch) com.google.android.material.R.attr.colorPrimaryContainer
                    else com.google.android.material.R.attr.colorSurface,
                ))
                line.card.strokeWidth = line.card.context.dp(if (isMatch) 2 else 1)
                line.card.strokeColor = line.card.context.themeColor(
                    if (isMatch) androidx.appcompat.R.attr.colorPrimary
                    else com.google.android.material.R.attr.colorOutlineVariant,
                )
                line.card.contentDescription =
                    "${row.path}, line ${row.line.lineNumber}, ${if (isMatch) "match" else "context"}: ${row.line.text}"
            }
        }
    }

    override fun getItemCount(): Int = rows.size

    private class HeaderHolder(
        val card: MaterialCardView,
        val title: TextView,
        val detail: TextView,
    ) : RecyclerView.ViewHolder(card)

    private class LineHolder(
        val card: MaterialCardView,
        val number: TextView,
        val match: TextView,
        val text: TextView,
    ) : RecyclerView.ViewHolder(card)

    private companion object {
        const val VIEW_HEADER = 0
        const val VIEW_LINE = 1
    }

}
