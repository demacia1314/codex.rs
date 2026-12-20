//! Only these two per-user documents travel through the configuration API.
//! Never accept whole client settings, login tokens or arbitrary session data.
use serde_json::Value as V;
use std::collections::HashSet;

pub const LIMIT: usize = 480 * 1024;

fn fields(row: &V, names: &[&str]) -> bool {
    row.as_object()
        .is_some_and(|o| o.len() == names.len() && names.iter().all(|n| o.contains_key(*n)))
}

fn text(v: &V, max: usize) -> Option<&str> {
    v.as_str()
        .filter(|s| s.len() <= max && !s.chars().any(char::is_control))
}

fn id(value: &V) -> Option<&str> {
    let s = value.as_str()?;
    (s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        }))
    .then_some(s)
}

fn valid_label(v: &V) -> bool {
    text(v, 180).is_some_and(|s| {
        !s.trim().is_empty()
            && !s.contains("eyJ")
            && !s.starts_with("sk-")
            && !s.starts_with("rt_")
            && !s.starts_with("Bearer ")
    })
}

fn valid_provider(p: &V) -> bool {
    if !fields(
        p,
        &[
            "id", "name", "base", "chat_api", "enabled", "weight", "keys", "models",
        ],
    ) || !p["enabled"].is_boolean()
        || !p["chat_api"].is_boolean()
        || !p["weight"].as_u64().is_some_and(|n| (1..=100).contains(&n))
        || text(&p["name"], 512).is_none_or(|s| s.trim().is_empty())
        || text(&p["base"], 4096).is_none_or(|s| {
            !(s.starts_with("https://")
                || s.starts_with("http://localhost:")
                || s.starts_with("http://127.0.0.1:")
                || s.starts_with("http://[::1]:")
                || matches!(
                    s.split('/').nth(2),
                    Some("localhost" | "127.0.0.1" | "[::1]")
                ) && s.starts_with("http://"))
                || s.contains(['@', '?', '#', '\\', ' '])
        })
    {
        return false;
    }
    let Some(keys) = p["keys"].as_array() else {
        return false;
    };
    let mut seen = HashSet::new();
    if keys.is_empty()
        || !keys.iter().all(|v| {
            v.as_str().is_some_and(|k| {
                k.len() <= 65536
                    && (keys.len() == 1 || !k.is_empty())
                    && k.bytes().all(|c| c.is_ascii_graphic())
                    && seen.insert(k)
            })
        })
    {
        return false;
    }
    let mut names = HashSet::new();
    let mut preferred = false;
    p["models"].as_array().is_some_and(|models| {
        (p["enabled"] != true || models.iter().any(|m| m["enabled"] == true))
            && models.iter().all(|m| {
                fields(m, &["alias", "upstream", "enabled", "preferred"])
                    && m["enabled"].is_boolean()
                    && m["preferred"].is_boolean()
                    && (m["preferred"] == false
                        || (m["enabled"] == true && !std::mem::replace(&mut preferred, true)))
                    && text(&m["alias"], 1024).is_some_and(|v| {
                        !v.trim().is_empty() && !v.contains(['=', ',', '，']) && names.insert(v)
                    })
                    && text(&m["upstream"], 1024)
                        .is_some_and(|v| !v.trim().is_empty() && !v.contains(['=', ',', '，']))
            })
    })
}

pub fn valid(section: &str, doc: &V) -> bool {
    if doc["version"] != 1 {
        return false;
    }
    let Some(rows) = doc[section].as_array().filter(|r| r.len() <= 256) else {
        return false;
    };
    let mut ids = HashSet::new();
    if !rows
        .iter()
        .all(|r| id(&r["id"]).is_some_and(|key| ids.insert(key)))
    {
        return false;
    }
    match section {
        "accounts" => {
            fields(doc, &["version", "accounts"])
                && rows.iter().all(|r| {
                    fields(r, &["id", "label", "kind"])
                        && valid_label(&r["label"])
                        && matches!(r["kind"].as_str(), Some("external" | "chatgpt"))
                })
        }
        "providers" => {
            let strategy = &doc["strategy"];
            fields(doc, &["version", "providers", "strategy", "pool", "model"])
                && doc["pool"].is_boolean()
                && text(&doc["model"], 2048).is_some()
                && (matches!(
                    strategy.as_str(),
                    Some("Priority" | "RoundRobin" | "WeightedRoundRobin")
                ) || fields(strategy, &["Pinned"])
                    && rows
                        .iter()
                        .any(|r| r["enabled"] == true && r["id"] == strategy["Pinned"]))
                && (doc["pool"] == false || rows.iter().any(|r| r["enabled"] == true))
                && rows.iter().all(valid_provider)
        }
        _ => false,
    }
}
