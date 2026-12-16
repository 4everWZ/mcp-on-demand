use crate::{
    cli::{self, invalid},
    storage::{hash, normalized, private_file},
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::Path,
};

pub fn entry(args: &[String]) -> io::Result<()> {
    cli::parse(args)?;
    let mut argv = vec!["serve".to_owned()];
    argv.extend_from_slice(args);
    let v = json!({"type":"stdio","command":env::current_exe()?,"args":argv});
    println!("{}", serde_json::to_string_pretty(&v)?);
    Ok(())
}
fn read(path: &Path) -> io::Result<Value> {
    let text = fs::read_to_string(path)?;
    let raw = text.trim_start_matches('\u{feff}');
    if path.extension().is_some_and(|x| x == "toml") {
        toml::from_str(raw).map_err(|_| invalid("Invalid TOML"))
    } else {
        serde_json::from_str(raw).map_err(|_| invalid("Invalid JSON"))
    }
}
fn section(v: &Value) -> io::Result<&'static str> {
    let mut matches = ["mcpServers", "mcp_servers", "servers"]
        .into_iter()
        .filter(|k| v[*k].is_object());
    let key = matches
        .next()
        .ok_or_else(|| invalid("Expected an MCP server map"))?;
    if matches.next().is_some() {
        return Err(invalid("Ambiguous server map"));
    }
    Ok(key)
}
struct Identity {
    key: String,
    wrapper: Option<String>,
    enabled: bool,
}
fn identity(v: &Value) -> Option<Identity> {
    let mut obj = v.as_object()?.clone();
    if let Some(t) = obj.remove("type")
        && t != "stdio"
    {
        return None;
    }
    if obj.contains_key("url") {
        return None;
    }
    let command = obj.remove("command")?.as_str()?.to_owned();
    let args: Vec<String> = serde_json::from_value(obj.remove("args").unwrap_or(json!([]))).ok()?;
    let is_wrapper = Path::new(&command)
        .file_stem()?
        .to_str()?
        .eq_ignore_ascii_case("mcp-on-demand");
    let (mut cmd, wrapper) = if is_wrapper {
        if args.first()?.as_str() != "serve" {
            return None;
        }
        let options = cli::parse(&args[1..]).ok()?;
        let n = args.len() - options.cmd.len();
        (
            options.cmd,
            Some(hash(&json!([normalized(&command), args[..n]]))),
        )
    } else {
        let mut cmd = vec![command];
        cmd.extend(args);
        (cmd, None)
    };
    let enabled = obj.get("enabled").is_none_or(|b| b == true)
        && obj.get("disabled").is_none_or(|b| b == false);
    if obj.get("env") == Some(&json!({})) {
        obj.remove("env");
    }
    cmd[0] = normalized(&cmd[0]);
    // All residual fields, including cwd, environment and tool permissions, are significant.
    Some(Identity {
        key: hash(&json!([cmd, obj])),
        wrapper,
        enabled,
    })
}
pub fn clean(servers: &mut Map<String, Value>) -> Vec<(String, String)> {
    let mut groups: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    for (k, v) in servers.iter() {
        if let Some(i) = identity(v)
            && i.enabled
        {
            groups
                .entry(i.key)
                .or_default()
                .push((k.clone(), i.wrapper))
        }
    }
    let mut plan = vec![];
    for mut items in groups.into_values() {
        // Prefer the wrapped spelling so a raw duplicate cannot bypass the gate.
        items.sort_by_key(|(k, w)| (w.is_none(), k.len(), k.clone()));
        let (first, policy) = &items[0];
        for (key, other) in items.iter().skip(1) {
            if other.is_some() && other != policy {
                continue;
            }
            servers.remove(key);
            plan.push((key.clone(), first.clone()));
        }
    }
    plan
}
pub fn audit(args: &[String]) -> io::Result<()> {
    if args.is_empty() {
        return Err(invalid("audit needs a configuration path"));
    }
    for (index, name) in args.iter().enumerate() {
        let mut v = read(Path::new(name))?;
        let k = section(&v)?;
        let plan = clean(v[k].as_object_mut().unwrap());
        println!(
            "Input {}: {} redundant stdio entries",
            index + 1,
            plan.len()
        );
        for (drop, keep) in plan {
            println!("  {drop:?} -> {keep:?}");
        }
    }
    Ok(())
}
pub fn dedupe(args: &[String]) -> io::Result<()> {
    let [input, output] = args else {
        return Err(invalid("dedupe INPUT.json OUTPUT.json"));
    };
    export(input, output, None)
}
pub fn wrap(args: &[String]) -> io::Result<()> {
    let [input, output, name, flags @ ..] = args else {
        return Err(invalid("wrap INPUT.json OUTPUT.json NAME [OPTIONS]"));
    };
    export(input, output, Some((name, flags)))
}
fn export(input: &str, output: &str, target: Option<(&str, &[String])>) -> io::Result<()> {
    if ![input, output]
        .iter()
        .all(|s| s.to_lowercase().ends_with(".json"))
    {
        return Err(invalid("Use JSON for dedupe. TOML is read-only."));
    }
    let mut v = read(Path::new(input))?;
    let k = section(&v)?;
    let servers = v[k].as_object_mut().unwrap();
    if let Some((name, flags)) = target {
        let row = servers
            .get_mut(name)
            .ok_or_else(|| invalid("Unknown server name"))?;
        let original = identity(row)
            .ok_or_else(|| invalid("Expected a stdio command and string arguments"))?;
        if !original.enabled || original.wrapper.is_some() {
            return Err(invalid("Server is disabled or already wrapped"));
        }
        if flags.iter().any(|f| f == "--") {
            return Err(invalid("wrap reads the command from the selected entry"));
        }
        let mut options = flags.to_vec();
        if let Some(env) = row["env"].as_object() {
            for key in env.keys() {
                options.extend(["--vary-env".into(), key.clone()]);
            }
        }
        for item in row["env_vars"].as_array().into_iter().flatten() {
            if let Some(key) = item.as_str().or_else(|| item["name"].as_str()) {
                options.extend(["--vary-env".into(), key.to_string()]);
            }
        }
        options.extend(["--".into(), row["command"].as_str().unwrap().to_owned()]);
        for arg in row["args"].as_array().into_iter().flatten() {
            options.push(arg.as_str().unwrap().to_owned());
        }
        cli::parse(&options)?;
        options.insert(0, "serve".into());
        row["command"] = json!(env::current_exe()?);
        row["args"] = json!(options);
    }
    let changes = clean(servers);
    let mut file = private_file(Path::new(output))?;
    writeln!(file, "{}", serde_json::to_string_pretty(&v)?)?;
    println!(
        "Removed {} redundant entries in the new copy",
        changes.len()
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_server_keeps_wrapper_and_boundaries() {
        let mut v = json!({
            "service-2":{"command":"example-stdio","args":["one"]},
            "service":{"type":"stdio","command":"mcp-on-demand","args":["serve","--","example-stdio","one"],"env":{}},
            "separate":{"command":"example-stdio","args":["one"],"env":{"SCOPE":"different"}},
            "disabled":{"command":"example-stdio","args":["one"],"enabled":false},
            "tools":{"command":"example-stdio","args":["one"],"enabled_tools":["read"]},
            "other":{"command":"example-stdio","args":["two"]},
            "http":{"type":"http","url":"https://example.org/mcp"},
            "other-wrapper":{"command":"mcp-on-demand","args":["serve","--idle","11","--","example-stdio","one"]}
        });
        let map = v.as_object_mut().unwrap();
        assert_eq!(clean(map), vec![("service-2".into(), "service".into())]);
        assert!(clean(map).is_empty());
        assert_eq!(map.len(), 7);
    }
}
