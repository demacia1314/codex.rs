use anyhow::{Context, Result, bail, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, env, fs, io::Write, path::PathBuf, ptr, slice};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub enum Strategy {
    #[default]
    Priority,
    RoundRobin,
    Pinned(String),
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub base: String,
    #[serde(default)]
    pub chat_api: bool,
    pub keys: Vec<String>,
    pub models: String,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            enabled: true,
            base: String::new(),
            chat_api: false,
            keys: vec![String::new()],
            models: String::new(),
        }
    }
}

impl Provider {
    pub fn endpoint(&self, resource: &str) -> Result<String> {
        let base = self.base.trim().trim_end_matches('/');
        let url = Url::parse(base).context(crate::i18n::text("请填写完整的 API 地址"))?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if crate::i18n::english() {
            ensure!(
                url.scheme() == "https" || local && url.scheme() == "http",
                "HTTP is only allowed on localhost. Remote addresses require HTTPS"
            )
        } else {
            ensure!(
                url.scheme() == "https" || local && url.scheme() == "http",
                "仅本机允许 HTTP，远程地址需使用 HTTPS"
            )
        };
        if crate::i18n::english() {
            ensure!(
                url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "The address must not contain credentials, query parameters or fragments"
            )
        } else {
            ensure!(
                url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "地址中不能包含凭据、查询参数或片段"
            )
        };
        if crate::i18n::english() {
            ensure!(
                !base.ends_with("/responses")
                    && !base.ends_with("/models")
                    && !base.ends_with("/chat/completions"),
                "Enter the API base address, usually ending in /v1"
            )
        } else {
            ensure!(
                !base.ends_with("/responses")
                    && !base.ends_with("/models")
                    && !base.ends_with("/chat/completions"),
                "请填写基础地址，通常以 /v1 结尾"
            )
        };
        Ok(format!("{base}/{resource}"))
    }

