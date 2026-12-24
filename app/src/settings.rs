//! The few values that are kept between runs, in one text file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub struct Settings {
    /// Nothing is kept when there is no place for the file.
    file: Option<PathBuf>,
    values: Mutex<BTreeMap<String, String>>,
}

impl Settings {
    pub fn load(file: Option<PathBuf>) -> Self {
        let text = file.as_ref().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
        let values = text.lines().filter_map(|line| line.split_once('=')).map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
        Self { file, values: Mutex::new(values) }
    }

    fn values(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values().get(key).cloned()
    }

    pub fn set(&self, key: &str, value: &str) {
        let mut values = self.values();
        values.insert(key.to_owned(), value.replace(['\n', '\r'], " "));
        let Some(file) = &self.file else { return };
        let text: String = values.iter().map(|(key, value)| format!("{key}={value}\n")).collect();
        let saved = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(file, text));
        if let Err(error) = saved {
            eprintln!("tools-slint: settings not saved: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_values_between_runs() {
        let folder = std::env::temp_dir().join(format!("tools-slint-settings-{}", std::process::id()));
        let file = folder.join("new").join("settings");
        let settings = Settings::load(Some(file.clone()));
        assert_eq!(settings.get("theme"), None);
        settings.set("theme", "dark");
        settings.set("zones", "local=x,UTC");
        let again = Settings::load(Some(file));
        assert_eq!(again.get("theme").as_deref(), Some("dark"));
        assert_eq!(again.get("zones").as_deref(), Some("local=x,UTC"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
