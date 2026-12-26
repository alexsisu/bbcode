//! A service run by another program, one JSON object per line in each direction.
use super::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

const JEDI: &str = include_str!("jedi_service.py");

/// Long, because the first look at a big library is slow on an old machine.
const LIMIT: Duration = Duration::from_secs(20);
/// Failures in a row after which a service is left alone for a while.
const TRIES: usize = 3;

/// Longest answer that is read.
const ANSWER_MAX: u64 = 16 << 20;

type Job = (Request, Arc<Snapshot>, Reply);

pub struct Process { shared: Arc<Shared> }

struct Shared { state: Mutex<State>, wake: Condvar }

#[derive(Default)]
struct State {
    /// At most one of each kind: the newest.
    jobs: Vec<Job>,
    /// Changed only while `closed` is known to be false, so that none is left behind.
    child: Option<Child>,
    closed: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            // It leads its own group, so what it started goes too.
            unsafe { libc::killpg(c.id() as i32, libc::SIGKILL) };
            let _ = c.wait();
        }
    }
}

/// The two ends of the thread that talks to one child.
struct Talk { jobs: Sender<Job>, answers: Receiver<Option<Answer>> }

fn talk(child: &mut Child) -> Option<Talk> {
    let (mut to, mut from) = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
    let (jobs, inbox) = channel::<Job>();
    let (outbox, answers) = channel();
    thread::spawn(move || {
        while let Ok(job) = inbox.recv() {
            if outbox.send(ask(&mut to, &mut from, &job)).is_err() {
                return;
            }
        }
    });
    Some(Talk { jobs, answers })
}

fn work(shared: &Shared, mut command: Command, limit: Duration) {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let mut line: Option<Talk> = None;
    let mut failures = 0;
    let mut rest_until = Instant::now();
    loop {
        let mut s = shared.lock();
        while s.jobs.is_empty() && !s.closed {
            s = shared.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if s.closed {
            return;
        }
        let job = s.jobs.remove(0);
        if failures >= TRIES && Instant::now() < rest_until {
            drop(s);
            job.2.send(Answer::Unavailable("the service keeps failing; it gets another try in a while".into()));
            continue;
        }
        if line.is_none() {
            match command.spawn() {
                Ok(mut c) => {
                    line = talk(&mut c);
                    s.child = Some(c);
                }
                Err(e) => {
                    drop(s);
                    failures += 1;
                    rest_until = Instant::now() + 3 * limit;
                    job.2.send(Answer::Unavailable(e.to_string()));
                    continue;
                }
            }
        }
        drop(s);
        let answer = line.as_ref().and_then(|t| {
            t.jobs.send(job.clone()).ok()?;
            t.answers.recv_timeout(limit).ok()?
        });
        let answer = answer.inspect(|_| failures = 0).unwrap_or_else(|| {
            failures += 1;
            rest_until = Instant::now() + 3 * limit;
            line = None;
            shared.lock().kill();
            Answer::Unavailable("the service gave no answer".into())
        });
        job.2.send(answer);
    }
}

impl Process {
    /// Starts `command` when first needed, and again if it dies or takes too long.
    pub fn new(command: Command, limit: Duration) -> Self {
        let shared = Arc::new(Shared { state: Mutex::default(), wake: Condvar::new() });
        let worker = shared.clone();
        thread::spawn(move || work(&worker, command, limit));
        Process { shared }
    }

    /// Python completion by jedi: the private copy if there is one, else the one `python` has.
    /// This starts while typing, so `python` must be the user's own and never the project's.
    pub fn jedi(python: PathBuf, private: Option<PathBuf>) -> Self {
        let mut c = Command::new(python);
        // Isolated, so that a project's own json.py is not mistaken for the real one.
        c.args(["-I", "-u", "-c", JEDI]).args(private);
        Process::new(c, LIMIT)
    }

    /// A command line from the settings file.
    pub fn shell(line: &str) -> Self { Self::shell_within(line, LIMIT) }

    pub fn shell_within(line: &str, limit: Duration) -> Self {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(format!("exec {line}"));
        Process::new(c, limit)
    }
}

impl Service for Process {
    fn request(&self, what: Request, at: Arc<Snapshot>, reply: Reply) {
        let mut s = self.shared.lock();
        s.jobs.retain(|j| j.0 != what);
        s.jobs.push((what, at, reply));
        self.shared.wake.notify_one();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let mut s = self.shared.lock();
        s.closed = true;
        s.jobs.clear();
        s.kill();
        self.shared.wake.notify_one();
    }
}

fn ask(to: &mut impl Write, from: &mut impl BufRead, (what, at, reply): &Job) -> Option<Answer> {
    let line = at.text.split('\n').nth(at.cursor.line).unwrap_or("");
    let question = json!({
        "id": reply.id,
        "method": match what { Request::Complete => "complete", Request::Definition => "definition" },
        "path": at.path, "root": at.root, "text": at.text, "venv": at.venv,
        "line": at.cursor.line + 1,
        "column": line.get(..at.cursor.col).map_or(0, |s| s.chars().count()),
    });
    writeln!(to, "{question}").and_then(|_| to.flush()).ok()?;
    let mut s = String::new();
    if from.take(ANSWER_MAX).read_line(&mut s).ok()? == 0 {
        return None;
    }
    let a: Value = serde_json::from_str(&s).ok()?;
    if let Some(e) = a["error"].as_str() {
        return Some(Answer::Unavailable(e.into()));
    }
    let clean = |v: &Value| v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).collect::<String>();
    Some(match what {
        Request::Complete => Answer::Items(a["items"].as_array().into_iter().flatten()
            .map(|i| Item { label: clean(&i["label"]), kind: clean(&i["kind"]) })
            .filter(|i| !i.label.is_empty())
            .collect()),
        Request::Definition => Answer::Place(
            a["path"].as_str().map(PathBuf::from).zip(a["line"].as_u64().map(|l| l as usize))),
    })
}

