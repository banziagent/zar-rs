package org.zar.manager.core

import android.content.Context
import android.webkit.MimeTypeMap
import androidx.documentfile.provider.DocumentFile
import org.zar.jarlib.jni.ZarLibrary
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.util.concurrent.atomic.AtomicBoolean

fun interface OverwritePrompt {
    /** Returns null when the user cancels the complete operation. */
    fun confirm(prompt: String): ZarLibrary.OverwriteDecision?
}

class SafCopyPolicy(initialExisting: String) {
    var existing: String = initialExisting
}

class SafTreeWriter(context: Context, private val prompt: OverwritePrompt) {
    private val io = SafIo(context)

    fun copyDirectoryToTree(
        source: File,
        destination: DocumentFile,
        extractionRoot: File,
        cancelled: AtomicBoolean,
        policy: SafCopyPolicy,
    ) {
        val children = source.listFiles() ?: throw IOException("Could not list extracted files")
        for (child in children) {
            SafIo.checkNotCancelled(cancelled)
            if (Files.isSymbolicLink(child.toPath()) ||
                !child.canonicalFile.toPath().startsWith(extractionRoot.toPath())
            ) {
                throw IOException("Symbolic links and special files cannot be copied to SAF destinations: ${child.name}")
            }
            val name = child.name
            when {
                child.isDirectory -> copyDirectory(child, destination, extractionRoot, cancelled, policy, name)
                child.isFile -> copyFile(child, destination, cancelled, policy, name)
                else -> throw IOException("Unsupported extracted item: $name")
            }
        }
    }

    private fun copyDirectory(
        child: File,
        destination: DocumentFile,
        extractionRoot: File,
        cancelled: AtomicBoolean,
        policy: SafCopyPolicy,
        name: String,
    ) {
        val existing = destination.findFile(name)
        if (existing != null && !existing.isDirectory) {
            when (decide(policy, "A file already exists at $name. Replace it with a folder?", cancelled)) {
                ZarLibrary.OverwriteDecision.YES, ZarLibrary.OverwriteDecision.ALWAYS -> {
                    if (!existing.delete()) throw IOException("Could not replace $name")
                }
                ZarLibrary.OverwriteDecision.NO, ZarLibrary.OverwriteDecision.NEVER -> return
                null -> throw IOException("Operation cancelled")
            }
        }
        val target = destination.findFile(name) ?: destination.createDirectory(name)
            ?: throw IOException("Could not create destination folder $name")
        copyDirectoryToTree(child, target, extractionRoot, cancelled, policy)
    }

    private fun copyFile(
        child: File,
        destination: DocumentFile,
        cancelled: AtomicBoolean,
        policy: SafCopyPolicy,
        name: String,
    ) {
        val existing = destination.findFile(name)
        var target = existing
        if (existing != null) {
            when (decide(policy, "Replace the existing file $name?", cancelled)) {
                ZarLibrary.OverwriteDecision.YES, ZarLibrary.OverwriteDecision.ALWAYS -> Unit
                ZarLibrary.OverwriteDecision.NO, ZarLibrary.OverwriteDecision.NEVER -> return
                null -> throw IOException("Operation cancelled")
            }
        } else {
            val extension = name.substringAfterLast('.', "").lowercase()
            val mimeType = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                ?: "application/octet-stream"
            target = destination.createFile(mimeType, name)
                ?: throw IOException("Could not create destination file $name")
        }
        io.copyFileToUri(child, target!!.uri, cancelled, truncate = true)
    }

    private fun decide(
        policy: SafCopyPolicy,
        promptText: String,
        cancelled: AtomicBoolean,
    ): ZarLibrary.OverwriteDecision? {
        when (policy.existing) {
            "error" -> throw IOException(promptText)
            "skip" -> return ZarLibrary.OverwriteDecision.NO
            "overwrite" -> return ZarLibrary.OverwriteDecision.YES
            "ask" -> {
                val decision = prompt.confirm(promptText)
                if (decision == ZarLibrary.OverwriteDecision.ALWAYS) policy.existing = "overwrite"
                if (decision == ZarLibrary.OverwriteDecision.NEVER) policy.existing = "skip"
                return decision
            }
            else -> throw IOException("Unknown existing-file policy: ${policy.existing}")
        }
    }
}
