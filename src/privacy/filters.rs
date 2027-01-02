// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/filters.rs
// Description: Compiles WebKit content rules into cached binary rule stores.
//              Matching happens inside WebKit's own processes, before a
//              request reaches the network.
// ============================================================================

use std::collections::HashSet;
use std::ffi::CString;
use std::ptr;
use std::rc::Rc;

use gtk::gio::ffi as gio_ffi;
use gtk::glib::{self, translate::*};
use webkit2gtk::{UserContentManager, ffi};

/// A compiled rule list.
pub struct Filter(ptr::NonNull<ffi::WebKitUserContentFilter>);

impl Filter {
    pub fn apply(&self, manager: &UserContentManager) {
        // SAFETY: both pointers are live GObject/boxed instances.
        unsafe { ffi::webkit_user_content_manager_add_filter(manager.to_glib_none().0, self.0.as_ptr()) }
    }
}

impl Drop for Filter {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { ffi::webkit_user_content_filter_unref(self.0.as_ptr()) }
    }
}

type Done = Box<dyn FnOnce(Result<Filter, String>)>;

unsafe extern "C" fn saved(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut gio_ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    // SAFETY: `data` is the box leaked in `compile`, and this runs exactly once.
    unsafe {
        let done: Box<Done> = Box::from_raw(data.cast());
        let mut error = ptr::null_mut();
        let filter = ffi::webkit_user_content_filter_store_save_finish(source.cast(), result, &mut error);
        done(match ptr::NonNull::new(filter) {
            Some(filter) => Ok(Filter(filter)),
            None if !error.is_null() => Err(glib::Error::from_glib_full(error).to_string()),
            None => Err("unknown content filter error".to_string()),
        });
    }
}

unsafe extern "C" fn loaded(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut gio_ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    // SAFETY: `data` is the box leaked in `load_or_compile`; this runs once.
    unsafe {
        let done: Box<Done> = Box::from_raw(data.cast());
        let mut error = ptr::null_mut();
        let filter = ffi::webkit_user_content_filter_store_load_finish(source.cast(), result, &mut error);
        if !error.is_null() {
            glib::ffi::g_error_free(error);
        }
        done(ptr::NonNull::new(filter).map(Filter).ok_or_else(|| "not compiled yet".to_string()));
    }
}

/// Computes the deterministic store key for `(name, rules)`.
pub fn store_key(name: &str, rules: &str) -> String {
    format!("{name}-{}", super::filter_lists::fnv1a_128_hex(rules.as_bytes()))
}

/// Reuses the list compiled from identical rules on an earlier launch, which
/// keeps startup from waiting on the rule compiler.
pub fn load_or_compile(
    dir: &std::path::Path,
    name: &str,
    rules: String,
    done: impl FnOnce(Result<Filter, String>) + 'static,
) {
    let id = store_key(name, &rules);
    load_or_compile_id(dir, &id, rules, done);
}

fn load_or_compile_id(
    dir: &std::path::Path,
    id: &str,
    rules: String,
    done: impl FnOnce(Result<Filter, String>) + 'static,
) {
    let (Some(path), Ok(key)) = (dir.to_str().and_then(|d| CString::new(d).ok()), CString::new(id)) else {
        return done(Err("invalid filter store path".to_string()));
    };
    let dir_buf = dir.to_path_buf();
    let id_owned = id.to_string();
    let fallback: Box<Done> = Box::new(Box::new(move |result: Result<Filter, String>| match result {
        Ok(filter) => done(Ok(filter)),
        Err(_) => compile(&dir_buf, &id_owned, rules, done),
    }));
    // SAFETY: the store is kept alive by the pending operation; `loaded`
    // reclaims `fallback`.
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(path.as_ptr());
        ffi::webkit_user_content_filter_store_load(
            store,
            key.as_ptr(),
            ptr::null_mut(),
            Some(loaded),
            Box::into_raw(fallback).cast(),
        );
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}

/// Loads already-compiled filters strictly from disk without recompiling.
/// Returns `Err` with the first missing/corrupt key so the caller can rebuild.
pub fn load_existing_many(
    dir: &std::path::Path,
    keys: Vec<String>,
    done: impl FnOnce(Result<Vec<Filter>, String>) + 'static,
) {
    let dir = dir.to_path_buf();
    let done = Rc::new(std::cell::RefCell::new(Some(done)));
    load_existing_seq(dir, keys, Vec::new(), done);
}

