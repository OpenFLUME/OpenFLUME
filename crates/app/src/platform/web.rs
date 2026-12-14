//! Web platform: `localStorage`, Blob downloads and a hidden file input.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use super::{OpenedFile, PickedFiles, Platform, SaveOutcome, StartupArgs};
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
pub struct WebPlatform {
    opened: Rc<RefCell<Option<Result<OpenedFile, String>>>>,
    imported: Rc<RefCell<Option<PickedFiles>>>,
}

impl WebPlatform {
    pub fn new() -> Self {
        WebPlatform::default()
    }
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

    fn save_text(
        &self,
        suggested_name: &str,
        contents: &str,
        _filter: &str,
        _ext: &str,
    ) -> SaveOutcome {
        match download(suggested_name, contents) {
            Ok(()) => SaveOutcome::Saved("downloads".into()),
            Err(e) => SaveOutcome::Failed(e),
        }
    }

    fn request_open_model(&self, ctx: &egui::Context) {
        let Some(document) = window().and_then(|w| w.document()) else {
            return;
        };
        let Ok(element) = document.create_element("input") else {
            return;
        };
        let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>() else {
            return;
        };
        input.set_type("file");
        input.set_accept(".fn,.json");
        let slot = self.opened.clone();
        let ctx = ctx.clone();
        let input_for_cb = input.clone();
        let on_change = Closure::once_into_js(move || {
            let Some(file) = input_for_cb.files().and_then(|f| f.get(0)) else {
                return;
            };
            let name = file.name();
            wasm_bindgen_futures::spawn_local(async move {
                let result = match wasm_bindgen_futures::JsFuture::from(file.text()).await {
                    Ok(text) => Ok(OpenedFile {
                        name,
                        text: text.as_string().unwrap_or_default(),
                    }),
                    Err(_) => Err("cannot read the selected file".to_string()),
                };
                *slot.borrow_mut() = Some(result);
                ctx.request_repaint();
            });
        });
        input.set_onchange(Some(on_change.unchecked_ref()));
        input.click();
    }

    fn take_opened(&self) -> Option<Result<OpenedFile, String>> {
        self.opened.borrow_mut().take()
    }

    fn request_import_components(&self, ctx: &egui::Context) {
        let Some(document) = window().and_then(|w| w.document()) else {
            return;
        };
        let Ok(element) = document.create_element("input") else {
            return;
        };
        let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>() else {
            return;
        };
        input.set_type("file");
        input.set_accept(".rhai");
        input.set_multiple(true);
        let slot = self.imported.clone();
        let ctx = ctx.clone();
        let input_for_cb = input.clone();
        let on_change = Closure::once_into_js(move || {
            let Some(list) = input_for_cb.files() else {
                return;
            };
            let files: Vec<web_sys::File> =
                (0..list.length()).filter_map(|i| list.get(i)).collect();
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
                *slot.borrow_mut() = Some(out);
                ctx.request_repaint();
            });
        });
        input.set_onchange(Some(on_change.unchecked_ref()));
        input.click();
    }

    fn take_imported(&self) -> Option<PickedFiles> {
        self.imported.borrow_mut().take()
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
