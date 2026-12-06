//! Model-facing tools for reading and authoring procedural skills (`skill_view`, `skill_manage`).
use super::{MAX_DESCRIPTION_CHARS, MAX_SKILL_FILE_BYTES, SkillError, Skills};
use crate::tools::failure::failure;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use taco_core::{
    Effect, Failure, NativeCode, Outcome, SchemaError, ToolSpec, code, parse_arguments,
};
use taco_kernel::{CallContext, Tool};

/// Tool name that loads `SKILL.md` or a supporting file on demand.
pub const SKILL_VIEW: &str = "skill_view";

/// Tool name that creates, updates, patches, archives or restores procedural skills.
pub const SKILL_MANAGE: &str = "skill_manage";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewArguments {
    /// Hyphenated lowercase skill name from Available Skills.
    name: String,
    /// Optional relative path inside the skill directory; defaults to `SKILL.md`.
    file: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ManageAction {
    /// List active and archived skills.
    List,
    /// Create a brand-new skill with `SKILL.md` content.
    Create,
    /// Overwrite `SKILL.md` of an existing or new skill.
    Write,
    /// Replace `old_string` with `new_string` inside `SKILL.md`.
    Patch,
    /// Write a supporting file such as `references/notes.md` or `scripts/run.sh`.
    WriteFile,
    /// Hide a skill from the active prompt index without deleting it.
    Archive,
    /// Move an archived skill back into the active index.
    Restore,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ManageArguments {
    /// Operation to perform on `<home>/skills`.
    action: ManageAction,
    /// Target skill name (required for every action except `list`).
    name: Option<String>,
    /// Full file text for `create`, `write`, or `write_file`.
    content: Option<String>,
    /// Exact substring to replace when `action` is `patch`.
    old_string: Option<String>,
    /// Replacement text when `action` is `patch`.
    new_string: Option<String>,
    /// Relative supporting file path (such as `references/api.md`) when `action` is `write_file`.
    file: Option<String>,
}

/// Declarations of `skill_view` and `skill_manage` for host tool reservation.
pub fn skill_tool_specs() -> Result<Vec<ToolSpec>, SchemaError> {
    Ok(vec![view_spec()?, manage_spec()?])
}

/// Construct the host's `skill_view` and `skill_manage` tools bound to `skills`.
pub fn skill_tools(skills: Arc<Skills>) -> Result<Vec<Arc<dyn Tool>>, SchemaError> {
    Ok(vec![
        Arc::new(SkillViewTool {
            skills: skills.clone(),
            spec: view_spec()?,
        }),
        Arc::new(SkillManageTool {
            skills,
            spec: manage_spec()?,
        }),
    ])
}

fn view_spec() -> Result<ToolSpec, SchemaError> {
    ToolSpec::of::<ViewArguments>(
        SKILL_VIEW,
        "Read a skill's SKILL.md instructions or one of its supporting files (such as \
         references/* or scripts/*) on demand.",
        Effect::ReadOnly,
    )
}

fn manage_spec() -> Result<ToolSpec, SchemaError> {
    ToolSpec::of::<ManageArguments>(
        SKILL_MANAGE,
        format!(
            "Create, update, patch, archive, restore, or list procedural skills under <home>/skills \
             (at most {} KiB per file). Every SKILL.md must start with `---` frontmatter containing \
             `name` and a one-line `description` (at most {MAX_DESCRIPTION_CHARS} characters).",
            MAX_SKILL_FILE_BYTES / 1024,
        ),
        Effect::SideEffect,
    )
}

fn tool_code() -> NativeCode {
    NativeCode {
        name: "skills".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

struct SkillViewTool {
    skills: Arc<Skills>,
    spec: ToolSpec,
}

#[async_trait]
impl Tool for SkillViewTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn code(&self) -> NativeCode {
        tool_code()
    }

    async fn call(&self, _ctx: CallContext, args: Map<String, Value>) -> Outcome {
        let parsed: ViewArguments = match parse_arguments(args) {
            Ok(parsed) => parsed,
            Err(failure) => return Outcome::Failed { failure },
        };
        match self.skills.view(&parsed.name, parsed.file.as_deref()).await {
            Ok(view) => Outcome::Ok {
                value: json!(view),
                images: Vec::new(),
                outgoing: None,
            },
            Err(err) => Outcome::Failed {
                failure: map_error(err),
            },
        }
    }
}

struct SkillManageTool {
    skills: Arc<Skills>,
    spec: ToolSpec,
}

#[async_trait]
impl Tool for SkillManageTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn code(&self) -> NativeCode {
        tool_code()
    }

    async fn call(&self, _ctx: CallContext, args: Map<String, Value>) -> Outcome {
        match self.execute(args).await {
            Ok(value) => Outcome::Ok {
                value,
                images: Vec::new(),
                outgoing: None,
            },
            Err(failure) => Outcome::Failed { failure },
        }
    }
}

impl SkillManageTool {
    async fn execute(&self, args: Map<String, Value>) -> Result<Value, Failure> {
        let arguments: ManageArguments = parse_arguments(args)?;
        let require_name = || {
            arguments
                .name
                .as_deref()
                .ok_or_else(|| failure(code::TOOL_INVALID_ARGUMENTS, "name is required"))
        };
        let require_content = || {
            arguments
                .content
                .as_deref()
                .ok_or_else(|| failure(code::TOOL_INVALID_ARGUMENTS, "content is required"))
        };
        match arguments.action {
            ManageAction::List => {
                let (active, archived) = self.skills.list(true).await.map_err(map_error)?;
                Ok(json!({ "active": active, "archived": archived }))
            }
            ManageAction::Create => {
                let summary = self
                    .skills
                    .write_skill(require_name()?, require_content()?, true)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "created": summary }))
            }
            ManageAction::Write => {
                let summary = self
                    .skills
                    .write_skill(require_name()?, require_content()?, false)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "written": summary }))
            }
            ManageAction::Patch => {
                let old_str = arguments.old_string.as_deref().ok_or_else(|| {
                    failure(code::TOOL_INVALID_ARGUMENTS, "old_string is required")
                })?;
                let new_str = arguments.new_string.as_deref().ok_or_else(|| {
                    failure(code::TOOL_INVALID_ARGUMENTS, "new_string is required")
                })?;
                let summary = self
                    .skills
                    .patch_skill(require_name()?, old_str, new_str)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "patched": summary }))
            }
            ManageAction::WriteFile => {
                let name = require_name()?;
                let file = arguments
                    .file
                    .as_deref()
                    .ok_or_else(|| failure(code::TOOL_INVALID_ARGUMENTS, "file is required"))?;
                self.skills
                    .write_supporting_file(name, file, require_content()?)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "name": name, "file": file, "written": true }))
            }
            ManageAction::Archive => {
                let name = require_name()?;
                self.skills
                    .set_archived(name, true)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "archived": name }))
            }
            ManageAction::Restore => {
                let name = require_name()?;
                self.skills
                    .set_archived(name, false)
                    .await
                    .map_err(map_error)?;
                Ok(json!({ "restored": name }))
            }
        }
    }
}

fn map_error(error: SkillError) -> Failure {
    let kind = match &error {
        SkillError::InvalidName(_)
        | SkillError::InvalidFile(_)
        | SkillError::InvalidFrontmatter(_)
        | SkillError::FileTooLarge { .. }
        | SkillError::ForbiddenCharacters
        | SkillError::Patch(_) => code::TOOL_INVALID_ARGUMENTS,
        SkillError::NotFound(_) | SkillError::AlreadyExists(_) | SkillError::Io { .. } => {
            code::TOOL_FAILED
        }
    };
    failure(kind, error.to_string())
}
