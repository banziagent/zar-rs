package org.zar.manager.ui

import android.content.Context
import org.zar.manager.model.ArchiveLogic
import org.zar.manager.model.CreateOptions

fun showBenchmarkDialog(
    context: Context,
    initial: CreateOptions,
    onStart: (CreateOptions) -> Unit,
) {
    val dialog = FormDialog(context, "Benchmark archive", "Start")
    val form = dialog.form
    form.addMatch(context.card(
        context.text(
            "Extracts to scratch space, then times creating and extracting a new archive. No user files are changed.",
            14f,
            colorAttribute = com.google.android.material.R.attr.colorOnPrimaryContainer,
        ),
        containerAttribute = com.google.android.material.R.attr.colorPrimaryContainer,
        stroke = false,
    ), top = 0)
    form.addMatch(context.sectionHeader(
        "Benchmark options", "Choose the compression and metadata settings to measure.",
    ), top = 20)
    val levels = (-7..22).map { it.toString() }
    val (levelLabel, level) = context.spinner("Compression level", levels, initial.compressionLevel + 7)
    val blocks = listOf(65_536L, 262_144L, 1_048_576L, 2_097_152L, 4_194_304L, 8_388_608L, 16_777_216L, 33_554_432L)
    val labels = listOf("64 KiB", "256 KiB", "1 MiB", "2 MiB", "4 MiB", "8 MiB", "16 MiB", "32 MiB")
    val selectedBlock = blocks.indexOf(initial.blockSize).let { if (it < 0) 5 else it }
    val (blockLabel, block) = context.spinner("Block size", labels, selectedBlock)
    form.addMatch(levelLabel); form.addMatch(level)
    form.addMatch(blockLabel); form.addMatch(block)
    val metadata = context.check("Save owner and permissions", initial.saveMetadata)
    val modified = context.check("Save modification times", initial.saveModificationTime)
    val created = context.check("Save creation times", initial.saveCreationTime)
    val accessed = context.check("Save access times", initial.saveAccessTime)
    val special = context.check("Include symbolic links and special files", initial.includeSpecialFiles)
    listOf(metadata, modified, created, accessed, special).forEach { form.addMatch(it, top = 0) }
    dialog.show {
        val options = initial.copy(
            compressionLevel = levels[level.selectedItemPosition].toInt(),
            blockSize = blocks[block.selectedItemPosition],
            saveMetadata = metadata.isChecked,
            saveModificationTime = modified.isChecked,
            saveCreationTime = created.isChecked,
            saveAccessTime = accessed.isChecked,
            includeSpecialFiles = special.isChecked,
            encrypt = false,
        )
        val error = ArchiveLogic.validateCreateOptions(options)
        if (error == null) onStart(options)
        error
    }
}
