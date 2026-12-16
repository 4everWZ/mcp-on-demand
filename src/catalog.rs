use crate::{cli::Options, storage::*};
use serde_json::{Value, json};
use std::{fs, io, path::PathBuf};

pub fn cacheable(msg: &Value, o: &Options) -> Option<String> {
    let method = msg.get("method")?.as_str()?;
    if method != "tools/list"
        && !(o.lists
            && matches!(
                method,
                "resources/list" | "resources/templates/list" | "prompts/list"
            ))
    {
        return None;
    }
    let params = &msg["params"];
    if !params.is_null()
        && !params
            .as_object()
            .is_some_and(|p| p.keys().all(|k| k == "_meta"))
    {
        return None;
    }
    Some(method.to_owned())
}
pub struct Catalog {
    path: PathBuf,
    data: Value,
    stamp: String,
    ttl: u64,
}
pub fn describe() -> io::Result<()> {
    for item in fs::read_dir(root()?)? {
        let path = item?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(data) = fs::read(&path) else { continue };
        let Ok(d) = serde_json::from_slice::<Value>(&data) else {
            continue;
        };
        let server = &d["hello"]["serverInfo"];
        if server.is_object() {
            println!(
                "{} {}  tools={}  age={}s",
                server["name"],
                server["version"],
                d["lists"]["tools/list"]["tools"]
                    .as_array()
                    .map_or_else(|| "-".to_owned(), |v| v.len().to_string()),
                now().saturating_sub(d["at"].as_u64().unwrap_or(0))
            );
        }
    }
    Ok(())
}
impl Catalog {
    pub fn load(o: &Options, init: &Value) -> io::Result<Self> {
        let path = root()?.join(format!("{}.json", cache_key(o, init)));
        let mut c = Self {
            path,
            data: Value::Null,
            stamp: fingerprint(o),
            ttl: o.ttl,
        };
        if o.ttl > 0
            && !o.refresh
            && let Ok(raw) = fs::read(&c.path)
            && let Ok(d) = serde_json::from_slice::<Value>(&raw)
            && d["hello"].is_object()
            && d["lists"].is_object()
            && d["stamp"] == c.stamp
            && d["at"]
                .as_u64()
                .is_some_and(|t| now().checked_sub(t).is_some_and(|age| age < o.ttl))
        {
            c.data = d;
        }
        Ok(c)
    }
    fn save(&self) {
        if self.ttl > 0 && self.data.is_object() && atomic(&self.path, &self.data).is_err() {
            eprintln!("mcp-on-demand: failed to persist catalog, continuing with memory cache");
        }
    }
    pub fn hello(&self) -> Option<&Value> {
        self.data.get("hello")
    }
    pub fn lookup(&mut self, key: &str, o: &Options) -> Option<&Value> {
        // An idle client must see invalidations and refreshed lists from another client.
        if self.ttl > 0 && !o.refresh {
            let fresh = serde_json::from_slice::<Value>(&fs::read(&self.path).ok()?).ok()?;
            if fresh["stamp"] != self.stamp || fresh["hello"] != self.data["hello"] {
                return None;
            }
            self.data = fresh;
        }
        if self.ttl == 0
            || self.data["at"]
                .as_u64()
                .is_none_or(|at| now().saturating_sub(at) >= self.ttl)
            || fingerprint(o) != self.stamp
        {
            return None;
        }
        self.data.get("lists")?.get(key)
    }
    pub fn handshake(&mut self, hello: &Value, o: &Options) -> bool {
        let stamp = fingerprint(o);
        // Do not restore a stale tool list when taking over from another client.
        if self.ttl > 0
            && !o.refresh
            && let Ok(raw) = fs::read(&self.path)
            && let Ok(latest) = serde_json::from_slice::<Value>(&raw)
            && latest["stamp"] == stamp
            && latest["hello"] == *hello
            && latest["lists"].is_object()
        {
            let changed = self
                .hello()
                .is_some_and(|old| old != hello || stamp != self.stamp);
            self.data = latest;
            self.stamp = stamp.clone();
            if self.data["at"]
                .as_u64()
                .is_some_and(|at| now().saturating_sub(at) < self.ttl)
            {
                return changed;
            }
        }
        let changed = self
            .hello()
            .is_some_and(|old| old != hello || stamp != self.stamp);
        let lists = if !changed
            && self.data["at"]
                .as_u64()
                .is_some_and(|t| now().saturating_sub(t) < self.ttl)
        {
            self.data["lists"].clone()
        } else {
            json!({})
        };
        // A worker wake must not keep an unrefreshed tool list alive indefinitely.
        let at = if lists.as_object().is_some_and(|l| !l.is_empty()) {
            self.data["at"].as_u64().unwrap_or_else(now)
        } else {
            now()
        };
        self.stamp = stamp;
        self.data = json!({"stamp":self.stamp,"at":at,"hello":hello,"lists":lists});
        self.save();
        changed
    }
    pub fn remember(&mut self, key: &str, result: &Value) {
        if self.ttl == 0 || !result.is_object() {
            return;
        }
        if result.get("nextCursor").is_some_and(|v| !v.is_null()) {
            self.forget(key);
            return;
        }
        self.data["lists"][key] = result.clone();
        self.save();
    }
    fn forget(&mut self, key: &str) {
        if let Some(lists) = self.data["lists"].as_object_mut() {
            lists.remove(key);
            self.save();
        }
    }
    pub fn notification(&mut self, method: &str) {
        match method {
            "notifications/tools/list_changed" => self.forget("tools/list"),
            "notifications/resources/list_changed" => {
                self.forget("resources/list");
                self.forget("resources/templates/list");
            }
            "notifications/prompts/list_changed" => self.forget("prompts/list"),
            _ => {}
        }
    }
}
