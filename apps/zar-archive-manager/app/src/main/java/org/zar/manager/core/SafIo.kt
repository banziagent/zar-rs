package org.zar.manager.core

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.documentfile.provider.DocumentFile
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.atomic.AtomicBoolean

class SafIo(private val context: Context) {
    private val resolver = context.contentResolver

    fun displayName(uri: Uri): String {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) {
                val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (column >= 0) cursor.getString(column)?.let { return it }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "archive.zar"
    }

    fun copyUriToFile(uri: Uri, destination: File, cancelled: AtomicBoolean) {
        val input = resolver.openInputStream(uri) ?: throw IOException("Could not read the selected document")
        input.use { source ->
            FileOutputStream(destination).use { output -> copyCancellable(source, output, cancelled) }
        }
    }

    fun copyFileToUri(source: File, destination: Uri, cancelled: AtomicBoolean, truncate: Boolean = true) {
        val output = resolver.openOutputStream(destination, if (truncate) "wt" else "w")
            ?: throw IOException("Could not write the selected document")
        source.inputStream().use { input ->
            output.use { target -> copyCancellable(input, target, cancelled) }
        }
    }

    fun copyTreeToDirectory(uri: Uri, destination: File, cancelled: AtomicBoolean) {
        val root = DocumentFile.fromTreeUri(context, uri) ?: throw IOException("Could not open the selected folder")
        if (!root.isDirectory || !destination.mkdir()) {
            throw IOException("Could not create the temporary input folder")
        }
        copyDirectoryContents(root, destination, cancelled)
    }

    private fun copyDirectoryContents(source: DocumentFile, destination: File, cancelled: AtomicBoolean) {
        for (child in source.listFiles()) {
            checkNotCancelled(cancelled)
            val name = child.name?.takeIf {
                it.isNotBlank() && it != "." && it != ".." && '/' !in it && '\\' !in it
            } ?: throw IOException("The selected folder contains an invalid file name")
            val target = File(destination, name)
            when {
                child.isDirectory -> {
                    if (!target.mkdir()) throw IOException("Could not create folder $name")
                    copyDirectoryContents(child, target, cancelled)
                }
                child.isFile -> copyUriToFile(child.uri, target, cancelled)
                else -> throw IOException("The selected folder contains an unsupported item: $name")
            }
        }
    }

    fun releasePermission(uri: Uri, flags: Int) {
        try {
            resolver.releasePersistableUriPermission(uri, flags)
        } catch (_: SecurityException) {
            // The provider may already have revoked the grant.
        }
    }

    companion object {
        fun copyCancellable(input: InputStream, output: OutputStream, cancelled: AtomicBoolean) {
            val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
            while (true) {
                checkNotCancelled(cancelled)
                val count = input.read(buffer)
                if (count < 0) return
                output.write(buffer, 0, count)
            }
        }

        fun checkNotCancelled(cancelled: AtomicBoolean) {
            if (cancelled.get()) throw IOException("Operation cancelled")
        }

        fun uniqueStagedInputName(name: String, usedNames: MutableSet<String>): String {
            val baseName = name.substringAfterLast('/').substringAfterLast('\\')
                .takeIf { it.isNotBlank() && it != "." && it != ".." } ?: "input"
            if (usedNames.add(baseName)) return baseName
            val extensionStart = baseName.lastIndexOf('.').takeIf { it > 0 } ?: baseName.length
            val stem = baseName.substring(0, extensionStart)
            val extension = baseName.substring(extensionStart)
            var suffix = 2
            while (true) {
                val candidate = "$stem ($suffix)$extension"
                if (usedNames.add(candidate)) return candidate
                suffix++
            }
        }
    }
}
