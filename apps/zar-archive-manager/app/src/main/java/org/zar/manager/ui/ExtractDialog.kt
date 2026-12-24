package org.zar.manager.ui

import android.content.Context
import org.zar.manager.model.CommitInfo
import org.zar.manager.model.ExtractOptions

fun showExtractDialog(
    context: Context,
    initial: ExtractOptions,
    commits: List<CommitInfo>,
    onSubmit: (ExtractOptions) -> Unit,
) {
    val dialog = FormDialog(context, "Extract archive", "Continue")
    val form = dialog.form
    form.addMatch(context.sectionHeader(
        "Extraction options", "Choose a commit and how destination files should be handled.",
    ), top = 0)
    val commitIds = listOf("") + commits.map { it.id }
    val commitLabels = listOf("Latest readable commit") + commits.map { "${it.title} · ${it.id}" }
    val (commitLabel, commit) = context.spinner(
        "Commit", commitLabels, commitIds.indexOf(initial.commit).coerceAtLeast(0),
    )
    val dryRun = context.check("Dry run (validate without writing files)", initial.dryRun)
    val collisionValues = listOf("error", "latest", "first", "rename", "ask")
    val collisionLabels = listOf("Error on collision", "Keep latest", "Keep first", "Rename incoming file", "Ask each time")
    val (collisionLabel, collision) = context.spinner(
        "Case-collision policy", collisionLabels, collisionValues.indexOf(initial.collision).coerceAtLeast(0),
    )
    val existingValues = listOf("error", "overwrite", "skip", "ask")
    val existingLabels = listOf("Error", "Overwrite", "Skip", "Ask each time")
    val (existingLabel, existing) = context.spinner(
        "Existing destination files", existingLabels, existingValues.indexOf(initial.existing).coerceAtLeast(0),
    )
    val metadata = context.check("Restore recorded metadata", initial.restoreMetadata)
    val validate = context.check("Validate checksums while reading", initial.validateOnRead)
    val skip = context.check("Skip unselected frame validation", initial.skipUnselectedValidation)
    val strip = context.check("Strip top-level folder", initial.stripTopLevel)
    form.addMatch(commitLabel); form.addMatch(commit)
    form.addMatch(dryRun); form.addMatch(collisionLabel); form.addMatch(collision)
    form.addMatch(existingLabel); form.addMatch(existing)
    form.addMatch(metadata); form.addMatch(validate); form.addMatch(skip); form.addMatch(strip)
    form.addMatch(context.card(
        context.text(
            "Android SAF destinations cannot recreate symbolic links or device entries. Those entries are rejected during copying.",
            13f,
            colorAttribute = com.google.android.material.R.attr.colorOnSurfaceVariant,
        ),
        containerAttribute = com.google.android.material.R.attr.colorSurfaceVariant,
        stroke = false,
    ), top = 12)
    form.addMatch(context.sectionHeader(
        "Filters", "Enter one fnmatch pattern per line. Blank fields allow all matching entries.",
    ), top = 20)
    val (includeFilesLayout, includeFiles) = context.input("Include files", initial.includeFiles, multiline = true)
    val (excludeFilesLayout, excludeFiles) = context.input("Exclude files", initial.excludeFiles, multiline = true)
    val (includeFoldersLayout, includeFolders) = context.input("Include folders", initial.includeFolders, multiline = true)
    val (excludeFoldersLayout, excludeFolders) = context.input("Exclude folders", initial.excludeFolders, multiline = true)
    listOf(includeFilesLayout, excludeFilesLayout, includeFoldersLayout, excludeFoldersLayout).forEach { form.addMatch(it) }
    dialog.show {
        onSubmit(ExtractOptions(
            commit = commitIds[commit.selectedItemPosition],
            dryRun = dryRun.isChecked,
            collision = collisionValues[collision.selectedItemPosition],
            existing = existingValues[existing.selectedItemPosition],
            restoreMetadata = metadata.isChecked,
            validateOnRead = validate.isChecked,
            skipUnselectedValidation = skip.isChecked,
            stripTopLevel = strip.isChecked,
            includeFiles = includeFiles.text.toString(),
            excludeFiles = excludeFiles.text.toString(),
            includeFolders = includeFolders.text.toString(),
            excludeFolders = excludeFolders.text.toString(),
        ))
        null
    }
}
