use crate::{
    catalog::{self, Catalog},
    cli::Options,
    process::{Event, Gate, Process},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

fn emit(v: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{v}")?;
    out.flush()
}
fn fail(id: &Value, reason: &str) -> io::Result<()> {
    emit(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":reason}}))
}
fn result(id: &Value, value: &Value) -> io::Result<()> {
    emit(&json!({"jsonrpc":"2.0","id":id,"result":value}))
}

struct Session {
    tx: Sender<Event>,
    options: Options,
    gate: Gate,
    worker: Option<Process>,
    catalog: Option<Catalog>,
    generation: u64,
    init: Value,
    notice: Option<Value>,
    announced: bool,
    starting: bool,
    ready: bool,
    queue: Vec<Value>,
    pending: Vec<(Value, Option<String>)>,
    outbound: Vec<Value>,
    last: Instant,
}
impl Session {
    fn idle(&self) -> bool {
        self.ready && self.pending.is_empty() && self.outbound.is_empty() && self.queue.is_empty()
    }
    fn stop(&mut self) {
        self.worker = None;
        self.ready = false;
        self.outbound.clear();
    }
    fn disconnected(&mut self, reason: &str) -> io::Result<()> {
        // Never replay an action after a broken pipe: the backend may have already applied it.
        self.stop();
        for (id, _) in self.pending.drain(..) {
            fail(&id, reason)?;
        }
        for req in self.queue.drain(..) {
            if let Some(id) = req.get("id") {
                fail(id, reason)?;
            }
        }
        if !self.announced {
            self.init = Value::Null;
            self.catalog = None;
        }
        Ok(())
    }
    fn send(&mut self, msg: &Value) -> io::Result<()> {
        self.last = Instant::now();
        self.worker.as_mut().expect("running").send(msg)
    }
    fn forward(&mut self, msg: &Value) -> io::Result<()> {
        if let Some(id) = msg.get("id") {
            if msg.get("method").is_some() {
                self.pending
                    .push((id.clone(), catalog::cacheable(msg, &self.options)));
            } else {
                self.outbound.retain(|x| x != id);
            }
        }
        self.send(msg)
    }
    fn client(&mut self, msg: Value) -> io::Result<()> {
        let method = msg["method"].as_str().unwrap_or("");
        let id = &msg["id"];
        match method {
            "initialize" => {
                if !self.init.is_null() {
                    return fail(id, "Duplicate initialize");
                }
                self.init = msg.clone();
                let catalog = Catalog::load(&self.options, &msg)?;
                if let Some(hello) = catalog.hello() {
                    result(id, hello)?;
                    self.announced = true;
                }
                self.catalog = Some(catalog);
                if self.announced {
                    return Ok(());
                }
            }
            "notifications/initialized" => {
                self.notice = Some(msg.clone());
                return if self.ready { self.send(&msg) } else { Ok(()) };
            }
            "notifications/cancelled" => {
                let cancelled = &msg["params"]["requestId"];
                self.queue.retain(|req| &req["id"] != cancelled);
                self.pending.retain(|(i, _)| i != cancelled);
                return if self.ready { self.send(&msg) } else { Ok(()) };
            }
            "ping" if msg.get("id").is_some() => return result(id, &json!({})),
            _ if self.init.is_null() => {
                return if msg.get("id").is_some() {
                    fail(id, "Initialize first")
                } else {
                    Ok(())
                };
            }
            // Replies to server-initiated requests must also pass during startup.
            "" => {
                return if self.worker.is_some() {
                    self.forward(&msg)
                } else {
                    Ok(())
                };
            }
            _ => {}
        }
        if (self.worker.is_none() || self.ready)
            && !self.starting
            && self.announced
            && let Some(key) = catalog::cacheable(&msg, &self.options)
            && let Some(hit) = self
                .catalog
                .as_mut()
                .and_then(|c| c.lookup(&key, &self.options))
        {
            return result(id, hit);
        }
        if self.ready {
            return self.forward(&msg);
        }
        if msg.get("id").is_none() && self.worker.is_none() && !self.starting {
            return Ok(());
        }
        self.queue.push(msg);
        if self.worker.is_none() && !self.starting {
            self.starting = true;
            self.gate.request(self.tx.clone());
        }
        Ok(())
    }

    fn slot(&mut self, lock: io::Result<Option<std::fs::File>>) -> io::Result<()> {
        self.starting = false;
        if self.queue.is_empty() {
            return Ok(());
        }
        // Another client may have populated the cache while we waited.
        if !self.announced && self.queue.len() == 1 && !self.options.refresh {
            let catalog = Catalog::load(&self.options, &self.init)?;
            if let Some(hello) = catalog.hello() {
                result(&self.init["id"], hello)?;
                self.announced = true;
                self.queue.clear();
                self.catalog = Some(catalog);
                return Ok(());
            }
        }
        self.generation += 1;
        self.worker = Some(Process::start(
            &self.options,
            &self.init,
            self.generation,
            lock?,
            self.tx.clone(),
        )?);
        Ok(())
    }

    fn initialized(&mut self, msg: &Value) -> io::Result<()> {
        if !msg["result"].is_object() {
            if !self.announced {
                emit(msg)?;
                self.queue.retain(|m| m["method"] != "initialize");
            }
            return self.disconnected("Backend initialization failed");
        }
        let hello = &msg["result"];
        let catalog = self.catalog.as_mut().unwrap();
        let incompatible = self.announced
            && catalog
                .hello()
                .is_some_and(|old| old["protocolVersion"] != hello["protocolVersion"]);
        let changed = catalog.handshake(hello, &self.options);
        if incompatible {
            return self
                .disconnected("Protocol changed. Reconnect this MCP client before calling tools.");
        }
        if !self.announced {
            emit(msg)?;
            self.announced = true;
        } else if changed && hello["capabilities"]["tools"]["listChanged"] == true {
            emit(&json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}))?;
        }
        self.ready = true;
        self.last = Instant::now();
        self.queue.retain(|m| m["method"] != "initialize");
        if let Some(notice) = self.notice.clone() {
            self.send(&notice)?;
        }
        while !self.queue.is_empty() {
            let call = self.queue.remove(0);
            self.forward(&call)?;
        }
        Ok(())
    }

    fn backend(&mut self, msg: Value) -> io::Result<()> {
        if let Some(method) = msg["method"].as_str() {
            if let Some(id) = msg.get("id") {
                self.outbound.push(id.clone());
            }
            if let Some(c) = self.catalog.as_mut() {
                c.notification(method);
            }
        } else if let Some(id) = msg.get("id") {
            if !self.ready && id == &self.init["id"] {
                return self.initialized(&msg);
            }
            if let Some(i) = self.pending.iter().position(|(key, _)| key == id) {
                let (_, kind) = self.pending.swap_remove(i);
                if let (Some(k), Some(res)) = (kind, msg.get("result")) {
                    self.catalog.as_mut().unwrap().remember(&k, res);
                }
                self.last = Instant::now();
            }
        }
        emit(&msg)
    }
}
pub fn run(o: Options) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let reader = tx.clone();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if reader.send(Event::Input(line)).is_err() {
                return;
            }
        }
        let _ = reader.send(Event::End);
    });
    let mut s = Session {
        tx,
        gate: Gate::new(&o)?,
        options: o,
        worker: None,
        catalog: None,
        generation: 0,
        init: Value::Null,
        notice: None,
        announced: false,
        starting: false,
        ready: false,
        queue: vec![],
        pending: vec![],
        outbound: vec![],
        last: Instant::now(),
    };
    loop {
        let event = if s.idle() {
            let left = s.options.idle.saturating_sub(s.last.elapsed());
            if left.is_zero() || s.gate.contended() {
                s.stop();
                continue;
            }
            match rx.recv_timeout(left.min(Duration::from_millis(250))) {
                Ok(e) => e,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        } else {
            match rx.recv() {
                Ok(e) => e,
                Err(_) => break,
            }
        };
        let status = match event {
            Event::End => break,
            Event::Input(line) => match serde_json::from_str::<Value>(&line) {
                Ok(msg) if msg.is_object() => s.client(msg),
                _ => fail(&Value::Null, "Expected a JSON-RPC object"),
            },
            Event::Slot(lock) => s.slot(lock),
            Event::Backend(g, line) => {
                if s.worker.as_ref().is_none_or(|w| w.generation != g) {
                    continue;
                }
                match line {
                    None => Err(io::Error::other("Backend exited")),
                    Some(line) => match serde_json::from_str(&line) {
                        Ok(msg) => s.backend(msg),
                        Err(_) => Err(io::Error::other("Backend returned malformed JSON")),
                    },
                }
            }
        };
        if let Err(e) = status {
            eprintln!("mcp-on-demand: {e}");
            s.disconnected(
                "MCP backend unavailable. Check its logs and action state before retrying.",
            )?;
        }
    }
    Ok(())
}
