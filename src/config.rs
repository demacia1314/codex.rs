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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Mapping {
    pub alias: String,
    pub upstream: String,
    pub enabled: bool,
    pub preferred: bool,
}

impl Mapping {
    pub fn parse_rows(text: &str) -> impl Iterator<Item = Self> + '_ {
        text.split([',', '，', '\n'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(Self::parse)
    }

    pub fn parse(value: &str) -> Self {
        let (alias, upstream) = value.split_once('=').unwrap_or((value, value));
        Self {
            alias: alias.trim().into(),
            upstream: upstream.trim().into(),
            enabled: true,
            preferred: false,
        }
    }
}

fn read_models<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Mapping>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Rows(Vec<Mapping>),
        Legacy(Option<String>),
    }
    Ok(match Stored::deserialize(input)? {
        Stored::Rows(rows) => rows,
        Stored::Legacy(text) => Mapping::parse_rows(text.as_deref().unwrap_or_default()).collect(),
    })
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
    #[serde(default, deserialize_with = "read_models")]
    pub models: Vec<Mapping>,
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
            models: Vec::new(),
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
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.alias.trim(), row.upstream.trim()))
    }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            Url::parse(self.base.trim())
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default()
        } else {
            self.name.trim().to_owned()
        }
    }

    pub fn preferred(&self) -> Option<&str> {
        self.models
            .iter()
            .find(|row| row.enabled && row.preferred)
            .or_else(|| self.models.iter().find(|row| row.enabled))
            .map(|row| row.alias.trim())
    }

    pub fn sync_models(&mut self, models: &[String]) -> usize {
        self.models
            .retain(|row| !row.alias.trim().is_empty() || !row.upstream.trim().is_empty());
        let initial = self.models.is_empty();
        let mut aliases: BTreeSet<_> = self
            .models
            .iter()
            .map(|row| row.alias.trim().to_owned())
            .collect();
        let mut known: BTreeSet<_> = self
            .models
            .iter()
            .map(|row| row.upstream.trim().to_owned())
            .collect();
        let before = self.models.len();
        for id in models {
            let id = id.trim();
            if id.is_empty() || !known.insert(id.to_owned()) {
                continue;
            }
            let mut row = Mapping::parse(id);
            row.enabled = initial;
            let mut suffix = 1;
            while !aliases.insert(row.alias.clone()) {
                suffix += 1;
                row.alias = format!("{id}-{suffix}");
            }
            self.models.push(row);
        }
        self.models.len() - before
    }

    fn normalize(&mut self) {
        self.base = self.base.trim().trim_end_matches('/').to_owned();
        self.name = self.display_name();
        for key in &mut self.keys {
            *key = key.trim().to_owned();
        }
        self.models
            .retain(|row| !row.alias.trim().is_empty() || !row.upstream.trim().is_empty());
        for row in &mut self.models {
            row.alias = row.alias.trim().to_owned();
            row.upstream = row.upstream.trim().to_owned();
            if row.alias.is_empty() {
                row.alias.clone_from(&row.upstream);
            }
            if row.upstream.is_empty() {
                row.upstream.clone_from(&row.alias);
            }
            row.preferred &= row.enabled;
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Typography {
    pub interface: u8,
    pub chat: u8,
    pub code: u8,
    pub terminal: u8,
    pub draft_rows: u8,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            interface: 15,
            chat: 16,
            code: 14,
            terminal: 14,
            draft_rows: 4,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub typography: Typography,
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

    pub fn provider_changes(&self, edit: &Self, activate: Option<&str>) -> Result<Self> {
        let mut next = self.clone();
        next.providers.clone_from(&edit.providers);
        next.strategy = edit.strategy.clone();
        for provider in &mut next.providers {
            provider.normalize();
        }
        next.validate()?;
        let selected = if let Some(id) = activate {
            let preferred = next
                .active()
                .find(|provider| provider.id == id)
                .and_then(Provider::preferred);
            ensure!(
                preferred.is_some(),
                "{}",
                crate::i18n::text("请启用此供应商并检查固定路由")
            );
            preferred.map(str::to_owned)
        } else if edit.pool {
            let keep = self.pool && next.models().contains(&self.model);
            if keep {
                Some(self.model.clone())
            } else {
                next.active()
                    .find_map(Provider::preferred)
                    .map(str::to_owned)
            }
        } else {
            None
        };
        if edit.pool && selected.is_none() {
            bail!("{}", crate::i18n::text("聚合模式需要至少一个已启用的模型"));
        }
        next.pool = selected.is_some();
        if let Some(alias) = selected {
            next.model = alias;
        } else if self.pool {
            next.model.clear();
        }
        Ok(next)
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
            for (index, row) in provider.models.iter().enumerate() {
                let (alias, model) = (row.alias.trim(), row.upstream.trim());
                ensure!(
                    !alias.contains(['=', ',', '，', '\n', '\r'])
                        && !model.contains([',', '，', '\n', '\r']),
                    "{}",
                    crate::i18n::text("模型名称不能包含逗号、等号或换行")
                );
                if crate::i18n::english() {
                    ensure!(
                        !alias.is_empty()
                            && !model.is_empty()
                            && !model.contains('=')
                            && aliases.insert(alias),
                        "{} · mapping {} has an empty, duplicate or invalid model name",
                        provider.name,
                        index + 1
                    )
                } else {
                    ensure!(
                        !alias.is_empty()
                            && !model.is_empty()
                            && !model.contains('=')
                            && aliases.insert(alias),
                        "{} · 第 {} 行模型名称为空、重复或映射错误",
                        provider.name,
                        index + 1
                    )
                };
            }
            if provider.enabled && crate::i18n::english() {
                ensure!(
                    provider.preferred().is_some(),
                    "{} requires model names. Enter them or fetch the list",
                    provider.name
                )
            } else if provider.enabled {
                ensure!(
                    provider.preferred().is_some(),
                    "{}：请先添加并勾选至少一个模型",
                    provider.name
                )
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
        let mut settings: Self = serde_json::from_slice(&clear)?;
        let fonts = &mut settings.typography;
        fonts.interface = fonts.interface.clamp(12, 19);
        fonts.chat = fonts.chat.clamp(12, 24);
        fonts.code = fonts.code.clamp(11, 22);
        fonts.terminal = fonts.terminal.clamp(11, 22);
        fonts.draft_rows = fonts.draft_rows.clamp(3, 10);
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
    fn legacy_mappings_and_typography_survive_encrypted_migration() {
        let mut settings: Settings = serde_json::from_value(serde_json::json!({"providers":[{
            "id":"old", "enabled":true, "name":"Legacy", "base":"https://example.org", "keys":[""],
            "models":"coding=upstream, test\nother， more=extra"
        }]}))
        .unwrap();
        settings.validate().unwrap();
        assert_eq!(settings.typography, Typography::default());
        assert_eq!(
            settings.providers[0].mappings().next(),
            Some(("coding", "upstream"))
        );
        settings.providers[0].models[1].enabled = false;
        settings.providers[0].models[3].preferred = true;
        settings.typography.chat = 22;
        settings.typography.draft_rows = 9;
        let encrypted = crypt(&serde_json::to_vec(&settings).unwrap(), true).unwrap();
        let restored: Settings =
            serde_json::from_slice(&crypt(&encrypted, false).unwrap()).unwrap();
        assert!(restored == settings);
        assert_eq!(restored.models(), ["coding", "more", "other"]);
        assert_eq!(restored.providers[0].preferred(), Some("more"));

        let base = serde_json::json!({
            "id":"legacy-empty", "enabled":false, "name":"Legacy", "base":"https://example.org", "keys":[""]
        });
        for models in [
            None,
            Some(serde_json::Value::Null),
            Some(serde_json::Value::String(String::new())),
        ] {
            let mut legacy = base.clone();
            if let Some(models) = models {
                legacy["models"] = models;
            }
            let provider: Provider = serde_json::from_value(legacy).unwrap();
            assert!(provider.models.is_empty());
        }
    }

    #[test]
    fn direct_mode_lists_all_saved_models_and_activation_uses_star() {
        let mut draft = Settings::default();
        let mut provider = Provider {
            base: " https://api.example.org/ ".into(),
            ..Default::default()
        };
        let ids = (1..=28)
            .map(|index| format!("model-{index}"))
            .collect::<Vec<_>>();
        assert_eq!(provider.sync_models(&ids), 28);
        provider.models[12].alias = "coding".into();
        provider.models[12].preferred = true;
        provider.models.push(Mapping::parse("   "));
        draft.providers.push(provider);
        let direct = Settings::default().provider_changes(&draft, None).unwrap();
        assert!(!direct.pool);
        assert_eq!(direct.providers[0].name, "api.example.org");
        assert_eq!(
            direct.providers[0].endpoint("models").unwrap(),
            "https://api.example.org/models"
        );
        assert_eq!(direct.models().len(), 28);
        assert!(direct.models().contains(&"coding".to_owned()));
        let id = &direct.providers[0].id;
        let active = direct.provider_changes(&draft, Some(id)).unwrap();
        assert!(active.pool);
        assert_eq!(active.model, "coding");
        draft.providers[0].models[12].enabled = false;
        let fallback = active.provider_changes(&draft, Some(id)).unwrap();
        assert_eq!(fallback.model, "model-1");
        assert_eq!(fallback.models().len(), 27);
    }

    #[test]
    fn sync_preserves_manual_routes_and_pin_limits_the_pool() {
        let mut provider = Provider {
            base: "https://example.org/v1".into(),
            models: vec![
                Mapping::parse("shared=custom"),
                Mapping::parse("local=other"),
            ],
            ..Default::default()
        };
        provider.models[1].preferred = true;
        let upstream = [
            "custom".to_owned(),
            "shared".to_owned(),
            "shared".to_owned(),
        ];
        assert_eq!(provider.sync_models(&upstream), 1);
        assert_eq!(provider.sync_models(&upstream), 0);
        assert_eq!(provider.models[2].alias, "shared-2");
        assert!(!provider.models[2].enabled);
        assert_eq!(provider.preferred(), Some("local"));
        assert_eq!(provider.mappings().next(), Some(("shared", "custom")));
        let other = Provider {
            base: "https://other.example.org".into(),
            models: vec![Mapping::parse("extra")],
            ..Default::default()
        };
        let draft = Settings {
            strategy: Strategy::Pinned(provider.id.clone()),
            providers: vec![provider, other],
            ..Default::default()
        };
        let saved = Settings::default().provider_changes(&draft, None).unwrap();
        assert_eq!(saved.models(), ["local", "shared"]);
        assert!(
            saved
                .provider_changes(&draft, Some(&draft.providers[1].id))
                .is_err()
        );
    }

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
