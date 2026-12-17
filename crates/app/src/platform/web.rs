//! Web platform: `localStorage`, Blob downloads and a hidden file input.

use std::cell::Cell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use super::{DialogReply, FileReply, FileRequest, OpenedFile, Platform, StartupArgs};
use crate::state::persistence::{Storage, StorageError};

fn window() -> Option<web_sys::Window> {
    web_sys::window()
}

/// `window.localStorage` (the keys OpenFLUME 0.2–0.4 used).
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalStorageBackend;

impl LocalStorageBackend {
    fn storage() -> Option<web_sys::Storage> {
        window()?.local_storage().ok().flatten()
    }
}

impl Storage for LocalStorageBackend {
    fn get(&self, key: &str) -> Option<String> {
        Self::storage()?.get_item(key).ok().flatten()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let storage =
            Self::storage().ok_or_else(|| StorageError("localStorage is unavailable".into()))?;
        // Quota errors surface here; the in-memory model is unaffected.
        storage
            .set_item(key, value)
            .map_err(|_| StorageError("localStorage refused the write (quota?)".into()))
    }

    fn remove(&self, key: &str) {
        if let Some(s) = Self::storage() {
            let _ = s.remove_item(key);
        }
    }
}

#[derive(Default)]
pub struct WebPlatform;

impl WebPlatform {
    pub fn new() -> Self {
        WebPlatform
    }
}

/// What one open file picker answers with (finish: what to make of the
/// files read).
type Finish = Box<dyn FnOnce(Vec<Result<OpenedFile, String>>) -> FileReply>;

/// One open file picker: its watch (`super::picker`), the reply it owes
/// and the window listeners to remove once it has answered.  `Cell`s only:
/// no borrow is ever held.
struct Picker {
    win: web_sys::Window,
    input: web_sys::HtmlInputElement,
    watch: Cell<super::picker::PickerWatch>,
    reply: Cell<Option<DialogReply>>,
    finish: Cell<Option<Finish>>,
    listeners: Cell<Option<(js_sys::Function, js_sys::Function)>>,
}

impl Picker {
    fn on(self: &Rc<Self>, event: super::picker::PickerEvent) {
        use super::picker::{FOCUS_GRACE_MS, PickerAction, PickerEvent};
        let mut w = self.watch.get();
        let action = w.on(event);
        self.watch.set(w);
        if w.is_settled()
            && let Some((blur, focus)) = self.listeners.take()
        {
            let _ = self.win.remove_event_listener_with_callback("blur", &blur);
            let _ = self
                .win
                .remove_event_listener_with_callback("focus", &focus);
        }
        match action {
            PickerAction::Nothing => {}
            PickerAction::Cancel => {
                if let Some(reply) = self.reply.take() {
                    reply.send(FileReply::Cancelled);
                }
            }
            PickerAction::ArmTimer { .. } => {
                let me = self.clone();
                let fire = Closure::once_into_js(move || {
                    me.on(PickerEvent::Timer {
                        at_ms: js_sys::Date::now(),
                    })
                });
                let _ = self
                    .win
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        fire.unchecked_ref(),
                        FOCUS_GRACE_MS as i32,
                    );
            }
            PickerAction::ReadFiles => {
                let (Some(reply), Some(finish)) = (self.reply.take(), self.finish.take()) else {
                    return;
                };
                let files: Vec<web_sys::File> = self
                    .input
                    .files()
                    .map(|list| (0..list.length()).filter_map(|i| list.get(i)).collect())
                    .unwrap_or_default();
                wasm_bindgen_futures::spawn_local(async move {
                    let mut out = Vec::new();
                    for file in files {
                        let name = file.name();
                        out.push(
                            match wasm_bindgen_futures::JsFuture::from(file.text()).await {
                                Ok(text) => Ok(OpenedFile {
                                    name,
                                    text: text.as_string().unwrap_or_default(),
                                }),
                                Err(_) => Err(format!("cannot read {name}")),
                            },
                        );
                    }
                    reply.send(finish(out));
                });
            }
        }
    }
}

