//! The Agent API's token when the app starts it. While the API runs, any
//! program on this Mac can reach it, and through it Bugle's Screen
//! Recording, Accessibility and microphone access, so the app never starts
//! it without a token: with none configured it makes one, saves it as
//! `[api] token` and offers it in the menu (*Copy Agent API Token*).

use crate::config_edit::{self, Access, Edit};
use anyhow::{Context, Result};
use bugle_core::Config;
use std::io::Read;
use std::path::Path;
use tray_icon::menu::{Menu, MenuItem};

/// Menu item id of *Copy Agent API Token*.
pub const COPY_ID: &str = "copy_api_token";
const COPY_LABEL: &str = "Copy Agent API Token";

/// The token of the running session, and the menu item that copies it.
#[derive(Default)]
pub struct ApiToken {
    session: Option<String>,
    /// `session` could not be saved, so the next start uses it again. A saved
    /// one that is gone from the file was taken out to be replaced.
    unsaved: bool,
    item: Option<MenuItem>,
}

/// The token to start the API with.
pub struct Chosen {
    pub token: String,
    /// The config with a new token in it, once saved.
    pub saved: Option<Config>,
    /// Why a new token could not be saved.
    pub unsaved: Option<String>,
}

fn configured(cfg: &Config) -> Option<String> {
    cfg.api.token.clone().filter(|t| !t.is_empty())
}

/// 256 random bits, in hex.
fn generate() -> Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).context("reading random bytes")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl ApiToken {
    /// The configured token, or this session's or a new one, saved to `path`.
    pub fn choose(&mut self, cfg: &Config, path: &Path) -> Result<Chosen> {
        if let Some(token) = configured(cfg) {
            self.session = Some(token.clone());
            self.unsaved = false;
            return Ok(Chosen { token, saved: None, unsaved: None });
        }
        let token = match self.session.clone().filter(|_| self.unsaved) {
            Some(t) => t,
            None => generate()?,
        };
        self.session = Some(token.clone());
        let saved = config_edit::set(path, &[Edit::set(&["api", "token"], token.as_str())], Access::OwnerOnly);
        self.unsaved = saved.is_err();
        Ok(match saved {
            Ok(saved) => Chosen { token, saved: Some(saved), unsaved: None },
            Err(e) => Chosen { token, saved: None, unsaved: Some(config_edit::for_log(&e)) },
        })
    }

    /// Show *Copy Agent API Token* below the item with id `below`.
    pub fn show_item(&mut self, menu: &Menu, below: &str) {
        if self.item.is_some() {
            return;
        }
        let item = MenuItem::with_id(COPY_ID, COPY_LABEL, true, None);
        // Found each time: the level meter's rows move the ones below them.
        let at = menu.items().iter().position(|i| i.id().0 == below).map_or(menu.items().len(), |i| i + 1);
        match menu.insert(&item, at) {
            Ok(()) => self.item = Some(item),
            Err(e) => tracing::warn!("menu: {e}"),
        }
    }

    pub fn hide_item(&mut self, menu: &Menu) {
        if let Some(item) = self.item.take() {
            let _ = menu.remove(&item);
        }
    }

    pub fn copy(&self) -> Result<()> {
        let token = self.session.as_deref().context("the Agent API is not running")?;
        bugle_platform::settings::clipboard_write_secret(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_missing_token_is_made_once_and_saved_privately() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[api]\n# mine\nbind = \"127.0.0.1:0\"\n").unwrap();
        let cfg = Config::load_from(&path).unwrap();
        let mut t = ApiToken::default();
        let first = t.choose(&cfg, &path).unwrap();
        assert_eq!(first.token.len(), 64);
        assert_eq!(first.saved.unwrap().api.token.as_deref(), Some(first.token.as_str()));
        assert_eq!(Config::load_from(&path).unwrap().api.token.as_deref(), Some(first.token.as_str()));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));
        // Taken out of the file: whoever has the old one is locked out.
        assert_ne!(t.choose(&cfg, &path).unwrap().token, first.token);
    }

    #[test]
    fn a_configured_token_is_used_and_an_unsaved_one_still_protects() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.api.token = Some("mine".into());
        assert_eq!(ApiToken::default().choose(&cfg, &path).unwrap().token, "mine");
        assert!(!path.exists());
        // Empty means none, as the server reads it.
        cfg.api.token = Some(String::new());
        std::fs::write(&path, "not = = toml").unwrap();
        let mut t = ApiToken::default();
        let c = t.choose(&cfg, &path).unwrap();
        assert_eq!(c.token.len(), 64);
        assert!(c.saved.is_none() && c.unsaved.is_some());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not = = toml");
        assert_eq!(t.choose(&cfg, &path).unwrap().token, c.token, "until Bugle quits, as the toast says");
    }
}
