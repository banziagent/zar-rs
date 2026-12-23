package org.zar.manager.model

enum class Screen { HOME, CONTENTS, HISTORY, TOOLS, SETTINGS }

enum class ThemeMode(val value: String, val label: String) {
    SYSTEM("system", "System"),
    LIGHT("light", "Light"),
    DARK("dark", "Dark"),
    LATTE("catppuccin-latte", "Catppuccin Latte"),
    FRAPPE("catppuccin-frappe", "Catppuccin Frappe"),
    MACCHIATO("catppuccin-macchiato", "Catppuccin Macchiato"),
    MOCHA("catppuccin-mocha", "Catppuccin Mocha");

    companion object {
        fun from(value: String): ThemeMode = entries.firstOrNull { it.value == value } ?: SYSTEM
    }
}

enum class IconTheme(val value: String, val label: String) {
    CRYSTAL("crystal", "Crystal"),
    FLAT("flat", "Flat");

    companion object {
        fun from(value: String): IconTheme = entries.firstOrNull { it.value == value } ?: CRYSTAL
    }
}

data class AppSettings(
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val iconTheme: IconTheme = IconTheme.CRYSTAL,
    val uiScale: Float = 1.0f,
    val compressionLevel: Int = 6,
    val blockSize: Long = 0L,
    val saveMetadata: Boolean = true,
    val saveModificationTime: Boolean = true,
    val saveCreationTime: Boolean = false,
    val saveAccessTime: Boolean = false,
    val includeSpecialFiles: Boolean = false,
    val validateOnRead: Boolean = true,
    val skipUnselectedValidation: Boolean = false,
    val defaultAead: String = "aes-256-gcm",
    val defaultEncryptionScope: String = "header-and-data",
    val includeFiles: String = "",
    val excludeFiles: String = "",
    val includeFolders: String = "",
    val excludeFolders: String = "",
)
