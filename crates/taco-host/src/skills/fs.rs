//! Frontmatter parsing, path validation, directory scanning, and atomic file writes for skills.
use super::{MAX_DESCRIPTION_CHARS, MAX_SKILL_FILE_BYTES, SKILL_FILE, SkillError, SkillSummary};
use std::path::{Component, Path};

pub(super) fn validate_skill_name(name: &str) -> Result<(), SkillError> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(SkillError::InvalidName(name.to_owned()))
    }
}

pub(super) fn validate_relative_file(raw: &str, allow_skill_md: bool) -> Result<(), SkillError> {
    let path = Path::new(raw);
    let bad = raw.trim().is_empty()
        || path.is_absolute()
        || (!allow_skill_md && raw == SKILL_FILE)
        || path.components().any(|c| match c {
            Component::Normal(seg) => seg.to_str().is_none_or(|s| s.starts_with('.')),
            _ => true,
        });
    if bad {
        return Err(SkillError::InvalidFile(raw.to_owned()));
    }
    Ok(())
}

pub(super) fn check_content_safety(content: &str) -> Result<(), SkillError> {
    if content.len() > MAX_SKILL_FILE_BYTES {
        return Err(SkillError::FileTooLarge {
            bytes: content.len(),
            max: MAX_SKILL_FILE_BYTES,
        });
    }
    let smuggled = content.chars().any(|c| {
        matches!(
            c,
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
    });
    if smuggled {
        return Err(SkillError::ForbiddenCharacters);
    }
    Ok(())
}

/// Extract `name` and one-line `description` from `---` YAML frontmatter at the start of `SKILL.md`.
pub fn parse_frontmatter(expected_name: &str, content: &str) -> Result<SkillSummary, SkillError> {
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
        .ok_or_else(|| {
            SkillError::InvalidFrontmatter("SKILL.md must start with `---` frontmatter".into())
        })?;
    let (header, body) = rest
        .split_once("\n---\n")
        .or_else(|| rest.split_once("\r\n---\r\n"))
        .ok_or_else(|| {
            SkillError::InvalidFrontmatter("closing `---` frontmatter fence not found".into())
        })?;
    if body.trim().is_empty() {
        return Err(SkillError::InvalidFrontmatter(
            "SKILL.md body after frontmatter must not be empty".into(),
        ));
    }
    let mut name = None;
    let mut description = None;
    for line in header.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once(':') else {
            return Err(SkillError::InvalidFrontmatter(format!(
                "malformed frontmatter line: {trimmed}"
            )));
        };
        let val = raw_val
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .to_owned();
        match key.trim() {
            "name" => name = Some(val),
            "description" => description = Some(val),
            _ => {}
        }
    }
    let declared = name.ok_or_else(|| {
        SkillError::InvalidFrontmatter("frontmatter requires `name: <skill-name>`".into())
    })?;
    if declared != expected_name {
        return Err(SkillError::InvalidFrontmatter(format!(
            "frontmatter name `{declared}` must match directory `{expected_name}`"
        )));
    }
    let description = description.filter(|d| !d.is_empty()).ok_or_else(|| {
        SkillError::InvalidFrontmatter("frontmatter requires non-empty `description`".into())
    })?;
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillError::InvalidFrontmatter(format!(
            "description exceeds {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(SkillSummary {
        name: declared,
        description,
    })
}

pub(super) fn scan_directory(dir: &Path) -> Result<Vec<SkillSummary>, SkillError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(SkillError::Io {
                path: dir.to_owned(),
                source,
            });
        }
    };
    let mut skills = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|source| SkillError::Io {
                path: dir.to_owned(),
                source,
            })?
            .path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !path.is_dir() || validate_skill_name(name).is_err() {
            continue;
        }
        let skill_md = path.join(SKILL_FILE);
        if let Ok(text) = std::fs::read_to_string(&skill_md)
            && let Ok(summary) = parse_frontmatter(name, &text)
        {
            skills.push(summary);
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skills)
}

pub(super) fn collect_supporting_files(
    root: &Path,
    current: &Path,
) -> Result<Vec<String>, SkillError> {
    let mut files = Vec::new();
    let entries = std::fs::read_dir(current).map_err(|source| SkillError::Io {
        path: current.to_owned(),
        source,
    })?;
    for entry in entries {
        let path = entry
            .map_err(|source| SkillError::Io {
                path: current.to_owned(),
                source,
            })?
            .path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            files.extend(collect_supporting_files(root, &path)?);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
            && let Some(rel_str) = rel.to_str()
        {
            let normalized = rel_str.replace(std::path::MAIN_SEPARATOR, "/");
            if normalized != SKILL_FILE {
                files.push(normalized);
            }
        }
    }
    files.sort();
    Ok(files)
}

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), SkillError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(".tmp-{}", ulid::Ulid::generate()));
    std::fs::write(&temp, bytes).map_err(|source| SkillError::Io {
        path: temp.clone(),
        source,
    })?;
    std::fs::rename(&temp, path).map_err(|source| {
        let _ = std::fs::remove_file(&temp);
        SkillError::Io {
            path: path.to_owned(),
            source,
        }
    })
}

pub(super) fn io_other(path: &Path, message: String) -> SkillError {
    SkillError::Io {
        path: path.to_owned(),
        source: std::io::Error::other(message),
    }
}
