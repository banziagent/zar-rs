use crate::MetadataType;
use std::collections::HashMap;

pub(crate) use crate::commit_name::NAME_KEY as COMMIT_NAME_KEY;
pub(crate) const COMMIT_DESCRIPTION_KEY: &str = "zar.commit.description";
pub const COMMIT_DESCRIPTION_MAX_LINE_CHARS: usize = 128;
pub const COMMIT_DESCRIPTION_MAX_LINES: usize = 8;
pub const COMMIT_DESCRIPTION_MAX_CHARS: usize = COMMIT_DESCRIPTION_MAX_LINES
    * COMMIT_DESCRIPTION_MAX_LINE_CHARS
    + 2 * (COMMIT_DESCRIPTION_MAX_LINES - 1);

/// Checks the per-line character and total line limits for a commit description.
pub fn is_valid_commit_description(description: &str) -> bool {
    let lines = description.split('\n');
    let mut line_count = 0;
    for line in lines {
        line_count += 1;
        if line_count > COMMIT_DESCRIPTION_MAX_LINES
            || line.strip_suffix('\r').unwrap_or(line).chars().count()
                > COMMIT_DESCRIPTION_MAX_LINE_CHARS
        {
            return false;
        }
    }
    true
}

/// Optional name and description to store on a newly created commit.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitDetails<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
}

/// A field can be left unchanged, set, or removed.
#[derive(Debug, Clone, Copy, Default)]
pub enum CommitField<'a> {
    #[default]
    Unchanged,
    Set(&'a str),
    Remove,
}

/// Changes to the name and description of an existing commit.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitDetailsUpdate<'a> {
    pub name: CommitField<'a>,
    pub description: CommitField<'a>,
}

impl CommitDetails<'_> {
    pub(crate) fn apply(
        self,
        metadata: &mut HashMap<String, MetadataType>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        apply_update(
            metadata,
            CommitDetailsUpdate {
                name: self.name.map_or(CommitField::Unchanged, CommitField::Set),
                description: self
                    .description
                    .map_or(CommitField::Unchanged, CommitField::Set),
            },
        )
    }
}

pub(crate) fn apply_update(
    metadata: &mut HashMap<String, MetadataType>,
    update: CommitDetailsUpdate<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    if let CommitField::Set(name) = update.name
        && (name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.'))
    {
        return Err(
            "commit name must be 1-64 ASCII letters, digits, underscores, or periods".into(),
        );
    }
    if let CommitField::Set(description) = update.description
        && !is_valid_commit_description(description)
    {
        return Err(
            "commit description must have at most 8 lines of up to 128 characters each".into(),
        );
    }
    for (key, field) in [
        (COMMIT_NAME_KEY, update.name),
        (COMMIT_DESCRIPTION_KEY, update.description),
    ] {
        match field {
            CommitField::Unchanged => {}
            CommitField::Set(value) => {
                metadata.insert(key.to_owned(), MetadataType::String(value.to_owned()));
            }
            CommitField::Remove => {
                metadata.remove(key);
            }
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;

    #[test]
    fn description_validation_enforces_line_and_character_limits() {
        assert!(is_valid_commit_description(""));
        assert!(is_valid_commit_description(&"é".repeat(128)));
        assert!(!is_valid_commit_description(&"é".repeat(129)));
        let eight_lines = (0..8)
            .map(|_| "x".repeat(128))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(is_valid_commit_description(&eight_lines));
        assert!(!is_valid_commit_description(&format!("{eight_lines}\nx")));
        assert!(is_valid_commit_description("first\r\nsecond"));
    }
}
