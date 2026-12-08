use crate::types::AppConfig;
use std::fs;
use std::path::{Path, PathBuf};

fn appdata_base() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string()))
}

pub fn app_data_dir() -> PathBuf {
    appdata_base().join("KairosStudio")
}

fn legacy_data_dir() -> PathBuf {
    appdata_base().join("JapaLive")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

/// Copia a config da versão anterior apenas quando a nova ainda não existe.
pub fn migrate_legacy_config(legacy_dir: &Path, current_dir: &Path) -> bool {
    let source = legacy_dir.join("config.json");
    let target = current_dir.join("config.json");
    if target.exists() || !source.is_file() {
        return false;
    }
    fs::create_dir_all(current_dir).is_ok() && fs::copy(&source, &target).is_ok()
}

pub fn load() -> AppConfig {
    migrate_legacy_config(&legacy_data_dir(), &app_data_dir());
    let path = config_path();
    let mut cfg = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<AppConfig>(&text).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    };
    cfg.normalize();
    cfg
}

pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível criar {dir:?}: {e}"))?;
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(config_path(), text)
        .map_err(|e| format!("Não foi possível salvar a configuração: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "kairos-config-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let legacy = root.join("legacy");
        let current = root.join("current");
        fs::create_dir_all(&legacy).unwrap();
        (legacy, current)
    }

    #[test]
    fn migra_config_quando_novo_nao_existe() {
        let (legacy, current) = sandbox("migra");
        let fixture = br#"{"sourceKind":"monitor","monitorIndex":0}"#;
        fs::write(legacy.join("config.json"), fixture).unwrap();

        assert!(migrate_legacy_config(&legacy, &current));
        assert_eq!(fs::read(current.join("config.json")).unwrap(), fixture);

        let _ = fs::remove_dir_all(current.parent().unwrap());
    }

    #[test]
    fn nao_sobrescreve_config_novo() {
        let (legacy, current) = sandbox("novo");
        fs::write(legacy.join("config.json"), b"legado").unwrap();
        fs::create_dir_all(&current).unwrap();
        fs::write(current.join("config.json"), b"atual").unwrap();

        assert!(!migrate_legacy_config(&legacy, &current));
        assert_eq!(fs::read(current.join("config.json")).unwrap(), b"atual");

        let _ = fs::remove_dir_all(current.parent().unwrap());
    }

    #[test]
    fn sem_config_legado_nao_migra() {
        let (legacy, current) = sandbox("sem-legado");

        assert!(!migrate_legacy_config(&legacy, &current));
        assert!(!current.join("config.json").exists());

        let _ = fs::remove_dir_all(current.parent().unwrap());
    }
}