#[test]
fn a_shell_command_can_be_a_service() {
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let p = Process::shell(r#"sh -c 'while read -r l; do echo "{\"items\":[{\"label\":\"hello\",\"kind\":\"x\"}]}"; done'"#);
    let at = Arc::new(Snapshot { path: None, root: "/".into(), venv: None, text: "h".into(), cursor: Pos { line: 0, col: 1 } });
    p.request(Request::Complete, at.clone(), Reply { id: 7, rank: 0, tx: tx.clone() });
    let Msg::Answer { id: 7, answer, .. } = rx.recv().unwrap() else { panic!() };
    assert_eq!(answer, Answer::Items(vec![Item { label: "hello".into(), kind: "x".into() }]));
    let dead = Process::shell("true");
    dead.request(Request::Complete, at, Reply { id: 8, rank: 0, tx });
    assert!(matches!(rx.recv().unwrap(), Msg::Answer { id: 8, answer: Answer::Unavailable(_), .. }));
}

#[cfg(test)]
fn requests(p: &Process, whats: &[Request]) -> Receiver<Msg> {
    let (tx, rx) = std::sync::mpsc::sync_channel(16);
    for (id, what) in (1..).zip(whats) {
        let at = Arc::new(Snapshot { path: None, root: "/".into(), venv: None, text: "h".into(), cursor: Pos { line: 0, col: 1 } });
        p.request(*what, at, Reply { id, rank: 0, tx: tx.clone() });
        thread::sleep(Duration::from_millis(100));
    }
    rx
}

#[test]
fn newest_request_of_each_kind_is_answered() {
    use Request::*;
    let p = Process::shell("sh -c 'while read -r l; do sleep 0.6; echo \"{}\"; done'");
    let rx = requests(&p, &[Complete, Definition, Complete, Complete]);
    let ids: Vec<u64> = rx.iter().map(|m| if let Msg::Answer { id, .. } = m { id } else { 0 }).collect();
    assert_eq!(ids, [1, 2, 4]);
}

#[test]
fn hung_service_is_restarted() {
    // The first process hangs; the next one works.
    let d = tempfile::tempdir().unwrap();
    let flag = d.path().join("f");
    let p = Process::shell_within(
        &format!("sh -c 'if [ -e {0} ]; then while read -r l; do echo \"{{}}\"; done; else touch {0}; sleep 60; fi'", flag.display()),
        Duration::from_millis(500),
    );
    let first = requests(&p, &[Request::Complete]).recv().unwrap();
    assert!(matches!(first, Msg::Answer { answer: Answer::Unavailable(_), .. }));
    let second = requests(&p, &[Request::Complete]).recv().unwrap();
    assert!(matches!(second, Msg::Answer { answer: Answer::Items(_), .. }));
}

#[test]
fn dropping_a_hung_service_leaves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("pids");
    // Two processes: the shell and what it started.
    let p = Process::shell(&format!("sh -c 'echo $$ >> {0}; sleep 30 & echo $! >> {0}; wait'", log.display()));
    let _rx = requests(&p, &[Request::Complete, Request::Complete, Request::Definition]);
    thread::sleep(Duration::from_millis(300));
    drop(p);
    thread::sleep(Duration::from_millis(300));
    let pids: Vec<i32> = std::fs::read_to_string(&log).unwrap().lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(pids.len(), 2, "started once");
    for p in pids {
        assert_ne!(unsafe { libc::kill(p, 0) }, 0, "{p} is alive");
    }
}

#[test]
fn a_failing_service_gets_another_chance() {
    let d = tempfile::tempdir().unwrap();
    let flag = d.path().join("works");
    let p = Process::shell_within(&format!("sh -c '[ -e {} ] && while read -r l; do echo \"{{}}\"; done'", flag.display()), Duration::from_millis(400));
    let ask = || match requests(&p, &[Request::Complete]).recv().unwrap() {
        Msg::Answer { answer: Answer::Unavailable(why), .. } => why,
        _ => "works".into(),
    };
    for _ in 0..TRIES { assert!(ask().contains("no answer")); }
    std::fs::write(&flag, "").unwrap();
    assert!(ask().contains("keeps failing"));
    thread::sleep(Duration::from_millis(1300));
    assert_eq!(ask(), "works");
}
