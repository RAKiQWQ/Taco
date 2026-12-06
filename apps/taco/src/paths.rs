use anyhow::{Context, Result};
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) struct Paths {
    pub home: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        let path = std::env::var_os("TACO_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|p| p.join(".taco")))
            .context("cannot determine home directory; set TACO_HOME")?;
        Ok(Self {
            home: std::path::absolute(path)?,
        })
    }

    pub fn config(&self) -> PathBuf {
        taco_core::IntentPath::Configuration.locate(&self.home)
    }

    pub fn workspace(&self) -> PathBuf {
        self.home.join("workspace")
    }

    pub fn profiles(&self) -> PathBuf {
        self.home.join("profiles")
    }

    pub fn skills(&self) -> PathBuf {
        self.home.join("skills")
    }

    pub fn data(&self) -> PathBuf {
        self.home.join(".data")
    }
    pub fn owner_instructions(&self) -> PathBuf {
        self.home.join("AGENTS.md")
    }
    pub fn db(&self) -> PathBuf {
        self.data().join("taco.db")
    }
    pub fn blobs(&self) -> PathBuf {
        self.data().join("blobs")
    }
    pub fn artifacts(&self) -> PathBuf {
        self.data().join("artifacts")
    }
    pub fn memory_db(&self) -> PathBuf {
        self.data().join("memory.db")
    }
    pub fn memory_index(&self) -> PathBuf {
        self.data().join("memory-index")
    }
    pub fn notepad_db(&self) -> PathBuf {
        self.data().join("notepad.db")
    }
    pub fn subagents_db(&self) -> PathBuf {
        self.data().join("subagents.db")
    }

    pub fn socket(&self) -> PathBuf {
        self.data().join("taco.sock")
    }

    pub fn lock(&self) -> PathBuf {
        self.data().join("taco.lock")
    }
}
