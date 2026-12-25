//! External ChatGPT accounts are deliberately separate from provider routing.
//! Only access tokens cross the private app-server pipe. Refresh tokens never do.
use super::{atomic_write, crypt, data_dir, lock_file, read_optional, revision};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use eframe::egui::Context as UiContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_TOKEN: usize = 64 * 1024;
const TOKEN_ENDPOINT: &str = "https://auth.openai.com/oauth/token";
// Public OAuth client ID used by the bundled engine's login crate.
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

#[derive(Serialize, Deserialize)]
struct Account {
    key: String,
    label: String,
    workspace: String,
    access: String,
    refresh: String,
}

fn field<'a>(value: &'a Value, names: &[&str]) -> &'a str {
    names
        .iter()
        .find_map(|key| {
            value[*key]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_default()
}

fn valid_secret(value: &str) -> bool {
    value.len() <= MAX_TOKEN && value.bytes().all(|ch| ch.is_ascii_graphic())
}

// Claims are hints for detecting a mismatched workspace. They never authorize a
// request or decide which origin receives credentials.
fn workspace_for(access: &str, supplied: &str) -> Result<String> {
    ensure!(valid_secret(access));
    let mut parts = access.split('.');
    ensure!(parts.next().is_some_and(|v| !v.is_empty()));
    let body = parts.next().context("Missing token payload")?;
    ensure!(parts.next().is_some_and(|v| !v.is_empty()) && parts.next().is_none());
    let bytes = URL_SAFE_NO_PAD.decode(body)?;
    let claims: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid account claims"))?;
    ensure!(claims.is_object());
    let claimed = field(
        &claims["https://api.openai.com/auth"],
        &["chatgpt_account_id"],
    );
    ensure!(claimed.is_empty() || supplied.is_empty() || claimed == supplied);
    let workspace = if supplied.is_empty() {
        claimed
    } else {
        supplied
    };
    ensure!(!workspace.is_empty() && workspace.len() <= 256 && valid_secret(workspace));
    Ok(workspace.into())
}

impl Account {
    fn new(label: &str, access: &str, refresh: &str, workspace: &str) -> Result<Self> {
        let (access, refresh) = (access.trim(), refresh.trim());
        ensure!(valid_secret(refresh));
        let workspace = workspace_for(access, workspace.trim())?;
        let key = uuid::Uuid::new_v4().to_string();
        let label = label.trim();
        ensure!(label.len() <= 180 && !label.chars().any(char::is_control));
        let label = if label.is_empty() {
            format!("ChatGPT · {}", &key[..6])
        } else {
            ensure!(label != access && label != refresh && label != workspace);
            label.to_owned()
        };
        Ok(Self {
            key,
            label,
            workspace,
            access: access.into(),
            refresh: refresh.into(),
        })
    }

    fn from_json(row: &Value) -> Result<Self> {
        let data = row
            .get("credentials")
            .or_else(|| row.get("tokens"))
            .unwrap_or(row);
        let ids = &[
            "chatgpt_account_id",
            "account_id",
            "chatgptAccountId",
            "accountId",
        ];
        let mut workspace = field(data, ids);
        if workspace.is_empty() {
            workspace = field(row, ids);
        }
        // Ignore untrusted labels, addresses, issuers, proxy and endpoint fields.
        Self::new(
            "",
            field(data, &["access_token", "accessToken", "at"]),
            field(data, &["refresh_token", "refreshToken", "rt"]),
            workspace,
        )
    }

    fn payload(&self) -> Value {
        json!({"accessToken":self.access, "chatgptAccountId":self.workspace,
            "chatgptPlanType":null})
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Vault {
    accounts: Vec<Account>,
    active: Option<String>,
}

impl Vault {
    fn read(path: &Path) -> Result<Self> {
        let Some(bytes) = read_optional(path)? else {
            return Ok(Self::default());
        };
        serde_json::from_slice(&crypt(&bytes, false)?)
            .map_err(|_| anyhow::anyhow!("Invalid account data"))
    }

    fn save(&self, path: &Path) -> Result<()> {
        atomic_write(path, &crypt(&serde_json::to_vec(self)?, true)?)
    }

    fn find(&self, key: &str) -> Result<&Account> {
        self.accounts
            .iter()
            .find(|acct| acct.key == key)
            .context("Account unavailable")
    }
}

struct Login {
    until: Option<i64>,
    key: String,
    token_hash: [u8; 32],
}

#[derive(Default)]
pub(crate) struct Session {
    path: Option<PathBuf>,
    pub profiles: Vec<(String, String)>,
    active: Option<Login>,
    pending: Option<Login>,
    refreshing: Option<(Value, mpsc::Receiver<Result<Value>>)>,
}

impl Session {
    pub fn local() -> Result<Self> {
        Ok(Self {
            path: Some(data_dir()?.join("accounts.dpapi")),
            ..Self::default()
        })
    }

    fn path(&self) -> Result<&Path> {
        self.path.as_deref().context("Account storage unavailable")
    }

    pub fn active(&self) -> Option<&str> {
        self.active.as_ref().map(|login| login.key.as_str())
    }

    pub fn membership_until(&self) -> Option<i64> {
        self.active.as_ref().and_then(|l| l.until)
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn refreshing(&self) -> bool {
        self.refreshing.is_some()
    }

    fn list(&mut self, vault: &Vault) {
        self.profiles = vault
            .accounts
            .iter()
            .map(|acct| (acct.key.clone(), acct.label.clone()))
            .collect();
    }

    fn update(&mut self, action: impl FnOnce(&mut Vault) -> Result<()>) -> Result<()> {
        let path = self.path()?;
        let _guard = lock_file(path)?;
        let mut vault = Vault::read(path)?;
        action(&mut vault)?;
        vault.save(path)?;
        self.list(&vault);
        Ok(())
    }

    pub fn rename(&mut self, key: &str, label: &str) -> Result<()> {
        let label = label.trim();
        ensure!(!label.is_empty() && label.len() <= 180 && !label.chars().any(char::is_control));
        self.update(|vault| {
            ensure!(!vault.accounts.iter().any(|a| a.access == label
                || a.refresh == label
                || a.workspace == label
                || (a.key != key && a.label == label)));
            let account = vault
                .accounts
                .iter_mut()
                .find(|a| a.key == key)
                .context("Account unavailable")?;
            label.clone_into(&mut account.label);
            Ok(())
        })
    }

    pub fn remove(&mut self, key: &str) -> Result<()> {
        ensure!(self.active() != Some(key) && !self.pending());
        self.update(|vault| {
            ensure!(vault.active.as_deref() != Some(key));
            vault.accounts.retain(|acct| acct.key != key);
            Ok(())
        })
    }

    pub fn add(&mut self, label: &str, access: &str, refresh: &str, workspace: &str) -> Result<()> {
        let account = Account::new(label, access, refresh, workspace)?;
        self.store(vec![account])
    }

    pub fn import(&mut self, path: &Path) -> Result<usize> {
        let file = std::fs::File::open(path)?;
        ensure!(file.metadata()?.is_file());
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_FILE);
        self.import_json(std::str::from_utf8(
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
        )?)
    }

    /// Import the same account document accepted by the file picker from a
    /// pasted JSON string. Keep parsing and validation identical to file
    /// imports so a pasted document never gets a more permissive path.
    pub fn import_json(&mut self, text: &str) -> Result<usize> {
        ensure!(text.len() as u64 <= MAX_FILE);
        let root: Value = serde_json::from_str(text.trim())
            .map_err(|_| anyhow::anyhow!("Invalid account JSON"))?;
        let rows = root.get("accounts").unwrap_or(&root);
        let rows = rows
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(rows));
        ensure!(!rows.is_empty() && rows.len() <= 256);
        let accounts = rows
            .iter()
            .map(Account::from_json)
            .collect::<Result<Vec<_>>>()?;
        self.store(accounts)?;
        Ok(rows.len())
    }

    fn store(&mut self, accounts: Vec<Account>) -> Result<()> {
        self.update(|vault| {
            ensure!(vault.accounts.len() + accounts.len() <= 256);
            for account in accounts {
                // Importing a stale export must never overwrite a rotated refresh token.
                ensure!(
                    !vault
                        .accounts
                        .iter()
                        .any(|saved| saved.access == account.access
                            || (!account.refresh.is_empty() && saved.refresh == account.refresh))
                );
                vault.accounts.push(account);
            }
            Ok(())
        })
    }

    pub fn resume(&mut self) -> Result<Option<Value>> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let vault = Vault::read(path)?;
        self.list(&vault);
        vault
            .active
            .as_deref()
            .map(|key| Ok(self.prepare(vault.find(key)?)))
            .transpose()
    }

    pub fn begin(&mut self, key: &str) -> Result<Value> {
        ensure!(!self.pending() && !self.refreshing());
        let vault = Vault::read(self.path()?)?;
        Ok(self.prepare(vault.find(key)?))
    }

    /// Re-push the locally active external account if a reattached worker
    /// reports no active account. Clears stale in-memory selection first so a
    /// rejected token cannot leave the UI falsely claiming to be signed in.
    pub fn resync_active(&mut self) -> Result<Option<Value>> {
        ensure!(!self.pending() && !self.refreshing());
        let Some(login) = self.active.take() else {
            return Ok(None);
        };
        let vault = Vault::read(self.path()?)?;
        match vault.find(&login.key) {
            Ok(account) => Ok(Some(self.prepare(account))),
            Err(_) => Ok(None),
        }
    }

    fn prepare(&mut self, account: &Account) -> Value {
        self.pending = Some(Login {
            key: account.key.clone(),
            until: subscription_hint(&account.access, Some(&account.workspace), None),
            token_hash: revision(account.access.as_bytes()),
        });
        let mut params = account.payload();
        params["type"] = json!("chatgptAuthTokens");
        params
    }

    pub fn finish(&mut self, success: bool, restoring: bool) -> Result<()> {
        let login = self.pending.take().context("No pending sign-in")?;
        if !success {
            if restoring {
                self.clear_selected(&login.key)?;
            }
            return Ok(());
        }
        let key = login.key.clone();
        self.active = Some(login);
        if !restoring {
            self.update(|vault| {
                vault.find(&key)?;
                vault.active = Some(key);
                Ok(())
            })?;
        }
        Ok(())
    }

    fn clear_selected(&mut self, key: &str) -> Result<()> {
        self.update(|vault| {
            if vault.active.as_deref() == Some(key) {
                vault.active = None;
            }
            Ok(())
        })
    }

    pub fn sign_out(&mut self) -> Result<()> {
        if let Some(login) = self.active.take() {
            self.clear_selected(&login.key)?;
        }
        Ok(())
    }

    pub fn request_refresh(&mut self, ctx: &UiContext, message: &Value) -> Result<()> {
        let login = self.active.as_ref().context("No active account")?;
        let params = &message["params"];
        ensure!(params["reason"] == "unauthorized" && !self.refreshing() && !self.pending());
        let path = self.path()?.to_owned();
        let (key, hash) = (login.key.clone(), login.token_hash);
        let expected = params["previousAccountId"].clone();
        let (tx, rx) = mpsc::channel();
        self.refreshing = Some((message["id"].clone(), rx));
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = refresh(&path, &key, hash, &expected).await;
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        Ok(())
    }

    pub fn poll_refresh(&mut self) -> Option<Value> {
        let (id, rx) = self.refreshing.as_ref()?;
        let result = match rx.try_recv() {
            Ok(Ok(payload)) if self.active.is_some() => Some(payload),
            Err(mpsc::TryRecvError::Empty) => return None,
            _ => None,
        };
        let reply = if let (Some(result), Some(login)) = (result, &mut self.active) {
            login.token_hash = revision(result["accessToken"].as_str()?.as_bytes());
            login.until = subscription_hint(
                result["accessToken"].as_str()?,
                result["chatgptAccountId"].as_str(),
                None,
            );
            json!({"id":id,"result":result})
        } else {
            refresh_error(id)
        };
        self.refreshing = None;
        Some(reply)
    }
}

pub(crate) fn refresh_error(id: &Value) -> Value {
    json!({"id":id,"error":{"code":-32001,"message":"Account refresh failed. Sign in again."}})
}

async fn refresh(path: &Path, key: &str, hash: [u8; 32], expected: &Value) -> Result<Value> {
    // Serialize token rotation across the primary chat, side chats and routines.
    // try_lock also excludes other desktop processes without blocking the UI.
    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _serial = REFRESH.lock().await;
    let _guard = lock_file(path)?;
    let mut vault = Vault::read(path)?;
    ensure!(vault.active.as_deref() == Some(key));
    let account = vault
        .accounts
        .iter_mut()
        .find(|item| item.key == key)
        .context("Missing account")?;
    ensure!(expected.is_null() || expected == &account.workspace);
    if hash != revision(account.access.as_bytes()) {
        return Ok(account.payload());
    }
    ensure!(!account.refresh.is_empty());
    let mut response = codex_link::network::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(7))
        .build()?.post(TOKEN_ENDPOINT)
        .json(&json!({"client_id":CLIENT_ID, "grant_type":"refresh_token", "refresh_token":account.refresh}))
        .send().await?;
    ensure!(response.status().is_success());
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= MAX_TOKEN * 4);
        bytes.extend_from_slice(&chunk);
    }
    let updated: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid token response"))?;
    rotate(account, &updated)?;
    let payload = account.payload();
    vault.save(path)?;
    Ok(payload)
}

