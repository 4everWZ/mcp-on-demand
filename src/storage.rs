use crate::cli::{self, Options};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub fn hash(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
pub fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
pub fn root() -> io::Result<PathBuf> {
    let path = cli::home()?.join("v1");
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(&path)?;
    Ok(path)
}
pub fn atomic(path: &Path, data: &Value) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), nanos()));
    let mut f = private_file(&tmp)?;
    let result = writeln!(f, "{data}").and_then(|_| f.sync_all());
    drop(f);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
pub fn now() -> u64 {
    (nanos() / 1_000_000_000) as u64
}

pub fn program(name: &str) -> PathBuf {
    let p = Path::new(name);
    let mut paths = vec![];
    if p.components().count() > 1 {
        paths.push(p.to_owned())
    } else if let Some(dirs) = env::var_os("PATH") {
        paths.extend(env::split_paths(&dirs).map(|dir| dir.join(p)))
    }
    for mut path in paths {
        if cfg!(windows) && path.extension().is_none() {
            path.set_extension("exe");
        }
        if path.is_file() {
            return path.canonicalize().unwrap_or(path);
        }
    }
    p.to_owned()
}
pub fn normalized(name: &str) -> String {
    let text = program(name).to_string_lossy().into_owned();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}
pub fn group(o: &Options) -> String {
    match &o.id {
        Some(id) => hash(&json!(["id", id])),
        None => hash(&json!(["cmd", normalized(&o.cmd[0]), o.cmd[1..]])),
    }
}
pub fn cache_key(o: &Options, init: &Value) -> String {
    // Never persist command arguments, working directories, environment values or client credentials.
    let envs = o
        .vary
        .iter()
        .map(|k| (k, env::var_os(k).map(|v| v.to_string_lossy().into_owned())))
        .collect::<Vec<_>>();
    hash(&json!([
        "catalog-v1",
        o.id,
        o.cmd,
        o.lists,
        o.watch,
        o.defaults,
        envs,
        env::current_dir().ok(),
        init["params"]["clientInfo"],
        init["params"]["protocolVersion"],
        init["params"]["capabilities"]
    ]))
}
fn stamp(path: &Path) -> Value {
    let meta = path.metadata().ok();
    let time = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let content = meta
        .as_ref()
        .filter(|m| m.is_file() && m.len() <= 512 * 1024)
        .and_then(|_| fs::read(path).ok())
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
    json!([
        path,
        path.canonicalize().ok(),
        meta.as_ref().map(|m| m.len()),
        time,
        content
    ])
}
pub fn fingerprint(o: &Options) -> String {
    let mut files = vec![program(&o.cmd[0])];
    files.extend(crate::packages::hints(o));
    files.extend(o.watch.iter().cloned());
    for arg in &o.cmd[1..] {
        let script = Path::new(arg);
        if matches!(
            script.extension().and_then(|s| s.to_str()),
            Some("js" | "mjs" | "cjs" | "ts" | "py" | "exe" | "ps1" | "sh" | "jar" | "wasm")
        ) {
            files.push(script.to_owned());
            if let Some(parent) = script.parent() {
                for dir in parent.ancestors().take(3) {
                    for name in ["package.json", "pyproject.toml"] {
                        let file = dir.join(name);
                        if file.is_file() {
                            files.push(file)
                        }
                    }
                }
            }
        }
    }
    hash(&Value::Array(files.iter().map(|f| stamp(f)).collect()))
}
