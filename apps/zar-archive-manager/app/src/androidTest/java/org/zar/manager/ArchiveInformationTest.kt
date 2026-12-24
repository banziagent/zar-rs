package org.zar.manager

import android.content.Context
import android.view.KeyEvent
import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveInformationParser
import org.zar.manager.ui.shouldCloseInformationDialog

class ArchiveInformationTest(context: Context) : DeviceTest(context) {
    fun testInformationParsingAndLockedHeaders() {
        val first = JSONObject()
            .put("id", "00000001")
            .put("name", "initial")
            .put("description", "First commit")
            .put("size", 1000L)
            .put("header_size", 100L)
            .put("data_size", 900L)
            .put("created_unix_millis", 1_700_000_000_000L)
            .put("user", "alice")
            .put("uncompressed_size", 2000L)
            .put("ratio_percent", 50.0)
            .put("header_encrypted", false)
            .put("data_encrypted", false)
            .put("header_compression", JSONObject()
                .put("compressed_size", 80L)
                .put("uncompressed_size", 100L)
                .put("ratio_percent", 80.0))
            .put("cross_commit_references", JSONArray().put(JSONObject()
                .put("referencing_commit", "00000002")
                .put("source_commit", "00000001")
                .put("path", "docs/a.txt")))
            .put("header_changes", JSONObject().put("files_added_or_updated", 2))
            .put("details", JSONObject()
                .put("header_changes", JSONObject().put("files_added_or_updated", 2))
                .put("groups", JSONObject().put("tiny files", JSONObject()
                    .put("files", 2)
                    .put("compressed_size", 100L)
                    .put("uncompressed_size", 200L)))
                .put("deduplicated_files", 1)
                .put("deduplicated_uncompressed_size", 50L)
                .put("entry_metadata", JSONObject().put("owner", 2)))
            .put("blocks", JSONArray().put(JSONObject()
                .put("index", 10)
                .put("compressed_size", 500L)
                .put("ratio_percent", 25.0)
                .put("file_count", 2)
                .put("file_groups", JSONArray().put("tiny files"))))
        val locked = JSONObject()
            .put("id", "00000002")
            .put("size", 500L)
            .put("header_size", 50L)
            .put("data_size", 450L)
            .put("uncompressed_size", JSONObject.NULL)
            .put("header_encrypted", true)
            .put("data_encrypted", true)
            .put("encryption_algorithm", "aes-256-gcm")
            .put("header_changes", JSONObject.NULL)
            .put("details", JSONObject.NULL)
            .put("cross_commit_references", JSONObject.NULL)
            .put("blocks", JSONArray().put(JSONObject()
                .put("index", 11)
                .put("compressed_size", 250L)
                .put("file_count", JSONObject.NULL)
                .put("file_groups", JSONObject.NULL)))
        val payload = JSONObject()
            .put("archive", "sample.zar")
            .put("commits", JSONArray().put(first).put(locked))
            .put("metadata", JSONObject().put("version", 3).put("owner", "alice"))

        val information = ArchiveInformationParser.parse(payload.toString())
        assertEquals("sample.zar", information.archiveName)
        assertEquals(2, information.commits.size)
        assertEquals(1500L, information.storedSize)
        assertNull(information.uncompressedSize)
        assertNull(information.referenceCount)
        assertEquals(3, information.metadata.getInt("version"))

        val readable = information.commits[0]
        assertEquals(1, readable.references?.size)
        assertEquals("docs/a.txt", readable.references?.get(0)?.path)
        assertEquals(1, readable.blocks.size)
        assertEquals(10L, readable.blocks[0].index)
        assertEquals(listOf("tiny files"), readable.blocks[0].fileGroups)
        assertEquals(80.0, readable.headerCompression?.ratioPercent)

        val lockedCommit = information.commits[1]
        assertTrue(lockedCommit.locked)
        assertEquals("header and data (AES-256-GCM)", lockedCommit.encryptionLabel)
        assertNull(lockedCommit.blocks[0].fileCount)
        assertNull(lockedCommit.blocks[0].fileGroups)

        val readableOnly = ArchiveInformationParser.parse(JSONObject()
            .put("archive", "sample.zar")
            .put("commits", JSONArray().put(first))
            .toString())
        assertEquals(2000L, readableOnly.uncompressedSize)
        assertEquals(1, readableOnly.referenceCount)
        assertEquals(0, readableOnly.metadata.length())
    }

    fun testInformationDialogCloseShortcut() {
        fun event(action: Int, keyCode: Int, metaState: Int) =
            KeyEvent(0L, 0L, action, keyCode, 0, metaState)

        assertTrue(shouldCloseInformationDialog(
            KeyEvent.KEYCODE_C,
            event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_C, KeyEvent.META_ALT_ON),
        ))
        assertFalse(shouldCloseInformationDialog(
            KeyEvent.KEYCODE_C,
            event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_C, 0),
        ))
        assertFalse(shouldCloseInformationDialog(
            KeyEvent.KEYCODE_X,
            event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_X, KeyEvent.META_ALT_ON),
        ))
        assertFalse(shouldCloseInformationDialog(
            KeyEvent.KEYCODE_C,
            event(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_C, KeyEvent.META_ALT_ON),
        ))
        assertFalse(shouldCloseInformationDialog(
            KeyEvent.KEYCODE_C,
            event(
                KeyEvent.ACTION_UP,
                KeyEvent.KEYCODE_C,
                KeyEvent.META_ALT_ON or KeyEvent.META_CTRL_ON,
            ),
        ))
    }
}
