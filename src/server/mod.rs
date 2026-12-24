//! This module is the language server. One thread holds the workspace and reads the messages of the
//! editor. Other threads calculate the responses from snapshots of the workspace.

pub mod calls;
pub mod check;
pub mod clause;
pub mod complete;
pub mod edits;
pub mod hints;
pub mod hover;
pub mod links;
pub mod navigate;
pub mod official;
pub mod requests;
pub mod symbols;
pub mod tokens;
pub mod world;

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    Diagnostic, DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, FileChangeType,
};
use lsp_types::{InitializeParams, PublishDiagnosticsParams, Uri};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::antt;
use crate::antt::library::{Home, Library};
use crate::host::{Host, Loaded};
use crate::position::{Encoding, Lines};
use crate::workspace::Workspace;
use links::Links;
use official::{Ask, Checked, Official};
use world::{Known, Names, World};

const WORKERS: usize = 8;

/// Some editors show only the first line. Thus the first line is a full message.
const NO_RATTLE: &str = "Rattle's own files are not found, so the types of its standard library are unknown.\n\
    Fetch them with Bazel, for example with a build of the project, or give a checkout of Rattle in the environment variable \
    RATTLE_FOLDER. Then start the server again.";

/// The time without a change before the server checks the open files.
const CHECK_AFTER: Duration = Duration::from_millis(200);

/// The time without a change before the server loads the workspace again.
const RELOAD_AFTER: Duration = Duration::from_millis(400);

/// The maximum number of changed files that the server reads one at a time. For more files, it
/// loads the workspace again.
const MANY: usize = 40;

/// The names of the two parts of the start. The editor shows them.
const LOAD: &str = "rattle-analyzer/load";
const INDEX: &str = "rattle-analyzer/index";

type Job = Box<dyn FnOnce() + Send>;

enum Event {
    Loaded(Box<(Loaded, Library, Known)>),
    Answered(Response),
    /// The workspace changed before the server had the response.
    Again(Request),
    Diagnosed {
        path: PathBuf,
        generation: u64,
        found: Vec<Diagnostic>,
    },
    CheckAgain,
}

struct Document {
    address: Uri,
    version: i32,
    text: Arc<str>,
}

/// The features that the editor supports.
#[derive(Clone, Copy, Default)]
pub struct Client {
    pub has_snippets: bool,
    /// `true` if a response can give the range of a declaration and the range of its name.
    pub takes_links: bool,
    shows_progress: bool,
    watches_files: bool,
    refreshes_tokens: bool,
    refreshes_hints: bool,
    refreshes_diagnostics: bool,
}

struct Server {
    editor: Sender<Message>,
    events: Sender<Event>,
    jobs: Sender<Job>,
    client: Client,
    encoding: Encoding,
    roots: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
    rattle: Option<PathBuf>,

    host: Host,
    antt: Arc<Library>,
    links: Arc<Links>,
    names: Arc<Names>,
    documents: HashMap<PathBuf, Document>,
    official: Official,
    /// The last result of the checker for each open file, with the text of that check.
    checked: HashMap<PathBuf, Checked>,

    is_loaded: bool,
    is_loading: bool,
    reload_at: Option<Instant>,
    check_at: Option<Instant>,
    /// `true` after the server told the editor that it cannot find Rattle.
    missed_rattle: bool,
    /// Each change increases this number. Thus the server can ignore the result of a previous
    /// check.
    generation: u64,
    own: HashMap<PathBuf, Vec<Diagnostic>>,
    waiting: Vec<Request>,
    pending: HashSet<RequestId>,
    cancelled: Arc<Mutex<HashSet<RequestId>>>,
    next: i32,
}

