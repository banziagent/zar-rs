package org.zar.manager.ui

import android.view.View
import org.zar.manager.core.SettingsStore
import org.zar.manager.model.AppSettings
import org.zar.manager.model.IconTheme
import org.zar.manager.model.ThemeMode

internal fun MainActivity.settingsScreen(): View {
    val initial = model.snapshot().settings
    val content = verticalContent(20)
    content.addMatch(text("Settings", 26f))
    content.addMatch(text("Appearance", 20f))
    val themes = ThemeMode.entries
    val (themeLabel, theme) = contextSpinner("Theme", themes.map { it.label }, themes.indexOf(initial.themeMode))
    val icons = IconTheme.entries
    val (iconLabel, icon) = contextSpinner("Icon theme", icons.map { it.label }, icons.indexOf(initial.iconTheme))
    val scales = SettingsStore.UI_SCALES.sorted()
    val (scaleLabel, scale) = contextSpinner("UI text scale", scales.map { "${it}×" }, scales.indexOf(initial.uiScale))
    content.addMatch(themeLabel); content.addMatch(theme)
    content.addMatch(iconLabel); content.addMatch(icon)
    content.addMatch(scaleLabel); content.addMatch(scale)

    content.addMatch(text("Compression and metadata", 20f))
    val levels = (-7..22).map { it.toString() }
    val (levelLabel, level) = contextSpinner("Default compression level", levels, initial.compressionLevel + 7)
    val blocks = listOf(0L, 65_536L, 131_072L, 262_144L, 524_288L, 1_048_576L, 2_097_152L, 4_194_304L, 8_388_608L, 16_777_216L, 33_554_432L)
    val blockLabels = listOf("Automatic", "64 KiB", "128 KiB", "256 KiB", "512 KiB", "1 MiB", "2 MiB", "4 MiB", "8 MiB", "16 MiB", "32 MiB")
    val (blockLabel, block) = contextSpinner("Default block size", blockLabels, blocks.indexOf(initial.blockSize).coerceAtLeast(0))
    content.addMatch(levelLabel); content.addMatch(level)
    content.addMatch(blockLabel); content.addMatch(block)
    val metadata = check("Save file metadata by default", initial.saveMetadata)
    val modified = check("Save modification times by default", initial.saveModificationTime)
    val created = check("Save creation times by default", initial.saveCreationTime)
    val accessed = check("Save access times by default", initial.saveAccessTime)
    val special = check("Include special files by default", initial.includeSpecialFiles)
    listOf(metadata, modified, created, accessed, special).forEach { content.addMatch(it, top = 0) }

    content.addMatch(text("Extraction validation", 20f))
    val validate = check("Validate checksums while reading", initial.validateOnRead)
    val skip = check("Skip unselected frame validation", initial.skipUnselectedValidation)
    content.addMatch(validate); content.addMatch(skip)

    content.addMatch(text("Encryption defaults", 20f))
    val algorithmValues = listOf("aes-256-gcm", "chacha20-poly1305")
    val (aeadLabel, aead) = contextSpinner(
        "Algorithm", listOf("AES-256-GCM", "ChaCha20-Poly1305"), algorithmValues.indexOf(initial.defaultAead).coerceAtLeast(0),
    )
    val scopeValues = listOf("header-and-data", "header", "data")
    val (scopeLabel, scope) = contextSpinner(
        "Scope", listOf("Header and data", "Header only", "Data only"), scopeValues.indexOf(initial.defaultEncryptionScope).coerceAtLeast(0),
    )
    content.addMatch(aeadLabel); content.addMatch(aead)
    content.addMatch(scopeLabel); content.addMatch(scope)

    content.addMatch(text("Default filters (one pattern per line)", 20f))
    val (includeFilesLayout, includeFiles) = input("Include files", initial.includeFiles, multiline = true)
    val (excludeFilesLayout, excludeFiles) = input("Exclude files", initial.excludeFiles, multiline = true)
    val (includeFoldersLayout, includeFolders) = input("Include folders", initial.includeFolders, multiline = true)
    val (excludeFoldersLayout, excludeFolders) = input("Exclude folders", initial.excludeFolders, multiline = true)
    listOf(includeFilesLayout, excludeFilesLayout, includeFoldersLayout, excludeFoldersLayout).forEach { content.addMatch(it) }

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
    content.addMatch(actionButton("Save settings", {
        model.updateSettings(readSettings())
        model.status("Settings saved.")
    }))
    content.addMatch(actionButton("Apply appearance and recreate", {
        val settings = readSettings()
        model.updateSettings(settings)
        applyTheme(settings.themeMode)
        recreate()
    }))
    content.addMatch(actionButton("About ZAR Archive Manager", { showAbout(this) }))
    return scrollContent(content)
}

private fun MainActivity.contextSpinner(
    label: String,
    items: List<String>,
    selected: Int,
) = spinner(label, items, selected)
