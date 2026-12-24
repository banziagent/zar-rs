package org.zar.manager.core

import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveEntry
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CreateOptions
import org.zar.manager.model.ExtractOptions
import java.io.File

object Requests {
    fun create(archive: File, paths: List<String>, options: CreateOptions): JSONObject {
        val error = ArchiveLogic.validateCreateOptions(options)
        require(error == null) { error ?: "Invalid archive options" }
        return JSONObject()
            .put("archive", archive.absolutePath)
            .put("paths", JSONArray(paths))
            .apply { putCreateOptions(this, options) }
            .apply {
                if (options.encrypt) {
                    put("password", options.password)
                    put("aead", options.aead)
                    put("encryption_scope", options.encryptionScope)
                }
            }
    }

    fun add(
        archive: File,
        paths: List<String>,
        options: CreateOptions,
        passwords: PasswordStore,
        commitIds: List<String>,
    ): JSONObject {
        val error = ArchiveLogic.validateCreateOptions(options)
        require(error == null) { error ?: "Invalid archive options" }
        return JSONObject()
            .put("archive", archive.absolutePath)
            .put("paths", JSONArray(paths))
            .apply { putCreateOptions(this, options) }
            .apply {
                if (options.encrypt) {
                    passwords.applyTo(this, options.password)
                    put("aead", options.aead)
                    put("encryption_scope", options.encryptionScope)
                } else {
                    // The default password unlocks history but must not encrypt the new commit.
                    passwords.applyTo(
                        this,
                        includeDefault = false,
                        expandDefaultTo = commitIds,
                    )
                }
            }
    }

    fun read(archive: File, passwords: PasswordStore, commit: String? = null, details: Boolean = false) =
        JSONObject().put("archive", archive.absolutePath).apply {
            passwords.applyTo(this)
            if (!commit.isNullOrBlank()) put("to", commit)
            if (details) put("details", true)
        }

    fun extract(
        archive: File,
        destination: File,
        selected: List<ArchiveEntry>,
        options: ExtractOptions,
        passwords: PasswordStore,
    ): JSONObject {
        val includeFiles = JSONArray()
        val includeFolders = JSONArray()
        selected.forEach { entry ->
            when (entry.type) {
                "file" -> includeFiles.put(ArchiveLogic.escapeFilterPath(entry.path))
                "directory" -> includeFolders.put(ArchiveLogic.escapeFilterPath(entry.path))
                else -> throw IllegalArgumentException("Unsupported selection: ${entry.path}")
            }
        }
        return JSONObject()
            .put("archive", archive.absolutePath)
            .put("destination", destination.absolutePath)
            .put("dry_run", options.dryRun)
            .put("collision", options.collision)
            .put("existing", options.existing)
            .put("restore_metadata", options.restoreMetadata)
            .put("restore_symlinks", false)
            .put("restore_devices", false)
            .put("validate_on_read", options.validateOnRead)
            .put("skip_unselected_frame_validation", options.skipUnselectedValidation)
            .put("strip_top_level", options.stripTopLevel)
            .apply {
                passwords.applyTo(this)
                if (options.commit.isNotBlank()) put("to", options.commit)
                putFilters(this, options.includeFiles, options.excludeFiles, options.includeFolders, options.excludeFolders)
                fun merge(key: String, additions: JSONArray) {
                    val target = optJSONArray(key) ?: JSONArray()
                    for (index in 0 until additions.length()) target.put(additions.get(index))
                    put(key, target)
                }
                if (selected.isNotEmpty()) {
                    merge("include_files", includeFiles)
                    merge("include_folders", includeFolders)
                }
            }
    }

    fun putCreateOptions(request: JSONObject, options: CreateOptions) {
        if (options.commitName.isNotBlank()) request.put("commit_name", options.commitName)
        if (options.commitDescription.isNotBlank()) {
            request.put("commit_description", options.commitDescription)
        }
        request.put("compression_level", options.compressionLevel)
        request.put("block_size", options.blockSize)
        request.put("save_metadata", options.saveMetadata)
        request.put("save_modification_time", options.saveModificationTime)
        request.put("save_creation_time", options.saveCreationTime)
        request.put("save_access_time", options.saveAccessTime)
        request.put("include_special_files", options.includeSpecialFiles)
        request.put("strict", options.strict)
        putFilters(
            request,
            options.includeFiles,
            options.excludeFiles,
            options.includeFolders,
            options.excludeFolders,
        )
    }

    fun putFilters(
        request: JSONObject,
        includeFiles: String,
        excludeFiles: String,
        includeFolders: String,
        excludeFolders: String,
    ) {
        fun putPatterns(key: String, value: String) {
            val patterns = ArchiveLogic.patterns(value)
            if (patterns.isNotEmpty()) request.put(key, JSONArray(patterns))
        }
        putPatterns("include_files", includeFiles)
        putPatterns("exclude_files", excludeFiles)
        putPatterns("include_folders", includeFolders)
        putPatterns("exclude_folders", excludeFolders)
    }
}
