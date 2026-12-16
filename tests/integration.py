"""Run with python tests/integration.py [path/to/mcp-on-demand]. No external MCP or network."""
import json
import os
from pathlib import Path
import queue
import subprocess as sp
import sys
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
BIN = (Path(sys.argv.pop(1)) if len(sys.argv)>1 else
       ROOT/"target"/"debug"/("mcp-on-demand.exe" if os.name=="nt" else "mcp-on-demand")).resolve(strict=True)
FAKE = Path(__file__).with_name("server.py").resolve()
CMD = [sys.executable, "-I", "-B", str(FAKE)]

class Client:
    def __init__(self, base, *options, env=None):
        self.p=sp.Popen([BIN,"serve","--idle","1",*options,"--",*CMD],cwd=base,stdin=sp.PIPE,
            stdout=sp.PIPE,text=True,encoding="utf8",
            env=dict(os.environ,MCP_ON_DEMAND_HOME=str(base/"cache")) | (env or {}))
        self.output=queue.Queue()
        def pump():
            for line in self.p.stdout:
                self.output.put(json.loads(line))
            self.output.put(None)
        self.reader=threading.Thread(target=pump,daemon=True)
        self.reader.start()
    def send(self,method=None,rid=None,**kw):
        if method is not None:kw["method"]=method
        if rid is not None:kw["id"]=rid
        print(json.dumps(dict(jsonrpc="2.0", **kw)),file=self.p.stdin,flush=True)
    def recv(self,expected=None):
        result=self.output.get(timeout=10)
        if result is None or result.get("id") != expected:raise AssertionError((expected,result))
        return result
    def call(self,method,rid=8,**params):
        self.send(method,rid,params=params)
        return self.recv(rid)["result"]
    def init(self,name="client"):
        hello=self.call("initialize",0,protocolVersion="2025-11-25",
                        clientInfo=dict(name=name,version="1"),capabilities={})
        self.send("notifications/initialized")
        return hello["serverInfo"]["version"]
    def tools(self):
        return self.call("tools/list","catalog")["tools"][0]["name"]
    def close(self):
        if self.p.stdin.closed:return
        self.p.stdin.close()
        try:
            code = self.p.wait(timeout=8)
            if code:raise AssertionError(f"launcher exited with {code}")
        finally:
            if self.p.poll() is None:self.p.kill()
            self.reader.join(timeout=2)
            self.p.stdout.close()

