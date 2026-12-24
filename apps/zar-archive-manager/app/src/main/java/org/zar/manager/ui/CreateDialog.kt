package org.zar.manager.ui

import android.content.Context
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CreateOptions

fun showCreateDialog(
    context: Context,
    title: String,
    initial: CreateOptions,
    onSubmit: (CreateOptions) -> Unit,
) {
    val dialog = FormDialog(context, title, if (title.startsWith("Add")) "Add" else "Create")
    val form = dialog.form
    form.addMatch(context.sectionHeader(
        "Commit details", "Name and describe this commit. Both fields are optional.",
    ), top = 0)
    val (nameLayout, name) = context.input("Commit name (optional)", initial.commitName)
    val (descriptionLayout, description) = context.input(
        "Description (optional)", initial.commitDescription, multiline = true,
    )
    form.addMatch(nameLayout)
    form.addMatch(descriptionLayout)
    form.addMatch(context.sectionHeader(
        "Compression and input",
        "Choose compression, block size, metadata, and input validation options.",
    ), top = 20)
    val levels = (-7..22).map { it.toString() }
    val (levelLabel, level) = context.spinner("Compression level", levels, initial.compressionLevel + 7)
    val blocks = listOf(0L, 65_536L, 131_072L, 262_144L, 524_288L, 1_048_576L, 2_097_152L, 4_194_304L, 8_388_608L, 16_777_216L, 33_554_432L)
    val blockLabels = listOf("Automatic", "64 KiB", "128 KiB", "256 KiB", "512 KiB", "1 MiB", "2 MiB", "4 MiB", "8 MiB", "16 MiB", "32 MiB")
    val (blockLabel, block) = context.spinner("Block size", blockLabels, blocks.indexOf(initial.blockSize).coerceAtLeast(0))
    form.addMatch(levelLabel); form.addMatch(level)
    form.addMatch(blockLabel); form.addMatch(block)
    val metadata = context.check("Save file metadata", initial.saveMetadata)
    val modified = context.check("Save modification times", initial.saveModificationTime)
    val created = context.check("Save creation times", initial.saveCreationTime)
    val accessed = context.check("Save access times", initial.saveAccessTime)
    val special = context.check("Include special files", initial.includeSpecialFiles)
    val strict = context.check("Strict input validation", initial.strict)
    listOf(metadata, modified, created, accessed, special, strict).forEach { form.addMatch(it, top = 0) }
    form.addMatch(context.sectionHeader(
        "Filters", "Enter one fnmatch pattern per line. Blank fields allow all matching entries.",
    ), top = 20)
    val (includeFilesLayout, includeFiles) = context.input("Include files", initial.includeFiles, multiline = true)
    val (excludeFilesLayout, excludeFiles) = context.input("Exclude files", initial.excludeFiles, multiline = true)
    val (includeFoldersLayout, includeFolders) = context.input("Include folders", initial.includeFolders, multiline = true)
    val (excludeFoldersLayout, excludeFolders) = context.input("Exclude folders", initial.excludeFolders, multiline = true)
    listOf(includeFilesLayout, excludeFilesLayout, includeFoldersLayout, excludeFoldersLayout).forEach { form.addMatch(it) }
    form.addMatch(context.sectionHeader(
        "Encryption", "Optionally protect this commit with authenticated encryption.",
    ), top = 20)
    val encrypt = context.check("Encrypt this commit", initial.encrypt)
    val (passwordLayout, password) = context.input(
        "Password", initial.password, password = true, helper = "Required when encryption is enabled",
    )
    val (confirmationLayout, confirmation) = context.input(
        "Confirm password", initial.passwordConfirmation, password = true, helper = "Must match the password above",
    )
    val algorithms = listOf("AES-256-GCM", "ChaCha20-Poly1305")
    val algorithmValues = listOf("aes-256-gcm", "chacha20-poly1305")
    val (aeadLabel, aead) = context.spinner("Algorithm", algorithms, algorithmValues.indexOf(initial.aead).coerceAtLeast(0))
    val scopes = listOf("Header and data", "Header only", "Data only")
    val scopeValues = listOf("header-and-data", "header", "data")
    val (scopeLabel, scope) = context.spinner("Encryption scope", scopes, scopeValues.indexOf(initial.encryptionScope).coerceAtLeast(0))
    form.addMatch(encrypt)
    form.addMatch(passwordLayout); form.addMatch(confirmationLayout)
    form.addMatch(aeadLabel); form.addMatch(aead)
    form.addMatch(scopeLabel); form.addMatch(scope)
    fun syncEncryption() {
        val enabled = encrypt.isChecked
        listOf(passwordLayout, confirmationLayout, aeadLabel, aead, scopeLabel, scope).forEach { it.isEnabled = enabled }
        password.isEnabled = enabled; confirmation.isEnabled = enabled
    }
    encrypt.setOnCheckedChangeListener { _, _ -> syncEncryption() }
    syncEncryption()
    dialog.show {
        val options = CreateOptions(
            commitName = name.text.toString().trim(),
            commitDescription = description.text.toString(),
            compressionLevel = levels[level.selectedItemPosition].toInt(),
            blockSize = blocks[block.selectedItemPosition],
            saveMetadata = metadata.isChecked,
            saveModificationTime = modified.isChecked,
            saveCreationTime = created.isChecked,
            saveAccessTime = accessed.isChecked,
            includeSpecialFiles = special.isChecked,
            strict = strict.isChecked,
            includeFiles = includeFiles.text.toString(),
            excludeFiles = excludeFiles.text.toString(),
            includeFolders = includeFolders.text.toString(),
            excludeFolders = excludeFolders.text.toString(),
            encrypt = encrypt.isChecked,
            password = password.text.toString(),
            passwordConfirmation = confirmation.text.toString(),
            aead = algorithmValues[aead.selectedItemPosition],
            encryptionScope = scopeValues[scope.selectedItemPosition],
        )
        val error = ArchiveLogic.validateCreateOptions(options)
        if (error == null) onSubmit(options)
        error
    }
}
