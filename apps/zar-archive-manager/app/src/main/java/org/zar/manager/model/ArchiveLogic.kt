package org.zar.manager.model

object ArchiveLogic {
    fun entriesInDirectory(
        entries: List<ArchiveEntry>,
        directory: String,
        query: String = "",
    ): List<ArchiveEntry> {
        val prefix = if (directory.isEmpty()) "" else "$directory/"
        val visible = linkedMapOf<String, ArchiveEntry>()
        entries.forEach { entry ->
            val normalizedPath = entry.path.trimEnd('/')
            if (!normalizedPath.startsWith(prefix)) return@forEach
            val relativePath = normalizedPath.removePrefix(prefix)
            if (relativePath.isEmpty()) return@forEach
            val separator = relativePath.indexOf('/')
            if (separator >= 0) {
                val childDirectory = prefix + relativePath.substring(0, separator)
                visible.putIfAbsent(childDirectory, ArchiveEntry(childDirectory, "directory", 0L))
            } else {
                visible[normalizedPath] = entry.copy(path = normalizedPath)
            }
        }
        val normalizedQuery = query.trim().lowercase()
        return visible.values.filter {
            normalizedQuery.isEmpty() || it.path.lowercase().contains(normalizedQuery)
        }.sortedWith(compareBy<ArchiveEntry>({ !it.isDirectory }, { it.name.lowercase() }))
    }

    fun summarizeDirectories(entries: List<ArchiveEntry>): Map<String, DirectorySummary> {
        val childNames = mutableMapOf<String, MutableSet<String>>()
        val directorySizes = mutableMapOf<String, Long>()
        entries.forEach { entry ->
            val segments = entry.path.split('/')
            for (index in 1 until segments.size) {
                val directory = segments.take(index).joinToString("/")
                childNames.getOrPut(directory) { mutableSetOf() }.add(segments[index])
                if (entry.isFile) {
                    val current = directorySizes[directory] ?: 0L
                    directorySizes[directory] = saturatedAdd(current, entry.size)
                }
            }
            if (entry.isDirectory) childNames.getOrPut(entry.path) { mutableSetOf() }
        }
        return childNames.mapValues { (path, names) ->
            DirectorySummary(names.size, directorySizes[path] ?: 0L)
        }
    }

    fun saturatedAdd(first: Long, second: Long): Long =
        if (second > 0L && first > Long.MAX_VALUE - second) Long.MAX_VALUE else first + second

    fun validateCommitName(value: String): String? {
        if (value.isEmpty()) return null
        if (value.length > 64 || !value.matches(Regex("[A-Za-z0-9_.]+"))) {
            return "Commit names use 1–64 letters, digits, underscores, or periods."
        }
        return null
    }

    fun validateDescription(value: String): String? {
        val lines = value.split('\n')
        if (lines.size > 8) return "Commit descriptions are limited to 8 lines."
        if (lines.any { it.length > 128 }) return "Each description line is limited to 128 characters."
        return null
    }

    fun validateCreateOptions(options: CreateOptions): String? {
        validateCommitName(options.commitName)?.let { return it }
        validateDescription(options.commitDescription)?.let { return it }
        if (options.compressionLevel !in -7..22) return "Compression level must be between -7 and 22."
        if (options.blockSize != 0L && options.blockSize !in 65_536L..33_554_432L) {
            return "Block size must be automatic or between 64 KiB and 32 MiB."
        }
        if (options.encrypt) {
            if (options.password.isEmpty()) return "Enter a password or disable encryption."
            if (options.password != options.passwordConfirmation) return "Passwords do not match."
        }
        if (options.aead !in setOf("aes-256-gcm", "chacha20-poly1305")) {
            return "Choose a supported encryption algorithm."
        }
        if (options.encryptionScope !in setOf("data", "header", "header-and-data")) {
            return "Choose a supported encryption scope."
        }
        return null
    }

    fun validArchivePath(value: String): Boolean {
        if (value.isBlank() || value.startsWith('/') || value.contains('\u0000') || value.contains('\\')) {
            return false
        }
        return value.split('/').all { it.isNotEmpty() && it != "." && it != ".." }
    }

    fun patterns(value: String): List<String> = value.lines().map { it.trim() }.filter { it.isNotEmpty() }

    fun escapeFilterPath(path: String): String = buildString(path.length) {
        for (character in path) {
            if (character in "*?[{") append('[').append(character).append(']') else append(character)
        }
    }

    fun commitRange(commits: List<CommitInfo>, from: String, to: String): List<CommitInfo>? {
        if (commits.isEmpty()) return null
        val start = if (from.isBlank()) 0 else commits.indexOfFirst { it.id == from }
        val end = if (to.isBlank()) commits.lastIndex else commits.indexOfFirst { it.id == to }
        if (start < 0 || end < start || end >= commits.size) return null
        return commits.subList(start, end + 1)
    }
}
