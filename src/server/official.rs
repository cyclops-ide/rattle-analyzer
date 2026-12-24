//! This module runs the checker of AnTT. The checker gives accurate types, goals and errors for the
//! files of an AnTT project.
//!
//! The checker is a language server that completes one message before it reads the next. A check
//! can continue for some seconds. Thus it runs in a different process, and this module stops the
//! process if a newer text must not wait.

use std::collections::{BTreeMap, HashMap};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use lsp_server::{Message, Notification, Request, RequestId, Response};
use lsp_types::{Diagnostic, Position, Uri};
use serde_json::{Value, json};

use super::world::uri;

pub enum Ask {
    /// The text of a file that is open in the editor.
    Text(PathBuf, Arc<str>),
    Close(PathBuf),
    /// A request about a position of an open file, in UTF-16 columns.
    Place {
        method: &'static str,
        path: PathBuf,
        at: Position,
        answer: Sender<Value>,
    },
}

/// The result of the checker for a file.
pub struct Checked {
    pub path: PathBuf,
    pub text: Arc<str>,
    pub diagnostics: Vec<Diagnostic>,
}

/// The maximum time of a check. After it, the server does not check that text again.
const PATIENCE: Duration = Duration::from_secs(120);

/// The maximum time of a check after the text changes.
const OUTDATED: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Official {
    asks: Sender<Ask>,
}

impl Official {
    pub fn start(program: PathBuf, checked: Sender<Checked>) -> Official {
        let (asks, received) = unbounded();
        let run = move || {
            Keeper {
                program,
                checked,
                process: None,
                wanted: BTreeMap::new(),
                sent: HashMap::new(),
                working: None,
                given_up: HashMap::new(),
                waiting: HashMap::new(),
                next: 0,
            }
            .run(&received)
        };
        std::thread::Builder::new()
            .name("antt".into())
            .spawn(run)
            .expect("a thread starts");
        Official { asks }
    }

    pub fn tell(&self, ask: Ask) {
        _ = self.asks.send(ask);
    }

    /// Requests data about a position. The result is `None` after `patience`, because the checker
    /// can be at work on a different file.
    pub fn ask(
        &self,
        method: &'static str,
        path: &Path,
        at: Position,
        patience: Duration,
    ) -> Option<Value> {
        let (answer, answered) = bounded(1);
        self.tell(Ask::Place {
            method,
            path: path.to_owned(),
            at,
            answer,
        });
        answered
            .recv_timeout(patience)
            .ok()
            .filter(|it| !it.is_null())
    }
}

struct Process {
    child: Child,
    input: ChildStdin,
    output: Receiver<Message>,
}