/// Open the browser's file picker (a hidden `<input type=file>`) and answer
/// `reply` once: with what `finish` makes of the files read, or with Cancel
/// on the input's `cancel` event or, for a browser without it, when the
/// page regains focus and no `change` follows (`super::picker`).  The
/// browser runs the handlers from its event loop, after this call returns.
fn pick_files(
    accept: &str,
    multiple: bool,
    reply: DialogReply,
    finish: impl FnOnce(Vec<Result<OpenedFile, String>>) -> FileReply + 'static,
) {
    use super::picker::{PickerEvent, PickerWatch};
    let (Some(win), Some(input)) = (
        window(),
        window()
            .and_then(|w| w.document())
            .and_then(|d| d.create_element("input").ok())
            .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok()),
    ) else {
        reply.send(FileReply::Cancelled);
        return;
    };
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(multiple);
    let picker = Rc::new(Picker {
        win: win.clone(),
        input: input.clone(),
        watch: Cell::new(PickerWatch::default()),
        reply: Cell::new(Some(reply)),
        finish: Cell::new(Some(Box::new(finish))),
        listeners: Cell::new(None),
    });
    let listener = |event: fn() -> PickerEvent| {
        let picker = picker.clone();
        Closure::<dyn FnMut()>::new(move || picker.on(event())).into_js_value()
    };
    let on_change = listener(|| PickerEvent::Change);
    let on_cancel = listener(|| PickerEvent::Cancel);
    let on_blur = listener(|| PickerEvent::Blur);
    let on_focus = listener(|| PickerEvent::Focus {
        at_ms: js_sys::Date::now(),
    });
    let _ = input.add_event_listener_with_callback("change", on_change.unchecked_ref());
    let _ = input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref());
    let _ = win.add_event_listener_with_callback("blur", on_blur.unchecked_ref());
    let _ = win.add_event_listener_with_callback("focus", on_focus.unchecked_ref());
    picker
        .listeners
        .set(Some((on_blur.unchecked_into(), on_focus.unchecked_into())));
    input.click();
}

fn download(file_name: &str, contents: &str) -> Result<(), String> {
    let document = window().and_then(|w| w.document()).ok_or("no document")?;
    let parts = js_sys::Array::of1(&JsValue::from_str(contents));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/plain;charset=utf-8");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options)
        .map_err(|_| "cannot create a Blob")?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)
        .map_err(|_| "cannot create an object URL")?;
    let anchor: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(|_| "cannot create a link")?
        .dyn_into()
        .map_err(|_| "not an anchor")?;
    anchor.set_href(&url);
    anchor.set_download(file_name);
    let body = document.body().ok_or("no body")?;
    let _ = body.append_child(&anchor);
    anchor.click();
    let _ = body.remove_child(&anchor);
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

impl Platform for WebPlatform {
    fn solver_backend(
        &self,
        wake: super::Waker,
    ) -> Box<dyn crate::state::solver_runner::SolveBackend> {
        Box::new(super::solve_web::WorkerBackend::new(wake))
    }

    fn storage(&self) -> Box<dyn Storage> {
        Box::new(LocalStorageBackend)
    }

    fn open_dialog(&self, request: FileRequest, reply: DialogReply) {
        match request {
            FileRequest::OpenModel => pick_files(".fn,.json", false, reply, |files| {
                match files.into_iter().next() {
                    Some(file) => FileReply::Opened(file),
                    None => FileReply::Cancelled,
                }
            }),
            FileRequest::ImportComponents => pick_files(".rhai", true, reply, FileReply::Imported),
            // A download needs no dialog: it is answered at once.
            FileRequest::Save {
                suggested_name,
                contents,
                ..
            } => reply.send(FileReply::Saved(
                download(&suggested_name, &contents).map(|()| "downloads".to_string()),
            )),
            FileRequest::LibraryFolder => reply.send(FileReply::Cancelled),
        }
    }

    fn startup_args(&self) -> StartupArgs {
        let hash = window()
            .and_then(|w| w.location().hash().ok())
            .unwrap_or_default();
        let example = hash
            .trim_start_matches('#')
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, v)| *k == "example" && !v.is_empty())
            .map(|(_, v)| v.to_string());
        StartupArgs {
            example,
            file: None,
        }
    }

    fn clear_startup_link(&self) {
        if let Some(w) = window()
            && let Ok(history) = w.history()
        {
            let loc = w.location();
            let path = format!(
                "{}{}",
                loc.pathname().unwrap_or_default(),
                loc.search().unwrap_or_default()
            );
            let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
        }
    }
}