class Launch(unittest.TestCase):
    def setUp(self):
        scratch=ROOT/"tmp"
        scratch.mkdir(exist_ok=True)
        temp=tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(temp.cleanup)
        self.base=Path(temp.name)
        self.version=self.base/"version"
        self.version.write_text("1")
    def client(self,*options,env=None):
        c=Client(self.base,*options,env=env)
        self.addCleanup(c.close)
        return c
    def events(self):
        f=self.base/"events"
        return f.read_text(encoding="utf8").splitlines() if f.exists() else []
    def wait_for(self,tag,n=1):
        until=time.monotonic()+5
        while time.monotonic()<until:
            if self.events().count(tag)>=n:return
            time.sleep(.025)
        self.fail(f"missing {tag}: {self.events()}")

    def test_cached_discovery_and_idle(self):
        a=self.client("--cache-lists")
        self.assertEqual(a.init(),"1")
        self.assertEqual(a.tools(),"tool1")
        a.call("resources/list")
        for _ in range(6):
            time.sleep(.2)
            a.call("ping")
            self.assertEqual(a.tools(),"tool1")
        self.wait_for("end")
        self.assertEqual(self.events().count("tools/list"),1)
        b=self.client("--cache-lists")
        b.init()
        self.assertEqual(b.tools(),"tool1")
        self.assertEqual(b.call("resources/list"),{"resources":[]})
        self.assertEqual(self.events().count("start"),1)
        out=b.call("tools/call",name="slow",arguments={"secret":"sample-private-data"})
        self.assertEqual(out["content"][0]["text"],"ok")
        self.assertEqual(self.events().count("start"),2)
        self.assertEqual(self.events().count("action slow"),1)
        for f in (self.base/"cache").rglob("*.json"):
            self.assertNotIn("sample-private-data",f.read_text())
    def test_watch_upgrade_without_rebuild(self):
        first=self.client("--watch","version")
        first.init()
        self.assertEqual(first.tools(),"tool1")
        first.close()
        self.version.write_text("2")
        b=self.client("--watch","version")
        self.assertEqual(b.init(),"2")
        self.assertEqual(b.tools(),"tool2")
        self.wait_for("end",2)
        self.version.write_text("3")
        b.send("tools/list",17)
        self.assertEqual(b.recv()["method"],"notifications/tools/list_changed")
        self.assertEqual(b.recv(17)["result"]["tools"][0]["name"],"tool3")
    def test_version_change_on_wake_invalidates_tools(self):
        a=self.client()
        a.init()
        a.tools()
        self.wait_for("end")
        self.version.write_text("2")
        a.send("tools/call",2,params={"name":"run"})
        self.assertEqual(a.recv()["method"],"notifications/tools/list_changed")
        self.assertIn("result",a.recv(2))
        a.close()
        b=self.client()
        self.assertEqual(b.init(),"2")
        self.assertEqual(b.tools(),"tool2")
    def test_duplex_and_list_changed(self):
        a=self.client()
        a.init()
        a.tools()
        a.send("tools/call",5,params={"name":"ask"})
        self.assertEqual(a.recv("request")["method"],"roots/list")
        time.sleep(1.2)
        a.send(rid="request",result={"roots":[]})
        self.assertIn("result",a.recv(5))
        a.send("tools/call",6,params={"name":"change"})
        self.assertEqual(a.recv()["method"],"notifications/tools/list_changed")
        self.assertIn("result",a.recv(6))
        self.assertEqual(a.tools(),"toolchanged")
    def test_crash_never_replays(self):
        a=self.client()
        a.init()
        a.send("tools/call","x",params={"name":"crash"})
        self.assertIn("error",a.recv("x"))
        self.assertIn("content",a.call("tools/call",name="run"))
        self.assertEqual(self.events().count("action crash"),1)
    def test_gate_queues_and_cancels(self):
        a=self.client()
        a.init()
        a.tools()
        b,c=self.client(),self.client()
        b.init()
        c.init()
        a.send("tools/call",2,params={"name":"slow"})
        self.wait_for("action slow")
        b.send("tools/call",3,params={"name":"run"})
        c.send("tools/call",4,params={"name":"discard"})
        c.send("notifications/cancelled",params={"requestId":4})
        c.call("ping")
        self.assertIn("result",a.recv(2))
        self.assertIn("result",b.recv(3))
        b.close()
        c.call("ping")
        ev=self.events()
        self.assertEqual([v for v in ev if v in ("start","end")],["start","end","start","end"])
        self.assertNotIn("action discard",ev)
    def test_ttl_manual_refresh_and_partitions(self):
        args=["--vary-env","DEMO_SCOPE","--client-env","special","MODE=custom"]
        for flags,name,scope in [([],"special","one"),([],"regular","one"),([],"regular","two"),
                                  (["--refresh"],"regular","two"),(["--ttl","0"],"regular","two")]:
            a=self.client(*args,*flags,env={"DEMO_SCOPE":scope})
            a.init(name)
            a.tools()
            if name=="special":
                self.assertEqual(a.call("tools/call",name="mode")["content"][0]["text"],"custom")
            a.close()
        self.assertEqual(self.events().count("start"),5)
    def test_partial_catalog_and_corrupt_disk(self):
        (self.base/"paged").touch()
        a=self.client()
        a.init()
        self.assertEqual(a.call("tools/list")["nextCursor"],"2")
        a.close()
        b=self.client()
        b.init()
        b.tools()
        b.close()
        for path in (self.base/"cache").rglob("*.json"): path.write_text("{")
        c=self.client()
        c.init()
        self.assertEqual(self.events().count("start"),3)
    def test_sibling_invalidation_and_expiry(self):
        a=self.client()
        a.init()
        a.tools()
        b=self.client()
        b.init()
        self.assertEqual(b.tools(),"tool1")
        a.send("tools/call",7,params={"name":"change"})
        self.assertEqual(a.recv()["method"],"notifications/tools/list_changed")
        a.recv(7)
        self.assertEqual(a.tools(),"toolchanged")
        self.assertEqual(b.tools(),"toolchanged")
        self.assertEqual(self.events().count("start"),1)
        a.close()
        b.close()
        self.version.write_text("7")
        time.sleep(1.1)
        c=self.client("--ttl","1")
        self.assertEqual(c.init(),"7")
        self.assertEqual(c.tools(),"tool7")
        c.close()
        env=dict(os.environ,MCP_ON_DEMAND_HOME=str(self.base/"cache"))
        self.assertIn('"fixture" "7"',sp.check_output([BIN,"catalogs"],text=True,env=env))
    def test_wrap_keeps_permissions_and_separates_environment(self):
        src=self.base/"original.json"
        dst=self.base/"copy.json"
        server={"command":CMD[0],"args":CMD[1:],"env":{"TEAM":"test-scope"},
                "enabled_tools":["echo"],"env_vars":["EXAMPLE_MODE"]}
        src.write_text(json.dumps({"mcpServers":{"main":server,"main-2":server,"extra":dict(server,env={})}}))
        sp.run([BIN,"wrap",src,dst,"main","--idle","3"],check=True)
        out=json.loads(dst.read_text())["mcpServers"]
        self.assertEqual(set(out),{"main","extra"})
        self.assertEqual(out["main"]["enabled_tools"],["echo"])
        self.assertEqual(out["main"]["env"],server["env"])
        self.assertIn("TEAM",out["main"]["args"])
        self.assertIn("EXAMPLE_MODE",out["main"]["args"])
        self.assertNotIn("test-scope",out["main"]["args"])
    def test_config_roundtrip(self):
        cfg=json.loads(sp.check_output([BIN,"entry","--id","editor","--",*CMD],text=True))
        source=self.base/"input.json"
        dest=self.base/"export.json"
        servers={"editor":cfg,"editor-2":{"command":CMD[0],"args":CMD[1:]},
                 "different":dict(cfg,env={"DEMO_SCOPE":"two"})}
        source.write_text(json.dumps(dict(mcpServers=servers)))
        sp.run([BIN,"dedupe",source,dest],check=True)
        self.assertEqual(set(json.loads(dest.read_text())["mcpServers"]),{"editor","different"})
        self.assertNotEqual(sp.run([BIN,"dedupe",source,dest],stderr=sp.PIPE).returncode,0)
        self.assertIn("editor-2",source.read_text())
        t=self.base/"config.toml"
        t.write_text('[mcp_servers.one]\ncommand="example"\n[mcp_servers.two]\ncommand="example"\n')
        self.assertIn("1 redundant",sp.check_output([BIN,"audit",t],text=True))

if __name__=="__main__":
    unittest.main(verbosity=2)
