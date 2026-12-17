//! Web solver backend: a dedicated Web Worker running this crate's own wasm.
//!
//! # Why a worker, and not time slices
//!
//! The solver is a blocking, synchronous call: it cannot be suspended halfway
//! and resumed from an `async` task, so "chunking" a solve on the page's thread
//! is not possible without rewriting the numerics as a resumable state machine.
//! The only way to keep the page responsive is a second thread, which on the
//! web means a Worker.  The worker is the same crate built as a second wasm
//! binary (`openflume-worker`, `trunk` `data-type="worker"`); it receives the
//! preflighted config as JSON and posts back [`WorkerMessage`]s as JSON.
//!
//! Tradeoffs: the worker is a second wasm module to download and instantiate
//! (it carries the solver and the 3.2 MB HEOS fluid data, which the page's
//! own module does not link: the linker drops it there), a solve pays one
//! JSON round trip of the config and result, and cancellation cannot be cooperative (no shared memory without
//! cross-origin isolation), so Cancel **terminates the worker** — as the
//! TypeScript app did — and the partial data is the last live progress report.
//! A worker is created per page (pre-warmed after the first frame, so the
//! first Run does not wait for the second wasm download), reused between jobs,
//! and replaced only after a cancel or a crash.  An ordinary solver error
//! (non-convergence, a rejected fluid state) is a normal reply from a healthy
//! worker and keeps it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent, Worker};

use super::Waker;
use crate::state::solve::{
    PROGRESS_INTERVAL_MS, RunJob, WorkerMessage, WorkerRequest, execute_solve,
};
use crate::state::solver_runner::{JobEvent, RunEvent, SolveBackend};

/// The loader shim `trunk` emits for the worker bin (`data-loader-shim`).
const WORKER_URL: &str = "./openflume-worker_loader.js";

/// The worker's `onmessage` / `onerror` closures must be `'static`, so the
/// state they share with the backend is `Rc<RefCell<…>>` / `Rc<Cell<…>>`.
/// No borrow can overlap another: the browser runs the closures from its
/// event loop, never while backend code is on the stack (`post_message` only
/// queues), and every borrow ends within the statement that takes it.
type Inbox = Rc<RefCell<VecDeque<JobEvent>>>;

/// Handshake state shared with the worker's message handler.  A message posted
/// to a worker before its `onmessage` handler exists is lost, and the worker
/// installs it only after its wasm has instantiated, so a request waits for the
/// worker's `Ready` message.
#[derive(Default)]
struct Handshake {
    ready: bool,
    pending: Option<String>,
}

pub struct WorkerBackend {
    wake: Waker,
    inbox: Inbox,
    worker: Option<Worker>,
    handshake: Rc<RefCell<Handshake>>,
    /// Keeps the `onmessage` / `onerror` closures alive.
    _handlers: Vec<Closure<dyn FnMut(MessageEvent)>>,
    current: Rc<RefCell<Option<u64>>>,
    /// The worker failed to load, trapped, or could not be posted to: it is
    /// replaced before the next job.
    crashed: Rc<Cell<bool>>,
}

impl WorkerBackend {
    pub fn new(wake: Waker) -> Self {
        WorkerBackend {
            wake,
            inbox: Rc::default(),
            worker: None,
            handshake: Rc::default(),
            _handlers: Vec::new(),
            current: Rc::default(),
            crashed: Rc::default(),
        }
    }

