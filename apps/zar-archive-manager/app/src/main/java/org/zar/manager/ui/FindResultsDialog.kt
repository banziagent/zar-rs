package org.zar.manager.ui

import android.app.Dialog
import android.content.res.ColorStateList
import android.graphics.drawable.ColorDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.button.MaterialButton
import org.zar.manager.R
import org.zar.manager.model.FindQuery
import org.zar.manager.model.FindResultsParser
import org.zar.manager.model.OperationProgress

internal class FindResultsDialog(
    private val activity: MainActivity,
    private val query: FindQuery,
) {
    private val dialog = Dialog(activity)
    private val adapter = FindResultsAdapter(activity.model.snapshot().settings.iconTheme)
    private lateinit var statusView: TextView
    private lateinit var actionButton: MaterialButton
    private lateinit var toolbar: MaterialToolbar
    private lateinit var stateContainer: FrameLayout
    private lateinit var resultsHeader: LinearLayout
    private lateinit var resultsList: RecyclerView
    private lateinit var invalidWarning: TextView
    private lateinit var progressBar: ProgressBar
    private lateinit var progressText: TextView
    private var running = true
    private var completed = false
    private var cancelling = false

    val isShowing: Boolean get() = dialog.isShowing

    fun show() {
        buildContent()
        activity.findDialog = this
        dialog.setOnDismissListener {
            if (activity.findDialog === this) activity.findDialog = null
        }
        dialog.show()
        dialog.window?.setLayout(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.MATCH_PARENT,
        )
        dialog.window?.setBackgroundDrawable(ColorDrawable(
            activity.themeColor(android.R.attr.colorBackground),
        ))
        showLoading()
    }

    private fun buildContent() {
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE)
        val root = activity.verticalContent(0).apply {
            setBackgroundColor(activity.themeColor(android.R.attr.colorBackground))
        }
        toolbar = MaterialToolbar(activity).apply {
            title = "Find results"
            subtitle = query.archiveName
            navigationIcon = activity.getDrawable(R.drawable.ic_close)
            setNavigationOnClickListener { requestClose() }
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
        root.addView(activity.queryCard(query), LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { setMargins(activity.dp(16), activity.dp(12), activity.dp(16), 0) })

        resultsHeader = activity.verticalContent(20).apply {
            visibility = View.GONE
            addView(activity.sectionHeader(
                "Results", "Grouped by file. Matching lines are highlighted; context lines are muted.",
            ))
            invalidWarning = activity.text(
                "Invalid UTF-8 bytes are shown as replacement characters.",
                13f,
                muted = true,
            ).apply {
                visibility = View.GONE
                setPadding(0, activity.dp(8), 0, 0)
            }
            addView(invalidWarning)
        }
        root.addView(resultsHeader)

        stateContainer = FrameLayout(activity)
        root.addView(stateContainer, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ))
        resultsList = RecyclerView(activity).apply {
            layoutManager = LinearLayoutManager(activity)
            adapter = this@FindResultsDialog.adapter
            clipToPadding = false
            setPadding(activity.dp(16), activity.dp(8), activity.dp(16), activity.dp(16))
            visibility = View.GONE
        }
        root.addView(resultsList, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ))
        root.addView(activity.informationDivider())
        val actions = activity.rowContent().apply {
            setPadding(activity.dp(16), activity.dp(8), activity.dp(16), activity.dp(8))
        }
        statusView = activity.text("", 14f, muted = true).apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        actions.addView(statusView, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        actionButton = activity.button("Cancel", { requestClose() }, emphasis = ButtonEmphasis.TONAL)
        actions.addView(actionButton, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { marginStart = activity.dp(12) })
        root.addView(actions)

        dialog.setContentView(root)
        dialog.setCancelable(false)
        dialog.setCanceledOnTouchOutside(false)
        dialog.setOnKeyListener { _, keyCode, event ->
            if (event.action == KeyEvent.ACTION_UP &&
                (keyCode == KeyEvent.KEYCODE_BACK || shouldCloseInformationDialog(keyCode, event))
            ) {
                requestClose()
                true
            } else {
                false
            }
        }
    }

    private fun showLoading() {
        showState(loadingState())
        statusView.text = "Searching archive…"
        setCancelAction()
    }

    fun showResults(payload: String) {
        val results = try {
            FindResultsParser.parse(payload)
        } catch (_: Exception) {
            showError("The search results could not be displayed.")
            return
        }
        completed = true
        running = false
        cancelling = false
        adapter.submit(results)
        invalidWarning.visibility = if (results.invalidUtf8) View.VISIBLE else View.GONE
        resultsHeader.visibility = View.VISIBLE
        val fileLabel = if (results.files.size == 1) "matching file" else "matching files"
        val lineLabel = if (results.matchCount == 1) "matching line" else "matching lines"
        statusView.text = "${results.files.size} $fileLabel · ${results.matchCount} $lineLabel"
        setCloseAction()
        if (results.files.isEmpty()) {
            showState(activity.emptyState(
                "No matches found",
                "Try a different pattern or file filter.",
                R.drawable.ic_search,
            ), showHeader = true)
        } else {
            stateContainer.visibility = View.GONE
            resultsList.visibility = View.VISIBLE
        }
    }

    fun showError(message: String) {
        completed = true
        running = false
        cancelling = false
        val content = activity.verticalContent(24)
        content.addView(activity.text(
            "Search failed",
            20f,
            bold = true,
            colorAttribute = com.google.android.material.R.attr.colorOnErrorContainer,
        ))
        content.addMatch(activity.card(
            activity.text(
                message,
                15f,
                colorAttribute = com.google.android.material.R.attr.colorOnErrorContainer,
            ).apply { setTextIsSelectable(true) },
            containerAttribute = com.google.android.material.R.attr.colorErrorContainer,
            stroke = false,
        ), top = 12)
        showState(content)
        statusView.text = "Search failed"
        setCloseAction()
    }

    fun onProgress(operation: OperationProgress) {
        if (!running || completed) return
        if (!operation.active) {
            // A stale or coalesced inactive value can arrive before the result event.
            // Only an explicit request from this dialog establishes cancellation.
            if (cancelling) showCancelled()
            return
        }
        val percentage = operation.percentage
        progressBar.visibility = View.VISIBLE
        progressBar.isIndeterminate = percentage == null
        if (percentage != null) progressBar.progress = percentage
        progressText.text = operation.message.ifBlank { operation.label }
        statusView.text = progressText.text
        actionButton.text = if (operation.cancellable) "Cancel" else "Cancelling…"
        actionButton.isEnabled = operation.cancellable && !cancelling
    }

    private fun showCancelled() {
        completed = true
        running = false
        showState(activity.emptyState(
            "Search cancelled",
            "You can edit the criteria and try again.",
            R.drawable.ic_close,
        ))
        statusView.text = "Search cancelled"
        setCloseAction()
    }

    private fun loadingState(): View {
        val content = activity.verticalContent(24).apply { gravity = Gravity.CENTER }
        progressBar = ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = true
            progressTintList = ColorStateList.valueOf(activity.themeColor(androidx.appcompat.R.attr.colorPrimary))
            progressBackgroundTintList = ColorStateList.valueOf(activity.themeColor(
                com.google.android.material.R.attr.colorOutlineVariant,
            ))
        }
        content.addView(progressBar, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, activity.dp(8),
        ))
        progressText = activity.text("Searching archive…", 15f, muted = true).apply {
            gravity = Gravity.CENTER
        }
        content.addMatch(progressText, top = 16)
        return content
    }

    private fun showState(view: View, showHeader: Boolean = false) {
        stateContainer.removeAllViews()
        stateContainer.addView(view, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT,
        ))
        stateContainer.visibility = View.VISIBLE
        resultsList.visibility = View.GONE
        resultsHeader.visibility = if (showHeader) View.VISIBLE else View.GONE
    }

    private fun setCancelAction() {
        actionButton.text = "Cancel"
        actionButton.isEnabled = true
        actionButton.setOnClickListener { requestClose() }
        toolbar.navigationContentDescription = "Cancel search"
    }

    private fun setCloseAction() {
        actionButton.text = "Close"
        actionButton.isEnabled = true
        actionButton.setOnClickListener { dialog.dismiss() }
        toolbar.navigationContentDescription = "Close find results"
    }

    fun requestClose() {
        if (running && !completed) {
            if (!cancelling) {
                cancelling = true
                activity.model.cancelOperation()
                statusView.text = "Cancelling…"
                progressText.text = "Cancelling…"
                actionButton.isEnabled = false
            }
        } else {
            dialog.dismiss()
        }
    }

}

private fun MainActivity.queryCard(query: FindQuery): com.google.android.material.card.MaterialCardView {
    val content = verticalContent(0)
    content.addView(text("Pattern: ${query.pattern}", 16f, bold = true).apply {
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
    })
    val details = buildList {
        add("Filter: ${query.fileFilter}")
        add("Context: ${query.before} before / ${query.after} after")
        if (query.commit.isNotBlank()) add("Commit: ${query.commit}")
    }
    content.addMatch(text(details.joinToString(" · "), 13f, muted = true).apply {
        maxLines = 3
        ellipsize = TextUtils.TruncateAt.END
    }, top = 6)
    return card(
        content,
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    )
}

internal fun showFindResultsDialog(activity: MainActivity, query: FindQuery) {
    FindResultsDialog(activity, query).show()
}

internal fun showFindResultsDialog(activity: MainActivity, payload: String) {
    val results = try {
        FindResultsParser.parse(payload)
    } catch (_: Exception) {
        showTextDialog(activity, "Find results", "The search results could not be displayed.", error = true)
        return
    }
    val dialog = FindResultsDialog(activity, results.query)
    dialog.show()
    dialog.showResults(payload)
}