fn rotate(account: &mut Account, updated: &Value) -> Result<()> {
    let access = field(updated, &["access_token"]);
    workspace_for(access, &account.workspace)?;
    let refresh = field(updated, &["refresh_token"]);
    ensure!(valid_secret(refresh));
    if !refresh.is_empty() {
        account.refresh = refresh.to_owned();
    }
    account.access = access.to_owned();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(workspace: &str) -> String {
        let body = json!({"https://api.openai.com/auth":{"chatgpt_account_id":workspace}});
        format!("fake.{}.test", URL_SAFE_NO_PAD.encode(body.to_string()))
    }

    #[test]
    fn local_accounts_roundtrip_and_logout() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("accounts.dpapi");
        let new_session = || Session {
            path: Some(path.clone()),
            ..Default::default()
        };
        let mut session = new_session();
        let file = dir.path().join("fixture.json");
        let at = fixture("first");
        let data = json!({"accounts":[{"credentials":{
            "access_token":at, "refresh_token":"test-only", "chatgpt_account_id":"first"
        }}]});
        std::fs::write(&file, data.to_string())?;
        assert_eq!(session.import(&file)?, 1);
        assert!(session.import(&file).is_err());
        assert!(
            !std::fs::read(&path)?
                .windows(at.len())
                .any(|s| s == at.as_bytes())
        );
        let first = session.profiles[0].0.clone();
        session.rename(&first, "Primary")?;
        assert_eq!(session.profiles[0].1, "Primary");
        assert!(session.rename(&first, &at).is_err());
        let request = session.begin(&first)?;
        assert_eq!(request["accessToken"], at);
        assert!(!request.to_string().contains("test-only"));
        session.finish(true, false)?;
        assert!(session.remove(&first).is_err());
        let mut restored = new_session();
        assert_eq!(restored.resume()?, Some(request));
        restored.finish(true, true)?;
        restored.add("Second", &fixture("second"), "", "")?;
        let second = restored.profiles[1].0.clone();
        restored.begin(&second)?;
        restored.finish(false, false)?;
        assert_eq!(restored.active(), Some(first.as_str()));
        restored.begin(&second)?;
        restored.finish(true, false)?;
        assert_eq!(
            new_session().resume()?.unwrap()["chatgptAccountId"],
            "second"
        );
        restored.sign_out()?;
        assert!(new_session().resume()?.is_none());
        restored.remove(&first)?;
        restored.remove(&second)?;
        assert!(restored.profiles.is_empty());
        Ok(())
    }

    #[test]
    fn pasted_account_json_uses_the_same_validation_as_file_import() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("accounts.dpapi");
        let mut session = Session {
            path: Some(path),
            ..Default::default()
        };
        let access = fixture("one");
        let document = json!({"accounts":[{"credentials":{
            "access_token":access,
            "refresh_token":"refresh-pasted",
            "chatgpt_account_id":"one"
        }}]});
        assert_eq!(session.import_json(&format!("  {}\n", document))?, 1);
        assert_eq!(session.profiles.len(), 1);
        assert!(
            session
                .import_json("{\"accounts\":[{\"credentials\":{\"access_token\":\"bad\"}}]}")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn resync_active_rebuilds_login_payload_and_clears_stale_active_on_rejection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("accounts.dpapi");
        let mut session = Session {
            path: Some(path),
            ..Default::default()
        };
        session.add("Primary", &fixture("one"), "rt-1", "")?;
        let key = session.profiles[0].0.clone();
        session.begin(&key)?;
        session.finish(true, false)?;
        assert_eq!(session.active(), Some(key.as_str()));

        let payload = session.resync_active()?.expect("resync payload");
        assert_eq!(payload["type"], "chatgptAuthTokens");
        assert_eq!(payload["chatgptAccountId"], "one");
        assert!(session.active().is_none() && session.pending());

        // If the engine rejects the re-pushed token, active stays cleared.
        session.finish(false, false)?;
        assert!(session.active().is_none() && !session.pending());
        // If re-accepted, active is restored.
        session.begin(&key)?;
        session.finish(true, false)?;
        assert_eq!(session.active(), Some(key.as_str()));
        let _ = session.resync_active()?;
        session.finish(true, false)?;
        assert_eq!(session.active(), Some(key.as_str()));
        Ok(())
    }

    #[test]
    fn rotation_cannot_change_workspace() -> Result<()> {
        let mut account = Account::new("Primary", &fixture("one"), "initial", "")?;
        let wrong = json!({"access_token":fixture("two"),"refresh_token":"wrong"});
        assert!(rotate(&mut account, &wrong).is_err());
        assert_eq!(account.refresh, "initial");
        rotate(
            &mut account,
            &json!({"access_token":fixture("one"),"refresh_token":"updated"}),
        )?;
        assert_eq!(account.refresh, "updated");
        Ok(())
    }
}

