//! Registration-keyed cache shared by host configuration table owners.
use serde_json::Value;
use std::sync::{Arc, Mutex};
use taco_core::RegistrationId;
use taco_kernel::{KernelSettings, SettingsError, View};

struct Cached<T> {
    registration: RegistrationId,
    settings: Result<Arc<T>, SettingsError>,
}

/// Evaluates a host table's configuration once per active configuration registration.
pub(crate) struct SettingsCache<T>(Mutex<Option<Cached<T>>>);

impl<T> Default for SettingsCache<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T> SettingsCache<T> {
    pub(crate) fn get(
        &self,
        view: &View,
        parse: impl FnOnce(&Value, &KernelSettings) -> Result<T, SettingsError>,
    ) -> Result<Arc<T>, SettingsError> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = &*guard
            && cached.registration == view.config.registration
        {
            return cached.settings.clone();
        }
        let settings = parse(&view.config.document, &view.config.kernel).map(Arc::new);
        *guard = Some(Cached {
            registration: view.config.registration,
            settings: settings.clone(),
        });
        settings
    }
}
