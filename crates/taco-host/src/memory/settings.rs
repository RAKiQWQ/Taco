//! The `[memory]` table: embedding and relevance endpoints, plus lexical search ranking.
use serde::Deserialize;
use serde_json::Value;
use std::num::NonZeroUsize;
use taco_kernel::{
    Endpoint, KernelSettings, Need, SettingsError, TableOwner, Use, UseTarget, parse_table,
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
        serde_json::json!({
            "base_url": self.endpoint.settings.base_url,
            "model": self.endpoint.settings.model,
            "options": self.endpoint.settings.options,
            "dimensions": self.dimensions
        })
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
    pub(super) fn from_document(
        document: &Value,
        kernel: &KernelSettings,
    ) -> Result<Self, SettingsError> {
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
pub const TABLE_OWNER: TableOwner = TableOwner {
    tables: &[taco_kernel::ConfigTable::Single("memory")],
    declare: |document, kernel| Ok(MemorySettings::from_document(document, kernel)?.uses()),
};

fn query_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for token in query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
    {
        if token.is_ascii() {
            terms.push(token);
        } else {
            let chars: Vec<char> = token.chars().collect();
            if chars.len() <= 2 {
                terms.push(token);
            } else {
                for pair in chars.windows(2) {
                    terms.push(pair.iter().collect());
                }
            }
        }
    }
    terms.sort();
    terms.dedup();
    terms
}

/// Rank unindexed backlog rows by keyword/CJK overlap and recency, keeping `score == 0` rows.
pub(super) fn lexical_rank(
    rows: Vec<taco_core::Memory>,
    query: &str,
    limit: usize,
) -> Vec<taco_core::Memory> {
    rank_with_terms(rows, &query_terms(query), limit, false)
}

/// Search SQLite memories in zero-embedding mode, filtering out unrelated (`score == 0`) rows.
pub(super) fn lexical_search(
    rows: Vec<taco_core::Memory>,
    query: &str,
    limit: usize,
) -> Vec<taco_core::Memory> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    rank_with_terms(rows, &terms, limit, true)
}

fn rank_with_terms(
    rows: Vec<taco_core::Memory>,
    terms: &[String],
    limit: usize,
    require_match: bool,
) -> Vec<taco_core::Memory> {
    let mut scored: Vec<(usize, taco_core::Memory)> = rows
        .into_iter()
        .filter_map(|row| {
            let lower = row.text.to_lowercase();
            let score = terms.iter().filter(|t| lower.contains(t.as_str())).count();
            if require_match && score == 0 {
                None
            } else {
                Some((score, row))
            }
        })
        .collect();
    scored.sort_by(|(sa, a), (sb, b)| sb.cmp(sa).then_with(|| b.id.cmp(&a.id)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, row)| row).collect()
}