fn load_existing_seq(
    dir: std::path::PathBuf,
    mut remaining: Vec<String>,
    mut filters: Vec<Filter>,
    done: Rc<std::cell::RefCell<Option<impl FnOnce(Result<Vec<Filter>, String>) + 'static>>>,
) {
    if remaining.is_empty() {
        if let Some(cb) = done.borrow_mut().take() {
            cb(Ok(filters));
        }
        return;
    }
    let key = remaining.remove(0);
    let (Some(path), Ok(c_key)) = (dir.to_str().and_then(|d| CString::new(d).ok()), CString::new(key.as_str())) else {
        if let Some(cb) = done.borrow_mut().take() {
            cb(Err(format!("invalid filter key: {key}")));
        }
        return;
    };
    let dir_next = dir.clone();
    let missing_label = key.clone();
    let handler: Box<Done> = Box::new(Box::new(move |result: Result<Filter, String>| match result {
        Ok(filter) => {
            filters.push(filter);
            load_existing_seq(dir_next, remaining, filters, done);
        }
        Err(_) => {
            if let Some(cb) = done.borrow_mut().take() {
                cb(Err(format!("{missing_label}: not compiled")));
            }
        }
    }));
    // SAFETY: the store stays alive during the async load; `loaded` reclaims `handler`.
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(path.as_ptr());
        ffi::webkit_user_content_filter_store_load(
            store,
            c_key.as_ptr(),
            ptr::null_mut(),
            Some(loaded),
            Box::into_raw(handler).cast(),
        );
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}

/// Compiles/loads a batch of named rule chunks and removes stale compiled blobs
/// matching `prefix` only after the new batch compiles cleanly.
pub fn load_or_compile_many(
    dir: &std::path::Path,
    prefix: &str,
    entries: Vec<(String, String)>,
    done: impl FnOnce(Vec<Filter>, Vec<String>) + 'static,
) {
    let keep: HashSet<String> = entries
        .iter()
        .map(|(name, rules)| store_key(name, rules))
        .collect();
    let keyed: Vec<(String, String)> = entries
        .into_iter()
        .map(|(name, rules)| (store_key(&name, &rules), rules))
        .collect();
    let dir_cleanup = dir.to_path_buf();
    let prefix = prefix.to_string();

    let dir = dir.to_path_buf();
    let done = Rc::new(std::cell::RefCell::new(Some(move |filters, errors: Vec<String>| {
        if errors.is_empty() {
            remove_stale_except(&dir_cleanup, &prefix, &keep);
        }
        done(filters, errors);
    })));
    compile_seq(dir, keyed, Vec::new(), Vec::new(), done);
}

fn compile_seq(
    dir: std::path::PathBuf,
    mut remaining: Vec<(String, String)>,
    mut filters: Vec<Filter>,
    mut errors: Vec<String>,
    done: Rc<std::cell::RefCell<Option<impl FnOnce(Vec<Filter>, Vec<String>) + 'static>>>,
) {
    if remaining.is_empty() {
        if let Some(cb) = done.borrow_mut().take() {
            cb(filters, errors);
        }
        return;
    }
    let (id, rules) = remaining.remove(0);
    let label = id.clone();
    let dir_next = dir.clone();
    load_or_compile_id(&dir, &id, rules, move |result| {
        match result {
            Ok(filter) => filters.push(filter),
            Err(err) => errors.push(format!("{label}: {err}")),
        }
        compile_seq(dir_next, remaining, filters, errors, done);
    });
}

/// Deletes compiled files matching `prefix` whose names are not in `keep`.
pub fn remove_stale_except(dir: &std::path::Path, prefix: &str, keep: &HashSet<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && name.starts_with(prefix) && !keep.contains(&name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Compiles `rules` asynchronously into the store at `dir`.
pub fn compile(dir: &std::path::Path, name: &str, rules: String, done: impl FnOnce(Result<Filter, String>) + 'static) {
    let (Some(dir), Ok(name)) = (dir.to_str().and_then(|d| CString::new(d).ok()), CString::new(name)) else {
        return done(Err("invalid filter store path".to_string()));
    };
    let bytes = glib::Bytes::from_owned(rules.into_bytes());
    let done: Box<Done> = Box::new(Box::new(done));
    // SAFETY: the store is kept alive by the pending operation after we drop
    // our reference; `saved` reclaims `done`.
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(dir.as_ptr());
        ffi::webkit_user_content_filter_store_save(
            store,
            name.as_ptr(),
            bytes.to_glib_none().0,
            ptr::null_mut(),
            Some(saved),
            Box::into_raw(done).cast(),
        );
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}
