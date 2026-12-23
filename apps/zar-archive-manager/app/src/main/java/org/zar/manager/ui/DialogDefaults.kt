package org.zar.manager.ui

import org.zar.manager.model.AppSettings
import org.zar.manager.model.CreateOptions
import org.zar.manager.model.ExtractOptions

fun defaultCreateOptions(settings: AppSettings) = CreateOptions(
    compressionLevel = settings.compressionLevel,
    blockSize = settings.blockSize,
    saveMetadata = settings.saveMetadata,
    saveModificationTime = settings.saveModificationTime,
    saveCreationTime = settings.saveCreationTime,
    saveAccessTime = settings.saveAccessTime,
    includeSpecialFiles = settings.includeSpecialFiles,
    includeFiles = settings.includeFiles,
    excludeFiles = settings.excludeFiles,
    includeFolders = settings.includeFolders,
    excludeFolders = settings.excludeFolders,
    aead = settings.defaultAead,
    encryptionScope = settings.defaultEncryptionScope,
)

fun defaultExtractOptions(settings: AppSettings) = ExtractOptions(
    validateOnRead = settings.validateOnRead,
    skipUnselectedValidation = settings.skipUnselectedValidation,
    includeFiles = settings.includeFiles,
    excludeFiles = settings.excludeFiles,
    includeFolders = settings.includeFolders,
    excludeFolders = settings.excludeFolders,
)
