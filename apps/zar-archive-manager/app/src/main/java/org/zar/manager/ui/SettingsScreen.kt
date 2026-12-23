package org.zar.manager.ui

import android.view.View
import org.zar.manager.R
import org.zar.manager.core.SettingsStore
import org.zar.manager.model.AppSettings
import org.zar.manager.model.IconTheme
import org.zar.manager.model.ThemeMode

internal fun MainActivity.settingsScreen(): View {
    val initial = model.snapshot().settings
    val content = verticalContent(20)
    content.addView(sectionHeader(
        "Preferences", "Customize appearance and the defaults used by archive operations.",
    ))
    fun addSection(title: String, description: String, body: android.widget.LinearLayout, top: Int = 20) {
        content.addMatch(sectionHeader(title, description), top = top)
        content.addMatch(card(body), top = 8)
    }

    val appearance = verticalContent(0)
    val themes = ThemeMode.entries
    val (themeLabel, theme) = contextSpinner("Theme", themes.map { it.label }, themes.indexOf(initial.themeMode))
    val icons = IconTheme.entries
    val (iconLabel, icon) = contextSpinner("Icon theme", icons.map { it.label }, icons.indexOf(initial.iconTheme))
    val scales = SettingsStore.UI_SCALES.sorted()
    val (scaleLabel, scale) = contextSpinner("UI text scale", scales.map { "${it}×" }, scales.indexOf(initial.uiScale))
    appearance.addMatch(themeLabel, top = 0)
    appearance.addMatch(theme, top = 4)
    appearance.addMatch(iconLabel, top = 12)
    appearance.addMatch(icon, top = 4)
    appearance.addMatch(scaleLabel, top = 12)
    appearance.addMatch(scale, top = 4)
    appearance.addMatch(text(
        "Crystal uses filled archive icons; Flat uses outlines. Text scale is combined with the system font size.",
        13f,
        muted = true,
    ), top = 12)
    addSection(
        "Appearance",
        "System, Light, Dark, and all Catppuccin variants remain available.",
        appearance,
        top = 8,
    )

    val compression = verticalContent(0)
    val levels = (-7..22).map { it.toString() }
    val (levelLabel, level) = contextSpinner("Default compression level", levels, initial.compressionLevel + 7)
    val blocks = listOf(0L, 65_536L, 131_072L, 262_144L, 524_288L, 1_048_576L, 2_097_152L, 4_194_304L, 8_388_608L, 16_777_216L, 33_554_432L)
    val blockLabels = listOf("Automatic", "64 KiB", "128 KiB", "256 KiB", "512 KiB", "1 MiB", "2 MiB", "4 MiB", "8 MiB", "16 MiB", "32 MiB")
    val (blockLabel, block) = contextSpinner("Default block size", blockLabels, blocks.indexOf(initial.blockSize).coerceAtLeast(0))
    compression.addMatch(levelLabel, top = 0)
    compression.addMatch(level, top = 4)
    compression.addMatch(blockLabel, top = 12)
    compression.addMatch(block, top = 4)
    val metadata = check("Save file metadata by default", initial.saveMetadata)
    val modified = check("Save modification times by default", initial.saveModificationTime)
    val created = check("Save creation times by default", initial.saveCreationTime)
    val accessed = check("Save access times by default", initial.saveAccessTime)
    val special = check("Include special files by default", initial.includeSpecialFiles)
    listOf(metadata, modified, created, accessed, special).forEach { compression.addMatch(it, top = 0) }
    addSection(
        "Compression and metadata",
        "Defaults for new archives. Individual operation dialogs can override them.",
        compression,
    )

    val validation = verticalContent(0)
    val validate = check("Validate checksums while reading", initial.validateOnRead)
    val skip = check("Skip unselected frame validation", initial.skipUnselectedValidation)
    validation.addMatch(validate, top = 0)
    validation.addMatch(skip, top = 0)
    validation.addMatch(text(
        "Checksum validation helps detect damaged data. Skipping unselected frames can reduce work during filtered extraction.",
        13f,
        muted = true,
    ), top = 8)
    addSection("Extraction validation", "Default integrity checks used when extracting.", validation)

    val encryption = verticalContent(0)
    val algorithmValues = listOf("aes-256-gcm", "chacha20-poly1305")
    val (aeadLabel, aead) = contextSpinner(
        "Algorithm", listOf("AES-256-GCM", "ChaCha20-Poly1305"), algorithmValues.indexOf(initial.defaultAead).coerceAtLeast(0),
    )
    val scopeValues = listOf("header-and-data", "header", "data")
    val (scopeLabel, scope) = contextSpinner(
        "Scope", listOf("Header and data", "Header only", "Data only"), scopeValues.indexOf(initial.defaultEncryptionScope).coerceAtLeast(0),
    )
    encryption.addMatch(aeadLabel, top = 0)
    encryption.addMatch(aead, top = 4)
    encryption.addMatch(scopeLabel, top = 12)
    encryption.addMatch(scope, top = 4)
    addSection(
        "Encryption defaults",
        "Used when encryption is enabled in an operation dialog. Passwords are never stored here.",
        encryption,
    )

    val filters = verticalContent(0)
    val (includeFilesLayout, includeFiles) = input("Include files", initial.includeFiles, multiline = true)
    val (excludeFilesLayout, excludeFiles) = input("Exclude files", initial.excludeFiles, multiline = true)
    val (includeFoldersLayout, includeFolders) = input("Include folders", initial.includeFolders, multiline = true)
    val (excludeFoldersLayout, excludeFolders) = input("Exclude folders", initial.excludeFolders, multiline = true)
    listOf(includeFilesLayout, excludeFilesLayout, includeFoldersLayout, excludeFoldersLayout).forEach {
        filters.addMatch(it, top = 8)
    }
    addSection(
        "Default filters",
        "Enter one fnmatch pattern per line. Leave a field blank to allow all matching entries.",
        filters,
    )

    fun readSettings() = AppSettings(
        themeMode = themes[theme.selectedItemPosition],
        iconTheme = icons[icon.selectedItemPosition],
        uiScale = scales[scale.selectedItemPosition],
        compressionLevel = levels[level.selectedItemPosition].toInt(),
        blockSize = blocks[block.selectedItemPosition],
        saveMetadata = metadata.isChecked,
        saveModificationTime = modified.isChecked,
        saveCreationTime = created.isChecked,
        saveAccessTime = accessed.isChecked,
        includeSpecialFiles = special.isChecked,
        validateOnRead = validate.isChecked,
        skipUnselectedValidation = skip.isChecked,
        defaultAead = algorithmValues[aead.selectedItemPosition],
        defaultEncryptionScope = scopeValues[scope.selectedItemPosition],
        includeFiles = includeFiles.text.toString(),
        excludeFiles = excludeFiles.text.toString(),
        includeFolders = includeFolders.text.toString(),
        excludeFolders = excludeFolders.text.toString(),
    )
    val actions = verticalContent(0)
    actions.addView(button("Save settings", {
        model.updateSettings(readSettings())
        model.status("Settings saved.")
    }, !model.isBusy(), icon = R.drawable.ic_save))
    actions.addMatch(button("Save & apply appearance", {
        val settings = readSettings()
        model.updateSettings(settings)
        applyTheme(settings.themeMode)
        recreate()
    }, !model.isBusy(), ButtonEmphasis.TONAL, R.drawable.ic_settings), top = 8)
    actions.addMatch(text(
        "Save settings keeps the current screen. Save & apply appearance recreates it to apply theme and text scale changes.",
        13f,
        muted = true,
    ), top = 8)
    actions.addMatch(button(
        "About ZAR Archive Manager", { showAbout(this) }, !model.isBusy(),
        ButtonEmphasis.TEXT, R.drawable.ic_info,
    ), top = 8)
    addSection("Apply and about", "Review your changes before leaving this screen.", actions)
    content.addMatch(View(this).apply { minimumHeight = dp(16) }, top = 8)
    return scrollContent(content)
}

private fun MainActivity.contextSpinner(
    label: String,
    items: List<String>,
    selected: Int,
) = spinner(label, items, selected)
