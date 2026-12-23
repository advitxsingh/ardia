use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ardia_state::settings::{COMMAND_BAR_START_MAX_TABS, RETIRED_SETTING_KEYS, Settings};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::ConfigTheme;

const DATA_FOLDER: &str = "config-schema";

static FILES: LazyLock<[(&str, String); 2]> = LazyLock::new(|| {
    [
        ("config.schema.json", text(&config_schema())),
        (
            "theme.schema.json",
            text(&ardia_theme::theme_file::theme_schema()),
        ),
    ]
});

static WRITING: Mutex<()> = Mutex::new(());

fn text(schema: &Value) -> String {
    format!("{schema:#}\n")
}

fn setting_specs() -> Map<String, Value> {
    let defaults = Settings::default();
    let rows: Vec<Value> =
        serde_json::from_str(include_str!("../control_ops/setting_schemas.json"))
            .unwrap_or_default();
    let mut specs: Map<String, Value> = crate::plugins::defaults::CONFIG_SETTING_KEYS
        .iter()
        .filter_map(|key| {
            let row = rows.iter().find(|row| row["key"] == **key)?;
            let mut spec = row.get("schema")?.clone();
            spec["default"] = defaults.get(key)?;
            Some(((*key).to_owned(), spec))
        })
        .collect();
    if let Some(start) = specs.get_mut("commandBarStart") {
        start["properties"]["openTabs"]["properties"]["limit"]["maximum"] =
            json!(COMMAND_BAR_START_MAX_TABS);
    }
    for key in RETIRED_SETTING_KEYS {
        specs.entry(key).or_insert_with(|| json!({}));
    }
    specs
}

fn config_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {
            "$schema": { "type": "string" },
            "theme": { "type": ["string", "null"] },
            "settings": {
                "type": "object",
                "additionalProperties": false,
                "properties": setting_specs(),
            },
        },
    })
}

fn put(folder: &Path, name: &str, contents: &str, replace: bool) -> std::io::Result<()> {
    let path = folder.join(name);
    if let Ok(found) = std::fs::symlink_metadata(&path) {
        let current =
            found.is_file() && std::fs::read(&path).is_ok_and(|bytes| bytes == contents.as_bytes());
        if current || !replace {
            return Ok(());
        }
    }
    std::fs::create_dir_all(folder)?;
    let staged = folder.join(format!(".{name}.{}.tmp", std::process::id()));
    match std::fs::remove_file(&staged) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::File::create_new(&staged)?.write_all(contents.as_bytes())?;
    std::fs::rename(&staged, &path)
}

impl ConfigTheme {
    pub(super) fn with_data_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.data_dir = dir;
        self
    }

    pub(super) fn publish_schemas(&self, replace: bool) {
        let Some(data_dir) = self.data_dir.as_deref() else {
            return;
        };
        let mut folders = vec![data_dir.join(DATA_FOLDER)];
        if self.config_dir.is_dir() {
            folders.push(self.config_dir.clone());
            if let Some(command_line) = &self.cli_dir {
                folders.push(self.config_dir.join(DATA_FOLDER));
                if command_line.is_dir() {
                    folders.push(command_line.clone());
                }
            }
        }
        let _writing = WRITING.lock();
        for folder in folders {
            for (name, contents) in FILES.iter() {
                if let Err(error) = put(&folder, name, contents, replace) {
                    log::warn!(
                        "[config] couldn't write {}: {error}",
                        folder.join(name).display()
                    );
                }
            }
        }
    }
}
