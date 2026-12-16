"""Deterministic line-oriented MCP fixture. All state lives in the test's temporary directory."""
import json
import os
from pathlib import Path
import sys
import time

def event(tag):
    with open("events", "a", encoding="utf8") as f:
        print(tag, file=f)

def send(**data):
    print(json.dumps(dict(jsonrpc="2.0", **data)), flush=True)

def reply(rid, **values):
    send(id=rid, result=values)

event("start")
version = Path("version").read_text()
ready = False
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    rid = msg.get("id")
    event(method or "answer")
    if method == "initialize":
        reply(rid, protocolVersion=msg["params"]["protocolVersion"],
              serverInfo=dict(name="fixture", version=version),
              capabilities={"tools":{"listChanged":True}})
    elif method == "notifications/initialized":
        ready = True
    elif not ready:
        raise AssertionError("request before MCP initialization")
    elif method == "tools/list":
        params=msg.get("params",{})
        extra={"nextCursor":"2"} if Path("paged").exists() and not params.get("cursor") else {}
        reply(rid, tools=[dict(name="tool"+version, inputSchema=dict(type="object"))], **extra)
    elif method == "resources/list":
        reply(rid, resources=[])
    elif method == "tools/call":
        action=msg["params"]["name"]
        event("action "+action)
        if action == "crash":
            sys.exit(3)
        if action == "slow":
            time.sleep(1.45)
        if action == "ask":
            send(id="request",method="roots/list",params={})
            assert json.loads(sys.stdin.readline())["id"]=="request"
        if action == "change":
            version = "changed"
            send(method="notifications/tools/list_changed")
        reply(rid,content=[dict(type="text",text=os.getenv("MODE","ok"))])
    else:
        send(id=rid,error={"code":-32601,"message":"Unknown method"})
event("end")
