//! The `[memory]` table: the endpoint that embeds memories, and the one, if any, that judges
//! relevance.
use serde::Deserialize;
use serde_json::Value;
use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};
use taco_core::RegistrationId;
use taco_kernel::{
    Endpoint, KernelSettings, Need, SettingsError, TableOwner, Use, UseTarget, View, parse_table,
};

/// Configured embedding caller. The adapter is resolved for each synchronization call.
#[derive(Clone)]
pub(super) struct EmbeddingEndpoint {
    pub endpoint: Endpoint,
    /// Expected vector width, part of the derived index identity.
    pub dimensions: NonZeroUsize,
}

impl EmbeddingEndpoint {
    /// All request facts that may change the vector space; credentials and labels do not.
    pub fn identity(&self) -> serde_json::Value {
        serde_json::json!({ "base_url": self.endpoint.settings.base_url, "model": self.endpoint.settings.model, "options": self.endpoint.settings.options, "dimensions": self.dimensions })
    }
}

/// Memory's choices of named model endpoints.
pub(super) struct MemorySettings {
    /// Optional vector embedding endpoint; absent when running in zero-embedding lexical mode.
    pub embedding: Option<EmbeddingEndpoint>,
    pub relevance: Option<Endpoint>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawSettings {
    embedding: Option<String>,
    relevance: Option<String>,
}

impl MemorySettings {
    fn from_document(document: &Value, kernel: &KernelSettings) -> Result<Self, SettingsError> {
        if document.get("memory").is_none_or(Value::is_null) {
            return Ok(Self {
                embedding: None,
                relevance: None,
            });
        }
        let raw: RawSettings = parse_table(document, "memory")?;
        let embedding = match raw.embedding {
            Some(name) => {
                let embed = kernel.endpoint(&name, "memory")?;
                let dimensions = embed.dimensions.ok_or_else(|| {
                    SettingsError::new("memory", format!("endpoint {name} needs dimensions"))
                })?;
                Some(EmbeddingEndpoint {
                    endpoint: embed.endpoint.clone(),
                    dimensions,
                })
            }
            None => None,
        };
        let relevance = raw
            .relevance
            .map(|name| {
                kernel
                    .endpoint(&name, "memory")
                    .map(|spec| spec.endpoint.clone())
            })
            .transpose()?;
        Ok(Self {
            embedding,
            relevance,
        })
    }

    fn uses(&self) -> Vec<Use> {
        let mut uses = Vec::new();
        if let Some(embed) = &self.embedding {
            uses.push(Use {
                user: "memory.embedding".into(),
                target: UseTarget::Endpoint {
                    endpoint: embed.endpoint.clone(),
                    need: Need::Embedding {
                        dimensions: embed.dimensions,
                    },
                },
            });
        }
        if let Some(endpoint) = &self.relevance {
            uses.push(Use {
                user: "memory.relevance".into(),
                target: UseTarget::Endpoint {
                    endpoint: endpoint.clone(),
                    need: Need::Decision,
                },
            });
        }
        uses
    }
}

/// The owner of the `[memory]` table, which declares the endpoints that memory uses.
///
/// The same parser supplies admission and runtime consumers.
pub const TABLE_OWNER: TableOwner = TableOwner {
    tables: &[taco_kernel::ConfigTable::Single("memory")],
    declare: |document, kernel| Ok(MemorySettings::from_document(document, kernel)?.uses()),
};

#[derive(Default)]
pub(super) struct SettingsCache(Mutex<Option<Cached>>);
struct Cached {
    /// Registration of the configuration these settings were parsed from.
    configuration: RegistrationId,
    settings: Result<Arc<MemorySettings>, SettingsError>,
}

impl SettingsCache {
    pub fn get(&self, view: &View) -> Result<Arc<MemorySettings>, SettingsError> {
        let mut cached = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = &*cached
            && cached.configuration == view.config.registration
        {
            return cached.settings.clone();
        }
        let settings =
            MemorySettings::from_document(&view.config.document, &view.config.kernel).map(Arc::new);
        *cached = Some(Cached {
            configuration: view.config.registration,
            settings: settings.clone(),
        });
        settings
    }
}

/// Rank candidate SQLite memories by keyword overlap and recency when no vector index is used.
pub(super) fn lexical_rank(
    mut rows: Vec<taco_core::Memory>,
    query: &str,
    limit: usize,
) -> Vec<taco_core::Memory> {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect();
    rows.sort_by(|a, b| {
        let al = a.text.to_lowercase();
        let bl = b.text.to_lowercase();
        let sa = tokens.iter().filter(|t| al.contains(t.as_str())).count();
        let sb = tokens.iter().filter(|t| bl.contains(t.as_str())).count();
        sb.cmp(&sa).then_with(|| b.id.cmp(&a.id))
    });
    rows.truncate(limit);
    rows
}