// A display hint only, never authentication. In particular JWT exp is a token
// lifetime, not a subscription date. Ignore missing or mismatched identities.
fn subscription_hint(jwt: &str, account: Option<&str>, email: Option<&str>) -> Option<i64> {
    if jwt.len() > MAX_TOKEN {
        return None;
    }
    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(jwt.split('.').nth(1)?).ok()?).ok()?;
    let auth = &claims["https://api.openai.com/auth"];
    let owner = auth["chatgpt_account_id"].as_str();
    let address = claims["email"]
        .as_str()
        .or_else(|| claims["https://api.openai.com/profile"]["email"].as_str());
    if account.is_some() && account != owner
        || email
            .zip(address)
            .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
    {
        return None;
    }
    if account.is_none()
        && !email
            .zip(address)
            .is_some_and(|(a, b)| !a.is_empty() && a.eq_ignore_ascii_case(b))
    {
        return None;
    }
    let until = &auth["chatgpt_subscription_active_until"];
    until
        .as_i64()
        .or_else(|| {
            chrono::DateTime::parse_from_rfc3339(until.as_str()?)
                .ok()
                .map(|date| date.timestamp())
        })
        .filter(|s| *s > 0 && *s < 32_503_680_000)
}

pub fn local_membership(account: Option<&str>, email: Option<&str>) -> Option<i64> {
    // Read only this application's isolated Codex home. No browser profile,
    // keychain export, token refresh or request to an external service.
    #[derive(Deserialize)]
    struct Local {
        tokens: Tokens,
    }
    #[derive(Deserialize)]
    struct Tokens {
        id_token: String,
        access_token: String,
    }
    let file = crate::runtime::home().ok()?.join("auth.json");
    let meta = file.symlink_metadata().ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let local: Local =
        serde_json::from_reader(std::fs::File::open(file).ok()?.take(MAX_FILE)).ok()?;
    subscription_hint(&local.tokens.id_token, account, email)
        .or_else(|| subscription_hint(&local.tokens.access_token, account, email))
}
#[test]
fn token_lifetime_is_not_the_subscription_date() {
    let fake = |extra: Value| {
        format!(
            "a.{}.b",
            URL_SAFE_NO_PAD.encode(
                json!({"email":"a@example.test","exp":12345,"https://api.openai.com/auth":extra})
                    .to_string()
            )
        )
    };
    assert_eq!(
        subscription_hint(&fake(json!({"chatgpt_account_id":"A"})), Some("A"), None),
        None
    );
    let jwt = fake(
        json!({"chatgpt_account_id":"A","chatgpt_subscription_active_until":"2030-01-01T00:00:00Z"}),
    );
    assert_eq!(subscription_hint(&jwt, Some("B"), None), None);
    assert_eq!(
        subscription_hint(&jwt, Some("A"), Some("b@example.test")),
        None
    );
    assert_eq!(subscription_hint(&jwt, Some("A"), None), Some(1893456000));
}
