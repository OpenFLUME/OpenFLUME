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

/// `window.localStorage` (the keys the TypeScript build used).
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

/// Open the browser's file picker (a hidden `<input type=file>`) and answer
/// `reply` with what `finish` makes of the files read, or with Cancel when
/// the picker is dismissed (the input's `cancel` event).  The browser runs
/// the handlers from its event loop, after this call has returned.
fn pick_files(
    accept: &str,
    multiple: bool,
    reply: DialogReply,
    finish: impl FnOnce(Vec<Result<OpenedFile, String>>) -> FileReply + 'static,
) {
    let Some(input) = window()
        .and_then(|w| w.document())
        .and_then(|d| d.create_element("input").ok())
        .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        reply.send(FileReply::Cancelled);
        return;
    };
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(multiple);
    // `change` and `cancel` race for the one reply; the first one takes it.
    let slot = Rc::new(Cell::new(Some(reply)));
    let on_cancel = {
        let slot = slot.clone();
        Closure::once_into_js(move || {
            if let Some(reply) = slot.take() {
                reply.send(FileReply::Cancelled);
            }
        })
    };
    let input_for_cb = input.clone();
    let on_change = Closure::once_into_js(move || {
        let Some(reply) = slot.take() else {
            return;
        };
        let files: Vec<web_sys::File> = input_for_cb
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
    });
    input.set_onchange(Some(on_change.unchecked_ref()));
    let _ = input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref());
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
        StartupArgs { example }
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