pub fn run() -> ExitCode {
    _ = rayon::ThreadPoolBuilder::new()
        .stack_size(antt::THREAD_STACK)
        .num_threads(WORKERS)
        .build_global();
    let (connection, threads) = Connection::stdio();
    let is_fine = serve(&connection);
    drop(connection);
    if is_fine {
        _ = threads.join();
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Runs the server for one editor. The result is `false` if the connection closes without a
/// shutdown request.
pub fn serve(connection: &Connection) -> bool {
    let Ok((id, params)) = connection.initialize_start() else {
        return false;
    };
    let options = params["initializationOptions"].clone();
    let params: InitializeParams = serde_json::from_value(params).unwrap_or_default();
    let encoding = encoding(&params);
    if connection
        .initialize_finish(id, requests::capabilities(encoding))
        .is_err()
    {
        return false;
    }

    let (events, heard) = unbounded();
    let (jobs, work) = unbounded::<Job>();
    for number in 0..WORKERS {
        let work = work.clone();
        let run = move || work.into_iter().for_each(|job| job());
        std::thread::Builder::new()
            .name(format!("worker-{number}"))
            .stack_size(antt::THREAD_STACK)
            .spawn(run)
            .expect("a thread starts");
    }
    let (say, checks) = unbounded();
    let program = std::env::current_exe().unwrap_or_else(|_| "rattle-analyzer".into());
    let mut server = Server {
        editor: connection.sender.clone(),
        events,
        jobs,
        client: client(&params),
        encoding,
        roots: Vec::new(),
        excluded: Vec::new(),
        rattle: None,
        host: Host::default(),
        antt: Arc::default(),
        links: Arc::default(),
        names: Arc::default(),
        documents: HashMap::new(),
        official: Official::start(program, say),
        checked: HashMap::new(),
        is_loaded: false,
        is_loading: false,
        reload_at: None,
        check_at: None,
        missed_rattle: false,
        generation: 0,
        own: HashMap::new(),
        waiting: Vec::new(),
        pending: HashSet::new(),
        cancelled: Arc::default(),
        next: 0,
    };
    server.set_up(&params, &options);
    server.watch();
    server.load();
    server.serve(connection, &heard, &checks)
}

fn encoding(params: &InitializeParams) -> Encoding {
    let offered = params
        .capabilities
        .general
        .as_ref()
        .and_then(|it| it.position_encodings.as_ref());
    match offered {
        Some(offered)
            if !offered.contains(&lsp_types::PositionEncodingKind::UTF16)
                && offered.contains(&lsp_types::PositionEncodingKind::UTF8) =>
        {
            Encoding::Utf8
        }
        _ => Encoding::Utf16,
    }
}

fn client(params: &InitializeParams) -> Client {
    let can = serde_json::to_value(&params.capabilities).unwrap_or_default();
    let has = |path: &str| can.pointer(path).and_then(Value::as_bool) == Some(true);
    Client {
        has_snippets: has("/textDocument/completion/completionItem/snippetSupport"),
        takes_links: has("/textDocument/definition/linkSupport"),
        shows_progress: has("/window/workDoneProgress"),
        watches_files: has("/workspace/didChangeWatchedFiles/dynamicRegistration"),
        refreshes_tokens: has("/workspace/semanticTokens/refreshSupport"),
        refreshes_hints: has("/workspace/inlayHint/refreshSupport"),
        refreshes_diagnostics: has("/workspace/diagnostics/refreshSupport"),
    }
}

fn read<T: DeserializeOwned>(params: Value) -> Option<T> {
    serde_json::from_value(params)
        .inspect_err(|error| tracing::warn!("a message can't be read: {error}"))
        .ok()
}

impl Server {
    fn set_up(&mut self, params: &InitializeParams, options: &Value) {
        let names = Arc::make_mut(&mut self.names);
        for folder in params.workspace_folders.iter().flatten() {
            self.roots
                .extend(world::path_of(&folder.uri).map(|it| names.add_root(&it)));
        }
        #[allow(deprecated)]
        if let (true, Some(root)) = (self.roots.is_empty(), &params.root_uri) {
            self.roots
                .extend(world::path_of(root).map(|it| names.add_root(&it)));
        }
        let path = |text: &str| match text
            .parse::<Uri>()
            .ok()
            .filter(|_| text.starts_with("file:"))
        {
            Some(address) => world::path_of(&address),
            None => Some(PathBuf::from(text)),
        };
        let real = |it: PathBuf| std::fs::canonicalize(&it).unwrap_or(it);
        let excluded = options["excludedFolders"].as_array().into_iter().flatten();
        self.excluded = excluded
            .filter_map(|it| path(it.as_str()?))
            .map(real)
            .collect();
        let written = options["rattleFolder"].as_str().and_then(path);
        self.rattle = written
            .or_else(|| std::env::var_os("RATTLE_FOLDER").map(PathBuf::from))
            .map(real);
    }

    fn serve(
        mut self,
        connection: &Connection,
        events: &Receiver<Event>,
        checks: &Receiver<Checked>,
    ) -> bool {
        loop {
            let next = [self.reload_at, self.check_at].into_iter().flatten().min();
            let timer = next.map_or_else(crossbeam_channel::never, crossbeam_channel::at);
            select! {
                recv(connection.receiver) -> message => match message {
                    Ok(Message::Request(request)) => match connection.handle_shutdown(&request) {
                        Ok(true) => return true,
                        Ok(false) => self.request(request),
                        Err(_) => return false,
                    },
                    Ok(Message::Notification(notification)) => {
                        if notification.method == "exit" {
                            return false;
                        }
                        self.notification(notification);
                    }
                    Ok(Message::Response(_)) => {}
                    Err(_) => return false,
                },
                recv(events) -> event => if let Ok(event) = event { self.event(event) },
                recv(checks) -> checked => if let Ok(checked) = checked { self.official(checked) },
                recv(timer) -> _ => {}
            }
            let now = Instant::now();
            if self.reload_at.is_some_and(|it| it <= now) && !self.is_loading {
                self.load();
            }
            if self.check_at.is_some_and(|it| it <= now) {
                self.check_at = None;
                self.check();
            }
        }
    }

    fn world(&self) -> World {
        World {
            analysis: self.host.analysis.analysis(),
            db: self.host.analysis.raw_database().clone(),
            files: self.host.files.clone(),
            workspace: self.host.workspace.clone(),
            antt: self.antt.clone(),
            links: self.links.clone(),
            names: self.names.clone(),
            encoding: self.encoding,
        }
    }

    fn say(&self, method: &str, params: Value) {
        _ = self.editor.send(
            Notification {
                method: method.to_owned(),
                params,
            }
            .into(),
        );
    }

    fn ask(&mut self, method: &str, params: Value) {
        self.next += 1;
        let id = RequestId::from(format!("rattle-analyzer-{}", self.next));
        _ = self.editor.send(
            Request {
                id,
                method: method.to_owned(),
                params,
            }
            .into(),
        );
    }

    fn watch(&mut self) {
        if self.client.watches_files {
            let patterns = [
                "**/*.{rt,rs,antt}",
                "**/{BUILD,BUILD.bazel,MODULE.bazel,antt-project.json}",
            ];
            let watchers: Vec<Value> = patterns
                .iter()
                .map(|it| json!({"globPattern": it}))
                .collect();
            let registration = json!({"id": "files", "method": "workspace/didChangeWatchedFiles", "registerOptions": {"watchers": watchers}});
            self.ask(
                "client/registerCapability",
                json!({"registrations": [registration]}),
            );
        }
    }

    // The workspace.

    /// Loads the workspace in a different thread. Until the end of the load, the server uses the
    /// previous workspace.
    fn load(&mut self) {
        self.reload_at = None;
        self.is_loading = true;
        if self.client.shows_progress {
            self.ask("window/workDoneProgress/create", json!({"token": LOAD}));
            self.say(
                "$/progress",
                json!({"token": LOAD, "value": {"kind": "begin", "title": "Loading Rattle"}}),
            );
        }
        let (roots, excluded, rattle, events) = (
            self.roots.clone(),
            self.excluded.clone(),
            self.rattle.clone(),
            self.events.clone(),
        );
        let open: HashMap<PathBuf, Arc<str>> = self
            .documents
            .iter()
            .map(|(path, it)| (path.clone(), it.text.clone()))
            .collect();
        let run = move || {
            let read = || {
                let workspace = Workspace::discover(&roots, &excluded, rattle);
                let library = Library::load(&roots, &excluded, &workspace, &open);
                let loaded = Loaded::read(workspace, &open);
                let known = world::known(
                    loaded
                        .paths()
                        .chain(library.files.par_iter().map(|it| &it.path)),
                );
                (loaded, library, known)
            };
            let loaded = std::panic::catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| {
                let workspace = Workspace::default();
                (
                    Loaded::read(workspace, &HashMap::new()),
                    Library::default(),
                    Known::new(),
                )
            });
            _ = events.send(Event::Loaded(Box::new(loaded)));
        };
        std::thread::Builder::new()
            .name("load".into())
            .stack_size(antt::THREAD_STACK)
            .spawn(run)
            .expect("a thread starts");
    }

    fn loaded(&mut self, loaded: Loaded, library: Library, known: Known) {
        self.host.apply(loaded);
        self.antt = Arc::new(library);
        self.links = Arc::default();
        self.is_loading = false;
        self.is_loaded = true;
        // A document can have a different link to the same file after the load.
        let names = Arc::make_mut(&mut self.names);
        names.learn(known);
        let documents = std::mem::take(&mut self.documents);
        for (old, document) in documents {
            names.close(&old);
            if let Some(path) = names.open(&document.address) {
                self.documents.insert(path, document);
            }
        }
        // These are the edits that the user made during the load.
        let texts: Vec<(PathBuf, Arc<str>)> = self
            .documents
            .iter()
            .map(|(path, it)| (path.clone(), it.text.clone()))
            .collect();
        for (path, text) in texts {
            self.change(&path, Some(text), false);
        }
        tracing::info!(
            "{} crates, {} files of code, {} of AnTT",
            self.host.workspace.crates.len(),
            self.host.files.all.len(),
            self.antt.files.len()
        );
        for request in std::mem::take(&mut self.waiting) {
            self.answer(request);
        }
        if self.host.workspace.rattle.is_none()
            && !self.host.workspace.crates.is_empty()
            && !std::mem::replace(&mut self.missed_rattle, true)
        {
            self.say(
                "window/showMessage",
                json!({"type": 2, "message": NO_RATTLE}),
            );
        }
        self.warm(true);
        if self.client.shows_progress {
            self.say(
                "$/progress",
                json!({"token": LOAD, "value": {"kind": "end"}}),
            );
        }
        self.refresh();
        self.changed();
    }

    /// Calculates the data of the crates that each request uses. Thus the first request does not
    /// wait for it. In a workspace with many crates, it uses only the crates of the open files.
    fn warm(&mut self, is_first: bool) {
        let shows_progress = is_first && self.client.shows_progress;
        if shows_progress {
            self.ask("window/workDoneProgress/create", json!({"token": INDEX}));
            self.say(
                "$/progress",
                json!({"token": INDEX, "value": {"kind": "begin", "title": "Indexing Rattle"}}),
            );
        }
        let (world, editor) = (self.world(), self.editor.clone());
        let open: Vec<PathBuf> = self.documents.keys().cloned().collect();
        let run = move || {
            let start = Instant::now();
            // An edit stops this task. Then the requests calculate the data that is missing.
            let done = std::panic::catch_unwind(AssertUnwindSafe(|| world.warm(&open, WORKERS)));
            drop(world);
            tracing::info!(
                "indexed in {:?}: {}",
                start.elapsed(),
                matches!(done, Ok(Ok(())))
            );
            if shows_progress {
                let params = json!({"token": INDEX, "value": {"kind": "end"}});
                _ = editor.send(
                    Notification {
                        method: "$/progress".to_owned(),
                        params,
                    }
                    .into(),
                );
            }
        };
        std::thread::Builder::new()
            .name("index".into())
            .stack_size(antt::THREAD_STACK)
            .spawn(run)
            .expect("a thread starts");
    }

    /// The editor got the data of its files before the end of the load.
    fn refresh(&mut self) {
        for (can, method) in [
            (
                self.client.refreshes_tokens,
                "workspace/semanticTokens/refresh",
            ),
            (self.client.refreshes_hints, "workspace/inlayHint/refresh"),
            (
                self.client.refreshes_diagnostics,
                "workspace/diagnostic/refresh",
            ),
        ] {
            if can {
                self.ask(method, Value::Null);
            }
        }
    }

    fn reload(&mut self) {
        self.reload_at = Some(Instant::now() + RELOAD_AFTER);
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.check_at = Some(Instant::now() + CHECK_AFTER);
    }

    /// Replaces the text of a file with the text of the editor, or with the text on the disk.
    fn change(&mut self, path: &std::path::Path, text: Option<Arc<str>>, may_reload: bool) {
        if !self.is_loaded {
            return;
        }
        let is_antt = path.extension().is_some_and(|it| it == "antt");
        let is_known = if is_antt {
            match self.antt.with_text(path, text.clone()) {
                Some(library) => {
                    self.antt = Arc::new(library);
                    true
                }
                None => false,
            }
        } else {
            match text
                .clone()
                .or_else(|| std::fs::read_to_string(path).ok().map(Into::into))
            {
                Some(text) => {
                    self.links = Arc::default();
                    self.host.edit(path, text)
                }
                None => false,
            }
        };
        if !is_known && may_reload {
            self.reload();
        }
        if is_antt && let Some(text) = text {
            self.tell_official(path, text);
        }
    }

    /// Gives the checker the files of an AnTT project. It cannot check the files of a crate,
    /// because they import generated modules.
    fn tell_official(&self, path: &std::path::Path, text: Arc<str>) {
        let is_in_project = self
            .antt
            .ids
            .get(path)
            .is_some_and(|it| matches!(self.antt.file(*it).home, Home::Project(_)));
        if is_in_project && self.documents.contains_key(path) {
            self.official.tell(Ask::Text(path.to_owned(), text));
        }
    }

    // The messages.

    fn notification(&mut self, notification: Notification) {
        let Notification { method, params } = notification;
        match method.as_str() {
            "textDocument/didOpen" => {
                let Some(params) = read::<DidOpenTextDocumentParams>(params) else {
                    return;
                };
                let Some(path) = Arc::make_mut(&mut self.names).open(&params.text_document.uri)
                else {
                    return;
                };
                let text: Arc<str> = params.text_document.text.into();
                self.documents.insert(
                    path.clone(),
                    Document {
                        address: params.text_document.uri,
                        version: params.text_document.version,
                        text: text.clone(),
                    },
                );
                self.change(&path, Some(text), false);
                self.changed();
                if self.is_loaded {
                    self.warm(false);
                }
            }
            "textDocument/didChange" => {
                let Some(params) = read::<DidChangeTextDocumentParams>(params) else {
                    return;
                };
                let Some(path) = self.names.path(&params.text_document.uri) else {
                    return;
                };
                let Some(document) = self.documents.get_mut(&path) else {
                    return;
                };
                let mut text = document.text.to_string();
                for change in params.content_changes {
                    match change.range {
                        Some(range) => {
                            let lines = Lines::new(&text);
                            let start = lines.offset(&text, range.start, self.encoding);
                            let end = lines.offset(&text, range.end, self.encoding).max(start);
                            text.replace_range(start as usize..end as usize, &change.text);
                        }
                        None => text = change.text,
                    }
                }
                document.text = text.into();
                document.version = params.text_document.version;
                let text = document.text.clone();
                self.change(&path, Some(text), true);
                self.changed();
            }
            "textDocument/didClose" => {
                let Some(params) = read::<DidCloseTextDocumentParams>(params) else {
                    return;
                };
                let Some(path) = self.names.path(&params.text_document.uri) else {
                    return;
                };
                self.documents.remove(&path);
                Arc::make_mut(&mut self.names).close(&path);
                self.official.tell(Ask::Close(path.clone()));
                self.checked.remove(&path);
                self.own.remove(&path);
                self.change(&path, None, false);
                let empty = PublishDiagnosticsParams {
                    uri: params.text_document.uri,
                    diagnostics: Vec::new(),
                    version: None,
                };
                self.say("textDocument/publishDiagnostics", json!(empty));
                self.changed();
            }
            "workspace/didChangeWatchedFiles" => {
                let Some(params) = read::<DidChangeWatchedFilesParams>(params) else {
                    return;
                };
                let is_many = params.changes.len() > MANY;
                for change in params.changes {
                    let Some(path) = self
                        .names
                        .path(&change.uri)
                        .filter(|it| !self.documents.contains_key(it))
                    else {
                        continue;
                    };
                    let is_source = path
                        .extension()
                        .is_some_and(|it| it == "rt" || it == "rs" || it == "antt");
                    if is_many || !is_source || change.typ != FileChangeType::CHANGED {
                        self.reload();
                    } else {
                        self.change(&path, None, true);
                        self.changed();
                    }
                }
            }
            "workspace/didChangeWorkspaceFolders" => {
                let Some(params) = read::<lsp_types::DidChangeWorkspaceFoldersParams>(params)
                else {
                    return;
                };
                let names = Arc::make_mut(&mut self.names);
                for folder in &params.event.removed {
                    let path = world::path_of(&folder.uri).map(|it| names.add_root(&it));
                    self.roots.retain(|it| Some(it) != path.as_ref());
                }
                for folder in &params.event.added {
                    self.roots
                        .extend(world::path_of(&folder.uri).map(|it| names.add_root(&it)));
                }
                self.reload();
            }
            "$/cancelRequest" => {
                let id = match &params["id"] {
                    Value::Number(number) => number
                        .as_i64()
                        .and_then(|it| i32::try_from(it).ok())
                        .map(RequestId::from),
                    Value::String(text) => Some(RequestId::from(text.clone())),
                    _ => None,
                };
                let Some(id) = id.filter(|it| self.pending.contains(it)) else {
                    return;
                };
                if let Some(at) = self.waiting.iter().position(|it| it.id == id) {
                    self.waiting.remove(at);
                    self.respond(refusal(id, ErrorCode::RequestCanceled, "canceled"));
                } else {
                    self.cancelled.lock().unwrap().insert(id);
                }
            }
            _ => {}
        }
    }

    fn request(&mut self, request: Request) {
        self.pending.insert(request.id.clone());
        if self.is_loaded {
            self.answer(request)
        } else {
            self.waiting.push(request)
        }
    }

    /// Sends a request to a worker thread, with a snapshot of the workspace.
    fn answer(&mut self, request: Request) {
        let (world, events, official, client) = (
            self.world(),
            self.events.clone(),
            self.official.clone(),
            self.client,
        );
        let cancelled = self.cancelled.clone();
        let job = move || {
            let id = request.id.clone();
            if cancelled.lock().unwrap().contains(&id) {
                drop(world);
                _ = events.send(Event::Answered(refusal(
                    id,
                    ErrorCode::RequestCanceled,
                    "canceled",
                )));
                return;
            }
            let answer = std::panic::catch_unwind(AssertUnwindSafe(|| {
                requests::answer(world, &request, client, &official)
            }));
            let event = match answer {
                Ok(Ok(Ok(value))) => Event::Answered(Response::new_ok(id, value)),
                Ok(Ok(Err(error))) => Event::Answered(refusal(id, error.0, &error.1)),
                Ok(Err(_)) => Event::Again(request),
                Err(_) => {
                    Event::Answered(refusal(id, ErrorCode::InternalError, "the analysis failed"))
                }
            };
            _ = events.send(event);
        };
        _ = self.jobs.send(Box::new(job));
    }

    fn respond(&mut self, response: Response) {
        self.pending.remove(&response.id);
        self.cancelled.lock().unwrap().remove(&response.id);
        _ = self.editor.send(response.into());
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Loaded(it) => self.loaded(it.0, it.1, it.2),
            Event::Answered(response) => self.respond(response),
            Event::Again(request) => self.answer(request),
            Event::CheckAgain => self.changed(),
            Event::Diagnosed {
                path,
                generation,
                found,
            } => {
                if generation == self.generation && self.documents.contains_key(&path) {
                    self.own.insert(path.clone(), found);
                    self.publish(&path);
                }
            }
        }
    }

    // The diagnostics.

    fn check(&mut self) {
        if !self.is_loaded {
            return;
        }
        for path in self.documents.keys() {
            let (world, events, path, generation) = (
                self.world(),
                self.events.clone(),
                path.clone(),
                self.generation,
            );
            let job = move || {
                let checked = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    world.text(&path).map(|it| check::check(&world, &it))
                }));
                drop(world);
                _ = events.send(match checked {
                    Ok(Some(Ok(found))) => Event::Diagnosed {
                        path,
                        generation,
                        found,
                    },
                    Ok(Some(Err(_))) => Event::CheckAgain,
                    _ => Event::Diagnosed {
                        path,
                        generation,
                        found: Vec::new(),
                    },
                });
            };
            _ = self.jobs.send(Box::new(job));
        }
    }

    fn official(&mut self, mut checked: Checked) {
        let Some(document) = self
            .documents
            .get(&checked.path)
            .filter(|it| it.text == checked.text)
        else {
            return;
        };
        if self.encoding == Encoding::Utf8 {
            let lines = Lines::new(&document.text);
            for it in &mut checked.diagnostics {
                let place = |at| {
                    lines.position(
                        &document.text,
                        lines.offset(&document.text, at, Encoding::Utf16),
                        Encoding::Utf8,
                    )
                };
                it.range = lsp_types::Range {
                    start: place(it.range.start),
                    end: place(it.range.end),
                };
            }
        }
        for it in &mut checked.diagnostics {
            it.source = Some("antt".into());
        }
        let path = checked.path.clone();
        self.checked.insert(path.clone(), checked);
        self.publish(&path);
    }

    fn publish(&self, path: &std::path::Path) {
        let Some(document) = self.documents.get(path) else {
            return;
        };
        let mut diagnostics = self.own.get(path).cloned().unwrap_or_default();
        if let Some(checked) = self.checked.get(path).filter(|it| it.text == document.text) {
            diagnostics.extend(checked.diagnostics.iter().cloned());
        }
        let params = PublishDiagnosticsParams {
            uri: document.address.clone(),
            diagnostics,
            version: Some(document.version),
        };
        self.say("textDocument/publishDiagnostics", json!(params));
    }
}

fn refusal(id: RequestId, code: ErrorCode, message: &str) -> Response {
    Response::new_err(id, code as i32, message.to_owned())
}
