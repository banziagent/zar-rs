package org.zar.manager.core

import android.text.format.Formatter
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CreateOptions
import org.zar.manager.model.ExtractOptions
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

fun ArchiveViewModel.benchmarkArchive(options: CreateOptions) {
    val validation = ArchiveLogic.validateCreateOptions(options)
    if (validation != null) {
        error(validation)
        return
    }
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    runOperation("Benchmark archive") { cancelled ->
        val scratch = File(context.cacheDir, "zar-benchmark-${UUID.randomUUID()}")
        try {
            val source = File(scratch, "source")
            val restored = File(scratch, "restored")
            if (!source.mkdirs() || !restored.mkdirs()) {
                throw IOException("Could not create benchmark scratch directories")
            }
            val extraction = ExtractOptions(
                collision = "rename",
                existing = "overwrite",
                restoreMetadata = options.saveMetadata || options.saveModificationTime,
            )
            val sourceRequest = Requests.extract(archive.file, source, emptyList(), extraction, passwords)
            sourceRequest.put("restore_symlinks", options.includeSpecialFiles)
            runner.execute("extract_archive", sourceRequest, cancelled, callbacksSupported = true)
            val stats = directoryStats(source)
            val inputs = source.listFiles()?.map { it.absolutePath }.orEmpty()
            if (inputs.isEmpty()) throw IOException("The archive has no entries to benchmark")

            val benchmark = File(scratch, "benchmark.zar")
            val createRequest = Requests.create(benchmark, inputs, options)
            val createStarted = System.nanoTime()
            runner.execute("create_archive", createRequest, cancelled, callbacksSupported = true)
            val createSeconds = (System.nanoTime() - createStarted) / 1_000_000_000.0

            val restoreRequest = Requests.extract(
                benchmark,
                restored,
                emptyList(),
                extraction,
                PasswordStore(),
            )
            restoreRequest.put("restore_symlinks", options.includeSpecialFiles)
            val extractStarted = System.nanoTime()
            runner.execute("extract_archive", restoreRequest, cancelled, callbacksSupported = true)
            val extractSeconds = (System.nanoTime() - extractStarted) / 1_000_000_000.0
            val archiveSize = benchmark.length()
            val ratio = if (stats.second > 0L) archiveSize * 100.0 / stats.second else 0.0
            val result = buildString {
                appendLine("Files: ${stats.first}")
                appendLine("Original size: ${formatSize(stats.second)}")
                appendLine("Archive size: ${formatSize(archiveSize)}")
                appendLine("Ratio: %.2f%%".format(ratio))
                appendLine("Create: %.3f s (%s/s)".format(createSeconds, throughput(stats.second, createSeconds)))
                appendLine("Extract: %.3f s (%s/s)".format(extractSeconds, throughput(stats.second, extractSeconds)))
            }
            runner.event(ArchiveEvent.Kind.RESULT, result)
            status("Benchmark completed.")
        } finally {
            scratch.deleteRecursively()
        }
    }
}

private fun directoryStats(root: File): Pair<Int, Long> {
    var files = 0
    var bytes = 0L
    root.walkTopDown().forEach { file ->
        if (file.isFile) {
            files++
            bytes = ArchiveLogic.saturatedAdd(bytes, file.length())
        }
    }
    return files to bytes
}

private fun ArchiveViewModel.formatSize(bytes: Long): String =
    Formatter.formatShortFileSize(context, bytes.coerceAtLeast(0L))

private fun ArchiveViewModel.throughput(bytes: Long, seconds: Double): String {
    if (seconds <= 0.0) return "n/a"
    return formatSize((bytes / seconds).toLong())
}
