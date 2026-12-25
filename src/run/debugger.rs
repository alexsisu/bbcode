//! Talks to debugpy over the Debug Adapter Protocol. Never blocks: requests are sent, and
//! answers come back through the UI's message queue to `handle`.
use super::runner::same_name;
use crate::{editor::buffer::pos, Msg};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::SyncSender,
    thread,
};

const VERSION: &str = "1.8.21";

/// Breakpoint lines (from 0) by file.
pub type Breakpoints = BTreeMap<PathBuf, BTreeSet<usize>>;

/// How a session begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Begin {
    /// Run until a breakpoint.
    Run,
    /// Stop on the first line.
    Step,
    /// Stop on this line of the script.
    To(usize),
}

#[derive(Clone, Copy, Debug)]
pub enum Resume { Continue, Into, Over, Out }

/// What the request with a given number was for.
enum Ask {
    Initialize,
    Launch,
    Stack,
    Scopes,
    /// Children of the variable with this path; empty for the locals themselves.
    Variables(String),
    Watch(String),
    Other,
}

pub struct Frame { pub id: i64, pub name: String, pub path: Option<PathBuf>, pub line: usize }

pub struct Var {
    pub path: String,
    pub name: String,
    pub value: String,
    pub depth: usize,
    /// Handle for fetching children; 0 if there are none.
    children: i64,
    pub open: bool,
}

impl Var {
    pub fn expandable(&self) -> bool { self.children > 0 }
}

/// What the IDE has to do in response to the debugger.
pub enum Effect {
    /// Start the program in our terminal.
    Spawn { seq: i64, args: Value },
    /// The program's own process.
    Process(i32),
    /// Stopped; the frames are known.
    Stopped,
    Watched(String, String),
    Message(String),
    Failed(String),
}

pub struct Debugger {
    id: u64,
    pub script: PathBuf,
    adapter: Child,
    stdin: ChildStdin,
    seq: i64,
    asks: HashMap<i64, (u64, Ask)>,
    /// Counts stops and resumes, to ignore answers about an earlier one.
    epoch: u64,
    breakpoints: Breakpoints,
    /// One-shot breakpoint for "run to cursor".
    temporary: Option<(PathBuf, usize)>,
    launch: Value,
    configured: bool,
    pub stopped: bool,
    reason: String,
    thread: i64,
    pub frames: Vec<Frame>,
    pub frame: usize,
    pub vars: Vec<Var>,
    /// Paths of variables the user opened, so they stay open from step to step.
    open: BTreeSet<String>,
}

// ---- the private copy of debugpy ----

pub fn debugpy_home() -> Option<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let data = data.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("bibi").join(format!("debugpy-{VERSION}")))
}

/// Folder that contains the `debugpy` package, if it has been installed.
pub fn debugpy_installed() -> Option<PathBuf> {
    debugpy_home().filter(|d| d.join("debugpy/adapter").is_dir())
}

/// Download debugpy with the first Python that has pip; reports `Msg::Debugpy`.
pub fn install_debugpy(pythons: Vec<PathBuf>, tx: SyncSender<Msg>) {
    thread::spawn(move || {
        let r = install(&pythons).map_err(|e| format!("{e:#}"));
        let _ = tx.send(Msg::Debugpy(r));
    });
}

fn install(pythons: &[PathBuf]) -> Result<PathBuf> {
    let home = debugpy_home().context("HOME is not set")?;
    let parent = home.parent().context("bad data folder")?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!("download-{}", std::process::id()));
    let mut why = String::from("no Python with pip was found");
    for py in pythons {
        let out = Command::new(py)
            .args(["-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-deps", "--target"])
            .arg(&tmp)
            .arg(format!("debugpy=={VERSION}"))
            .stdin(Stdio::null())
            .output();
        match out {
            Ok(o) if o.status.success() && tmp.join("debugpy/adapter").is_dir() => {
                // Renamed only when complete, so a broken download is never used.
                let moved = fs::rename(&tmp, &home);
                if moved.is_err() {
                    let _ = fs::remove_dir_all(&tmp);
                }
                if home.join("debugpy/adapter").is_dir() {
                    return Ok(home);
                }
                moved?;
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                if let Some(l) = err.lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with("WARNING")) {
                    why = l.trim().to_string();
                }
            }
            Err(e) => why = e.to_string(),
        }
        let _ = fs::remove_dir_all(&tmp);
    }
    bail!("{why}")
}

