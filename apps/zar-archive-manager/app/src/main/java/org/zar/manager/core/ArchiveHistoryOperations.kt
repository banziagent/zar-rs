package org.zar.manager.core

import org.json.JSONArray
import org.json.JSONObject
import org.zar.manager.model.ArchiveLogic
import java.io.IOException

fun ArchiveViewModel.joinCommits(from: String, to: String, newPassword: String = "") {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    if (ArchiveLogic.commitRange(archive.commits, from, to) == null) {
        error("Choose a valid inclusive commit range."); return
    }
    runOperation("Join commits") { cancelled ->
        val settings = snapshot().settings
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("from_id", from.ifBlank { archive.commits.first().id })
            .put("to_id", to.ifBlank { archive.commits.last().id })
            .put("compression_level", settings.compressionLevel)
            .put("block_size", settings.blockSize)
            .apply {
                passwords.applyTo(this)
                if (newPassword.isNotEmpty()) {
                    put("new_password", newPassword)
                    put("aead", settings.defaultAead)
                    put("encryption_scope", settings.defaultEncryptionScope)
                }
            }
        runner.execute("join_archive", request, cancelled, callbacksSupported = true)
        if (newPassword.isNotEmpty()) passwords.setDefault(newPassword)
        reloadAfterMutation("Commits joined. Save the archive to persist the result.", null, cancelled)
    }
}

fun ArchiveViewModel.removeCommits(from: String, to: String) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    val range = ArchiveLogic.commitRange(archive.commits, from, to)
    if (range == null || range.size >= archive.commits.size) {
        error("Choose a valid range and leave at least one commit."); return
    }
    runOperation("Remove commits") { cancelled ->
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("commits", JSONArray(range.map { it.id }))
            .apply { passwords.applyTo(this) }
        runner.execute("remove_archive_commits", request, cancelled, callbacksSupported = false)
        reloadAfterMutation("Commits removed. Save the archive to persist the result.", null, cancelled)
    }
}

fun ArchiveViewModel.undoCommits(count: Int) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    if (count <= 0 || count >= archive.commits.size) {
        error("Enter a positive number of trailing commits and leave the first commit intact."); return
    }
    runOperation("Undo commits") { cancelled ->
        val request = JSONObject().put("archive", archive.file.absolutePath).put("commits", count)
        runner.execute("undo_archive", request, cancelled, callbacksSupported = false)
        reloadAfterMutation("Trailing commits removed. Save the archive to persist the result.", null, cancelled)
    }
}

fun ArchiveViewModel.changeEncryption(
    mode: String,
    from: String,
    to: String,
    newPassword: String,
    strict: Boolean = true,
) {
    val archive = try { requireArchive() } catch (exception: IOException) {
        error(exception.message!!); return
    }
    if (mode !in setOf("encrypt", "reencrypt", "decrypt")) {
        error("Choose encrypt, re-encrypt, or decrypt."); return
    }
    if (ArchiveLogic.commitRange(archive.commits, from, to) == null) {
        error("Choose a valid inclusive commit range."); return
    }
    if (mode != "decrypt" && newPassword.isEmpty()) {
        error("A new password is required for encryption."); return
    }
    runOperation("Change commit encryption") { cancelled ->
        val settings = snapshot().settings
        val operation = when (mode) {
            "encrypt" -> "encrypt_archive_commits"
            "reencrypt" -> "change_encryption_for_commits"
            else -> "decrypt_archive_commits"
        }
        val request = JSONObject()
            .put("archive", archive.file.absolutePath)
            .put("from_id", from.ifBlank { archive.commits.first().id })
            .put("to_id", to.ifBlank { archive.commits.last().id })
            .put("strict", strict)
            .apply {
                passwords.applyTo(this)
                if (mode != "decrypt") {
                    put("new_password", newPassword)
                    put("aead", settings.defaultAead)
                    put("encryption_scope", settings.defaultEncryptionScope)
                }
            }
        runner.execute(operation, request, cancelled, callbacksSupported = false)
        if (mode != "decrypt") passwords.setDefault(newPassword) else passwords.setDefault("")
        reloadAfterMutation("Encryption updated. Save the archive to persist the result.", null, cancelled)
    }
}
