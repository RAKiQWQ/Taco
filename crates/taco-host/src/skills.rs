//! Progressive-disclosure skills stored under `<home>/skills/<name>/SKILL.md`.
//!
//! Only each active skill's short frontmatter summary enters the Round's system context; the Agent
//! loads full instructions or supporting files on demand with `skill_view` and authors or updates
//! procedures with `skill_manage`.
mod fs;
mod tools;

pub use fs::parse_frontmatter;
pub use tools::{SKILL_MANAGE, SKILL_VIEW, skill_tool_specs, skill_tools};

use fs::{
    atomic_write, check_content_safety, collect_supporting_files, io_other, scan_directory,
    validate_relative_file, validate_skill_name,
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Canonical Markdown entry file inside every skill directory.
pub const SKILL_FILE: &str = "SKILL.md";

/// Subdirectory under `skills/` holding archived skills hidden from the active prompt index.
pub const ARCHIVED_DIR: &str = ".archived";

/// Maximum character count allowed in a skill's one-line frontmatter `description`.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;

/// Maximum byte size accepted when writing a skill document or supporting file.
pub const MAX_SKILL_FILE_BYTES: usize = 128 * 1024;

/// Compact metadata extracted from a skill's YAML frontmatter for the system-prompt index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillSummary {
    /// Hyphenated lowercase identifier matching the directory name.
    pub name: String,
    /// One-line summary shown in the progressive-disclosure index.
    pub description: String,
}

/// Full text of one skill file together with the skill's supporting file paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillView {
    /// Skill identifier.
    pub name: String,
    /// Relative file path that was read, such as `SKILL.md` or `references/api.md`.
    pub file: String,
    /// UTF-8 file contents.
    pub content: String,
    /// Relative paths of additional files inside the skill directory.
    pub supporting_files: Vec<String>,
}

/// Failure while reading, validating or mutating a skill directory.
#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    /// Skill name violates the lowercase ASCII hyphenated identifier rules.
    #[error("invalid skill name `{0}`: use 1-64 lowercase ASCII letters, digits or single hyphens")]
    InvalidName(String),
    /// Supporting file path is empty, absolute, escapes the skill directory, or targets `SKILL.md`.
    #[error("invalid skill file path `{0}`")]
    InvalidFile(String),
    /// `SKILL.md` lacks valid YAML frontmatter or breaks length/matching rules.
    #[error("invalid SKILL.md frontmatter: {0}")]
    InvalidFrontmatter(String),
    /// File exceeds `MAX_SKILL_FILE_BYTES`.
    #[error("skill file is {bytes} bytes (limit {max})")]
    FileTooLarge {
        /// Actual byte length.
        bytes: usize,
        /// Maximum allowed byte length.
        max: usize,
    },
    /// Content contains invisible bidirectional or zero-width characters that could smuggle instructions.
    #[error("content contains forbidden invisible or bidirectional control characters")]
    ForbiddenCharacters,
    /// Requested skill or supporting file does not exist.
    #[error("skill `{0}` not found")]
    NotFound(String),
    /// Creating or restoring a skill collided with an existing directory.
    #[error("skill `{0}` already exists")]
    AlreadyExists(String),
    /// Patch target text was missing or ambiguous in `SKILL.md`.
    #[error("{0}")]
    Patch(String),
    /// Filesystem read or write failed.
    #[error("{path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying OS error.
        source: std::io::Error,
    },
}

/// Owner of `<home>/skills`, providing synchronous and async access to procedural skills.
#[derive(Clone)]
pub struct Skills {
    root: PathBuf,
}

