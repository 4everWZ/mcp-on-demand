# MCP On Demand

[简体中文](README.zh-CN.md) · [Windows build](https://github.com/4everWZ/mcp-on-demand/releases/latest) · [Changelog](CHANGELOG.md)

A small Rust launcher for **local stdio MCP servers**. Use one command in CC Switch, Codex, Claude Code or another stdio host. After the first discovery, clients can list tools without starting the full server. Real requests wake it. A quiet worker exits after 30 seconds by default.

Use it for restartable servers where the expensive state lives elsewhere, such as a Blender bridge. Each client still owns a lightweight stdio process. The launcher opens no TCP listener. It serializes access to the same backend across clients without passing one client's session to another.

## Try it

Download and extract the Windows x86-64 ZIP from [Releases](https://github.com/4everWZ/mcp-on-demand/releases). Check the ZIP against the accompanying SHA-256 file. The binary is unsigned. Keep it in a stable location. Alternatively, build with Rust 1.89 or newer using `cargo build --release --locked`.

If your current command is `uvx mcp-for-blender`, run this from the extracted directory in PowerShell.

```powershell
.\mcp-on-demand.exe entry --id blender --idle 8 --cache-lists -- uvx mcp-for-blender
```

1. In CC Switch, open **MCP → Edit the existing server → JSON**. Copy the generated connection object. Keep any existing credentials, environment and access settings. For a server with custom settings, consider using `wrap` on a local configuration export instead.
2. Keep the desired client checkboxes selected. Save and let each client reload. An existing session may keep the previous command until it reconnects.
3. List tools twice. The first discovery for each cache identity starts the real server. A warm list request should work with no worker. Invoke a safe tool to check the full path. Use `mcp-on-demand catalogs` to see reported server versions and cached tool counts.

For clients that accept an MCP server map, this is an example with both programs on PATH.

```json
{
  "mcpServers": {
    "blender": {
      "type": "stdio",
      "command": "mcp-on-demand",
      "args": ["serve", "--id", "blender", "--idle", "8", "--cache-lists", "--", "uvx", "mcp-for-blender"]
    }
  }
}
```

Use absolute executable paths if the desktop app has a different PATH. Keep each argument separate. The program after `--` is the actual backend command. For Windows Node servers, prefer `node.exe` and an absolute script path over a shell command string. HTTP and SSE entries go directly to their original endpoints.

## Updating a backend

There is no server-specific build step. Install upgrades through the backend's normal package manager. The launcher runs the configured command on wake and reads the negotiated MCP version and `serverInfo`. Some servers report the SDK version. The launcher also checks the executable, common script entry points, nearby manifests and explicit watch files. Small files up to 512 KiB are content-hashed. Larger files use path, size and modification time.

```sh
mcp-on-demand entry --watch ./package-lock.json --ttl 900 -- node ./server.js
```

- Hints for simple `uvx package` and `npx package` forms inspect local package caches. Their internal layouts may change. Use `--watch` on a known manifest, lockfile or version marker for unusual launchers. No registry polling or automatic package installation is added by the launcher. The configured backend command itself may download packages.
- Expiration, file changes and server notifications cause fresh discovery. The default catalog lifetime is one hour. Use `--refresh` for one launch to bypass old disk data, then remove the flag. Set `--ttl 0` to keep discovery off disk.
- An upgrade leaves in-flight tools alone. Let the worker retire, then list tools again or reconnect. If the protocol changes or the host caches its own tool list, reconnect the client. A pinned backend stays pinned until its command changes.

## Configuration maintenance

```sh
mcp-on-demand audit settings.json config.toml
mcp-on-demand wrap settings.json prepared.json blender --idle 8 --cache-lists
mcp-on-demand dedupe settings.json clean.json
```

`audit` checks each file independently. It reports equivalent enabled stdio entries by name. A shared service appearing once per application is expected. Supported maps are `mcpServers`, `mcp_servers` and `servers`. TOML is read-only. JSON inputs must be strict JSON with unique object keys.

`wrap` preserves the selected entry's settings, makes the launcher its command, partitions the cache by declared environment names and deduplicates the output. `dedupe` performs only the last step. Both require a **new output file**. Review the copy before importing. The utility never writes to CC Switch's database. A raw duplicate gives way to the wrapped command if the backend arguments and remaining settings agree. Disabled entries, different working directories, environment maps, permission lists and distinct wrapper policies are kept. Aliases can be referenced by other settings, so review removed names.

## Controls and boundaries

| Option | Behavior |
| --- | --- |
| `--id NAME` | Sets the exclusive worker group. Otherwise the resolved command and arguments identify the group. |
| `--idle N` | Reclaims the child after N idle seconds, minimum 1. Pings and cached reads do not extend the timer. |
| `--ttl N`, `--refresh`, `--watch FILE` | Set catalog lifetime, refresh on launch or track files. Repeat `--watch` as needed. |
| `--cache-lists` | Also cache unpaginated resource, resource-template and prompt lists. Use only when those lists are safe to persist. |
| `--vary-env NAME` | Include an environment value in the hashed cache identity. Repeat for account or workspace settings. |
| `--client-env CLIENT KEY=VALUE` | Supply a non-secret default for an exact MCP client name. Inherited values win. |
| `--parallel` | Allow multiple independent workers for this group when concurrency matters more than peak memory. |

The stdio transport uses one JSON-RPC object per line with the MCP initialize handshake. Cached discovery includes initialization and complete unfiltered tool lists. Paginated responses, actual tool results and resource bodies are never cached. A cold catalog, first use in another working directory or a different client capability profile can start a worker. By default a waiting client takes over after pending requests finish. Long tools may outlast a waiting host's timeout. A failure is reported without silently retrying an action. On shutdown the launcher closes stdin and allows three seconds for exit before stopping its direct child. Detached grandchildren are outside its control.

Avoid idle recycling for persistent REPLs, browser sessions, subscriptions, background jobs or servers that require process-local login or session continuity. Unsolicited notifications cannot arrive from a sleeping server. For those servers, keep the original command. Restore it in CC Switch to roll back.

**Privacy.** Metadata may contain private names, descriptions, schemas and instructions. Keep the cache and exported configuration files private. The cache uses `MCP_ON_DEMAND_HOME`, or a per-user directory under LocalAppData on Windows and XDG cache on Unix. Cache identity includes command arguments, working directory, client info, protocol, capabilities, options and explicit varying environment values. For credential-dependent catalogs, use `--vary-env` or separate cache roots. Do not put secrets in command-line flags.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
python tests/integration.py target/release/mcp-on-demand.exe
python scripts/package.py
```

Use Python 3.10+ for the test harness and packaging. On Unix, omit the executable suffix. The integration tests use a local synthetic stdio server and isolated temporary directories. The release build was tested on Windows x86-64. Other platforms have not been verified.

See the [MCP lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle), [tools protocol](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) and [CC Switch](https://github.com/farion1231/cc-switch) for the underlying interfaces.
