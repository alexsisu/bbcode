//! A service run by another program, one JSON object per line in each direction.
use super::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{mpsc::{channel, Sender}, Mutex},
    thread,
};

const JEDI: &str = include_str!("jedi_service.py");

type Job = (Request, Arc<Snapshot>, Reply);

pub struct Process { jobs: Sender<Job>, child: Arc<Mutex<Option<Child>>> }

impl Process {
    /// Starts `command` when first needed, and again if it dies, a few times.
    pub fn new(mut command: Command) -> Self {
        let (jobs, inbox) = channel::<Job>();
        let child = Arc::new(Mutex::new(None));
        let slot = child.clone();
        thread::spawn(move || {
            command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            let mut pipes = None;
            let mut starts = 0;
            while let Ok(mut job) = inbox.recv() {
                // While it was thinking the user typed on: skip to what matters now.
                while let Ok(newer) = inbox.try_recv() {
                    job = newer;
                }
                if pipes.is_none() {
                    starts += 1;
                    let started = if starts <= 3 { command.spawn() } else { Err(std::io::Error::other("it keeps failing")) };
                    match started {
                        Ok(mut c) => {
                            pipes = c.stdin.take().zip(c.stdout.take().map(BufReader::new));
                            *slot.lock().unwrap() = Some(c);
                        }
                        Err(e) => {
                            job.2.send(Answer::Unavailable(e.to_string()));
                            continue;
                        }
                    }
                }
                let answer = pipes.as_mut().and_then(|(i, o)| ask(i, o, &job));
                match answer {
                    Some(a) => job.2.send(a),
                    None => {
                        pipes = None;
                        if let Some(mut c) = slot.lock().unwrap().take() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                        job.2.send(Answer::Unavailable("the service stopped".into()));
                    }
                }
            }
        });
        Process { jobs, child }
    }

    /// Python completion by jedi: the private copy if there is one, else the environment's.
    pub fn jedi(python: PathBuf, private: Option<PathBuf>) -> Self {
        let mut c = Command::new(python);
        // Isolated, so that a project's own json.py is not mistaken for the real one.
        c.args(["-I", "-u", "-c", JEDI]).args(private);
        Process::new(c)
    }

    /// A command line from the settings file.
    pub fn shell(line: &str) -> Self {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(format!("exec {line}"));
        Process::new(c)
    }
}

impl Service for Process {
    fn request(&self, what: Request, at: Arc<Snapshot>, reply: Reply) {
        let _ = self.jobs.send((what, at, reply));
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn ask(to: &mut impl Write, from: &mut impl BufRead, (what, at, reply): &Job) -> Option<Answer> {
    let line = at.text.split('\n').nth(at.cursor.line).unwrap_or("");
    let question = json!({
        "id": reply.id,
        "method": match what { Request::Complete => "complete", Request::Definition => "definition" },
        "path": at.path, "root": at.root, "text": at.text,
        "line": at.cursor.line + 1,
        "column": line.get(..at.cursor.col).map_or(0, |s| s.chars().count()),
    });
    writeln!(to, "{question}").and_then(|_| to.flush()).ok()?;
    let mut s = String::new();
    if from.read_line(&mut s).ok()? == 0 {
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
    let at = Arc::new(Snapshot { path: None, root: "/".into(), text: "h".into(), cursor: Pos { line: 0, col: 1 } });
    p.request(Request::Complete, at.clone(), Reply { id: 7, rank: 0, tx: tx.clone() });
    let Msg::Answer { id: 7, answer, .. } = rx.recv().unwrap() else { panic!() };
    assert_eq!(answer, Answer::Items(vec![Item { label: "hello".into(), kind: "x".into() }]));
    let dead = Process::shell("true");
    dead.request(Request::Complete, at, Reply { id: 8, rank: 0, tx });
    assert!(matches!(rx.recv().unwrap(), Msg::Answer { id: 8, answer: Answer::Unavailable(_), .. }));
}
