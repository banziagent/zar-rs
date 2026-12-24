package org.zar.manager.ui

import android.text.TextUtils
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import org.zar.manager.R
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
    val hero = rowContent()
    hero.addView(ImageView(this).apply {
        setImageResource(R.mipmap.ic_launcher)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(dp(72), dp(72)).apply { marginEnd = dp(16) })
    val heroLabels = verticalContent(0)
    heroLabels.addView(text(
        "ZAR Archive Manager",
        26f,
        bold = true,
        colorAttribute = com.google.android.material.R.attr.colorOnPrimaryContainer,
    ))
    heroLabels.addMatch(text(
        "Create, browse, modify, verify, and extract archives with complete commit history.",
        15f,
        colorAttribute = com.google.android.material.R.attr.colorOnPrimaryContainer,
    ), top = 8)
    hero.addView(heroLabels, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
    content.addView(card(
        hero,
        padding = 20,
        containerAttribute = com.google.android.material.R.attr.colorPrimaryContainer,
        stroke = false,
    ))

    val archive = state.archive
    if (archive != null) {
        content.addMatch(sectionHeader("Current archive"), top = 24)
        val current = verticalContent(0)
        current.addView(text(archive.displayName, 20f, bold = true).apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        })
        if (archive.dirty) {
            current.addView(chip(
                "Unsaved changes",
                com.google.android.material.R.attr.colorTertiaryContainer,
                com.google.android.material.R.attr.colorOnTertiaryContainer,
            ), LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = dp(8) })
        }
        current.addMatch(text(
            "${archive.entries.size} entries · ${archive.commits.size} commits",
            14f,
            muted = true,
        ), top = 6)
        current.addMatch(text(
            if (archive.dirty) "Review your changes, then save them to the archive."
            else "All changes are saved.",
            14f,
            muted = true,
        ), top = 4)
        current.addMatch(button(
            "Continue browsing", { model.navigate(Screen.CONTENTS) }, !model.isBusy(),
            icon = R.drawable.ic_folder_flat,
        ), top = 16)
        val actions = mutableListOf<View>()
        actions += button(
            "Extract", { pickers.extract() }, !model.isBusy(),
            ButtonEmphasis.TONAL, R.drawable.ic_extract,
        )
        if (archive.dirty) {
            actions += button(
                "Save changes", { model.saveCurrent() }, !model.isBusy(),
                icon = R.drawable.ic_save,
            )
        }
        current.addMatch(actionRow(actions), top = 8)
        content.addMatch(card(current).apply {
            if (archive.dirty) {
                strokeWidth = dp(2)
                strokeColor = themeColor(com.google.android.material.R.attr.colorTertiary)
            }
        }, top = 12)
    }

    content.addMatch(sectionHeader(
        "Get started", "Open an existing archive or create a new one from your files.",
    ), top = 24)
    content.addMatch(button(
        "Open archive", { pickers.open() }, !model.isBusy(), icon = R.drawable.ic_folder_flat,
    ), top = 12)
    content.addMatch(button(
        "Create from files", { pickers.newFiles() }, !model.isBusy(),
        ButtonEmphasis.TONAL, R.drawable.ic_add,
    ), top = 8)
    content.addMatch(button(
        "Create from folder", { pickers.newFolder() }, !model.isBusy(),
        ButtonEmphasis.OUTLINED, R.drawable.ic_folder_flat,
    ), top = 8)

    content.addMatch(sectionHeader(
        "Recent archives",
        if (state.recents.isEmpty()) "Opened archives will appear here."
        else "${state.recents.size} recently opened archives",
    ), top = 24)
    if (state.recents.isEmpty()) {
        content.addMatch(emptyState(
            "No recent archives",
            "Open a ZAR archive and it will be available here for quick access.",
            R.drawable.ic_history_flat,
        ), top = 12)
    } else {
        val list = RecyclerView(this).apply {
            layoutManager = LinearLayoutManager(this@homeScreen)
            isNestedScrollingEnabled = false
            adapter = RecentAdapter(
                { recent -> pickers.openRecent(recent) },
                { recent ->
                    showConfirmation(this@homeScreen, "Remove recent archive", "Remove ${recent.displayName} from recents?", "Remove", destructive = true) {
                        model.removeRecent(recent)
                    }
                },
            ).also { it.submit(state.recents, model.isBusy()) }
        }
        content.addMatch(list, top = 8)
    }
    content.addMatch(View(this).apply { minimumHeight = dp(16) }, top = 8)
    return scrollContent(content)
}

internal fun MainActivity.emptyScreen(title: String, message: String): View {
    val state = model.snapshot()
    val operation = model.progress.value
    val heading: String
    val body: String
    val icon: Int
    when {
        model.isBusy() -> {
            heading = "Working…"
            body = operation?.let { it.message.ifBlank { it.label } } ?: "Loading archive…"
            icon = R.drawable.ic_history_flat
        }
        state.error != null -> {
            heading = "Unable to open archive"
            body = state.error
            icon = R.drawable.ic_error
        }
        else -> {
            heading = title
            body = message
            icon = R.drawable.ic_folder_flat
        }
    }
    val actions = verticalContent(0)
    if (!model.isBusy()) {
        actions.addView(button(
            "Open archive", { pickers.open() }, icon = R.drawable.ic_folder_flat,
        ))
        actions.addMatch(button(
            "Create from files", { pickers.newFiles() },
            emphasis = ButtonEmphasis.OUTLINED, icon = R.drawable.ic_add,
        ), top = 8)
    }
    val content = verticalContent(20)
    content.addMatch(emptyState(
        heading,
        body,
        icon,
        if (model.isBusy()) null else actions,
    ), top = 16)
    return scrollContent(content)
}
