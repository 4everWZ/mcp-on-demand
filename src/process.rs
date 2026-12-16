use crate::{cli::Options, storage};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};
pub enum Event {
    Input(String),
    End,
    Slot(io::Result<Option<File>>),
    Backend(u64, Option<String>),
}

pub struct Gate {
    path: PathBuf,
    parallel: bool,
}
impl Gate {
    pub fn new(o: &Options) -> io::Result<Self> {
        Ok(Self {
            path: storage::root()?.join(storage::group(o)),
            parallel: o.parallel,
        })
    }
    fn file(&self, extension: &str) -> io::Result<File> {
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension(extension))
    }
    pub fn request(&self, tx: Sender<Event>) {
        let gate = Self {
            path: self.path.clone(),
            parallel: self.parallel,
        };
        thread::spawn(move || {
            let _ = tx.send(Event::Slot(gate.acquire()));
        });
    }
    fn acquire(&self) -> io::Result<Option<File>> {
        if self.parallel {
            return Ok(None);
        }
        let file = self.file("lock")?;
        let demand = self.file("waiting")?;
        demand.lock_shared()?;
        file.lock()?;
        Ok(Some(file))
    }
    pub fn contended(&self) -> bool {
        !self.parallel && self.file("waiting").is_ok_and(|f| f.try_lock().is_err())
    }
}

pub struct Process {
    _lock: Option<File>,
    child: Child,
    input: Option<ChildStdin>,
    pub generation: u64,
}
impl Process {
    pub fn start(
        o: &Options,
        init: &Value,
        generation: u64,
        lock: Option<File>,
        tx: Sender<Event>,
    ) -> io::Result<Self> {
        let mut command = Command::new(&o.cmd[0]);
        command.args(&o.cmd[1..]);
        for (name, key, value) in &o.defaults {
            if init["params"]["clientInfo"]["name"] == name.as_str()
                && std::env::var_os(key).is_none()
            {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let source = BufReader::new(child.stdout.take().expect("piped worker stdout"));
        let input = child.stdin.take();
        thread::spawn(move || {
            for line in source.lines().map_while(Result::ok) {
                if tx.send(Event::Backend(generation, Some(line))).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Backend(generation, None));
        });
        let mut p = Self {
            _lock: lock,
            child,
            input,
            generation,
        };
        p.send(init)?;
        Ok(p)
    }
    pub fn send(&mut self, msg: &Value) -> io::Result<()> {
        let pipe = self.input.as_mut().expect("piped worker stdin");
        writeln!(pipe, "{msg}")?;
        pipe.flush()
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        drop(self.input.take());
        let start = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && start.elapsed() < Duration::from_secs(3)
        {
            thread::sleep(Duration::from_millis(25));
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            // Only the exact child we own. Never scan by executable name.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
