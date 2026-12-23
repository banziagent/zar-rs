package org.zar.manager.core

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.AppSettings
import org.zar.manager.model.IconTheme
import org.zar.manager.model.RecentArchive
import org.zar.manager.model.ThemeMode

class SettingsStore(context: Context) {
    private val preferences = context.getSharedPreferences("zar-manager-settings", Context.MODE_PRIVATE)

    fun load(): AppSettings {
        val scale = preferences.getFloat("ui_scale", 1.0f)
        val blockSize = preferences.getLong("block_size", 0L)
        return AppSettings(
            themeMode = ThemeMode.from(preferences.getString("theme", ThemeMode.SYSTEM.value)!!),
            iconTheme = IconTheme.from(preferences.getString("icons", IconTheme.CRYSTAL.value)!!),
            uiScale = if (scale in UI_SCALES) scale else 1.0f,
            compressionLevel = preferences.getInt("compression", 6).coerceIn(-7, 22),
            blockSize = if (blockSize == 0L || blockSize in 65_536L..33_554_432L) blockSize else 0L,
            saveMetadata = preferences.getBoolean("save_metadata", true),
            saveModificationTime = preferences.getBoolean("save_modification_time", true),
            saveCreationTime = preferences.getBoolean("save_creation_time", false),
            saveAccessTime = preferences.getBoolean("save_access_time", false),
            includeSpecialFiles = preferences.getBoolean("include_special_files", false),
            validateOnRead = preferences.getBoolean("validate_on_read", true),
            skipUnselectedValidation = preferences.getBoolean("skip_unselected_validation", false),
            defaultAead = preferences.getString("aead", "aes-256-gcm")!!,
            defaultEncryptionScope = preferences.getString("encryption_scope", "header-and-data")!!,
            includeFiles = preferences.getString("include_files", "")!!,
            excludeFiles = preferences.getString("exclude_files", "")!!,
            includeFolders = preferences.getString("include_folders", "")!!,
            excludeFolders = preferences.getString("exclude_folders", "")!!,
        )
    }

    fun save(settings: AppSettings) {
        preferences.edit()
            .putString("theme", settings.themeMode.value)
            .putString("icons", settings.iconTheme.value)
            .putFloat("ui_scale", settings.uiScale)
            .putInt("compression", settings.compressionLevel)
            .putLong("block_size", settings.blockSize)
            .putBoolean("save_metadata", settings.saveMetadata)
            .putBoolean("save_modification_time", settings.saveModificationTime)
            .putBoolean("save_creation_time", settings.saveCreationTime)
            .putBoolean("save_access_time", settings.saveAccessTime)
            .putBoolean("include_special_files", settings.includeSpecialFiles)
            .putBoolean("validate_on_read", settings.validateOnRead)
            .putBoolean("skip_unselected_validation", settings.skipUnselectedValidation)
            .putString("aead", settings.defaultAead)
            .putString("encryption_scope", settings.defaultEncryptionScope)
            .putString("include_files", settings.includeFiles)
            .putString("exclude_files", settings.excludeFiles)
            .putString("include_folders", settings.includeFolders)
            .putString("exclude_folders", settings.excludeFolders)
            .apply()
    }

    fun recents(): List<RecentArchive> {
        val array = try {
            JSONArray(preferences.getString("recents", "[]")!!)
        } catch (_: Exception) {
            JSONArray()
        }
        return buildList {
            for (index in 0 until array.length()) {
                val item = array.optJSONObject(index) ?: continue
                val uri = item.optString("uri", "")
                if (uri.isNotBlank()) {
                    add(RecentArchive(uri, item.optString("name", "archive.zar"), item.optLong("opened", 0L)))
                }
            }
        }.sortedByDescending { it.lastOpened }.take(20)
    }

    fun saveRecents(recents: List<RecentArchive>) {
        val array = JSONArray()
        recents.sortedByDescending { it.lastOpened }.take(20).forEach { recent ->
            array.put(JSONObject()
                .put("uri", recent.uri)
                .put("name", recent.displayName)
                .put("opened", recent.lastOpened))
        }
        preferences.edit().putString("recents", array.toString()).apply()
    }

    companion object {
        val UI_SCALES = setOf(1.0f, 1.25f, 1.5f, 1.75f, 2.0f)
    }
}
