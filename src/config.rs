use anyhow::{Context, Result, bail, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    ptr, slice,
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

pub(crate) mod accounts;
pub(crate) mod drafts;
pub(crate) mod continuity {
    use super::*;
    pub fn lock() -> Result<fs::File> {
        lock_file(&data_dir()?.join("engine-v1.dpapi"))
    }
    pub fn read(file: &str) -> Result<serde_json::Value> {
        let Some(bytes) = read_optional(&data_dir()?.join(file))? else {
            return Ok(serde_json::Value::Null);
        };
        Ok(serde_json::from_slice(&crypt(&bytes, false)?)?)
    }
    pub fn write(file: &str, value: &serde_json::Value) -> Result<()> {
        let path = data_dir()?.join(file);
        if value.is_null() {
            if path.exists() {
                fs::remove_file(path)?;
            }
            return Ok(());
        }
        atomic_write(&path, &crypt(&serde_json::to_vec(value)?, true)?)
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub enum Strategy {
    #[default]
    Priority,
    RoundRobin,
    WeightedRoundRobin,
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
    #[serde(default = "default_weight")]
    pub weight: u8,
    pub keys: Vec<String>,
    #[serde(default, deserialize_with = "read_models")]
    pub models: Vec<Mapping>,
}

fn default_weight() -> u8 {
    1
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            enabled: true,
            base: String::new(),
            chat_api: false,
            weight: default_weight(),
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
    #[serde(default)]
    pub adaptive_draft: bool,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            interface: 15,
            chat: 16,
            code: 14,
            terminal: 14,
            draft_rows: 2,
            adaptive_draft: true,
        }
    }
}

// Store the meaning of the tier, not the account-specific service tier ID.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Speed {
    Standard,
    Fast,
    Ultrafast,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelChoice {
    pub pool: bool,
    pub model: String,
    pub effort: String,
    pub speed: Option<Speed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkWindow {
    /// Outer origin in signed desktop pixels, client size in logical points.
    pub position: [i32; 2],
    pub size: [f32; 2],
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    #[serde(skip)]
    pub disk_revision: Option<[u8; 32]>,
    #[serde(skip)]
    pub recovered: bool,
    pub typography: Typography,
    pub sidebar_sizes: [u16; 4],
    pub panel_widths: [u16; 2],
    pub link_window: Option<LinkWindow>,
    pub sidebar_folded: [bool; 4],
    pub language: crate::i18n::Language,
    pub disable_update_checks: bool,
    pub disable_proxy: bool,
    pub use_custom_proxy: bool,
    pub proxy_address: String,
    pub providers: Vec<Provider>,
    pub strategy: Strategy,
    pub dark: bool,
    pub custom_theme: bool,
    pub theme: codex_theme::ThemePack,
    pub reduced_motion: bool,
    pub hide_branch: bool,
    pub hide_usage: bool,
    pub show_chat_title: bool,
    pub computer_use: bool,
    pub routines: Vec<Routine>,
    pub projects: Vec<String>,
    pub pinned: Vec<String>,
    pub presets: [String; 9],
    #[serde(default)]
    pub workspace_access: std::collections::BTreeMap<String, String>,
    pub reasoning: Vec<ModelChoice>,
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

// A qualified model is a strict per-chat route. Never fall back to another
// provider when the specified one is disabled or removed.
pub fn split_model(model: &str) -> Option<(&str, &str)> {
    let (id, alias) = model.strip_prefix("cpx-")?.split_once('/')?;
    (uuid::Uuid::try_parse(id).is_ok() && !alias.is_empty()).then_some((id, alias))
}

impl Settings {
    pub fn network_route(&self) -> codex_link::network::Route {
        use codex_link::network::Route;
        if self.disable_proxy {
            Route::Direct
        } else if self.use_custom_proxy {
            Route::custom(&self.proxy_address).expect("validated proxy address")
        } else {
            Route::System
        }
    }
    pub fn set_network_route(&mut self, route: &codex_link::network::Route) {
        use codex_link::network::Route;
        self.disable_proxy = *route == Route::Direct;
        self.use_custom_proxy = matches!(route, Route::Custom(_));
        if self.use_custom_proxy {
            self.proxy_address = route.as_str().into();
        }
    }
    pub fn active(&self) -> impl Iterator<Item = &Provider> {
        self.routes(None)
    }

    // An explicit per-turn choice supersedes the default routing strategy.
    // Disabled providers and fallbacks to a different account stay excluded.
    pub fn routes<'a>(&'a self, selected: Option<&'a str>) -> impl Iterator<Item = &'a Provider> {
        let pin = selected.or(match &self.strategy {
            Strategy::Pinned(id) => Some(id.as_str()),
            _ => None,
        });
        self.providers
            .iter()
            .filter(move |p| p.enabled && pin.is_none_or(|id| p.id == id))
    }

    pub fn models(&self) -> Vec<String> {
        self.active()
            .flat_map(|provider| provider.mappings().map(|pair| pair.0.to_owned()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn scoped_model<'a>(&'a self, model: &'a str) -> Option<(&'a Provider, &'a str)> {
        let (id, alias) = split_model(model)?;
        self.routes(Some(id))
            .find(|p| p.mappings().any(|m| m.0 == alias))
            .map(|p| (p, alias))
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
            // Save & use binds the exact provider. The Auto route menu is
            // the only choice that should use a shared bare alias.
            preferred.map(|alias| format!("cpx-{id}/{alias}"))
        } else if edit.pool {
            let keep = self.pool
                && (next.scoped_model(&self.model).is_some()
                    || next.models().contains(&self.model));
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
        ensure!(
            (!self.use_custom_proxy && self.proxy_address.is_empty())
                || codex_link::network::Route::custom(&self.proxy_address).is_some(),
            "Invalid custom proxy"
        );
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
        Ok(data_dir()?.join("settings.dpapi"))
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?)
    }

    fn load_from(path: &Path) -> Result<Self> {
        let primary = read_optional(path)?;
        let mut restored = false;
        let bytes = match primary.as_deref().map(|bytes| crypt(bytes, false)) {
            Some(Ok(plain)) => plain,
            other => match read_optional(&path.with_extension("backup.dpapi"))? {
                Some(backup) => {
                    restored = true;
                    crypt(&backup, false)?
                }
                None => {
                    if let Some(Err(error)) = other {
                        return Err(error);
                    }
                    return Ok(Self {
                        dark: true,
                        ..Default::default()
                    });
                }
            },
        };
        // A readable but incompatible schema must never be overwritten with defaults.
        ensure!(
            bytes.iter().find(|ch| !ch.is_ascii_whitespace()) == Some(&b'{'),
            "Expected a settings object. The encrypted configuration was left untouched."
        );
        let mut settings: Self = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!(
                "Invalid settings format. The encrypted configuration was left untouched."
            )
        })?;
        settings.disk_revision = primary.as_deref().map(revision);
        settings.recovered = restored;
        let fonts = &mut settings.typography;
        fonts.interface = fonts.interface.clamp(12, 19);
        fonts.chat = fonts.chat.clamp(12, 24);
        fonts.code = fonts.code.clamp(11, 22);
        fonts.terminal = fonts.terminal.clamp(11, 22);
        if !fonts.adaptive_draft && fonts.draft_rows == 4 {
            fonts.draft_rows = Typography::default().draft_rows;
        }
        fonts.adaptive_draft = true;
        fonts.draft_rows = fonts.draft_rows.clamp(1, 10);
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&mut self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    fn save_to(&mut self, path: &Path) -> Result<()> {
        self.validate()?;
        let _lock = lock_file(path)?;
        let previous = read_optional(path)?;
        let backup = path.with_extension("backup.dpapi");
        // Reject stale snapshots from another app instance, including pre-update windows.
        ensure!(
            previous.as_deref().map(revision) == self.disk_revision
                && (previous.is_some() || self.recovered || !backup.try_exists()?),
            "{}",
            if crate::i18n::english() {
                "Settings changed in another window. Reopen the app before saving."
            } else {
                "设置已在其他窗口更改。请重新打开应用后再保存。"
            }
        );
        let encrypted = crypt(&serde_json::to_vec(self)?, true)?;
        // Both copies contain the latest snapshot, so deleted keys stay deleted on recovery.
        atomic_write(&backup, &encrypted)?;
        atomic_write(path, &encrypted)?;
        self.disk_revision = Some(revision(&encrypted));
        self.recovered = false;
        Ok(())
    }
}

fn data_dir() -> Result<PathBuf> {
    let local = PathBuf::from(
        env::var_os("LOCALAPPDATA").context(crate::i18n::text("找不到本机应用数据目录"))?,
    );
    ensure!(local.is_absolute(), "LOCALAPPDATA must be absolute");
    Ok(local.join(crate::APP_NAME))
}

fn revision(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn lock_file(path: &Path) -> Result<fs::File> {
    fs::create_dir_all(path.parent().context("Missing data directory")?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing data directory")?)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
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

/// A provider-only interchange format. Never serialize Settings here: projects,
/// workspace permissions, preferences and sign-ins aren't part of a provider file.
pub(crate) mod provider_archive {
    use super::*;
    use std::io::Read;

    const MAGIC: &[u8] = b"codex.rs/provider-backup/v1\0";
    const TEMPLATE: &str = "codex.rs/provider-template";
    const BACKUP: &str = "codex.rs/provider-backup";
    const LIMIT: usize = 4 * 1024 * 1024;

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Archive {
        format: String,
        version: u8,
        providers: Vec<Row>,
    }

    #[derive(Clone, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Row {
        #[serde(default, rename = "id", skip_serializing)]
        _id: Option<String>,
        #[serde(default, rename = "enabled", skip_serializing)]
        _enabled: Option<bool>,
        #[serde(default)]
        name: String,
        base: String,
        #[serde(default)]
        chat_api: bool,
        #[serde(default = "default_weight")]
        weight: u8,
        #[serde(default, deserialize_with = "read_models")]
        models: Vec<Mapping>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<String>,
    }

    // Legacy lists accept string mappings ("alias=upstream,other") as well as
    // structured rows. Reject unknown envelopes rather than guessing versions.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Legacy {
        providers: Vec<Row>,
    }

    pub(crate) struct Import {
        pub encrypted: bool,
        pub providers: Vec<Provider>,
    }

    #[derive(Debug, PartialEq)]
    pub(crate) enum Problem {
        File,
        Exists,
        Size,
        Invalid,
        Encryption,
        Secrets,
        Row(usize),
    }

    fn validate(rows: Vec<Row>, encrypted: bool) -> Result<Import, Problem> {
        if rows.is_empty() || rows.len() > 256 {
            return Err(Problem::Size);
        }
        let mut providers = Vec::with_capacity(rows.len());
        for (index, row) in rows.into_iter().enumerate() {
            if !encrypted && row.keys.iter().any(|key| !key.is_empty()) {
                return Err(Problem::Secrets);
            }
            let mut p = Provider {
                name: row.name.trim().into(),
                enabled: false,
                base: row.base.trim().trim_end_matches('/').into(),
                chat_api: row.chat_api,
                weight: row.weight,
                models: row.models,
                keys: if encrypted {
                    row.keys
                } else {
                    vec![String::new()]
                },
                ..Default::default()
            };
            p.name = p.display_name();
            for model in &mut p.models {
                model.alias = model.alias.trim().into();
                model.upstream = model.upstream.trim().into();
            }
            let invalid = p.name.chars().any(char::is_control)
                || p.base.contains(['\\', '\r', '\n', '\t', ' '])
                || !(p.base.starts_with("https://") || p.base.starts_with("http://"))
                || !(1..=100).contains(&p.weight)
                || p.keys
                    .iter()
                    .any(|k| k.bytes().any(|b| !b.is_ascii_graphic()))
                || p.models.iter().any(|m| {
                    m.alias.chars().any(char::is_control)
                        || m.upstream.chars().any(char::is_control)
                        || split_model(&m.alias).is_some()
                        || (m.preferred && !m.enabled)
                })
                || p.models.iter().filter(|m| m.preferred).count() > 1;
            if invalid {
                return Err(Problem::Row(index + 1));
            }
            let mut check = Settings {
                providers: vec![p],
                ..Default::default()
            };
            // Reuse the same endpoint, duplicate key and mapping checks as Save.
            check.validate().map_err(|_| Problem::Row(index + 1))?;
            providers.append(&mut check.providers);
        }
        Ok(Import {
            encrypted,
            providers,
        })
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PeerDocument {
        version: u8,
        providers: Vec<Row>,
    }

    // Device IDs, sign-ins, proxy settings and workspace permissions are
    // never transferable. Use the same strict validation as local backups.
    pub(crate) fn peer_export(providers: &[Provider]) -> Result<String, Problem> {
        if providers.is_empty() || providers.len() > 256 {
            return Err(Problem::Size);
        }
        let mut rows = serde_json::to_value(providers).map_err(|_| Problem::Invalid)?;
        for row in rows.as_array_mut().ok_or(Problem::Invalid)? {
            row.as_object_mut().ok_or(Problem::Invalid)?.remove("id");
        }
        serde_json::to_string(&serde_json::json!({"version":1,"providers":rows}))
            .map_err(|_| Problem::Invalid)
    }

    pub(crate) fn peer_import(doc: &str) -> Result<Vec<Provider>, Problem> {
        let file: PeerDocument = serde_json::from_str(doc).map_err(|_| Problem::Invalid)?;
        if file.version != 1 || file.providers.iter().any(|p| p._id.is_some()) {
            return Err(Problem::Invalid);
        }
        let enabled: Vec<_> = file
            .providers
            .iter()
            .map(|p| p._enabled.unwrap_or(false))
            .collect();
        let mut list = validate(file.providers, true)?.providers;
        for (row, active) in list.iter_mut().zip(enabled) {
            row.enabled = active && row.preferred().is_some();
        }
        Ok(list)
    }

    fn encode(providers: &[Provider], encrypted: bool) -> Result<Vec<u8>, Problem> {
        if providers.is_empty() || providers.len() > 256 {
            return Err(Problem::Size);
        }
        let mut rows = Vec::with_capacity(providers.len());
        for (index, p) in providers.iter().enumerate() {
            p.endpoint("responses")
                .map_err(|_| Problem::Row(index + 1))?;
            rows.push(Row {
                _id: None,
                _enabled: None,
                name: p.name.clone(),
                base: p.base.clone(),
                chat_api: p.chat_api,
                weight: p.weight,
                models: p.models.clone(),
                keys: if encrypted {
                    p.keys.clone()
                } else {
                    Vec::new()
                },
            });
        }
        // Block accidental copies of a saved secret into a name, URL or mapping.
        if !encrypted
            && providers
                .iter()
                .flat_map(|p| &p.keys)
                .filter(|k| !k.is_empty())
                .any(|key| {
                    rows.iter().any(|row| {
                        row.base.contains(key)
                            || row.name.contains(key)
                            || row
                                .models
                                .iter()
                                .any(|m| m.alias.contains(key) || m.upstream.contains(key))
                    })
                })
        {
            return Err(Problem::Secrets);
        }
        // Check the exact same constraints on both sides before writing a file.
        let _ = validate(rows.clone(), encrypted)?;
        let archive = Archive {
            format: if encrypted { BACKUP } else { TEMPLATE }.into(),
            version: 1,
            providers: rows,
        };
        let plain = serde_json::to_vec_pretty(&archive).map_err(|_| Problem::Invalid)?;
        let bytes = if encrypted {
            let mut data = MAGIC.to_vec();
            data.extend(crypt(&plain, true).map_err(|_| Problem::Encryption)?);
            data
        } else {
            plain
        };
        if bytes.len() > LIMIT {
            return Err(Problem::Size);
        }
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Import, Problem> {
        if bytes.len() > LIMIT {
            return Err(Problem::Size);
        }
        if let Some(data) = bytes.strip_prefix(MAGIC) {
            let clear = crypt(data, false).map_err(|_| Problem::Encryption)?;
            let file: Archive = serde_json::from_slice(&clear).map_err(|_| Problem::Invalid)?;
            if file.version != 1 || file.format != BACKUP {
                return Err(Problem::Invalid);
            }
            return validate(file.providers, true);
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let rows = if let Ok(file) = serde_json::from_slice::<Archive>(bytes) {
            if file.version != 1 || file.format != TEMPLATE {
                return Err(Problem::Invalid);
            }
            file.providers
        } else if let Ok(file) = serde_json::from_slice::<Legacy>(bytes) {
            file.providers
        } else {
            serde_json::from_slice::<Vec<Row>>(bytes).map_err(|_| Problem::Invalid)?
        };
        validate(rows, false)
    }

    pub(crate) fn read(path: &Path) -> Result<Import, Problem> {
        let file = fs::File::open(path).map_err(|_| Problem::File)?;
        if !file.metadata().map_err(|_| Problem::File)?.is_file() {
            return Err(Problem::File);
        }
        let mut data = Vec::new();
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| Problem::File)?;
        decode(&data)
    }

    pub(crate) fn write(
        path: &Path,
        providers: &[Provider],
        encrypted: bool,
    ) -> Result<(), Problem> {
        if path.try_exists().map_err(|_| Problem::File)? {
            return Err(Problem::Exists);
        }
        let bytes = encode(providers, encrypted)?;
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Problem::File)?)
            .map_err(|_| Problem::File)?;
        temp.write_all(&bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| Problem::File)?;
        temp.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == ErrorKind::AlreadyExists {
                Problem::Exists
            } else {
                Problem::File
            }
        })?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        fn fixture() -> Provider {
            let mut preferred = Mapping::parse("coding=upstream-1");
            preferred.preferred = true;
            let mut off = Mapping::parse("preview=upstream-2");
            off.enabled = false;
            Provider {
                name: "Personal".into(),
                base: "https://example.invalid/v1".into(),
                keys: vec!["not-a-real-key-A".into(), "not-a-real-key-B".into()],
                weight: 73,
                chat_api: true,
                models: vec![preferred, off],
                ..Default::default()
            }
        }

        #[test]
        fn template_excludes_secrets_and_ids_and_creates_inactive_copies() {
            let p = fixture();
            let bytes = encode(std::slice::from_ref(&p), false).unwrap();
            let plain = std::str::from_utf8(&bytes).unwrap();
            assert!(!plain.contains("not-a-real-key") && !plain.contains(&p.id));
            let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(doc["providers"][0].get("keys").is_none());
            let a = decode(&bytes).unwrap().providers.remove(0);
            let b = decode(&bytes).unwrap().providers.remove(0);
            assert!(!a.enabled && !b.enabled && a.chat_api);
            assert!(a.id != b.id && a.id != p.id && uuid::Uuid::try_parse(&a.id).is_ok());
            assert_eq!(a.keys, [""]);
            assert_eq!(a.weight, p.weight);
            assert_eq!(a.models, p.models);
            let mut leaking = p;
            leaking.name = leaking.keys[1].clone();
            assert_eq!(encode(&[leaking], false), Err(Problem::Secrets));
        }

        #[test]
        fn dpapi_backup_preserves_keys_rejects_damage_and_does_not_overwrite() {
            let p = fixture();
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("fixture.dpapi");
            write(&path, std::slice::from_ref(&p), true).unwrap();
            let mut data = fs::read(&path).unwrap();
            for key in &p.keys {
                assert!(
                    !data
                        .windows(key.len())
                        .any(|window| window == key.as_bytes())
                );
            }
            let imported = read(&path).unwrap();
            assert!(imported.encrypted && !imported.providers[0].enabled);
            assert!(imported.providers[0].keys == p.keys && imported.providers[0].id != p.id);
            assert_eq!(write(&path, &[p], false), Err(Problem::Exists));
            assert!(fs::read(&path).unwrap() == data);
            *data.last_mut().unwrap() ^= 1;
            assert!(matches!(decode(&data), Err(Problem::Encryption)));
        }

        #[test]
        fn legacy_strings_are_supported_but_untrusted_settings_are_rejected() {
            let row = json!({"base":"http://127.0.0.1:7001/v1/", "models":"local=m1,other=m2", "enabled":true, "id":"stored"});
            let valid = json!({"providers":[row]});
            let p = decode(valid.to_string().as_bytes())
                .unwrap()
                .providers
                .remove(0);
            assert!(p.id != "stored" && !p.enabled && p.weight == 1);
            assert_eq!(p.mappings().next(), Some(("local", "m1")));
            assert_eq!(p.display_name(), "127.0.0.1");
            let mut unsupported = valid.clone();
            unsupported["version"] = json!(99);
            assert!(matches!(
                decode(unsupported.to_string().as_bytes()),
                Err(Problem::Invalid)
            ));
            for (name, value) in [
                ("base", json!("http://remote.invalid/v1")),
                ("base", json!("https://test:pass@example.invalid/v1")),
                ("base", json!("https://example.invalid/?q=sensitive")),
                ("base", json!("https://example.invalid/v1/responses")),
                ("models", json!("same=m1,same=m2")),
                ("models", json!("missing=")),
                ("weight", json!(0)),
                ("weight", json!(101)),
                ("keys", json!(["fake-plaintext-secret"])),
                ("api_key", json!("unexpected")),
            ] {
                let mut bad = row.clone();
                bad[name] = value;
                let data = json!([row, bad]).to_string();
                assert!(
                    decode(data.as_bytes()).is_err(),
                    "Unexpectedly accepted {name}"
                );
            }
            assert!(matches!(decode(&vec![0; LIMIT + 1]), Err(Problem::Size)));
            assert!(matches!(decode(b"[]"), Err(Problem::Size)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_survives_updates_and_rejects_stale_writers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.dpapi");
        let mut current = Settings::load_from(&path)?;
        let mut stale = current.clone();
        current
            .providers
            .push(serde_json::from_value(serde_json::json!({
                "id":"old", "enabled":true, "name":"Legacy", "base":"https://example.org",
                "keys":[""], "models":"coding=upstream"
            }))?);
        current.save_to(&path)?;
        assert!(stale.save_to(&path).is_err());
        let mut stale = Settings::load_from(&path)?;
        current.providers[0].name = "Updated".into();
        current.save_to(&path)?;
        assert!(stale.save_to(&path).is_err());
        std::fs::write(&path, b"broken")?;
        let mut recovered = Settings::load_from(&path)?;
        assert!(recovered.recovered);
        assert_eq!(recovered.providers[0].name, "Updated");
        recovered.save_to(&path)?;
        assert!(!Settings::load_from(&path)?.recovered);
        let incompatible = crypt(b"[]", true)?;
        std::fs::write(&path, &incompatible)?;
        assert!(Settings::load_from(&path).is_err());
        assert_eq!(std::fs::read(path)?, incompatible);
        Ok(())
    }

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
        assert_eq!(active.model, format!("cpx-{id}/coding"));
        draft.providers[0].models[12].enabled = false;
        let fallback = active.provider_changes(&draft, Some(id)).unwrap();
        assert_eq!(fallback.model, format!("cpx-{id}/model-1"));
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
    fn language_update_and_proxy_preferences_survive_encrypted_roundtrip() {
        let settings = Settings {
            language: crate::i18n::Language::English,
            disable_update_checks: true,
            disable_proxy: true,
            ..Default::default()
        };
        settings.validate().unwrap();
        let encrypted = crypt(&serde_json::to_vec(&settings).unwrap(), true).unwrap();
        let restored: Settings =
            serde_json::from_slice(&crypt(&encrypted, false).unwrap()).unwrap();
        assert!(restored.language == settings.language);
        assert!(restored.disable_update_checks);
        assert!(restored.disable_proxy);
        assert!(
            !serde_json::from_str::<Settings>("{}")
                .unwrap()
                .disable_proxy
        );
        assert!(!Settings::default().disable_update_checks);
        assert!(Settings::default().language == crate::i18n::Language::System);
    }
}
