package org.zar.manager.ui

import androidx.appcompat.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.widget.FrameLayout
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
import com.google.android.material.color.MaterialColors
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
    private lateinit var progressBar: ProgressBar
    private lateinit var cancelButton: MaterialButton
    private lateinit var bottomNavigation: BottomNavigationView
    private var updatingNavigation = false
    private var lastBusy = false
    private var lastEventId = 0L
    private var lastOverwriteId = 0L
    private var overlayDialog: AlertDialog? = null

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
        val root = verticalContent(0)
        toolbar = MaterialToolbar(this).apply {
            title = getString(R.string.app_name)
            inflateMenu(R.menu.toolbar)
            setOnMenuItemClickListener { onToolbar(it.itemId) }
        }
        root.addView(toolbar, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT,
        ))
        progressBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            visibility = View.GONE
            setPadding(dp(16), 0, dp(16), 0)
        }
        root.addMatch(progressBar, top = 0)
        statusView = text("", 14f, muted = true).apply {
            setPadding(dp(16), dp(8), dp(16), dp(8))
            setTextIsSelectable(true)
        }
        root.addView(statusView)
        cancelButton = button("Cancel operation", { model.cancelOperation() }, enabled = false).apply {
            visibility = View.GONE
            setPadding(dp(16), 0, dp(16), 0)
        }
        root.addMatch(cancelButton, top = 0)
        screenContainer = FrameLayout(this)
        root.addView(screenContainer, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ))
        bottomNavigation = BottomNavigationView(this).apply {
            labelVisibilityMode = NavigationBarView.LABEL_VISIBILITY_LABELED
            inflateMenu(R.menu.bottom_navigation)
            setOnItemSelectedListener { item ->
                if (!updatingNavigation) model.navigate(screenFor(item.itemId))
                true
            }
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
            if (lastBusy != operation.active) {
                lastBusy = operation.active
                renderScreen()
            }
        }
        model.events.observe(this) { event ->
            if (event.id > lastEventId) {
                lastEventId = event.id
                when (event.kind) {
                    ArchiveEvent.Kind.RESULT -> showTextDialog(this, "Result", event.text)
                    ArchiveEvent.Kind.ERROR -> showTextDialog(this, "Operation error", event.text)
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
        toolbar.subtitle = state.archive?.let { archive ->
            archive.displayName + if (archive.dirty) " · Unsaved changes" else ""
        }
        statusView.text = state.status
        statusView.setTextColor(MaterialColors.getColor(
            statusView,
            if (state.error != null) android.R.attr.colorError
            else com.google.android.material.R.attr.colorOnSurfaceVariant,
        ))
        updatingNavigation = true
        bottomNavigation.selectedItemId = navigationId(state.screen)
        updatingNavigation = false
        val archiveOpen = state.archive != null
        toolbar.menu.findItem(R.id.action_open).isEnabled = !model.isBusy()
        toolbar.menu.findItem(R.id.action_new).isEnabled = !model.isBusy()
        toolbar.menu.findItem(R.id.action_save).isEnabled = archiveOpen && !model.isBusy()
        toolbar.menu.findItem(R.id.action_save_as).isEnabled = archiveOpen && !model.isBusy()
        toolbar.menu.findItem(R.id.action_close).isEnabled = archiveOpen && !model.isBusy()
    }

    private fun updateProgress(operation: OperationProgress) {
        progressBar.visibility = if (operation.active) View.VISIBLE else View.GONE
        val percentage = operation.percentage
        progressBar.isIndeterminate = percentage == null
        if (percentage != null) progressBar.progress = percentage
        cancelButton.visibility = if (operation.active) View.VISIBLE else View.GONE
        cancelButton.isEnabled = operation.active && operation.cancellable
        cancelButton.text = if (operation.cancellable) "Cancel operation" else "Cancelling…"
        if (operation.active) {
            statusView.text = operation.message.ifBlank { operation.label }
        }
    }

    internal fun onToolbar(itemId: Int): Boolean {
        when (itemId) {
            R.id.action_open -> if (!model.isBusy()) pickers.open()
            R.id.action_new -> if (!model.isBusy()) pickers.newFiles()
            R.id.action_save -> model.saveCurrent()
            R.id.action_save_as -> pickers.saveAs()
            R.id.action_close -> confirmCloseArchive { }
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
        MaterialAlertDialogBuilder(this)
            .setTitle("Unsaved changes")
            .setMessage("Save changes to ${archive.displayName} before closing?")
            .setNegativeButton("Cancel", null)
            .setNeutralButton("Save") { _, _ -> model.saveCurrent(onComplete = {
                model.closeArchive()
                onClosed()
            }) }
            .setPositiveButton("Discard") { _, _ ->
                model.closeArchive()
                onClosed()
            }
            .show()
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
            val actions = rowContent()
            listOf(
                button("Yes", { complete(ZarLibrary.OverwriteDecision.YES) }),
                button("No", { complete(ZarLibrary.OverwriteDecision.NO) }),
            ).forEach { actions.addRow(it) }
            content.addMatch(actions)
            content.addMatch(button("Yes to all", { complete(ZarLibrary.OverwriteDecision.ALWAYS) }))
            content.addMatch(button("No to all", { complete(ZarLibrary.OverwriteDecision.NEVER) }))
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

