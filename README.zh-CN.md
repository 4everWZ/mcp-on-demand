# MCP On Demand

[English](README.md) · [下载 Windows 版](https://github.com/4everWZ/mcp-on-demand/releases/latest) · [更新记录](CHANGELOG.md)

给本地 **stdio MCP** 加一个按需启动入口。每个客户端保留一个轻量进程。首次发现工具时会启动真实后端并缓存目录。之后命中缓存的发现请求可以直接返回，实际调用才会唤醒后端。默认空闲 30 秒回收后端。

适合 Blender 桥接等随时可以重启的服务。默认同一组只运行一个后端，其他客户端排队，各自保留独立的协议会话。启动器不监听网络端口。

## 在 CC Switch 里接入

从 [Releases](https://github.com/4everWZ/mcp-on-demand/releases/latest) 下载 Windows x86-64 压缩包和校验文件。核对 SHA-256 后解压到固定位置。可执行文件未做代码签名。也可以使用 Rust 1.89 或更高版本运行 `cargo build --release --locked`。

以原命令 `uvx mcp-for-blender` 为例，在解压目录打开 PowerShell。

```powershell
.\mcp-on-demand.exe entry --id blender --idle 8 --cache-lists -- uvx mcp-for-blender
```

1. 在 CC Switch 的 MCP 列表中编辑原有条目，选择 JSON 模式，填入生成的连接对象。保留原有环境变量和权限。已有复杂配置时，可以先导出 JSON，用下文的 `wrap` 命令处理副本。
2. 保持需要接入的客户端勾选，保存。桌面应用找不到 uvx 时，将示例里的 uvx 改为可执行文件绝对路径。旧会话可能要等重连后才加载新命令。
3. 连续查看两次工具列表，用 `mcp-on-demand catalogs` 查看缓存的服务版本、工具数量和缓存年龄。再调用一个只读工具，确认真实后端能启动。

Codex 需要为 Blender 打开专属界面时，可以按握手中的客户端名称补充默认值。其他客户端沿用各自的能力协商。

```powershell
.\mcp-on-demand.exe entry --id blender --idle 8 --cache-lists --client-env codex-mcp-client BLENDER_MCP_APPS=1 --client-env codex-mcp-client BLENDER_MCP_OPENAI_FORMS=1 -- uvx mcp-for-blender
```

直接使用 MCP 配置文件的客户端可参考 [完整 JSON 示例](README.md#try-it)。Windows 上使用 Node 服务时，优先给出 node.exe 和入口脚本的绝对路径。HTTP 和 SSE 服务保留原有地址。

## 更新 MCP

**升级后端不需要重新编译启动器。** 按原有方式升级软件包，等正在运行的请求结束、后端退出后再查看目录。固定版本的启动命令仍需自行调整版本号。客户端如果也缓存了旧目录，或升级改变了协商协议，需要重连。

启动器会读取握手中的版本，检查程序和常见脚本、附近的清单文件，并对常见的 uvx、npx 命令检查本机包缓存。小于等于 512 KiB 的文件还会比对内容。握手里有时只有 SDK 版本，包管理器的缓存结构也可能改变，建议为特殊启动方式加上版本标记文件。

```sh
mcp-on-demand entry --watch ./package-lock.json --ttl 900 -- node ./server.js
```

- `--watch 文件` 可重复使用。文件变化、工具列表变更通知、握手变化和缓存过期都会触发重新发现。启动器不会主动轮询软件仓库。原命令本身可能下载安装包。
- `--ttl 秒数` 默认为 3600，设为 0 可停用磁盘目录缓存。临时加上 `--refresh` 可以在下次启动时忽略旧缓存，刷新后去掉。
- `--cache-lists` 额外缓存无分页的资源列表、模板列表和提示词列表。默认只缓存握手和完整工具列表。工具调用结果和资源正文不会写入缓存。
- `--idle 秒数` 最低为 1。心跳和命中缓存的目录请求不延长计时。还有工具调用或服务端反向请求等待回复时不会因空闲回收。正常关闭会先断开标准输入，3 秒后仍不退出时尝试结束直接子进程。独立脱离启动器的后台进程不在其管理范围内。
- `--id 名称` 指定同一台机器同一缓存根目录下的互斥组。默认按实际命令和参数分组。其他客户端等待当前请求完成后再接手，过长的调用可能超过等待方的超时限制。需要并行时可选用 `--parallel`。后端中断后不会自动重放动作。

## 检查与去重

```sh
mcp-on-demand audit settings.json config.toml
mcp-on-demand wrap settings.json prepared.json blender --idle 8 --cache-lists
mcp-on-demand dedupe settings.json clean.json
```

- `audit` 逐份检查配置。同一服务分别出现在三个客户端中属于正常情况。支持 `mcpServers`、`mcp_servers` 和 `servers` 三种映射。TOML 只读。
- `wrap` 将指定服务改为按需启动，继承其权限和环境变量，并按声明的环境变量划分缓存。随后自动合并副本中等价的 stdio 条目。只想清理重复项可使用 `dedupe`。
- 两个命令都要求输出到新 JSON 文件。输入应为键名唯一的标准 JSON。启动器不会直接修改 CC Switch 数据库。相同命令已有按需入口时优先保留该入口。工作目录、参数、环境或工具权限不同的条目各自保留。停用的条目保持原样。导回前检查是否有其他规则引用被合并的别名。

## 使用边界

缓存按服务、工作目录、客户端名称和版本、协议、能力与配置隔离。切换工作区或客户端后可能需要重新发现。凭据会改变目录时，使用可重复的 `--vary-env 变量名` 或不同的 `MCP_ON_DEMAND_HOME`。环境值参与摘要，避免把密钥直接写成命令行参数。工具描述、资源名称和导出配置可能包含私密信息，请将缓存与副本留在本机。

需要持续登录、长期订阅、常驻浏览器、后台任务或进程内上下文的 REPL 建议继续直连。休眠期间收不到服务端主动推送。回退时在 CC Switch 中恢复原命令和参数，等待客户端重连。

构建和本地进程测试命令见 [开发说明](README.md#development)。本次已验证 Windows x86-64，其他平台尚未实测。
