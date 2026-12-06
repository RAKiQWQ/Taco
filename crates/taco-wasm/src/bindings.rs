//! Wasmtime bindings: one for what the host links and the lifecycle every plugin exports, and one
//! for each other interface a plugin can export.
//!
//! A plugin that exports several interfaces, such as a provider, is bound once for each; the
//! interfaces they share map to one set of Rust types.
mod base {
    // The host links `host` for every component and calls `lifecycle` on each; no plugin world
    // pairs them, since only tool plugins import `host`.
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        inline: "
            package taco:host;
            world base {
                import taco:plugin/host@0.18.0;
                export taco:plugin/lifecycle@0.18.0;
            }
        ",
        world: "taco:host/base",
        exports: { default: async },
    });
}

mod completion {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "completion-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
        },
    });
}

mod embedding {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "embedding-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
        },
    });
}

mod decision {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "decision-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
        },
    });
}

mod tools {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "tool-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
            "taco:plugin/host": super::base::taco::plugin::host,
        },
    });
}

mod composer {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "composer-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
        },
    });
}

/// Package version of `sdk/wit/plugin.wit`; change it together with the WIT.
pub(crate) const CONTRACT_VERSION: &str = "0.18.0";

pub(crate) use base::exports::taco::plugin::lifecycle;
pub(crate) use base::{BasePre, taco};
pub(crate) use completion::{
    CompletionPluginPre, exports::taco::plugin::completion as completions,
};
pub(crate) use decision::{DecisionPluginPre, exports::taco::plugin::decision as decisions};
pub(crate) use embedding::EmbeddingPluginPre;
pub(crate) use tools::ToolPluginPre;

pub(crate) use composer::{ComposerPluginPre, exports::taco::plugin::composer as composers};

mod channel {
    wasmtime::component::bindgen!({
        path: "../../sdk/wit",
        world: "channel-plugin",
        exports: { default: async },
        with: {
            "taco:plugin/types": super::base::taco::plugin::types,
        },
    });
}

pub(crate) use channel::{ChannelPluginPre, exports::taco::plugin::channel as channels};
