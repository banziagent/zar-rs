package org.zar.manager.ui

import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import org.zar.manager.model.Screen

internal fun MainActivity.renderScreen() {
    screenContainer.removeAllViews()
    val view = when (model.snapshot().screen) {
        Screen.HOME -> homeScreen()
        Screen.CONTENTS -> contentsScreen()
        Screen.HISTORY -> historyScreen()
        Screen.TOOLS -> toolsScreen()
        Screen.SETTINGS -> settingsScreen()
    }
    screenContainer.addView(view, FrameLayout.LayoutParams(
        FrameLayout.LayoutParams.MATCH_PARENT,
        FrameLayout.LayoutParams.MATCH_PARENT,
    ))
}

private fun MainActivity.homeScreen(): View {
    val state = model.snapshot()
    val content = verticalContent(20)
    content.addMatch(text("ZAR Archive Manager", 28f))
    content.addMatch(text(
        "Create, browse, modify, verify, and extract archives with complete commit history.",
        15f,
        muted = true,
    ))
    val archive = state.archive
    if (archive != null) {
        val current = verticalContent(12)
        current.addMatch(text(archive.displayName, 20f))
        current.addMatch(text(
            "${archive.entries.size} entries · ${archive.commits.size} commits" +
                if (archive.dirty) " · Unsaved changes" else "",
            14f,
            muted = true,
        ))
        current.addMatch(button("Continue browsing", { model.navigate(Screen.CONTENTS) }, !model.isBusy()))
        content.addMatch(card(current))
    }
    content.addMatch(text("Archive actions", 20f))
    content.addMatch(button("Open archive", { pickers.open() }, !model.isBusy()))
    content.addMatch(button("Create from files", { pickers.newFiles() }, !model.isBusy()))
    content.addMatch(button("Create from folder", { pickers.newFolder() }, !model.isBusy()))
    content.addMatch(text("Recent archives", 20f))
    if (state.recents.isEmpty()) {
        content.addMatch(text("No recent archives. Opened archives will appear here.", 14f, muted = true))
    } else {
        val list = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@homeScreen)
            isNestedScrollingEnabled = false
            adapter = RecentAdapter(
                { recent -> pickers.openRecent(recent) },
                { recent ->
                    showConfirmation(this@homeScreen, "Remove recent archive", "Remove ${recent.displayName} from recents?", "Remove") {
                        model.removeRecent(recent)
                    }
                },
            ).also { it.submit(state.recents, model.isBusy()) }
        }
        content.addMatch(list)
    }
    return scrollContent(content)
}

internal fun MainActivity.emptyScreen(title: String, message: String): View {
    val content = verticalContent(24)
    content.addMatch(text(title, 24f))
    content.addMatch(text(message, 15f, muted = true))
    content.addMatch(button("Open archive", { pickers.open() }, !model.isBusy()))
    return scrollContent(content)
}

internal fun MainActivity.actionButton(label: String, action: () -> Unit, enabled: Boolean = true) =
    button(label, action, enabled && !model.isBusy())

internal fun MainActivity.actionButton(label: String, enabled: Boolean, action: () -> Unit) =
    button(label, action, enabled && !model.isBusy())
