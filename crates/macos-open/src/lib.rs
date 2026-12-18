//! The files the macOS Finder asks OpenFLUME to open.
//!
//! A double-click on a `.fn` file, **Open With**, or `open -a OpenFLUME
//! model.fn` does not reach the program as an argument on macOS. The system
//! sends the running app an Apple Event (`kAEOpenDocuments`), at launch and
//! later. winit 0.30 installs its own application delegate and forwards no
//! such event, so this crate registers a handler for it with the Apple Event
//! Manager and puts the file paths in a queue ([`take`]) that the editor
//! drains every frame.
//!
//! This is the workspace's only crate that may use `unsafe` (AGENTS.md):
//! calling Objective-C needs it. It does exactly two things: register one
//! notification observer and one Apple Event handler. On every other target
//! it compiles to the queue alone, and [`install`] does nothing.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Called when files arrive, from the main thread (the editor repaints).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The paths received and not yet taken, in arrival order, and who to wake.
#[derive(Default)]
pub struct OpenQueue {
    paths: Mutex<Vec<PathBuf>>,
    wake: Mutex<Option<Waker>>,
}

impl OpenQueue {
    pub const fn new() -> Self {
        OpenQueue {
            paths: Mutex::new(Vec::new()),
            wake: Mutex::new(None),
        }
    }

    /// Add the paths of one open request and wake the editor.
    pub fn push(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let added = {
            let mut queue = self.paths.lock().unwrap_or_else(|e| e.into_inner());
            let before = queue.len();
            queue.extend(paths);
            queue.len() > before
        };
        // Outside the lock: the waker may call back into `take`.
        let wake = self.wake.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let (true, Some(wake)) = (added, wake) {
            wake();
        }
    }

    /// Everything received since the last call.
    pub fn take(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.paths.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Who to call when paths arrive (replaces an earlier waker).
    pub fn set_waker(&self, wake: Waker) {
        *self.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(wake);
    }
}

/// The process-wide queue the Apple Event handler fills.
static INBOX: OpenQueue = OpenQueue::new();

/// The paths the system asked to open since the last call.
pub fn take() -> Vec<PathBuf> {
    INBOX.take()
}

/// Wake the editor when paths arrive.
pub fn set_waker(wake: Waker) {
    INBOX.set_waker(wake);
}

/// Start listening. Call once on the main thread before the event loop runs
/// (eframe's `event_loop_builder` hook): the launch's open request is
/// dispatched while the application finishes launching. A no-op off macOS,
/// or off the main thread.
pub fn install() {
    #[cfg(target_os = "macos")]
    macos::install();
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
    use objc2_foundation::{
        MainThreadMarker, NSAppleEventDescriptor, NSAppleEventManager, NSNotification,
        NSNotificationCenter,
    };

    /// Four-character codes of the Apple Event (`AE/AppleEvents.h`).
    const K_CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
    const K_AE_OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
    const KEY_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and the class
        // adds no instance variables and overrides no NSObject method.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "OpenFLUMEOpenDocumentsHandler"]
        struct OpenDocumentsHandler;

        impl OpenDocumentsHandler {
            /// AppKit installs its own Apple Event handlers before this
            /// notification and dispatches the launch's open request after
            /// it, so a handler set here replaces AppKit's and sees that
            /// request (Apple's NSAppleEventManager documentation).
            // SAFETY: the signature is the notification observer's,
            // `- (void)name:(NSNotification *)n`.
            #[unsafe(method(applicationWillFinishLaunching:))]
            fn will_finish_launching(&self, _notification: &NSNotification) {
                let manager = NSAppleEventManager::sharedAppleEventManager();
                // SAFETY: `self` is never deallocated (`install` leaks it),
                // and the selector names the method below, whose signature
                // is the handler's, `- (void)h:(NSAppleEventDescriptor *)e
                // withReply:(NSAppleEventDescriptor *)r`.
                unsafe {
                    manager.setEventHandler_andSelector_forEventClass_andEventID(
                        self,
                        sel!(handleOpenDocuments:withReply:),
                        K_CORE_EVENT_CLASS,
                        K_AE_OPEN_DOCUMENTS,
                    );
                }
            }

            // SAFETY: the Apple Event handler's signature (see above).
            #[unsafe(method(handleOpenDocuments:withReply:))]
            fn handle_open_documents(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                super::INBOX.push(file_paths(event));
            }
        }
    );

    /// The file paths in the event's direct object: a list of file URLs, or
    /// a single one.
    fn file_paths(event: &NSAppleEventDescriptor) -> Vec<std::path::PathBuf> {
        let Some(direct) = event.paramDescriptorForKeyword(KEY_DIRECT_OBJECT) else {
            return Vec::new();
        };
        let path = |d: &NSAppleEventDescriptor| d.fileURLValue().and_then(|u| u.to_file_path());
        let count = direct.numberOfItems();
        if count == 0 {
            return path(&direct).into_iter().collect();
        }
        // Apple Event lists are 1-based.
        (1..=count)
            .filter_map(|i| direct.descriptorAtIndex(i))
            .filter_map(|d| path(&d))
            .collect()
    }

    impl OpenDocumentsHandler {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's designated initializer, on a fresh allocation.
            unsafe { msg_send![super(this), init] }
        }
    }

    pub(super) fn install() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let handler = OpenDocumentsHandler::new(mtm);
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: the handler outlives the registration (leaked below), the
        // selector is its one-argument observer method, and the name is
        // AppKit's constant (an immutable NSString static).
        unsafe {
            center.addObserver_selector_name_object(
                &handler,
                sel!(applicationWillFinishLaunching:),
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
            );
        }
        // One handler for the life of the process: the notification center
        // and the Apple Event Manager hold it unretained.
        std::mem::forget(handler);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn paths_arrive_in_order_and_are_taken_once() {
        let q = OpenQueue::new();
        assert!(q.take().is_empty());
        q.push([PathBuf::from("/m/a.fn"), PathBuf::from("/m/b.fn")]);
        q.push([PathBuf::from("/m/c.fn")]);
        assert_eq!(
            q.take(),
            ["/m/a.fn", "/m/b.fn", "/m/c.fn"].map(PathBuf::from)
        );
        assert!(q.take().is_empty());
    }

    #[test]
    fn the_waker_runs_once_per_request_that_brought_paths() {
        let q = OpenQueue::new();
        q.push([PathBuf::from("/early.fn")]); // before a waker: queued only
        let calls = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        q.set_waker(Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        q.push([PathBuf::from("/a.fn"), PathBuf::from("/b.fn")]);
        q.push(Vec::new());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(q.take().len(), 3);
    }

    #[test]
    fn a_waker_may_drain_the_queue() {
        let q = Arc::new(OpenQueue::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (qq, s) = (Arc::clone(&q), Arc::clone(&seen));
        q.set_waker(Arc::new(move || s.lock().unwrap().extend(qq.take())));
        q.push([PathBuf::from("/x.fn")]);
        assert_eq!(*seen.lock().unwrap(), [PathBuf::from("/x.fn")]);
    }
}