// ---- the session ----

fn read_message(r: &mut impl BufRead) -> Option<Value> {
    let mut len = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length:") {
            len = n.trim().parse::<usize>().ok();
        }
    }
    let mut buf = vec![0; len?];
    r.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

fn one_line(v: &Value) -> String {
    let s = v.as_str().unwrap_or("");
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

impl Debugger {
    pub fn start(
        id: u64, debugpy: &Path, python: &Path, script: &Path, begin: Begin, breakpoints: Breakpoints,
        tx: SyncSender<Msg>,
    ) -> Result<Self> {
        let mut adapter = Command::new(python)
            .arg(debugpy.join("debugpy/adapter"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("cannot start {}", python.display()))?;
        let stdin = adapter.stdin.take().context("no stdin")?;
        let mut out = BufReader::new(adapter.stdout.take().context("no stdout")?);
        thread::spawn(move || {
            while let Some(v) = read_message(&mut out) {
                if tx.send(Msg::Dap(id, v)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::DapClosed(id));
        });
        let launch = json!({
            "program": script, "python": [python], "cwd": script.parent(), "console": "integratedTerminal",
            "stopOnEntry": begin == Begin::Step, "justMyCode": true, "subProcess": false,
            "variablePresentation": {"special": "hide", "function": "hide", "class": "hide", "protected": "inline"},
        });
        let temporary = match begin {
            Begin::To(line) => Some((script.to_path_buf(), line)),
            _ => None,
        };
        let mut d = Debugger {
            id, script: script.into(), adapter, stdin, seq: 0, asks: HashMap::new(), epoch: 0, breakpoints,
            temporary, launch, configured: false, stopped: false, reason: String::new(), thread: 0,
            frames: vec![], frame: 0, vars: vec![], open: BTreeSet::new(),
        };
        d.ask("initialize", json!({
            "clientID": "bibi", "adapterID": "debugpy", "pathFormat": "path",
            "linesStartAt1": true, "columnsStartAt1": true,
            "supportsRunInTerminalRequest": true, "supportsVariableType": true,
        }), Ask::Initialize);
        Ok(d)
    }

    pub fn id(&self) -> u64 { self.id }

    fn write(&mut self, mut v: Value) {
        self.seq += 1;
        v["seq"] = json!(self.seq);
        let body = v.to_string();
        // A closed adapter is reported by the reader thread.
        let _ = write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).and_then(|_| self.stdin.flush());
    }

    fn ask(&mut self, command: &str, arguments: Value, ask: Ask) {
        self.write(json!({"type": "request", "command": command, "arguments": arguments}));
        self.asks.insert(self.seq, (self.epoch, ask));
    }

    pub fn spawned(&mut self, seq: i64, pid: Result<i32, String>) {
        let (ok, body, message) = match pid {
            Ok(p) => (true, json!({"processId": p}), String::new()),
            Err(e) => (false, json!({}), e),
        };
        self.write(json!({"type": "response", "request_seq": seq, "command": "runInTerminal",
            "success": ok, "body": body, "message": message}));
    }

    // ---- breakpoints ----

    pub fn set_breakpoints(&mut self, path: &Path, lines: BTreeSet<usize>) {
        self.breakpoints.insert(path.into(), lines);
        if self.configured {
            self.send_breakpoints(path);
        }
    }

    fn send_breakpoints(&mut self, path: &Path) {
        let mut lines = self.breakpoints.get(path).cloned().unwrap_or_default();
        if let Some((_, l)) = self.temporary.as_ref().filter(|(p, _)| p == path) {
            lines.insert(*l);
        }
        let list: Vec<_> = lines.iter().map(|l| json!({"line": l + 1})).collect();
        self.ask("setBreakpoints", json!({"source": {"path": path}, "breakpoints": list}), Ask::Other);
    }

    // ---- control ----

    pub fn resume(&mut self, how: Resume) {
        if !self.stopped {
            return;
        }
        self.stopped = false;
        self.epoch += 1;
        let command = match how {
            Resume::Continue => "continue",
            Resume::Into => "stepIn",
            Resume::Over => "next",
            Resume::Out => "stepOut",
        };
        self.ask(command, json!({"threadId": self.thread}), Ask::Other);
    }

    pub fn run_to(&mut self, path: &Path, line: usize) {
        self.temporary = Some((path.into(), line));
        self.send_breakpoints(path);
        self.resume(Resume::Continue);
    }

    pub fn pause(&mut self) {
        // debugpy pauses every thread, whichever one is named.
        self.ask("pause", json!({"threadId": self.thread.max(1)}), Ask::Other);
    }

    /// The program is off running: what was shown about the last stop is out of date.
    pub fn forget_stop(&mut self) {
        self.frames.clear();
        self.vars.clear();
        self.frame = 0;
    }

    // ---- inspecting ----

    pub fn select_frame(&mut self, i: usize) {
        if let Some(f) = self.frames.get(i) {
            let id = f.id;
            self.frame = i;
            self.epoch += 1; // answers for the previous frame no longer count
            self.ask("scopes", json!({"frameId": id}), Ask::Scopes);
        }
    }

    pub fn watch(&mut self, expr: &str) {
        if let Some(id) = self.frames.get(self.frame).filter(|_| self.stopped).map(|f| f.id) {
            self.ask("evaluate", json!({"expression": expr, "frameId": id, "context": "watch"}), Ask::Watch(expr.into()));
        }
    }

    pub fn toggle_var(&mut self, i: usize) {
        let Some(v) = self.vars.get_mut(i).filter(|v| v.children > 0) else { return };
        let (path, children) = (v.path.clone(), v.children);
        v.open = !v.open;
        if v.open {
            self.open.insert(path.clone());
            self.ask("variables", json!({"variablesReference": children}), Ask::Variables(path));
        } else {
            self.open.remove(&path);
            self.close_children(i);
        }
    }

    fn close_children(&mut self, i: usize) {
        let depth = self.vars[i].depth;
        let n = self.vars[i + 1..].iter().take_while(|v| v.depth > depth).count();
        self.vars.drain(i + 1..i + 1 + n);
    }

    fn add_vars(&mut self, parent: &str, list: &Value) {
        let (at, depth) = if parent.is_empty() {
            self.vars.clear();
            (0, 0)
        } else {
            let Some(i) = self.vars.iter().position(|v| v.path == parent && v.open) else { return };
            self.close_children(i);
            (i + 1, self.vars[i].depth + 1)
        };
        let new: Vec<Var> = list.as_array().into_iter().flatten().map(|v| {
            let name = one_line(&v["name"]);
            let path = format!("{parent}/{name}");
            let children = v["variablesReference"].as_i64().unwrap_or(0);
            Var { open: children > 0 && self.open.contains(&path), path, name, value: one_line(&v["value"]), depth, children }
        }).collect();
        let reopen: Vec<_> = new.iter().filter(|v| v.open).map(|v| (v.path.clone(), v.children)).collect();
        self.vars.splice(at..at, new);
        for (path, r) in reopen {
            self.ask("variables", json!({"variablesReference": r}), Ask::Variables(path));
        }
    }

    // ---- messages from debugpy ----

    pub fn handle(&mut self, m: Value) -> Vec<Effect> {
        match m["type"].as_str() {
            Some("request") if m["command"] == "runInTerminal" => {
                vec![Effect::Spawn { seq: m["seq"].as_i64().unwrap_or(0), args: m["arguments"].clone() }]
            }
            Some("event") => self.event(&m),
            Some("response") => self.response(m),
            _ => vec![],
        }
    }

    fn event(&mut self, m: &Value) -> Vec<Effect> {
        let body = &m["body"];
        match m["event"].as_str() {
            Some("initialized") => {
                self.configured = true;
                let mut paths: BTreeSet<PathBuf> = self.breakpoints.keys().cloned().collect();
                paths.extend(self.temporary.iter().map(|(p, _)| p.clone()));
                for p in paths {
                    self.send_breakpoints(&p);
                }
                self.ask("setExceptionBreakpoints", json!({"filters": ["uncaught"]}), Ask::Other);
                self.ask("configurationDone", json!({}), Ask::Other);
            }
            Some("process") => {
                return body["systemProcessId"].as_i64().map(|p| Effect::Process(p as i32)).into_iter().collect();
            }
            Some("stopped") => {
                self.epoch += 1;
                self.thread = body["threadId"].as_i64().unwrap_or(1);
                // sys.exit(1) is reported as an uncaught exception; it is not a crash.
                if body["text"] == "SystemExit" {
                    self.stopped = true;
                    self.resume(Resume::Continue);
                    return vec![];
                }
                self.reason = if body["reason"] == "exception" {
                    format!("{}: {}", one_line(&body["text"]), one_line(&body["description"]))
                } else {
                    String::new()
                };
                if let Some((p, _)) = self.temporary.take() {
                    self.send_breakpoints(&p);
                }
                self.ask("stackTrace", json!({"threadId": self.thread}), Ask::Stack);
            }
            _ => {}
        }
        vec![]
    }

    fn response(&mut self, mut m: Value) -> Vec<Effect> {
        let Some((epoch, ask)) = m["request_seq"].as_i64().and_then(|s| self.asks.remove(&s)) else { return vec![] };
        let ok = m["success"] == true;
        let why = one_line(&m["message"]);
        let body = m["body"].take();
        let current = epoch == self.epoch;
        match ask {
            Ask::Initialize if ok => {
                // Answered only after configurationDone, so nothing waits for it.
                let launch = self.launch.take();
                self.ask("launch", launch, Ask::Launch);
            }
            Ask::Initialize | Ask::Launch if !ok => return vec![Effect::Failed(why)],
            Ask::Stack if ok && current => {
                // Only now: until the frames arrive, the old ones would pass for this stop.
                self.stopped = true;
                let dir = self.script.parent().unwrap_or(Path::new("/")).to_path_buf();
                self.frames = body["stackFrames"].as_array().into_iter().flatten().map(|f| Frame {
                    id: f["id"].as_i64().unwrap_or(0),
                    name: one_line(&f["name"]),
                    path: f["source"]["path"].as_str().map(|p| same_name(&dir, Path::new(p))).filter(|p| p.is_file()),
                    line: (f["line"].as_u64().unwrap_or(1) as usize).max(1) - 1,
                }).collect();
                // Start at the innermost frame we can show.
                let i = self.frames.iter().position(|f| f.path.is_some()).unwrap_or(0);
                self.select_frame(i);
                let mut e = vec![Effect::Stopped];
                if !self.reason.is_empty() {
                    e.push(Effect::Message(format!("{}. F5 continues", self.reason)));
                }
                return e;
            }
            Ask::Scopes if ok && current => {
                let r = body["scopes"][0]["variablesReference"].clone();
                self.ask("variables", json!({"variablesReference": r}), Ask::Variables(String::new()));
            }
            Ask::Variables(parent) if ok && current => self.add_vars(&parent, &body["variables"]),
            Ask::Watch(expr) if current => {
                let value = if ok { one_line(&body["result"]) } else { format!("({why})") };
                return vec![Effect::Watched(expr, value)];
            }
            Ask::Other if !ok => return vec![Effect::Message(format!("Debugger: {why}"))],
            _ => {}
        }
        vec![]
    }

    /// Where execution is, as (file, position), for the selected frame.
    pub fn place(&self) -> Option<(&Path, crate::editor::buffer::Pos)> {
        let f = self.frames.get(self.frame)?;
        Some((f.path.as_deref()?, pos(f.line, 0)))
    }
}

impl Drop for Debugger {
    fn drop(&mut self) {
        let _ = self.adapter.kill();
        let _ = self.adapter.wait();
    }
}
