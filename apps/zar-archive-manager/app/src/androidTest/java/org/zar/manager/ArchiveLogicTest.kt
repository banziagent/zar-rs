package org.zar.manager

import android.content.Context
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.ArchiveJson
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CommitInfo
import org.zar.manager.model.CreateOptions

class ArchiveLogicTest(context: Context) : DeviceTest(context) {
    fun testDirectoryBrowsingFilteringAndSummaries() {
        val entries = listOf(
            ArchiveEntry("root.txt", "file", 10),
            ArchiveEntry("dir/a.txt", "file", 20),
            ArchiveEntry("dir/sub/b.txt", "file", 30),
            ArchiveEntry("dir/empty", "directory", 0),
        )
        val root = ArchiveLogic.entriesInDirectory(entries, "")
        assertEquals(listOf("dir", "root.txt"), root.map { it.path })
        val children = ArchiveLogic.entriesInDirectory(entries, "dir")
        assertEquals(listOf("dir/empty", "dir/sub", "dir/a.txt"), children.map { it.path })
        assertEquals(listOf("dir/a.txt"), ArchiveLogic.entriesInDirectory(entries, "dir", "a.txt").map { it.path })
        val summary = ArchiveLogic.summarizeDirectories(entries).getValue("dir")
        assertEquals(3, summary.itemCount)
        assertEquals(50L, summary.size)
        assertEquals(Long.MAX_VALUE, ArchiveLogic.saturatedAdd(Long.MAX_VALUE - 1, 20))
    }

    fun testValidationAndCanonicalPaths() {
        assertNull(ArchiveLogic.validateCommitName("release_1.2"))
        assertNotNull(ArchiveLogic.validateCommitName("not valid"))
        assertNotNull(ArchiveLogic.validateDescription((1..9).joinToString("\n")))
        assertTrue(ArchiveLogic.validArchivePath("folder/file.txt"))
        assertFalse(ArchiveLogic.validArchivePath("/absolute"))
        assertFalse(ArchiveLogic.validArchivePath("folder/../file"))
        assertFalse(ArchiveLogic.validArchivePath("folder//file"))
        assertNotNull(ArchiveLogic.validateCreateOptions(CreateOptions(encrypt = true)))
        assertNotNull(ArchiveLogic.validateCreateOptions(CreateOptions(
            encrypt = true, password = "one", passwordConfirmation = "two",
        )))
        assertNull(ArchiveLogic.validateCreateOptions(CreateOptions(
            encrypt = true, password = "secret", passwordConfirmation = "secret",
        )))
    }

    fun testCommitRanges() {
        val commits = listOf(commit("00000001"), commit("00000002"), commit("00000003"))
        assertEquals(2, ArchiveLogic.commitRange(commits, "00000002", "00000003")!!.size)
        assertEquals(3, ArchiveLogic.commitRange(commits, "", "")!!.size)
        assertNull(ArchiveLogic.commitRange(commits, "00000003", "00000001"))
        assertNull(ArchiveLogic.commitRange(commits, "missing", ""))
    }

    fun testJsonParsingAndLockedCommits() {
        val entries = ArchiveJson.entries("""[
            {"path":"a.txt","type":"file","size":12},
            {"path":"dir","type":"directory","size":0}
        ]""")
        assertEquals(2, entries.size)
        assertEquals("a.txt", entries[0].name)
        val commits = ArchiveJson.commits("""[
            {"id":"00000001","size":20,"header_encrypted":true,"data_encrypted":true,"header_changes":null},
            {"id":"00000002","size":30,"header_encrypted":false,"data_encrypted":false,"header_changes":{}}
        ]""")
        assertTrue(commits[0].locked)
        assertFalse(commits[1].locked)
        assertEquals("Header + data encrypted", commits[0].encryptionLabel)
    }

    private fun commit(id: String) = CommitInfo(
        id = id,
        name = null,
        description = null,
        createdUnixMillis = null,
        size = 0,
        uncompressedSize = null,
        headerEncrypted = false,
        dataEncrypted = false,
        encryptionAlgorithm = null,
        locked = false,
        referenceCount = null,
        detailsText = "{}",
    )
}