impl Skills {
    /// Bind to `<home>/skills`; the directory is created lazily when a skill is written.
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self { root })
    }

    /// Root directory where active skills live.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Active skills (and archived ones when `include_archived` is true), sorted by name.
    pub async fn list(
        &self,
        include_archived: bool,
    ) -> Result<(Vec<SkillSummary>, Vec<SkillSummary>), SkillError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let active = scan_directory(&root)?;
            let archived = if include_archived {
                scan_directory(&root.join(ARCHIVED_DIR))?
            } else {
                Vec::new()
            };
            Ok((active, archived))
        })
        .await
        .map_err(|e| io_other(&self.root, e.to_string()))?
    }

    /// Render the progressive-disclosure index block, or `None` when no active skills exist.
    pub async fn index_markdown(&self) -> Result<Option<String>, SkillError> {
        let (active, _) = self.list(false).await?;
        if active.is_empty() {
            return Ok(None);
        }
        let mut out = String::from(
            "## Available Skills\n\
             Call `skill_view` with a skill's name to read its full `SKILL.md` before running its workflow:",
        );
        for skill in active {
            out.push_str(&format!("\n- `{}`: {}", skill.name, skill.description));
        }
        Ok(Some(out))
    }

    /// Read `SKILL.md` or a supporting file from an active skill.
    pub async fn view(&self, name: &str, file: Option<&str>) -> Result<SkillView, SkillError> {
        validate_skill_name(name)?;
        let relative = file.unwrap_or(SKILL_FILE);
        validate_relative_file(relative, true)?;
        let skill_dir = self.root.join(name);
        let (name_owned, relative_owned) = (name.to_owned(), relative.to_owned());
        tokio::task::spawn_blocking(move || {
            if !skill_dir.is_dir() {
                return Err(SkillError::NotFound(name_owned));
            }
            let target = skill_dir.join(&relative_owned);
            let content = std::fs::read_to_string(&target).map_err(|source| {
                if source.kind() == std::io::ErrorKind::NotFound {
                    SkillError::NotFound(format!("{name_owned}/{relative_owned}"))
                } else {
                    SkillError::Io {
                        path: target,
                        source,
                    }
                }
            })?;
            let supporting_files = collect_supporting_files(&skill_dir, &skill_dir)?;
            Ok(SkillView {
                name: name_owned,
                file: relative_owned,
                content,
                supporting_files,
            })
        })
        .await
        .map_err(|e| io_other(&self.root, e.to_string()))?
    }

    /// Create or overwrite `SKILL.md` for `name`; when `create_only` is true, refuses existing skills.
    pub async fn write_skill(
        &self,
        name: &str,
        content: &str,
        create_only: bool,
    ) -> Result<SkillSummary, SkillError> {
        validate_skill_name(name)?;
        check_content_safety(content)?;
        let summary = parse_frontmatter(name, content)?;
        let (root, name_owned, body) = (self.root.clone(), name.to_owned(), content.to_owned());
        tokio::task::spawn_blocking(move || {
            let dir = root.join(&name_owned);
            let archived = root.join(ARCHIVED_DIR).join(&name_owned);
            if create_only && (dir.exists() || archived.exists()) {
                return Err(SkillError::AlreadyExists(name_owned));
            }
            std::fs::create_dir_all(&dir).map_err(|source| SkillError::Io {
                path: dir.clone(),
                source,
            })?;
            atomic_write(&dir.join(SKILL_FILE), body.as_bytes())?;
            Ok(summary)
        })
        .await
        .map_err(|e| io_other(&self.root, e.to_string()))?
    }

    /// Replace one exact substring in an active skill's `SKILL.md` and re-validate its frontmatter.
    pub async fn patch_skill(
        &self,
        name: &str,
        old_string: &str,
        new_string: &str,
    ) -> Result<SkillSummary, SkillError> {
        validate_skill_name(name)?;
        if old_string.is_empty() {
            return Err(SkillError::Patch("old_string must not be empty".into()));
        }
        check_content_safety(new_string)?;
        let current = self.view(name, None).await?;
        let matches = current.content.matches(old_string).count();
        if matches == 0 {
            return Err(SkillError::Patch(format!(
                "old_string was not found in {name}/{SKILL_FILE}"
            )));
        }
        if matches > 1 {
            return Err(SkillError::Patch(format!(
                "old_string matched {matches} times in {name}/{SKILL_FILE}; include more context"
            )));
        }
        let updated = current.content.replacen(old_string, new_string, 1);
        self.write_skill(name, &updated, false).await
    }

    /// Write a supporting file inside an active skill directory.
    pub async fn write_supporting_file(
        &self,
        name: &str,
        file: &str,
        content: &str,
    ) -> Result<(), SkillError> {
        validate_skill_name(name)?;
        validate_relative_file(file, false)?;
        check_content_safety(content)?;
        let skill_dir = self.root.join(name);
        let (name_owned, file_owned, body) = (name.to_owned(), file.to_owned(), content.to_owned());
        tokio::task::spawn_blocking(move || {
            if !skill_dir.is_dir() {
                return Err(SkillError::NotFound(name_owned));
            }
            let target = skill_dir.join(&file_owned);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|source| SkillError::Io {
                    path: parent.to_owned(),
                    source,
                })?;
            }
            atomic_write(&target, body.as_bytes())
        })
        .await
        .map_err(|e| io_other(&self.root, e.to_string()))?
    }

    /// Move an active skill to `.archived/<name>` (or back when `archive` is false).
    pub async fn set_archived(&self, name: &str, archive: bool) -> Result<(), SkillError> {
        validate_skill_name(name)?;
        let (root, name_owned) = (self.root.clone(), name.to_owned());
        tokio::task::spawn_blocking(move || {
            let active = root.join(&name_owned);
            let archived = root.join(ARCHIVED_DIR).join(&name_owned);
            let (from, to) = if archive {
                (active, archived)
            } else {
                (archived, active)
            };
            if !from.is_dir() {
                return Err(SkillError::NotFound(name_owned));
            }
            if to.exists() {
                return Err(SkillError::AlreadyExists(name_owned));
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|source| SkillError::Io {
                    path: parent.to_owned(),
                    source,
                })?;
            }
            std::fs::rename(&from, &to).map_err(|source| SkillError::Io { path: from, source })
        })
        .await
        .map_err(|e| io_other(&self.root, e.to_string()))?
    }
}
