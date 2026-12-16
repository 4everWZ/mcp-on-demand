// Advisory hints only. Never execute an inferred program or use these paths to select a worker.
use crate::cli::Options;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn default_cache() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".cache")))
    }
}
fn package(spec: &str) -> Option<String> {
    let start = usize::from(spec.starts_with('@'));
    let end = spec
        .get(start..)?
        .find('@')
        .map_or(spec.len(), |n| n + start);
    let name = &spec[..end];
    let parts: Vec<_> = name.trim_start_matches('@').split('/').collect();
    if parts.len() != start + 1
        || !parts.iter().all(|s| {
            !s.is_empty()
                && *s != "."
                && *s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    {
        return None;
    }
    Some(name.to_owned())
}
fn add_node(dir: &Path, pkg: &str, out: &mut Vec<PathBuf>) {
    let p = dir.join("node_modules").join(pkg).join("package.json");
    if p.is_file() {
        out.push(p)
    }
}
pub fn hints(o: &Options) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(name) = Path::new(&o.cmd[0]).file_stem().and_then(|s| s.to_str()) else {
        return out;
    };
    let Some(pkg) = o.cmd[1..]
        .iter()
        .find(|s| !s.starts_with('-'))
        .and_then(|s| package(s))
    else {
        return out;
    };
    match name.to_ascii_lowercase().as_str() {
        "uvx" if !pkg.contains('/') => {
            let pkg = pkg.to_ascii_lowercase().replace(['_', '.'], "-");
            if let Some(cache) = env::var_os("UV_CACHE_DIR").map(PathBuf::from).or_else(|| {
                default_cache().map(|p| {
                    if cfg!(windows) {
                        p.join("uv/cache")
                    } else {
                        p.join("uv")
                    }
                })
            }) {
                for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
                    if entry.file_name().to_string_lossy().starts_with("wheels-v") {
                        let d = entry.path().join("pypi").join(&pkg);
                        if d.is_dir() {
                            out.push(d.clone());
                            for wheel in fs::read_dir(d).into_iter().flatten().flatten() {
                                if wheel
                                    .path()
                                    .extension()
                                    .is_none_or(|s| s != "lock" && s != "http" && s != "msgpack")
                                {
                                    out.push(wheel.path());
                                }
                            }
                        }
                    }
                }
            }
            if let Some(dir) = env::var_os("UV_TOOL_DIR")
                .map(PathBuf::from)
                .or_else(|| env::var_os("XDG_DATA_HOME").map(|s| PathBuf::from(s).join("uv/tools")))
                .or_else(|| {
                    env::var_os("HOME")
                        .or_else(|| env::var_os("USERPROFILE"))
                        .map(|s| PathBuf::from(s).join(".local/share/uv/tools"))
                })
            {
                out.push(dir.join(&pkg).join("uv-receipt.toml"));
            }
        }
        "npx" => {
            if let Ok(cwd) = env::current_dir() {
                for dir in cwd.ancestors() {
                    add_node(dir, &pkg, &mut out);
                }
            }
            if let Some(cache) = env::var_os("npm_config_cache")
                .map(PathBuf::from)
                .or_else(|| {
                    if cfg!(windows) {
                        default_cache().map(|p| p.join("npm-cache"))
                    } else {
                        env::var_os("HOME").map(|p| PathBuf::from(p).join(".npm"))
                    }
                })
            {
                for slot in fs::read_dir(cache.join("_npx"))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    add_node(&slot.path(), &pkg, &mut out);
                }
            }
        }
        _ => {}
    }
    out.sort();
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_specs() {
        assert_eq!(package("@scope/thing@4").as_deref(), Some("@scope/thing"));
        assert_eq!(package("foo-bar@latest").as_deref(), Some("foo-bar"));
        assert_eq!(package("../private"), None);
        assert_eq!(package("@../private"), None);
    }
}