    pub fn mappings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.models
            .split([',', '\n', '，'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| part.split_once('=').unwrap_or((part, part)))
            .map(|(alias, model)| (alias.trim(), model.trim()))
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub language: crate::i18n::Language,
    pub disable_update_checks: bool,
    pub providers: Vec<Provider>,
    pub strategy: Strategy,
    pub dark: bool,
    pub custom_theme: bool,
    pub theme: codex_theme::ThemePack,
    pub reduced_motion: bool,
    pub hide_branch: bool,
    pub hide_usage: bool,
    pub show_chat_title: bool,
    pub routines: Vec<Routine>,
    pub projects: Vec<String>,
    pub pinned: Vec<String>,
    pub presets: [String; 9],
    pub model: String,
    pub pool: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Routine {
    pub prompt: String,
    pub cwd: String,
    pub minutes: u64,
    pub next: u64,
    pub enabled: bool,
    pub model: String,
    pub pool: bool,
}

impl Settings {
    pub fn active(&self) -> impl Iterator<Item = &Provider> {
        self.providers.iter().filter(|provider| {
            provider.enabled
                && match &self.strategy {
                    Strategy::Pinned(id) => id == &provider.id,
                    _ => true,
                }
        })
    }

    pub fn models(&self) -> Vec<String> {
        self.active()
            .flat_map(|provider| provider.mappings().map(|pair| pair.0.to_owned()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn validate(&self) -> Result<()> {
        self.theme.validate()?;
        for provider in &self.providers {
            if crate::i18n::english() {
                ensure!(!provider.name.trim().is_empty(), "Enter a provider name")
            } else {
                ensure!(!provider.name.trim().is_empty(), "请填写供应商名称")
            };
            provider.endpoint("responses")?;
            let mut aliases = BTreeSet::new();
            for (alias, model) in provider.mappings() {
                if crate::i18n::english() {
                    ensure!(
                        !alias.is_empty()
                            && !model.is_empty()
                            && !model.contains('=')
                            && aliases.insert(alias),
                        "{} contains empty, duplicate or invalid model mappings",
                        provider.name
                    )
                } else {
                    ensure!(
                        !alias.is_empty()
                            && !model.is_empty()
                            && !model.contains('=')
                            && aliases.insert(alias),
                        "{}：模型名称为空、重复或映射错误",
                        provider.name
                    )
                };
            }
            if crate::i18n::english() {
                ensure!(
                    !aliases.is_empty(),
                    "{} requires model names. Enter them or fetch the list",
                    provider.name
                )
            } else {
                ensure!(!aliases.is_empty(), "{}：请先填写或拉取模型", provider.name)
            };
            if crate::i18n::english() {
                ensure!(
                    !provider.keys.is_empty()
                        && provider
                            .keys
                            .iter()
                            .all(|key| key.is_ascii() && !key.chars().any(char::is_whitespace)),
                    "{} contains an invalid API key",
                    provider.name
                )
            } else {
                ensure!(
                    !provider.keys.is_empty()
                        && provider
                            .keys
                            .iter()
                            .all(|key| key.is_ascii() && !key.chars().any(char::is_whitespace)),
                    "{}：密钥含有非法字符",
                    provider.name
                )
            };
            let unique = provider.keys.iter().collect::<BTreeSet<_>>();
            if crate::i18n::english() {
                ensure!(
                    unique.len() == provider.keys.len()
                        && (unique.len() == 1 || !provider.keys.iter().any(String::is_empty)),
                    "{} contains empty or duplicate keys",
                    provider.name
                )
            } else {
                ensure!(
                    unique.len() == provider.keys.len()
                        && (unique.len() == 1 || !provider.keys.iter().any(String::is_empty)),
                    "{}：存在空白或重复密钥",
                    provider.name
                )
            };
        }
        if matches!(self.strategy, Strategy::Pinned(_)) && self.active().next().is_none() {
            if crate::i18n::english() {
                bail!("Enable the pinned provider or change the routing strategy")
            } else {
                bail!("请启用指定的供应商，或切换路由策略")
            };
        }
        Ok(())
    }

    fn path() -> Result<PathBuf> {
        Ok(PathBuf::from(
            env::var_os("LOCALAPPDATA").context(crate::i18n::text("找不到本机应用数据目录"))?,
        )
        .join(crate::APP_NAME)
        .join("settings.dpapi"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.try_exists()? {
            return Ok(Self {
                dark: true,
                ..Default::default()
            });
        }
        let clear = crypt(&fs::read(path)?, false)?;
        let settings: Self = serde_json::from_slice(&clear)?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = Self::path()?;
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        temp.write_all(&crypt(&serde_json::to_vec(self)?, true)?)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}

fn crypt(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    if crate::i18n::english() {
        ensure!(!bytes.is_empty(), "Configuration is empty")
    } else {
        ensure!(!bytes.is_empty(), "配置数据为空")
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let success = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if success == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if crate::i18n::english() {
            ensure!(!output.pbData.is_null(), "DPAPI returned empty data")
        } else {
            ensure!(!output.pbData.is_null(), "DPAPI 返回空数据")
        };
        let data = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let data = b"fake-secret-key";
        let encrypted = crypt(data, true).unwrap();
        assert!(!encrypted.windows(data.len()).any(|part| part == data));
        assert_eq!(crypt(&encrypted, false).unwrap(), data);
    }

    #[test]
    fn custom_theme_survives_encryption_and_old_settings_load() {
        let mut settings: Settings = serde_json::from_str(r#"{"dark":true}"#).unwrap();
        assert!(!settings.custom_theme);
        settings.validate().unwrap();
        settings.custom_theme = true;
        settings.theme =
            codex_theme::ThemePack::from_json(include_bytes!("../theme-api/examples/lagoon.json"))
                .unwrap();
        let encrypted = crypt(&serde_json::to_vec(&settings).unwrap(), true).unwrap();
        let restored: Settings =
            serde_json::from_slice(&crypt(&encrypted, false).unwrap()).unwrap();
        assert!(restored.custom_theme && restored.dark);
        assert_eq!(restored.theme, settings.theme);
    }

    #[test]
    fn only_local_plaintext() {
        for (base, allowed) in [
            ("http://localhost:1234/v1", true),
            ("http://127.0.0.1.example.org/v1", false),
            ("https://secret@api.example.com/v1", false),
            ("https://api.example.org/v1", true),
        ] {
            assert_eq!(
                Provider {
                    base: base.into(),
                    ..Default::default()
                }
                .endpoint("models")
                .is_ok(),
                allowed
            );
        }
    }

    #[test]
    fn language_and_update_preference_survive_encrypted_roundtrip() {
        let settings = Settings {
            language: crate::i18n::Language::English,
            disable_update_checks: true,
            ..Default::default()
        };
        settings.validate().unwrap();
        let encrypted = crypt(&serde_json::to_vec(&settings).unwrap(), true).unwrap();
        let restored: Settings =
            serde_json::from_slice(&crypt(&encrypted, false).unwrap()).unwrap();
        assert!(restored.language == settings.language);
        assert!(restored.disable_update_checks);
        assert!(!Settings::default().disable_update_checks);
        assert!(Settings::default().language == crate::i18n::Language::System);
    }
}
