package org.zar.manager.ui

import androidx.appcompat.app.AlertDialog
import android.app.Dialog
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.text.TextUtils
import android.view.Gravity
import android.view.KeyEvent
import android.view.MenuItem
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.app.AppCompatDelegate
import androidx.lifecycle.ViewModelProvider
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.button.MaterialButton
import com.google.android.material.bottomnavigation.BottomNavigationView
import com.google.android.material.card.MaterialCardView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.navigation.NavigationBarView
import org.json.JSONObject
import org.zar.jarlib.jni.ZarLibrary
import org.zar.manager.R
import org.zar.manager.core.*
import org.zar.manager.model.*

class MainActivity : AppCompatActivity() {
    internal lateinit var model: ArchiveViewModel
    internal lateinit var pickers: ArchivePickers
    internal lateinit var screenContainer: FrameLayout
    internal lateinit var toolbar: MaterialToolbar
    internal lateinit var statusView: TextView
    private lateinit var operationCard: MaterialCardView
    private lateinit var statusIcon: ImageView
    private lateinit var progressBar: ProgressBar
    private lateinit var progressLabel: TextView
    private lateinit var cancelButton: MaterialButton
    private lateinit var bottomNavigation: BottomNavigationView
    private var updatingNavigation = false
    private var lastBusy = false
    private var lastEventId = 0L
    private var lastOverwriteId = 0L
    internal var overlayDialog: Dialog? = null
    internal var findDialog: FindResultsDialog? = null

