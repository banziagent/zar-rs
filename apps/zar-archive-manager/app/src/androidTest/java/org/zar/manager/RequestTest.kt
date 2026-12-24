package org.zar.manager

import android.content.Context
import org.json.JSONObject
import org.zar.manager.core.PasswordStore
import org.zar.manager.core.Requests
import org.zar.manager.core.SafIo
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.CreateOptions
import org.zar.manager.model.ExtractOptions
import java.io.File

class RequestTest(context: Context) : DeviceTest(context) {
    fun testCreateRequestContainsEncryptionAndFilters() {
        val options = CreateOptions(
            compressionLevel = 9,
            blockSize = 1_048_576L,
            includeFiles = "*.txt\n",
            excludeFolders = "build\n",
            encrypt = true,
            password = "secret",
            passwordConfirmation = "secret",
            aead = "chacha20-poly1305",
            encryptionScope = "header",
        )
        val request = Requests.create(File("/tmp/archive.zar"), listOf("/tmp/source"), options)
        assertEquals(9, request.getInt("compression_level"))
        assertEquals(1_048_576L, request.getLong("block_size"))
        assertEquals("secret", request.getString("password"))
        assertEquals("chacha20-poly1305", request.getString("aead"))
        assertEquals("header", request.getString("encryption_scope"))
        assertEquals("*.txt", request.getJSONArray("include_files").getString(0))
        assertEquals("build", request.getJSONArray("exclude_folders").getString(0))
    }

    fun testAddCanLeaveNewCommitUnencrypted() {
        val passwords = PasswordStore()
        passwords.setDefault("old-secret")
        val plain = Requests.add(
            File("/tmp/archive.zar"),
            listOf("/tmp/source"),
            CreateOptions(),
            passwords,
            listOf("00000001", "00000002"),
        )
        assertFalse(plain.has("password"))
        val history = plain.getJSONObject("passwords")
        assertEquals("old-secret", history.getString("00000001"))
        assertEquals("old-secret", history.getString("00000002"))

        val encrypted = Requests.add(
            File("/tmp/archive.zar"),
            listOf("/tmp/source"),
            CreateOptions(encrypt = true, password = "new-secret", passwordConfirmation = "new-secret"),
            passwords,
            listOf("00000001"),
        )
        assertEquals("new-secret", encrypted.getString("password"))
    }

    fun testExtractMergesSelectionAndFilterPatterns() {
        val selected = listOf(
            ArchiveEntry("dir/a*.txt", "file", 1),
            ArchiveEntry("dir/sub", "directory", 0),
        )
        val request = Requests.extract(
            File("/tmp/archive.zar"),
            File("/tmp/output"),
            selected,
            ExtractOptions(
                dryRun = true,
                includeFiles = "*.md",
                includeFolders = "other",
            ),
            PasswordStore(),
        )
        val files = request.getJSONArray("include_files")
        val folders = request.getJSONArray("include_folders")
        assertEquals(2, files.length())
        assertEquals(2, folders.length())
        assertEquals("*.md", files.getString(0))
        assertEquals("dir/a[*].txt", files.getString(1))
        assertTrue(request.getBoolean("dry_run"))
        assertFalse(request.getBoolean("restore_symlinks"))
    }

    fun testPasswordCopyAndClear() {
        val original = PasswordStore()
        original.setDefault("default")
        original.setCommitPassword("00000001", "commit")
        val copy = original.copy()
        original.clear()
        val request = JSONObject()
        copy.applyTo(request)
        assertEquals("default", request.getString("password"))
        assertEquals("commit", request.getJSONObject("passwords").getString("00000001"))
        copy.clear()
        val cleared = JSONObject()
        copy.applyTo(cleared)
        assertFalse(cleared.has("password"))
        assertFalse(cleared.has("passwords"))
    }

    fun testUniqueStagedNames() {
        val used = mutableSetOf<String>()
        assertEquals("file.txt", SafIo.uniqueStagedInputName("file.txt", used))
        assertEquals("file (2).txt", SafIo.uniqueStagedInputName("file.txt", used))
        assertEquals("file (3).txt", SafIo.uniqueStagedInputName("file.txt", used))
    }
}
