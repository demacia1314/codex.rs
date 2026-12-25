//! Only a controlling viewer can request model preferences. All choices are
//! checked again on the host, including capabilities and the current route.
use super::*;
use crate::config::Speed;

pub(super) fn metrics(c: &Chat) -> V {
    let avg = c.average();
    json!({
        "first":avg.map(|a|a.first()).or_else(|| c.live_first()), "speed":avg.and_then(|a|a.speed()),
        "count":avg.map_or(0,|a|a.count), "usage":c.usage,"window":c.window,
        "elapsed":c.busy.then(||c.since.elapsed().as_secs()),"phase":c.phase().map(|(p,_)|format!("{p:?}"))
    })
}
fn tier(c: &Chat) -> &'static str {
    match c.tier.as_deref() {
        Some(t) if Some(t) == c.offered_tier(false) => "fast",
        Some(t) if Some(t) == c.offered_tier(true) => "ultra",
        Some("default") => "default",
        _ => "",
    }
}
fn prefs(c: &Chat) -> V {
    json!({"model":c.effective_model(),"pool":c.pool,"effort":c.effort,"tier":tier(c),"plan":c.plan_mode})
}
fn levels(c: &Chat, id: &str, pool: bool) -> Vec<String> {
    if pool {
        return ["low", "medium", "high", "xhigh"]
            .map(String::from)
            .to_vec();
    }
    c.efforts
        .get(id)
        .into_iter()
        .flatten()
        .take(16)
        .filter(|s| s.len() <= 32)
        .cloned()
        .collect()
}
pub(super) fn advertise<'a>(c: &'a Chat, s: &Settings, view: &mut V, pool_models: &'a [String]) {
    let follow_up = c.link_can_follow_up();
    view["queueSupported"] = json!(follow_up);
    view["steerSupported"] = json!(follow_up);
    view["queuedCount"] = json!(c.queued.len());
    view["messageAckSupported"] = json!(true);
    if let Some(signed) = c.codex_signed_in() {
        view["codexSignedIn"] = json!(signed);
    }
    let mut choices = Vec::new();
    let mut budget = 24000usize;
    let can_switch_route = c.active.id.is_empty() || (!c.busy && !c.temporary);
    let mut seen = std::collections::HashSet::new();
    let mut option = |pool: bool, id: &'a str| {
        if id.len() > 256 || choices.len() >= 128 || budget < 80 || !seen.insert((pool, id)) {
            return;
        }
        let levels = levels(c, id, pool);
        let fast = !pool && c.fast_tiers.contains_key(id);
        let ultra = !pool && c.ultra_tiers.contains_key(id);
        let saved = s.reasoning.iter().find(|p| p.pool == pool && p.model == id);
        let effort = saved
            .map(|p| &p.effort)
            .filter(|v| levels.contains(v))
            .map_or("", String::as_str);
        let speed = match saved.and_then(|p| p.speed) {
            Some(Speed::Fast) if fast => "fast",
            Some(Speed::Ultrafast) if ultra => "ultra",
            Some(Speed::Standard) if !pool => "default",
            _ => "",
        };
        let entry = json!({"pool":pool,"id":id,"levels":levels,"fast":fast,"ultra":ultra,"saved":effort,"tier":speed});
        if let Some(left) = budget.checked_sub(entry.to_string().len() + 1) {
            budget = left;
            choices.push(entry);
        }
    };
    if !c.pool || can_switch_route {
        if !c.pool {
            option(false, c.effective_model());
        }
        for id in &c.models {
            option(false, id);
        }
    }
    if c.pool || can_switch_route {
        if c.pool {
            option(true, c.effective_model());
        }
        for id in pool_models {
            option(true, id);
        }
    }
    view["adjustable"] = json!(c.adjustable());
    view["prefs"] = prefs(c);
    view["choices"] = V::Array(choices);
    view["uploads"] = V::Bool(true);
}
pub(super) fn apply(c: &mut Chat, s: &Settings, p: &V) -> bool {
    if p.is_null() || *p == prefs(c) {
        return true;
    }
    let (Some(id), Some(pool), Some(effort), Some(speed), Some(plan)) = (
        p["model"].as_str(),
        p["pool"].as_bool(),
        p["effort"].as_str(),
        p["tier"].as_str(),
        p["plan"].as_bool(),
    ) else {
        return false;
    };
    let can_switch_route = c.active.id.is_empty() || (!c.busy && !c.temporary);
    if !c.adjustable() || id.len() > 256 || (pool != c.pool && !can_switch_route) {
        return false;
    }
    let change = pool != c.pool || id != c.effective_model();
    if change
        && if pool {
            !s.models().iter().any(|x| x == id) && s.scoped_model(id).is_none()
        } else {
            !c.models.iter().any(|x| x == id)
        }
    {
        return false;
    }
    if !effort.is_empty() && !levels(c, id, pool).iter().any(|l| l == effort) {
        return false;
    }
    let service = match speed {
        "" => None,
        "default" if !pool => Some("default".to_owned()),
        "fast" if !pool && c.fast_tiers.contains_key(id) => Some(c.fast_tiers[id].clone()),
        "ultra" if !pool && c.ultra_tiers.contains_key(id) => Some(c.ultra_tiers[id].clone()),
        _ => return false,
    };
    if change {
        if !c.active.id.is_empty() && pool != c.pool {
            c.switch_model(pool, id);
        } else {
            c.use_model(pool, id);
        }
    }
    c.effort = effort.into();
    c.tier = service;
    c.plan_mode = plan;
    c.adjust_live();
    true
}