    fn ensure_worker(&mut self) -> Result<&Worker, String> {
        if self.crashed.get() {
            self.discard_worker();
        }
        if self.worker.is_none() {
            let worker = Worker::new(WORKER_URL)
                .map_err(|e| format!("could not start the solver worker: {e:?}"))?;
            let inbox = self.inbox.clone();
            let current = self.current.clone();
            let wake = self.wake.clone();
            let handshake = self.handshake.clone();
            *handshake.borrow_mut() = Handshake::default();
            let crashed = self.crashed.clone();
            let post_to = worker.clone();
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
                let Some(text) = ev.data().as_string() else {
                    return;
                };
                let message = serde_json::from_str::<WorkerMessage>(&text);
                // `Ready` arrives with no job when the worker was pre-warmed.
                if let Ok(WorkerMessage::Ready) = message {
                    let mut h = handshake.borrow_mut();
                    h.ready = true;
                    if let Some(request) = h.pending.take()
                        && let Err(e) =
                            post_to.post_message(&wasm_bindgen::JsValue::from_str(&request))
                    {
                        crashed.set(true);
                        if let Some(job) = *current.borrow() {
                            inbox.borrow_mut().push_back(JobEvent {
                                job,
                                event: RunEvent::Error(format!(
                                    "could not post to the solver worker: {e:?}"
                                )),
                            });
                            wake();
                        }
                    }
                    return;
                }
                let Some(job) = *current.borrow() else {
                    return;
                };
                let event = match message {
                    Ok(WorkerMessage::Ready) => return,
                    Ok(WorkerMessage::Progress { payload }) => RunEvent::Progress(payload),
                    Ok(WorkerMessage::Done { result }) => RunEvent::Done(result),
                    // A solver error is the worker's normal reply to a model
                    // that does not solve; the worker stays.
                    Ok(WorkerMessage::Error { message }) => RunEvent::Error(message),
                    Err(e) => {
                        crashed.set(true);
                        RunEvent::Error(format!("malformed solver message: {e}"))
                    }
                };
                inbox.borrow_mut().push_back(JobEvent { job, event });
                wake();
            });
            worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            let inbox = self.inbox.clone();
            let current = self.current.clone();
            let wake = self.wake.clone();
            let crashed = self.crashed.clone();
            let on_error = Closure::<dyn FnMut(MessageEvent)>::new(move |_ev: MessageEvent| {
                crashed.set(true);
                if let Some(job) = *current.borrow() {
                    inbox.borrow_mut().push_back(JobEvent {
                        job,
                        event: RunEvent::Error(
                            "the solver worker failed to load or crashed".into(),
                        ),
                    });
                    wake();
                }
            });
            worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
            worker.set_onmessageerror(Some(on_error.as_ref().unchecked_ref()));
            self._handlers.push(on_message);
            self._handlers.push(on_error);
            self.worker = Some(worker);
        }
        Ok(self.worker.as_ref().expect("just created"))
    }

    fn discard_worker(&mut self) {
        if let Some(w) = self.worker.take() {
            w.terminate();
        }
        self._handlers.clear();
        *self.handshake.borrow_mut() = Handshake::default();
        self.crashed.set(false);
    }
}

impl SolveBackend for WorkerBackend {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        let request = serde_json::to_string(&WorkerRequest::Run {
            config: Box::new(job.config),
            mode: job.mode,
        })
        .map_err(|e| e.to_string())?;
        *self.current.borrow_mut() = Some(job.id);
        let worker = self.ensure_worker()?.clone();
        let mut h = self.handshake.borrow_mut();
        if h.ready {
            worker
                .post_message(&wasm_bindgen::JsValue::from_str(&request))
                .map_err(|e| {
                    self.crashed.set(true);
                    format!("could not post to the solver worker: {e:?}")
                })
        } else {
            h.pending = Some(request);
            Ok(())
        }
    }

    fn poll(&mut self) -> Vec<JobEvent> {
        let events: Vec<JobEvent> = self.inbox.borrow_mut().drain(..).collect();
        if self.crashed.get() {
            // A worker that failed to load or trapped may be wedged.
            self.discard_worker();
        }
        events
    }

    fn prewarm(&mut self) {
        // A failure here resurfaces, with its message, on the first Run.
        let _ = self.ensure_worker();
    }

    fn cancel(&mut self, job: u64) {
        // No shared memory: stop the worker and report the job as cancelled.
        self.discard_worker();
        self.inbox.borrow_mut().push_back(JobEvent {
            job,
            event: RunEvent::Cancelled,
        });
        (self.wake)();
    }
}

/// The worker side: answer `run` requests until terminated.
pub fn run_worker() {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let post_scope = scope.clone();
    let post = move |m: &WorkerMessage| {
        if let Ok(text) = serde_json::to_string(m) {
            let _ = post_scope.post_message(&wasm_bindgen::JsValue::from_str(&text));
        }
    };
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new({
        let post = post.clone();
        move |ev: MessageEvent| {
            let Some(text) = ev.data().as_string() else {
                return;
            };
            match serde_json::from_str::<WorkerRequest>(&text) {
                Ok(WorkerRequest::Run { config, mode }) => {
                    let outcome =
                        execute_solve(&config, mode, None, PROGRESS_INTERVAL_MS, &mut |payload| {
                            post(&WorkerMessage::Progress { payload })
                        });
                    post(&match outcome {
                        Ok(result) => WorkerMessage::Done { result },
                        Err(message) => WorkerMessage::Error { message },
                    });
                }
                Err(e) => post(&WorkerMessage::Error {
                    message: format!("malformed solver request: {e}"),
                }),
            }
        }
    });
    scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    post(&WorkerMessage::Ready);
}