    override fun attachBaseContext(newBase: Context) {
        val scale = SettingsStore(newBase).load().uiScale
        val configuration = Configuration(newBase.resources.configuration)
        configuration.fontScale = newBase.resources.configuration.fontScale * scale
        super.attachBaseContext(newBase.createConfigurationContext(configuration))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme(SettingsStore(this).load().themeMode)
        super.onCreate(savedInstanceState)
        lastEventId = savedInstanceState?.getLong("last_event") ?: 0L
        lastOverwriteId = savedInstanceState?.getLong("last_overwrite") ?: 0L
        model = ViewModelProvider(this, ArchiveViewModel.factory(application))[ArchiveViewModel::class.java]
        pickers = ArchivePickers(this, model)
        buildContent()
        observeState()
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val state = model.snapshot()
                when {
                    model.isBusy() -> showConfirmation(
                        this@MainActivity, "Operation running", "Cancel the current operation?", "Cancel operation",
                    ) { model.cancelOperation() }
                    state.screen == Screen.CONTENTS && state.currentDirectory.isNotEmpty() ->
                        model.navigateTo(state.currentDirectory.substringBeforeLast('/', ""))
                    state.screen != Screen.HOME -> model.navigate(Screen.HOME)
                    else -> confirmCloseArchive { finish() }
                }
            }
        })
        if (savedInstanceState == null) {
            intent?.data?.let { uri ->
                persistUri(uri, write = true)
                pickers.openRecent(RecentArchive(uri.toString(), SafIo(this).displayName(uri), 0L))
            }
        }
    }

    private fun buildContent() {
        val root = verticalContent(0).apply {
            setBackgroundColor(themeColor(android.R.attr.colorBackground))
        }
        toolbar = MaterialToolbar(this).apply {
            title = getString(R.string.app_name)
            inflateMenu(R.menu.toolbar)
            setOnMenuItemClickListener { onToolbar(it.itemId) }
            setBackgroundColor(themeColor(com.google.android.material.R.attr.colorSurface))
            setTitleTextColor(themeColor(com.google.android.material.R.attr.colorOnSurface))
            setSubtitleTextColor(themeColor(com.google.android.material.R.attr.colorOnSurfaceVariant))
            setContentInsetsRelative(dp(16), dp(16))
            elevation = 0f
        }
        root.addView(toolbar, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ))
        root.addView(View(this).apply {
            setBackgroundColor(themeColor(com.google.android.material.R.attr.colorOutlineVariant))
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)))

        val statusContent = verticalContent(0)
        val statusRow = rowContent()
        statusIcon = ImageView(this).apply {
            setImageResource(R.drawable.ic_info)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        statusRow.addView(statusIcon, LinearLayout.LayoutParams(dp(24), dp(24)).apply {
            marginEnd = dp(12)
        })
        statusView = text("", 14f, muted = true).apply {
            maxLines = 4
            ellipsize = TextUtils.TruncateAt.END
            setTextIsSelectable(true)
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        statusRow.addView(statusView, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        statusContent.addView(statusRow)
        progressLabel = text("", 12f, muted = true).apply { visibility = View.GONE }
        statusContent.addMatch(progressLabel, top = 6)
        progressBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            visibility = View.GONE
            progressTintList = ColorStateList.valueOf(themeColor(androidx.appcompat.R.attr.colorPrimary))
            progressBackgroundTintList = ColorStateList.valueOf(themeColor(
                com.google.android.material.R.attr.colorOutlineVariant,
            ))
            indeterminateTintList = ColorStateList.valueOf(themeColor(androidx.appcompat.R.attr.colorPrimary))
        }
        statusContent.addView(progressBar, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, dp(8),
        ).apply { topMargin = dp(10) })
        cancelButton = button(
            "Cancel", { model.cancelOperation() }, enabled = false, emphasis = ButtonEmphasis.TEXT,
        ).apply { visibility = View.GONE }
        statusContent.addView(cancelButton, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply {
            gravity = Gravity.END
            topMargin = dp(4)
        })
        operationCard = card(
            statusContent,
            padding = 12,
            containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
            stroke = false,
        ).apply { visibility = View.GONE }
        root.addView(operationCard, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { setMargins(dp(16), dp(8), dp(16), 0) })

        screenContainer = FrameLayout(this)
        root.addView(screenContainer, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ).apply { topMargin = dp(8) })
        root.addView(View(this).apply {
            setBackgroundColor(themeColor(com.google.android.material.R.attr.colorOutlineVariant))
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)))
        bottomNavigation = BottomNavigationView(this).apply {
            labelVisibilityMode = NavigationBarView.LABEL_VISIBILITY_LABELED
            inflateMenu(R.menu.bottom_navigation)
            setOnItemSelectedListener { item ->
                if (!updatingNavigation) model.navigate(screenFor(item.itemId))
                true
            }
            setBackgroundColor(themeColor(com.google.android.material.R.attr.colorSurface))
            elevation = 0f
        }
        root.addView(bottomNavigation, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ))
        setContentView(root)
    }

    private fun observeState() {
        model.state.observe(this) { state ->
            updateChrome(state)
            renderScreen()
        }
        model.progress.observe(this) { operation ->
            updateProgress(operation)
        }
        model.events.observe(this) { event ->
            if (event.id > lastEventId) {
                lastEventId = event.id
                when (event.kind) {
                    ArchiveEvent.Kind.INFORMATION -> showArchiveInformationDialog(this, event.text)
                    ArchiveEvent.Kind.FIND_RESULTS -> {
                        val target = findDialog
                        if (target?.isShowing == true) target.showResults(event.text)
                        else showFindResultsDialog(this, event.text)
                    }
                    ArchiveEvent.Kind.RESULT -> showTextDialog(this, "Result", event.text)
                    ArchiveEvent.Kind.ERROR -> {
                        val target = findDialog
                        if (target?.isShowing == true) target.showError(event.text)
                        else showTextDialog(this, "Operation error", event.text, error = true)
                    }
                    ArchiveEvent.Kind.METADATA -> showMetadataDialog(this, JSONObject(event.text)) { set, remove ->
                        model.updateMetadata(set, remove)
                    }
                    ArchiveEvent.Kind.MESSAGE -> model.status(event.text)
                }
            }
        }
        model.overwriteRequests.observe(this) { request ->
            if (request.id > lastOverwriteId) {
                lastOverwriteId = request.id
                showOverwrite(request)
            }
        }
    }


    internal fun updateChrome(state: ArchiveUiState) {
        val largeText = resources.configuration.fontScale >= 1.5f
        toolbar.title = when (state.screen) {
            Screen.HOME -> if (largeText) "ZAR" else getString(R.string.app_name)
            Screen.CONTENTS -> getString(R.string.contents)
            Screen.HISTORY -> getString(R.string.history)
            Screen.TOOLS -> getString(R.string.tools)
            Screen.SETTINGS -> getString(R.string.settings)
        }
        toolbar.subtitle = if (largeText) null else {
            state.archive?.let { archive ->
                archive.displayName + if (archive.dirty) " · Unsaved changes" else ""
            } ?: if (state.screen == Screen.HOME) "Open, create, manage archives" else null
        }
        updatingNavigation = true
        try {
            bottomNavigation.selectedItemId = navigationId(state.screen)
        } finally {
            updatingNavigation = false
        }
        val archiveOpen = state.archive != null
        toolbar.menu.findItem(R.id.action_open).isEnabled = !model.isBusy()
        toolbar.menu.findItem(R.id.action_new).isEnabled = !model.isBusy()
        toolbar.menu.findItem(R.id.action_save).isEnabled = archiveOpen && !model.isBusy()
        toolbar.menu.findItem(R.id.action_save).setTitle(
            if (state.archive?.dirty == true) R.string.save_changes else R.string.save_archive,
        )
        toolbar.menu.findItem(R.id.action_save_as).isEnabled = archiveOpen && !model.isBusy()
        toolbar.menu.findItem(R.id.action_close).isEnabled = archiveOpen && !model.isBusy()
        toolbar.menu.findItem(R.id.action_settings).isEnabled = true
        val actionVisibility = if (largeText) MenuItem.SHOW_AS_ACTION_NEVER else MenuItem.SHOW_AS_ACTION_IF_ROOM
        toolbar.menu.findItem(R.id.action_open).setShowAsAction(actionVisibility)
        toolbar.menu.findItem(R.id.action_new).setShowAsAction(actionVisibility)
        toolbar.menu.findItem(R.id.action_save).setShowAsAction(actionVisibility)
        renderStatus(state, model.progress.value ?: OperationProgress())
    }

    private fun updateProgress(operation: OperationProgress) {
        findDialog?.onProgress(operation)
        renderStatus(model.snapshot(), operation)
        if (lastBusy != operation.active) {
            lastBusy = operation.active
            renderScreen()
        }
    }

    private fun renderStatus(state: ArchiveUiState, operation: OperationProgress) {
        val containerAttribute = when {
            operation.active -> com.google.android.material.R.attr.colorPrimaryContainer
            state.error != null -> com.google.android.material.R.attr.colorErrorContainer
            else -> com.google.android.material.R.attr.colorSurfaceVariant
        }
        val contentAttribute = when {
            operation.active -> com.google.android.material.R.attr.colorOnPrimaryContainer
            state.error != null -> com.google.android.material.R.attr.colorOnErrorContainer
            else -> com.google.android.material.R.attr.colorOnSurfaceVariant
        }
        val message = if (operation.active) {
            operation.message.ifBlank { operation.label }
        } else {
            state.status
        }
        operationCard.visibility = if (message.isBlank() && !operation.active) View.GONE else View.VISIBLE
        operationCard.setCardBackgroundColor(themeColor(containerAttribute))
        operationCard.strokeWidth = if (!operation.active && state.error != null) dp(1) else 0
        operationCard.strokeColor = themeColor(
            if (state.error != null) android.R.attr.colorError
            else com.google.android.material.R.attr.colorOutlineVariant,
        )
        statusView.text = message
        statusView.contentDescription = message
        statusView.setTextColor(themeColor(contentAttribute))
        statusView.accessibilityLiveRegion = if (!operation.active && state.error != null) {
            View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
        } else {
            View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        statusIcon.setImageResource(when {
            operation.active -> R.drawable.ic_history_flat
            state.error != null -> R.drawable.ic_error
            else -> R.drawable.ic_info
        })
        statusIcon.imageTintList = ColorStateList.valueOf(themeColor(contentAttribute))

        val percentage = operation.percentage
        progressBar.visibility = if (operation.active) View.VISIBLE else View.GONE
        progressBar.isIndeterminate = percentage == null
        if (percentage != null) progressBar.progress = percentage
        progressLabel.visibility = if (operation.active) View.VISIBLE else View.GONE
        progressLabel.setTextColor(themeColor(contentAttribute))
        progressLabel.text = buildList {
            if (operation.label.isNotBlank()) add(operation.label)
            if (percentage != null) add("$percentage%")
        }.joinToString(" · ").ifBlank { "Working…" }
        cancelButton.visibility = if (operation.active) View.VISIBLE else View.GONE
        cancelButton.isEnabled = operation.active && operation.cancellable
        cancelButton.text = if (operation.cancellable) "Cancel" else "Cancelling…"
        cancelButton.contentDescription = if (operation.cancellable) {
            "Cancel current operation"
        } else {
            "Cancellation requested"
        }
        cancelButton.setTextColor(themeColor(contentAttribute))
    }

    internal fun onToolbar(itemId: Int): Boolean {
        when (itemId) {
            R.id.action_open -> if (!model.isBusy()) pickers.open()
            R.id.action_new -> if (!model.isBusy()) pickers.newFiles()
            R.id.action_save -> if (!model.isBusy()) model.saveCurrent()
            R.id.action_save_as -> if (!model.isBusy()) pickers.saveAs()
            R.id.action_close -> confirmCloseArchive { }
            R.id.action_settings -> model.navigate(Screen.SETTINGS)
            R.id.action_about -> showAbout(this)
            else -> return false
        }
        return true
    }

    internal fun confirmCloseArchive(onClosed: () -> Unit) {
        val archive = model.snapshot().archive
        if (archive == null || !archive.dirty) {
            model.closeArchive()
            onClosed()
            return
        }
        val dialog = MaterialAlertDialogBuilder(this)
            .setTitle("Unsaved changes")
            .setMessage("Save changes to ${archive.displayName} before closing? You can also cancel and keep it open.")
            .setNegativeButton("Cancel", null)
            .setNeutralButton("Discard") { _, _ ->
                model.closeArchive()
                onClosed()
            }
            .setPositiveButton("Save") { _, _ ->
                model.saveCurrent(onComplete = {
                    model.closeArchive()
                    onClosed()
                })
            }
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setTextColor(themeColor(android.R.attr.colorError))
        }
        dialog.show()
    }

    internal fun persistUri(uri: Uri, write: Boolean) {
        val resolver = contentResolver
        try {
            val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or
                if (write) Intent.FLAG_GRANT_WRITE_URI_PERMISSION else 0
            resolver.takePersistableUriPermission(uri, flags)
        } catch (_: SecurityException) {
            try {
                resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            } catch (_: SecurityException) {
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putLong("last_event", lastEventId)
        outState.putLong("last_overwrite", lastOverwriteId)
        super.onSaveInstanceState(outState)
    }


    internal fun withArchive(action: () -> Unit) {
        if (model.snapshot().archive == null) model.status("Open an archive first.")
        else if (!model.isBusy()) action()
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (event.repeatCount == 0 && event.isAltPressed && !event.isCtrlPressed && !event.isShiftPressed) {
            when (keyCode) {
                KeyEvent.KEYCODE_C -> {
                    if (model.isBusy()) model.cancelOperation()
                    else {
                        FormDialog.cancelActive()
                        overlayDialog?.dismiss()
                    }
                    return true
                }
                KeyEvent.KEYCODE_N -> { if (!model.isBusy()) pickers.newFiles(); return true }
                KeyEvent.KEYCODE_O -> { if (!model.isBusy()) pickers.open(); return true }
                KeyEvent.KEYCODE_A -> { withArchive { pickers.addFiles() }; return true }
                KeyEvent.KEYCODE_E -> { withArchive { pickers.extract() }; return true }
                KeyEvent.KEYCODE_S -> { model.navigate(Screen.SETTINGS); return true }
                KeyEvent.KEYCODE_F -> {
                    withArchive {
                        showFindDialog(this, model.snapshot().archive!!.commits) { filter, pattern, before, after, commit ->
                            model.grepArchive(filter, pattern, before, after, commit)
                        }
                    }
                    return true
                }
                KeyEvent.KEYCODE_I -> { withArchive { model.archiveInformation() }; return true }
                KeyEvent.KEYCODE_J -> {
                    withArchive {
                        showHistoryDialog(this, HistoryAction.JOIN, model.snapshot().archive!!.commits) { input ->
                            model.joinCommits(input.from, input.to, input.newPassword)
                        }
                    }
                    return true
                }
            }
        }
        return super.onKeyUp(keyCode, event)
    }

    private fun showOverwrite(request: OverwriteRequest) {
        val content = verticalContent(20)
        content.addMatch(text(request.prompt, 16f))
        val dialog = MaterialAlertDialogBuilder(this)
            .setTitle("Replace existing item?")
            .setView(content)
            .setNegativeButton("Cancel", null)
            .create()
        overlayDialog = dialog
        fun complete(decision: ZarLibrary.OverwriteDecision?) {
            if (!request.result.isDone) request.result.complete(decision)
            overlayDialog = null
            dialog.dismiss()
        }
        dialog.setOnShowListener {
            val yes = button(
                "Yes", { complete(ZarLibrary.OverwriteDecision.YES) }, emphasis = ButtonEmphasis.OUTLINED,
            ).apply { setTextColor(themeColor(android.R.attr.colorError)) }
            val no = button(
                "No", { complete(ZarLibrary.OverwriteDecision.NO) }, emphasis = ButtonEmphasis.TONAL,
            )
            val yesToAll = button(
                "Yes to all", { complete(ZarLibrary.OverwriteDecision.ALWAYS) }, emphasis = ButtonEmphasis.TEXT,
            ).apply { setTextColor(themeColor(android.R.attr.colorError)) }
            val noToAll = button(
                "No to all", { complete(ZarLibrary.OverwriteDecision.NEVER) }, emphasis = ButtonEmphasis.TEXT,
            )
            content.addMatch(actionRow(listOf(yes, no, yesToAll, noToAll)), top = 16)
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener {
                model.cancelOperation()
                complete(null)
            }
        }
        dialog.setOnDismissListener {
            overlayDialog = null
            if (!request.result.isDone) request.result.complete(null)
        }
        dialog.show()
    }

    companion object {
        private fun navigationId(screen: Screen): Int = when (screen) {
            Screen.HOME -> R.id.nav_home
            Screen.CONTENTS -> R.id.nav_contents
            Screen.HISTORY -> R.id.nav_history
            Screen.TOOLS -> R.id.nav_tools
            Screen.SETTINGS -> R.id.nav_settings
        }

        private fun screenFor(itemId: Int): Screen = when (itemId) {
            R.id.nav_contents -> Screen.CONTENTS
            R.id.nav_history -> Screen.HISTORY
            R.id.nav_tools -> Screen.TOOLS
            R.id.nav_settings -> Screen.SETTINGS
            else -> Screen.HOME
        }
    }
}


internal fun MainActivity.applyTheme(mode: ThemeMode) {
    val night = when (mode) {
        ThemeMode.SYSTEM -> AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM
        ThemeMode.LIGHT, ThemeMode.LATTE -> AppCompatDelegate.MODE_NIGHT_NO
        else -> AppCompatDelegate.MODE_NIGHT_YES
    }
    AppCompatDelegate.setDefaultNightMode(night)
    setTheme(
        when (mode) {
            ThemeMode.LATTE -> R.style.Theme_ZarManager_Latte
            ThemeMode.FRAPPE -> R.style.Theme_ZarManager_Frappe
            ThemeMode.MACCHIATO -> R.style.Theme_ZarManager_Macchiato
            ThemeMode.MOCHA -> R.style.Theme_ZarManager_Mocha
            else -> R.style.Theme_ZarManager
        },
    )
}

