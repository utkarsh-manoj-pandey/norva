// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/filters.rs
// Description: Compiles WebKit content rules. Matching then happens inside
//              WebKit's own processes, before a request reaches the network.
//              The Rust bindings omit this API, hence the FFI.
// ============================================================================

use gtk::gio::ffi as gio_ffi;
use gtk::glib::{self, translate::*};
use std::ffi::CString;
use std::ptr;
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

/// Reuses the list compiled from identical rules on an earlier launch, which
/// keeps startup from waiting on the rule compiler.
pub fn load_or_compile(
    dir: &std::path::Path,
    name: &str,
    rules: String,
    done: impl FnOnce(Result<Filter, String>) + 'static,
) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    rules.hash(&mut hasher);
    let id = format!("{name}-{:016x}", hasher.finish());
    let (Some(path), Ok(key)) = (dir.to_str().and_then(|d| CString::new(d).ok()), CString::new(id.clone())) else {
        return done(Err("invalid filter store path".to_string()));
    };
    let (dir, prefix) = (dir.to_path_buf(), format!("{name}-"));
    let fallback: Box<Done> = Box::new(Box::new(move |result: Result<Filter, String>| match result {
        Ok(filter) => done(Ok(filter)),
        Err(_) => {
            remove_stale(&dir, &prefix);
            compile(&dir, &id, rules, done);
        }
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

/// Deletes lists compiled from rules that are no longer current.
fn remove_stale(dir: &std::path::Path, prefix: &str) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().contains(prefix) {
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
