package org.zar.manager

import android.content.Context
import org.zar.manager.core.SettingsStore
import org.zar.manager.model.AppSettings
import org.zar.manager.model.IconTheme
import org.zar.manager.model.RecentArchive
import org.zar.manager.model.ThemeMode

class SettingsStoreTest(context: Context) : DeviceTest(context) {
    override fun setUp() {
        super.setUp()
        context.getSharedPreferences("zar-manager-settings", 0).edit().clear().commit()
    }

    override fun tearDown() {
        context.getSharedPreferences("zar-manager-settings", 0).edit().clear().commit()
        super.tearDown()
    }

    fun testSettingsRoundTrip() {
        val store = SettingsStore(context)
        val expected = AppSettings(
            themeMode = ThemeMode.MOCHA,
            iconTheme = IconTheme.FLAT,
            uiScale = 1.5f,
            compressionLevel = 12,
            blockSize = 1_048_576L,
            saveMetadata = false,
            saveModificationTime = false,
            saveCreationTime = true,
            validateOnRead = false,
            skipUnselectedValidation = true,
            defaultAead = "chacha20-poly1305",
            defaultEncryptionScope = "data",
            includeFiles = "*.kt",
            excludeFolders = "build",
        )
        store.save(expected)
        assertEquals(expected, store.load())
    }

    fun testRecentsAreSortedAndLimited() {
        val store = SettingsStore(context)
        val recents = (1..25).map { RecentArchive("content://$it", "archive-$it.zar", it.toLong()) }
        store.saveRecents(recents)
        val loaded = store.recents()
        assertEquals(20, loaded.size)
        assertEquals("content://25", loaded.first().uri)
        assertEquals("content://6", loaded.last().uri)
    }
}
