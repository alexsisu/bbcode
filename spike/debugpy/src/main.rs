//! Spike: drive debugpy over DAP (stdio) with the debuggee inside a PTY we own.
//! Everything arrives on ONE channel, the same shape the IDE event loop will have.
use anyhow::{anyhow, bail, ensure, Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(8);

enum Msg {
    Dap(Value),
    DapEof,
    Pty(Vec<u8>),
}

struct Session {
    adapter: Child,
    stdin: ChildStdin,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    seq: i64,
    events: VecDeque<Value>,
    responses: Vec<Value>,
    screen: String, // raw PTY output
    pty: Option<(Box<dyn MasterPty + Send>, Box<dyn Write + Send>)>,
    pid: Option<i64>,
    caps: Value,
    trace: bool,
}

fn read_dap(r: &mut impl BufRead) -> Result<Value> {
    let mut len = None;
    loop {
        let mut line = String::new();
        ensure!(r.read_line(&mut line)? > 0, "eof");
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Content-Length:") {
            len = Some(v.trim().parse::<usize>()?);
        }
    }
    let mut buf = vec![0; len.context("no Content-Length")?];
    r.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

impl Session {
    /// `adapter_py` has debugpy; `target_py` runs the user's program and need not.
    fn start(adapter_py: &str, target_py: &str, program: &str, stop_on_entry: bool, bps: &[u32]) -> Result<Self> {
        let mut adapter = Command::new(adapter_py)
            .args(["-m", "debugpy.adapter"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (tx, rx) = channel();
        let mut out = BufReader::new(adapter.stdout.take().unwrap());
        let t = tx.clone();
        thread::spawn(move || {
            while let Ok(v) = read_dap(&mut out) {
                if t.send(Msg::Dap(v)).is_err() {
                    return;
                }
            }
            let _ = t.send(Msg::DapEof);
        });
        let stdin = adapter.stdin.take().unwrap();
        let mut s = Session {
            adapter, stdin, tx, rx, seq: 0, events: VecDeque::new(), responses: vec![],
            screen: String::new(), pty: None, pid: None, caps: Value::Null,
            trace: std::env::var_os("TRACE").is_some(),
        };
        s.caps = s.call("initialize", json!({
            "clientID": "bibi", "adapterID": "debugpy", "pathFormat": "path",
            "linesStartAt1": true, "columnsStartAt1": true,
            "supportsRunInTerminalRequest": true, "supportsVariableType": true,
        }))?;
        // The launch response only arrives after configurationDone, so don't block on it.
        let launch = s.send("launch", json!({
            "program": program, "python": [target_py], "console": "integratedTerminal",
            "cwd": std::env::current_dir()?, "stopOnEntry": stop_on_entry,
            "justMyCode": true, "subProcess": false,
        }))?;
        s.event("initialized")?;
        s.breakpoints(program, bps)?;
        s.call("setExceptionBreakpoints", json!({"filters": ["uncaught"]}))?;
        s.call("configurationDone", json!({}))?;
        s.response(launch)?;
        Ok(s)
    }

    fn write(&mut self, mut v: Value) -> Result<i64> {
        self.seq += 1;
        v["seq"] = json!(self.seq);
        if self.trace {
            eprintln!("--> {v}");
        }
        let body = v.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
        self.stdin.flush()?;
        Ok(self.seq)
    }

    fn send(&mut self, cmd: &str, args: Value) -> Result<i64> {
        self.write(json!({"type": "request", "command": cmd, "arguments": args}))
    }

    fn pump(&mut self, deadline: Instant) -> Result<()> {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(left).map_err(|_| anyhow!("timeout; screen={:?}", self.screen))? {
            Msg::Pty(b) => self.screen.push_str(&String::from_utf8_lossy(&b)),
            Msg::DapEof => bail!("adapter closed"),
            Msg::Dap(v) => {
                if self.trace {
                    eprintln!("<-- {v}");
                }
                match v["type"].as_str() {
                    Some("response") => self.responses.push(v),
                    Some("request") => self.reverse_request(v)?,
                    _ => {
                        if v["event"] == "process" {
                            self.pid = v["body"]["systemProcessId"].as_i64();
                        }
                        // sys.exit(nonzero) is reported as an uncaught exception; it isn't a crash.
                        if v["event"] == "stopped" && v["body"]["text"] == "SystemExit" {
                            self.send("continue", json!({"threadId": v["body"]["threadId"]}))?;
                            return Ok(());
                        }
                        self.events.push_back(v)
                    }
                }
            }
        }
        Ok(())
    }

    fn reverse_request(&mut self, req: Value) -> Result<()> {
        ensure!(req["command"] == "runInTerminal", "unexpected reverse request {req}");
        let a = &req["arguments"];
        let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 })?;
        let argv = a["args"].as_array().context("args")?;
        let mut cmd = CommandBuilder::new(argv[0].as_str().context("argv0")?);
        cmd.args(argv[1..].iter().filter_map(|x| x.as_str()));
        if let Some(cwd) = a["cwd"].as_str() {
            cmd.cwd(cwd);
        }
        for (k, v) in a["env"].as_object().into_iter().flatten() {
            match v.as_str() {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            }
        }
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave); // otherwise the reader never sees EOF
        let pid = child.process_id();
        thread::spawn(move || child.wait()); // reap
        let mut reader = pair.master.try_clone_reader()?;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(Msg::Pty(buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
        let writer = pair.master.take_writer()?;
        self.pty = Some((pair.master, writer));
        self.write(json!({"type": "response", "request_seq": req["seq"], "success": true,
            "command": "runInTerminal", "body": {"processId": pid}}))?;
        Ok(())
    }

    fn response(&mut self, seq: i64) -> Result<Value> {
        let end = Instant::now() + TIMEOUT;
        loop {
            if let Some(i) = self.responses.iter().position(|r| r["request_seq"] == seq) {
                let r = self.responses.remove(i);
                ensure!(r["success"] == true, "{} failed: {}", r["command"], r["message"]);
                return Ok(r["body"].clone());
            }
            self.pump(end)?;
        }
    }

    fn call(&mut self, cmd: &str, args: Value) -> Result<Value> {
        let seq = self.send(cmd, args)?;
        self.response(seq).with_context(|| cmd.to_string())
    }

    fn event(&mut self, name: &str) -> Result<Value> {
        let end = Instant::now() + TIMEOUT;
        loop {
            if let Some(i) = self.events.iter().position(|e| e["event"] == name) {
                return Ok(self.events.remove(i).unwrap()["body"].clone());
            }
            self.pump(end).with_context(|| format!("waiting for event {name}"))?;
        }
    }

    fn output(&mut self, text: &str) -> Result<()> {
        let end = Instant::now() + TIMEOUT;
        while !self.screen.contains(text) {
            self.pump(end).with_context(|| format!("waiting for output {text:?}"))?;
        }
        Ok(())
    }

    fn type_in(&mut self, text: &str) -> Result<()> {
        let w = &mut self.pty.as_mut().context("no pty")?.1;
        w.write_all(text.as_bytes())?;
        Ok(w.flush()?)
    }

    fn breakpoints(&mut self, path: &str, lines: &[u32]) -> Result<Value> {
        let b: Vec<_> = lines.iter().map(|l| json!({"line": l})).collect();
        self.call("setBreakpoints", json!({"source": {"path": path}, "breakpoints": b}))
    }

    /// Wait for a stop; returns (reason, thread, frames as (id, name, line)).
    fn stopped(&mut self) -> Result<(String, i64, Vec<(i64, String, i64)>)> {
        let e = self.event("stopped")?;
        let tid = e["threadId"].as_i64().context("threadId")?;
        let st = self.call("stackTrace", json!({"threadId": tid}))?;
        let frames = st["stackFrames"].as_array().context("frames")?.iter()
            .map(|f| (f["id"].as_i64().unwrap(), f["name"].as_str().unwrap().into(), f["line"].as_i64().unwrap()))
            .collect();
        Ok((e["reason"].as_str().unwrap_or("").into(), tid, frames))
    }

    fn locals(&mut self, frame: i64) -> Result<Vec<(String, String)>> {
        let sc = self.call("scopes", json!({"frameId": frame}))?;
        let r = sc["scopes"][0]["variablesReference"].clone();
        let v = self.call("variables", json!({"variablesReference": r}))?;
        Ok(v["variables"].as_array().context("vars")?.iter()
            .map(|v| (v["name"].as_str().unwrap().into(), v["value"].as_str().unwrap().into())).collect())
    }

    fn watch(&mut self, frame: i64, expr: &str) -> Result<String> {
        let r = self.call("evaluate", json!({"expression": expr, "frameId": frame, "context": "watch"}))?;
        Ok(r["result"].as_str().unwrap_or("").into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.adapter.kill();
        let _ = self.adapter.wait();
    }
}

fn alive(pid: i64) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map_or(false, |s| s.success())
}

fn steps(ap: &str, tp: &str, dir: &str) -> Result<()> {
    let f = format!("{dir}/steps.py");
    let t0 = Instant::now();
    let mut s = Session::start(ap, tp, &f, true, &[9])?;
    let (reason, tid, fr) = s.stopped()?;
    println!("  entry: {reason} at line {} after {:?}", fr[0].2, t0.elapsed());
    s.call("continue", json!({"threadId": tid}))?;
    s.output("name? ")?;
    s.type_in("Ana\r")?;
    s.output("hello Ana tty True True")?;
    let (reason, tid, fr) = s.stopped()?;
    ensure!(reason == "breakpoint" && fr[0].2 == 9, "bad stop {reason} {fr:?}");
    println!("  input() worked mid-debug, isatty, breakpoint hit at line 9");

    let t = Instant::now();
    s.call("stepIn", json!({"threadId": tid}))?;
    let (_, tid, fr) = s.stopped()?;
    ensure!(fr[0].1 == "add" && fr[0].2 == 4 && fr.len() == 2, "stepIn {fr:?}");
    println!("  step into add(): line 4, {} frames, {:?}", fr.len(), t.elapsed());
    let l = s.locals(fr[0].0)?;
    ensure!(l.contains(&("a".into(), "2".into())) && l.contains(&("b".into(), "3".into())), "{l:?}");
    println!("  locals {l:?}");
    ensure!(s.watch(fr[0].0, "a * 100 + b")? == "203", "watch");
    let bad = s.watch(fr[0].0, "nope").unwrap_err();
    println!("  watch a*100+b = 203; bad watch is a clean error: {bad:#}");

    let t = Instant::now();
    s.call("next", json!({"threadId": tid}))?;
    let (_, tid, fr) = s.stopped()?;
    ensure!(fr[0].2 == 5 && s.watch(fr[0].0, "total")? == "5", "next {fr:?}");
    println!("  step over: line 5, total = 5, {:?}", t.elapsed());
    s.call("stepOut", json!({"threadId": tid}))?;
    let (_, tid, fr) = s.stopped()?;
    ensure!(fr[0].1 == "<module>", "stepOut {fr:?}");
    println!("  step out: line {}", fr[0].2);
    s.call("continue", json!({"threadId": tid}))?;
    let code = s.event("exited")?["exitCode"].clone();
    s.output("x is 5")?;
    s.event("terminated")?;
    ensure!(code == 7, "exit code {code}");
    println!("  finished, exit code 7 reported");
    Ok(())
}

fn pause_and_stop(ap: &str, tp: &str, dir: &str) -> Result<()> {
    let f = format!("{dir}/loop.py");
    let mut s = Session::start(ap, tp, &f, false, &[])?;
    s.output("looping")?;
    let th = s.call("threads", json!({}))?;
    let tid = th["threads"][0]["id"].clone();
    s.call("pause", json!({"threadId": tid}))?;
    let (reason, tid, fr) = s.stopped()?;
    ensure!(reason == "pause", "{reason}");
    println!("  paused a running loop at line {}", fr[0].2);
    s.call("continue", json!({"threadId": tid}))?;
    s.breakpoints(&f, &[5])?;
    let (reason, tid, fr) = s.stopped()?;
    ensure!(reason == "breakpoint" && fr[0].2 == 5, "{reason} {fr:?}");
    println!("  breakpoint added while running: hit");
    s.breakpoints(&f, &[])?;
    s.call("continue", json!({"threadId": tid}))?;
    let pid = s.pid.context("no pid")?;
    ensure!(alive(pid), "should be alive");
    let t = Instant::now();
    s.call("disconnect", json!({"terminateDebuggee": true}))?;
    while alive(pid) {
        ensure!(t.elapsed() < Duration::from_secs(5), "debuggee {pid} survived stop");
        thread::sleep(Duration::from_millis(10));
    }
    println!("  stop: process gone in {:?}", t.elapsed());
    Ok(())
}

fn crash(ap: &str, tp: &str, dir: &str) -> Result<()> {
    let mut s = Session::start(ap, tp, &format!("{dir}/crash.py"), false, &[])?;
    let (reason, tid, fr) = s.stopped()?;
    ensure!(reason == "exception" && fr[0].2 == 2, "{reason} {fr:?}");
    let i = s.call("exceptionInfo", json!({"threadId": tid}))?;
    println!("  stopped on uncaught {} ({}) at line 2", i["exceptionId"], i["description"]);
    s.call("continue", json!({"threadId": tid}))?;
    let code = s.event("exited")?["exitCode"].clone();
    s.output("KeyError")?;
    ensure!(code == 1, "exit {code}");
    println!("  traceback shown in PTY, exit code 1");
    Ok(())
}

fn main() -> Result<()> {
    let root = env!("CARGO_MANIFEST_DIR");
    let dir = format!("{root}/fixtures dir");
    let ap = format!("{root}/.venv/bin/python");
    // Usage: debugpy-spike [steps|stop|crash|foreign]   (no argument = all)
    let only = std::env::args().nth(1);
    let foreign = std::env::var("FOREIGN_PYTHON").unwrap_or("/usr/bin/python3".into());
    let mut failed = 0;
    let mut check = |name: &str, f: &dyn Fn() -> Result<()>| {
        if only.as_deref().map_or(false, |o| o != name) {
            return;
        }
        match f() {
            Ok(()) => println!("PASS {name}\n"),
            Err(e) => { failed += 1; println!("FAIL {name}: {e:#}\n") }
        }
    };
    check("steps", &|| steps(&ap, &ap, &dir));
    check("stop", &|| pause_and_stop(&ap, &ap, &dir));
    check("crash", &|| crash(&ap, &ap, &dir));
    check("foreign", &|| steps(&ap, &foreign, &dir)); // interpreter without debugpy
    ensure!(failed == 0, "{failed} scenario(s) failed");
    Ok(())
}
