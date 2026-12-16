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