impl Drop for Process {
    fn drop(&mut self) {
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

struct Working {
    path: PathBuf,
    /// The request after the check. Its response tells that the check is at its end, because the
    /// server completes one message at a time.
    mark: RequestId,
    since: Instant,
    text: Arc<str>,
}

struct Keeper {
    program: PathBuf,
    checked: Sender<Checked>,
    process: Option<Process>,
    wanted: BTreeMap<PathBuf, Arc<str>>,
    /// The text of each file in the process. A file that is not open there has no entry.
    sent: HashMap<PathBuf, Arc<str>>,
    working: Option<Working>,
    /// The texts that the checker could not check in the maximum time.
    given_up: HashMap<PathBuf, Arc<str>>,
    waiting: HashMap<RequestId, Sender<Value>>,
    next: i32,
}

impl Keeper {
    fn run(mut self, asks: &Receiver<Ask>) {
        let nothing = crossbeam_channel::never();
        loop {
            let output = self
                .process
                .as_ref()
                .map_or(&nothing, |it| &it.output)
                .clone();
            select! {
                recv(asks) -> ask => match ask {
                    Ok(ask) => self.take(ask),
                    Err(_) => return,
                },
                recv(output) -> message => match message {
                    Ok(message) => self.hear(message),
                    Err(_) => self.stop(true),
                },
                default(Duration::from_millis(500)) => {}
            }
            if let Some(working) = &self.working {
                let is_newest = self
                    .wanted
                    .get(&working.path)
                    .is_some_and(|it| *it == working.text);
                if working.since.elapsed() > PATIENCE
                    || !is_newest && working.since.elapsed() > OUTDATED
                {
                    self.stop(is_newest);
                }
            }
            self.go_on();
        }
    }

    fn take(&mut self, ask: Ask) {
        match ask {
            Ask::Text(path, text) => _ = self.wanted.insert(path, text),
            Ask::Close(path) => {
                self.wanted.remove(&path);
                self.given_up.remove(&path);
                if self.sent.remove(&path).is_some() {
                    let params = json!({"textDocument": {"uri": uri(&path)}});
                    self.notify("textDocument/didClose", params);
                }
            }
            Ask::Place {
                method,
                path,
                at,
                answer,
            } => {
                // A response about a different text gives incorrect positions.
                if self
                    .sent
                    .get(&path)
                    .is_some_and(|it| self.wanted.get(&path) == Some(it))
                {
                    let id = self.id();
                    self.waiting.insert(id.clone(), answer);
                    let params = json!({"textDocument": {"uri": uri(&path)}, "position": at});
                    self.write(
                        Request {
                            id,
                            method: method.into(),
                            params,
                        }
                        .into(),
                    );
                }
            }
        }
    }

    fn id(&mut self) -> RequestId {
        self.next += 1;
        self.next.into()
    }

    /// Starts the next check, if no check runs.
    fn go_on(&mut self) {
        if self.working.is_some() {
            return;
        }
        let is_new = |(path, text): &(&PathBuf, &Arc<str>)| {
            self.sent.get(*path) != Some(*text) && self.given_up.get(*path) != Some(*text)
        };
        let Some((path, text)) = self
            .wanted
            .iter()
            .find(is_new)
            .map(|(path, text)| (path.clone(), text.clone()))
        else {
            return;
        };
        if self.process.is_none() && !self.launch() {
            self.given_up.insert(path, text);
            return;
        }
        let address = uri(&path);
        if self.sent.contains_key(&path) {
            self.notify("textDocument/didChange", json!({"textDocument": {"uri": address, "version": 0}, "contentChanges": [{"text": &*text}]}));
        } else {
            self.notify("textDocument/didOpen", json!({"textDocument": {"uri": address, "languageId": "antt", "version": 0, "text": &*text}}));
        }
        let mark = self.id();
        self.write(
            Request {
                id: mark.clone(),
                method: "rattle-analyzer/done".into(),
                params: Value::Null,
            }
            .into(),
        );
        self.sent.insert(path.clone(), text.clone());
        self.working = Some(Working {
            path,
            mark,
            since: Instant::now(),
            text,
        });
    }

    fn hear(&mut self, message: Message) {
        match message {
            Message::Response(Response {
                id,
                response_result,
            }) => {
                if self.working.as_ref().is_some_and(|it| it.mark == id) {
                    self.working = None;
                } else if let Some(answer) = self.waiting.remove(&id) {
                    let value = response_result.unwrap_or(Value::Null);
                    _ = answer.send(value);
                }
            }
            Message::Notification(Notification { method, params })
                if method == "textDocument/publishDiagnostics" =>
            {
                let address: Option<Uri> = params["uri"].as_str().and_then(|it| it.parse().ok());
                let path = address.as_ref().and_then(super::world::path_of);
                if let Some(path) = path
                    && let Some(text) = self.sent.get(&path)
                {
                    let diagnostics =
                        serde_json::from_value(params["diagnostics"].clone()).unwrap_or_default();
                    _ = self.checked.send(Checked {
                        path,
                        text: text.clone(),
                        diagnostics,
                    });
                }
            }
            _ => {}
        }
    }

    fn launch(&mut self) -> bool {
        let started = Command::new(&self.program)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = started else {
            tracing::warn!("AnTT's checker can't start");
            return false;
        };
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return false;
        };
        let (sender, receiver) = unbounded();
        let read = move || {
            let mut output = BufReader::new(output);
            while let Ok(Some(message)) = Message::read(&mut output) {
                if sender.send(message).is_err() {
                    return;
                }
            }
        };
        std::thread::Builder::new()
            .name("antt-output".into())
            .spawn(read)
            .expect("a thread starts");
        self.process = Some(Process {
            child,
            input,
            output: receiver,
        });
        let id = self.id();
        self.write(
            Request {
                id,
                method: "initialize".into(),
                params: json!({"capabilities": {}}),
            }
            .into(),
        );
        self.notify("initialized", json!({}));
        true
    }

    /// Stops the process. The next check starts a new process, which has no open file.
    fn stop(&mut self, gives_up: bool) {
        self.process = None;
        self.sent.clear();
        self.waiting.clear();
        if let Some(working) = self.working.take().filter(|_| gives_up) {
            tracing::warn!("AnTT's checker gave up {}", working.path.display());
            self.given_up.insert(working.path, working.text);
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.write(
            Notification {
                method: method.into(),
                params,
            }
            .into(),
        );
    }

    fn write(&mut self, message: Message) {
        // If the process stopped, its output is also closed. The code that reads the output finds
        // the problem.
        if let Some(process) = &mut self.process {
            _ = message.write(&mut process.input);
        }
    }
}
