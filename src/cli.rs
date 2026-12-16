use std::{env, io, path::PathBuf, time::Duration};

pub const HELP: &str = "\
mcp-on-demand serve [OPTIONS] -- PROGRAM [ARGS...]
  --id NAME        Stable worker group across clients and working directories
  --idle SECONDS   Close an idle child after this many seconds (default 30)
  --ttl SECONDS    Recheck catalogs after this interval (default 3600, 0 disables cache)
  --watch PATH     Invalidate when a file changes (repeatable)
  --vary-env NAME  Separate cache by the value of this environment variable (repeatable)
  --client-env CLIENT KEY=VALUE  Non-secret default for a specific client (repeatable)
  --cache-lists    Also persist unpaginated resource, template and prompt lists
  --parallel       Allow different clients to use simultaneous workers
  --refresh        Ignore the disk catalog on this launch

mcp-on-demand entry [OPTIONS] -- PROGRAM [ARGS...]    Emit CC Switch JSON
mcp-on-demand wrap INPUT.json OUTPUT.json NAME [OPTIONS]   Wrap one entry and dedupe
mcp-on-demand catalogs                                Show cached server versions
mcp-on-demand audit FILE...                         Check JSON or Codex TOML
mcp-on-demand dedupe INPUT.json OUTPUT.json         Save a cleaned copy (new file)
mcp-on-demand version                               Print the launcher version

Use MCP_ON_DEMAND_HOME to override per-user cache storage. See README for session limits.";

pub fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
#[derive(Debug)]
pub struct Options {
    pub defaults: Vec<(String, String, String)>,
    pub id: Option<String>,
    pub idle: Duration,
    pub ttl: u64,
    pub watch: Vec<PathBuf>,
    pub vary: Vec<String>,
    pub lists: bool,
    pub refresh: bool,
    pub parallel: bool,
    pub cmd: Vec<String>,
}
pub fn parse(args: &[String]) -> io::Result<Options> {
    let mut o = Options {
        defaults: vec![],
        id: None,
        idle: Duration::from_secs(30),
        ttl: 3600,
        watch: vec![],
        vary: vec![],
        lists: false,
        refresh: false,
        parallel: false,
        cmd: vec![],
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .filter(|s| !s.is_empty() && s.as_str() != "--")
                .ok_or_else(|| invalid("option needs a value"))
        };
        let seconds = |v: &str| {
            v.parse::<u64>()
                .map_err(|_| invalid("expected integer seconds"))
        };
        match flag.as_str() {
            "--" => {
                o.cmd = it.cloned().collect();
                break;
            }
            "--id" => o.id = Some(value()?.clone()),
            "--idle" => o.idle = Duration::from_secs(seconds(value()?)?),
            "--ttl" => o.ttl = seconds(value()?)?,
            "--watch" => o.watch.push(value()?.into()),
            "--client-env" => {
                let name = value()?.clone();
                let (k, v) = value()?
                    .split_once('=')
                    .ok_or_else(|| invalid("expected KEY=VALUE"))?;
                if k.is_empty() {
                    return Err(invalid("missing variable name"));
                }
                o.defaults.push((name, k.to_owned(), v.to_owned()));
            }
            "--vary-env" => {
                let name = value()?;
                if name.contains('=') {
                    return Err(invalid("invalid variable name"));
                }
                o.vary.push(name.clone());
            }
            "--cache-lists" => o.lists = true,
            "--parallel" => o.parallel = true,
            "--refresh" => o.refresh = true,
            _ => return Err(invalid("unknown flag. Put -- before PROGRAM")),
        }
    }
    if o.cmd.first().is_none_or(String::is_empty) {
        return Err(invalid("missing -- PROGRAM"));
    }
    if o.idle.is_zero() {
        return Err(invalid(
            "--idle must be positive. Use a direct connection for persistent sessions",
        ));
    }
    Ok(o)
}
pub fn home() -> io::Result<PathBuf> {
    if let Some(p) = env::var_os("MCP_ON_DEMAND_HOME").filter(|v| !v.is_empty()) {
        return Ok(p.into());
    }
    let dir = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
    };
    Ok(dir
        .ok_or_else(|| invalid("set MCP_ON_DEMAND_HOME"))?
        .join("mcp-on-demand"))
}
