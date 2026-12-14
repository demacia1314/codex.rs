//! Account-wide data belongs to the login, not a transcript. Read-only
//! app-server calls only. No HTML parsing, web session cookies or redemption.
use super::*;
use std::{sync::mpsc, time::Duration};

pub const LIMITS: &str = "account/rateLimits/read";
pub const USAGE: &str = "account/usage/read";
pub const THREAD: &str = "quota/thread";
const TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Quota {
    pub active: bool,
    pub workspace: String,
    pub plan: String,
    account_id: Option<String>,
    pub until: Option<i64>,
    membership: Option<mpsc::Receiver<Option<i64>>>,
    pub limits: Value,
    pub usage: Value,
    pub usage_version: Option<Instant>,
    pub breakdown: Value,
    pub thread: String,
    pub limits_failed: bool,
    pub usage_failed: bool,
    pub thread_failed: bool,
    pub fetched: Option<i64>,
    limits_request: Option<Instant>,
    usage_request: Option<Instant>,
}

impl Quota {
    pub(super) fn sign_in(&mut self, result: &Value, external: &crate::config::accounts::Session) {
        *self = Self::default();
        let a = &result["account"];
        if a["type"] != "chatgpt" {
            return;
        }
        self.active = true;
        self.workspace = text(&a["workspaceName"]);
        self.plan = text(&a["planType"]);
        self.account_id = result["workspaceRouting"]["chatgptAccountId"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if external.active().is_some() {
            self.until = external.membership_until();
            return;
        }
        if cfg!(any(test, feature = "ui-smoke")) {
            return;
        }
        let id = self.account_id.clone();
        let email = a["email"].as_str().map(str::to_owned);
        let (tx, rx) = mpsc::channel();
        self.membership = Some(rx);
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(crate::config::accounts::local_membership(
                id.as_deref(),
                email.as_deref(),
            ));
        });
    }

    pub(super) fn poll(&mut self) {
        if let Some(rx) = &self.membership {
            match rx.try_recv() {
                Ok(value) => {
                    self.until = value;
                    self.membership = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.membership = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub(super) fn accept(&mut self, method: &str, message: &Value) -> bool {
        let r = &message["result"];
        let failed = !message["error"].is_null() || !r.is_object();
        match method {
            LIMITS => {
                self.limits_failed = failed
                    || self
                        .account_id
                        .as_deref()
                        .zip(r["accountId"].as_str())
                        .is_some_and(|(expect, got)| expect != got);
                if !self.limits_failed {
                    self.limits = json!({"rateLimits":r["rateLimits"],"rateLimitsByLimitId":r["rateLimitsByLimitId"],
                        "ordinaryUsageAllowed":r["ordinaryUsageAllowed"],"rateLimitResetCredits":r["rateLimitResetCredits"]});
                    self.fetched = Some(chrono::Local::now().timestamp());
                }
            }
            USAGE => {
                self.usage_failed = failed;
                if !failed {
                    self.usage_version = Some(Instant::now());
                    self.usage =
                        json!({"summary":r["summary"],"dailyUsageBuckets":r["dailyUsageBuckets"]});
                }
            }
            THREAD => {
                self.thread_failed = failed || r["threadUsage"]["threadId"] != self.thread;
                if !self.thread_failed {
                    self.breakdown = r["threadUsage"].clone();
                }
            }
            _ => return false,
        }
        true
    }
    pub fn primary(&self) -> &Value {
        let codex = &self.limits["rateLimitsByLimitId"]["codex"];
        if codex.is_object() {
            codex
        } else {
            &self.limits["rateLimits"]
        }
    }
    // Notifications are sparse, single-bucket updates. Keep the credit
    // summary, other model windows and account details from the full response.
    pub(super) fn update(&mut self, bucket: &Value) {
        if !self.active || !bucket.is_object() {
            return;
        }
        let id = bucket["limitId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or("codex");
        let mut value = if id == "codex" {
            self.primary().clone()
        } else {
            self.limits["rateLimitsByLimitId"][id].clone()
        };
        for (key, item) in bucket.as_object().unwrap() {
            if !item.is_null() {
                value[key] = item.clone();
            }
        }
        self.limits["rateLimitsByLimitId"][id] = value;
    }
    pub fn remaining(window: &Value) -> Option<f64> {
        window["usedPercent"]
            .as_f64()
            .map(|n| (100. - n).clamp(0., 100.))
    }
    pub fn available(&self) -> Option<u64> {
        self.limits["rateLimitResetCredits"]["availableCount"].as_u64()
    }
    pub fn cards(&self) -> Vec<&Value> {
        let mut available: Vec<_> = self.limits["rateLimitResetCredits"]["credits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["status"] == "available")
            .collect();
        available.sort_by_key(|v| v["expiresAt"].as_i64().unwrap_or(i64::MAX));
        available
    }
    pub fn windows(&self) -> impl Iterator<Item = &Value> {
        let main = self.primary();
        [&main["primary"], &main["secondary"]]
            .into_iter()
            .filter(|w| w.is_object())
    }
    #[cfg(test)]
    pub fn short(&self) -> String {
        let mut items = vec![];
        for w in self.windows() {
            if let (Some(time), Some(pct)) = (w["windowDurationMins"].as_u64(), Self::remaining(w))
            {
                let period = match time {
                    300 => "5h",
                    10080 => "7d",
                    _ => continue,
                };
                items.push(format!("{period} {pct:.0}%"));
            }
        }
        items.join("   ")
    }
}
impl Chat {
    pub fn sync_quota(&mut self, detailed: bool, force: bool) {
        if !self.ready
            || !self.quota.active
            || self.login.is_some()
            || self.waiting("account/read")
            || self.waiting("account/logout")
            || self.waiting("account/login/start")
            || cfg!(feature = "ui-smoke")
        {
            return;
        }
        let due = |at: Option<Instant>| force || at.is_none_or(|t| t.elapsed() >= TTL);
        if !self.waiting(LIMITS) && due(self.quota.limits_request) {
            self.quota.limits_request = Some(Instant::now());
            self.rpc(LIMITS, json!({"excludeResetCreditDetails":false}));
        }
        if detailed && !self.waiting(USAGE) && due(self.quota.usage_request) {
            self.quota.usage_request = Some(Instant::now());
            self.rpc(USAGE, json!({}));
        }
    }
    pub fn thread_usage(&mut self) {
        if !self.ready
            || !self.quota.active
            || self.active.id.is_empty()
            || self.pool
            || self.waiting(THREAD)
        {
            return;
        }
        self.quota.thread.clone_from(&self.active.id);
        self.quota.breakdown = Value::Null;
        self.quota.thread_failed = false;
        self.rpc(USAGE, json!({"threadId":self.active.id}));
        if self.ready {
            self.pending.insert(self.serial, THREAD);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_limits_credits_and_subscription() {
        let mut q = Quota {
            active: true,
            account_id: Some("A".into()),
            ..Default::default()
        };
        assert!(q.accept(LIMITS,&json!({"result":{"accountId":"A","rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":9},"secondary":{"windowDurationMins":10080,"usedPercent":101}},"rateLimitResetCredits":{"availableCount":4,"credits":[{"status":"available","expiresAt":120},{"status":"redeemed","expiresAt":33},{"status":"available","expiresAt":110}]}}})));
        assert_eq!(q.short(), "5h 91%   7d 0%");
        assert_eq!(q.available(), Some(4));
        assert_eq!(q.cards().len(), 2);
        assert_eq!(q.cards()[0]["expiresAt"], 110);
        assert!(q.until.is_none());
        q.update(&json!({"limitId":"other","primary":{"windowDurationMins":300,"usedPercent":77}}));
        q.update(&json!({"limitId":"codex","primary":{"windowDurationMins":300,"usedPercent":16},"secondary":null}));
        assert_eq!(q.short(), "5h 84%   7d 0%");
        assert_eq!(q.available(), Some(4));
        q.accept(
            LIMITS,
            &json!({"result":{"accountId":"B","rateLimitResetCredits":{"availableCount":0}}}),
        );
        assert!(q.limits_failed);
        assert_eq!(q.available(), Some(4));
        assert_eq!(
            q.limits["rateLimitsByLimitId"]["other"]["primary"]["usedPercent"],
            77
        );
    }
    #[test]
    fn missing_is_not_zero_and_thread_details_cannot_cross_sessions() {
        let mut q = Quota::default();
        assert!(q.available().is_none());
        q.thread = "new".into();
        q.accept(
            THREAD,
            &json!({"result":{"threadUsage":{"threadId":"old"}}}),
        );
        assert!(q.thread_failed && q.breakdown.is_null());
        q.accept(
            LIMITS,
            &json!({"result":{"rateLimitResetCredits":{"availableCount":0}}}),
        );
        assert_eq!(q.available(), Some(0));
        assert!(q.cards().is_empty());
    }
}
