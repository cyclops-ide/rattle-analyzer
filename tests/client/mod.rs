//! This module is a small editor. It starts the server, sends messages and waits for the responses.

use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use lsp_server::{Message, Notification, Request, RequestId, Response};
use serde_json::{Value, json};

const PATIENCE: Duration = Duration::from_secs(20);

pub struct Editor {
    pub root: PathBuf,
    server: Child,
    input: Option<ChildStdin>,
    output: Receiver<Message>,
    early: VecDeque<Message>,
    texts: HashMap<PathBuf, (i32, String)>,
    pub capabilities: Value,
    next: i32,
}

/// Makes a copy of a project of `tests/projects`. A test can change the copy.
pub fn project(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{name}-{}-{number}", std::process::id()));
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/projects")
            .join(name),
        &target,
    );
    target
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target)
        } else {
            _ = std::fs::copy(entry.path(), target).unwrap()
        }
    }
}

pub fn uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

impl Editor {
    pub fn open(name: &str) -> Editor {
        Editor::start(project(name), json!({}), json!({}))
    }

    pub fn start(root: PathBuf, options: Value, general: Value) -> Editor {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rattle-analyzer"));
        command
            .env_remove("RATTLE_FOLDER")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut server = command.spawn().unwrap();
        let mut output = BufReader::new(server.stdout.take().unwrap());
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = Message::read(&mut output) {
                if sender.send(message).is_err() {
                    return;
                }
            }
        });
        let input = server.stdin.take();
        let mut editor = Editor {
            root,
            server,
            input,
            output: receiver,
            early: VecDeque::new(),
            texts: HashMap::new(),
            capabilities: Value::Null,
            next: 0,
        };
        let folders = json!([{"uri": uri(&editor.root), "name": "project"}]);
        let capabilities = json!({"general": general, "window": {"workDoneProgress": true}, "textDocument": {"definition": {"linkSupport": false}}});
        let answer = editor.ask("initialize", json!({"processId": null, "rootUri": null, "workspaceFolders": folders, "capabilities": capabilities, "initializationOptions": options}));
        editor.capabilities = answer["capabilities"].clone();
        editor.tell("initialized", json!({}));
        editor.wait(|it| matches!(it, Message::Notification(it) if it.method == "$/progress" && it.params["value"]["kind"] == "end"));
        editor
    }

    fn send(&mut self, message: Message) {
        let input = self.input.as_mut().unwrap();
        message.write(input).unwrap();
        input.flush().unwrap();
    }

    pub fn tell(&mut self, method: &str, params: Value) {
        self.send(
            Notification {
                method: method.into(),
                params,
            }
            .into(),
        );
    }

    /// Gives the next message for which `is_it` is `true`. The other messages stay in the queue.
    fn wait(&mut self, is_it: impl Fn(&Message) -> bool) -> Message {
        if let Some(at) = self.early.iter().position(&is_it) {
            return self.early.remove(at).unwrap();
        }
        let end = Instant::now() + PATIENCE;
        loop {
            let message = self
                .output
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .expect("the server says it in time");
            if let Message::Request(request) = &message {
                self.send(
                    Response {
                        id: request.id.clone(),
                        response_result: Ok(Value::Null),
                    }
                    .into(),
                );
            } else if is_it(&message) {
                return message;
            } else {
                self.early.push_back(message);
            }
        }
    }

    pub fn post(&mut self, method: &str, params: Value) -> RequestId {
        self.next += 1;
        let id = RequestId::from(self.next);
        self.send(
            Request {
                id: id.clone(),
                method: method.into(),
                params,
            }
            .into(),
        );
        id
    }

    pub fn answer(&mut self, id: &RequestId) -> Result<Value, i32> {
        let Message::Response(answer) =
            self.wait(|it| matches!(it, Message::Response(it) if it.id == *id))
        else {
            unreachable!()
        };
        answer.response_result.map_err(|it| it.code)
    }

    pub fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.post(method, params);
        self.answer(&id).unwrap()
    }

    /// Opens a file of the project with the text on the disk.
    pub fn show(&mut self, file: &str) {
        let path = self.root.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        self.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri(&path), "languageId": "rattle", "version": 1, "text": text}}));
        self.texts.insert(path, (1, text));
    }

    /// Replaces `from` with `to` in the text of an open file. The message to the server has only
    /// that range.
    pub fn edit(&mut self, file: &str, from: &str, to: &str) {
        let path = self.root.join(file);
        let (start, end) = (
            self.place(file, from, 0),
            self.place(file, from, from.len()),
        );
        let (version, text) = self.texts.get_mut(&path).unwrap();
        *version += 1;
        *text = text.replacen(from, to, 1);
        let params = json!({"textDocument": {"uri": uri(&path), "version": *version}, "contentChanges": [{"range": {"start": start, "end": end}, "text": to}]});
        self.tell("textDocument/didChange", params);
    }

    pub fn text(&self, file: &str) -> String {
        let path = self.root.join(file);
        self.texts.get(&path).map_or_else(
            || std::fs::read_to_string(&path).unwrap(),
            |it| it.1.clone(),
        )
    }

    /// Gives the position that is `inside` bytes after the start of the first `needle`, in UTF-16
    /// columns.
    fn place(&self, file: &str, needle: &str, inside: usize) -> Value {
        let text = self.text(file);
        let at = text
            .find(needle)
            .unwrap_or_else(|| panic!("no {needle} in {file}"))
            + inside;
        let line = text[..at].rfind('\n').map_or(0, |it| it + 1);
        json!({"line": text[..at].matches('\n').count(), "character": text[line..at].encode_utf16().count()})
    }

    pub fn address(&self, file: &str) -> String {
        uri(&self.root.join(file))
    }

    /// Sends a request about the position that `^` gives in `needle`.
    pub fn at(&mut self, method: &str, file: &str, needle: &str) -> Value {
        self.at_with(method, file, needle, json!({}))
    }

    pub fn at_with(&mut self, method: &str, file: &str, needle: &str, mut params: Value) -> Value {
        let inside = needle.find('^').expect("a mark");
        params["textDocument"] = json!({"uri": uri(&self.root.join(file))});
        params["position"] = self.place(file, &needle.replace('^', ""), inside);
        self.ask(&format!("textDocument/{method}"), params)
    }

    /// Gives locations as `file:line text`, in sequence.
    pub fn places(&self, answer: &Value) -> Vec<String> {
        let one = [answer.clone()];
        let places = answer.as_array().map_or(&one[..], |it| it);
        let show = |it: &Value| {
            let path = PathBuf::from(it["uri"].as_str().unwrap().trim_start_matches("file://"));
            let file = path
                .strip_prefix(&self.root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let line = it["range"]["start"]["line"].as_u64().unwrap() as usize;
            format!(
                "{file}:{} {}",
                line + 1,
                self.text(&file).lines().nth(line).unwrap().trim()
            )
        };
        let mut shown: Vec<String> = places.iter().filter(|it| !it.is_null()).map(show).collect();
        shown.sort();
        shown
    }

    /// Gives the first diagnostics of a file for which `is_it` is `true`.
    pub fn diagnostics(&mut self, file: &str, is_it: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let address = uri(&self.root.join(file));
        let found = |it: &Message| match it {
            Message::Notification(it)
                if it.method == "textDocument/publishDiagnostics"
                    && it.params["uri"] == address =>
            {
                it.params["diagnostics"].as_array().cloned()
            }
            _ => None,
        };
        let message = self.wait(|it| found(it).is_some_and(|it| is_it(&it)));
        found(&message).unwrap()
    }

    /// Gives the first message that the server shows to the user.
    pub fn message(&mut self) -> String {
        let message = self.wait(
            |it| matches!(it, Message::Notification(it) if it.method == "window/showMessage"),
        );
        let Message::Notification(message) = message else {
            unreachable!()
        };
        message.params["message"].as_str().unwrap().to_owned()
    }

    /// Stops the server the same as an editor, and tells if the exit code is correct.
    pub fn close(mut self) -> bool {
        self.ask("shutdown", Value::Null);
        self.tell("exit", Value::Null);
        self.server.wait().unwrap().success()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.input = None;
        _ = self.server.kill();
        _ = self.server.wait();
        _ = std::fs::remove_dir_all(&self.root);
    }
}
