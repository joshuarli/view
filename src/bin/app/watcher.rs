//! FSEvents watcher for external file changes.
//!
//! One stream watches every open tab's root (rebuilt whenever the set of
//! roots changes). Callbacks run on a private serial queue, so the watcher
//! only hands changed paths to the main thread; all catalog, cache, and
//! view work happens there. The stream is created with
//! `kFSEventStreamCreateFlagFileEvents` so events arrive per file (not
//! just per containing directory), `kFSEventStreamCreateFlagIgnoreSelf`
//! so the app's own mutations do not echo back, and a 0.2 s latency so a
//! burst of writes coalesces into one delivery. Events whose path is not
//! inside (or a parent of) any tab root never reach the main thread at
//! all. The stream is replaced on navigation by starting the new one
//! before stopping the old, so events are not lost between the two.

use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use dispatch2::{DispatchQueue, DispatchRetained};

use super::{app_state, trim};

/// Opaque handle for a CoreServices FSEvents stream.
type FSEventStreamRef = *mut c_void;

const K_FSEVENT_STREAM_CREATE_FLAG_USE_CF_TYPES: u32 = 0x0000_0001;
const K_FSEVENT_STREAM_CREATE_FLAG_IGNORE_SELF: u32 = 0x0000_0008;
const K_FSEVENT_STREAM_CREATE_FLAG_FILE_EVENTS: u32 = 0x0000_0010;
const K_FSEVENT_STREAM_EVENT_ID_SINCE_NOW: u64 = u64::MAX;
const K_FSEVENT_STREAM_EVENT_FLAG_USER_DROPPED: u32 = 0x0000_0002;
const K_FSEVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED: u32 = 0x0000_0004;
const K_FSEVENT_STREAM_EVENT_FLAG_ROOT_CHANGED: u32 = 0x0000_0020;

struct Stream {
    /// Kept alive for the stream's lifetime; `FSEventStreamSetDispatchQueue`
    /// retains the queue, but holding the handle keeps ownership obvious.
    _queue: DispatchRetained<DispatchQueue>,
    ptr: FSEventStreamRef,
    watched: Vec<PathBuf>,
}

// SAFETY: the stream is created, started, and replaced only on the main
// thread via `sync`; the FSEvents callback touches no `Stream` state, so
// the raw pointer never crosses a thread boundary as data.
unsafe impl Send for Stream {}

static STREAM: LazyLock<Mutex<Option<Stream>>> = LazyLock::new(|| Mutex::new(None));
static WATCHER_DEFERRED: AtomicBool = AtomicBool::new(false);

/// Whether a changed path can affect any open tab's catalog.
///
/// This is the watcher's cheap pre-filter, run on the queue thread before
/// anything is posted to the main thread. It only asks whether `path`
/// lies inside a tab root, or is a parent of one (a rename of the root
/// itself arrives at the parent); it never touches the catalog.
fn event_is_relevant_to_tabs(path: &Path) -> bool {
    let state = unsafe { &*app_state() };
    state.tabs.iter().any(|tab| {
        // FSEvents reports canonicalized paths (e.g. /private/tmp) while
        // tab roots keep the literal form the user typed (/tmp), so
        // compare against the canonical root as well.
        let canonical = std::fs::canonicalize(&tab.root).unwrap_or_else(|_| tab.root.clone());
        path == tab.root || path.starts_with(&tab.root) || path == canonical || path.starts_with(&canonical)
            || tab.root.starts_with(path) || canonical.starts_with(path)
    })
}

/// Whether an event batch forces a full rescan of every tab.
///
/// A dropped event means the service may have lost events, and a root
/// change means a watched root was renamed or replaced. Both require a
/// structural refresh rather than a per-directory one.
fn batch_needs_full_rescan(flags: &[u32]) -> bool {
    flags.iter().any(|flags| {
        flags & (K_FSEVENT_STREAM_EVENT_FLAG_USER_DROPPED
            | K_FSEVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED
            | K_FSEVENT_STREAM_EVENT_FLAG_ROOT_CHANGED)
            != 0
    })
}

/// Entry point for a watcher callback on the private queue.
///
/// `event_paths` is a CFArray of CFString paths when `UseCFTypes` is set;
/// the array and its strings are owned by the framework and are released
/// when this callback returns.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn watcher_callback(
    _stream: FSEventStreamRef,
    _info: *mut c_void,
    num_events: usize,
    event_paths: *mut c_void,
    event_flags: *const u32,
    _event_ids: *const u64,
) {
    if num_events == 0 || event_paths.is_null() || event_flags.is_null() {
        return;
    }
    let count = cf_array_get_count(event_paths as *const c_void);
    let wanted = count.min(num_events as isize) as usize;
    let mut flags: Vec<u32> = Vec::with_capacity(wanted);
    let mut paths: Vec<PathBuf> = Vec::with_capacity(wanted);
    for index in 0..wanted {
        flags.push(unsafe { *event_flags.add(index) });
        if let Some(string) = cf_array_get_value_at_index(event_paths as *const c_void, index as isize)
            && let Some(path) = cf_string_to_path(string)
        {
            paths.push(path);
        }
    }
    let full_rescan = batch_needs_full_rescan(&flags);
    // Pre-filter on the queue thread: nothing reaches the main thread when
    // no tab root is involved and the batch does not force a full rescan.
    let relevant: Vec<(PathBuf, u32)> = paths
        .into_iter()
        .zip(flags.iter().copied())
        .filter(|(path, _)| event_is_relevant_to_tabs(path))
        .collect();
    if relevant.is_empty() && !full_rescan {
        return;
    }
    dispatch2::DispatchQueue::main().exec_async(move || {
        if trim::active() {
            // A trim operation owns the player and the source file. Do
            // not reload under it; `take_deferred` replays a full rescan
            // once the operation ends.
            WATCHER_DEFERRED.store(true, Ordering::SeqCst);
            return;
        }
        if full_rescan {
            super::refresh_all_tabs_for_external_change();
        } else {
            super::refresh_tabs_for_external_change(&relevant);
        }
    });
}

/// Rebuild the watch set after the tab roots changed. Called on the main
/// thread from every navigation and tab lifecycle entry point. Skips the
/// rebuild when the canonical root set is unchanged, so ordinary
/// navigation and tab activation do not churn the stream.
pub(crate) fn sync() {
    let roots: Vec<PathBuf> = {
        let state = unsafe { &*app_state() };
        state.tabs.iter().map(|tab| tab.root.clone()).collect()
    };
    if roots.is_empty() {
        return;
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for root in &roots {
        // Watch the canonical form so the stream's reported paths and
        // the roots used for classification agree.
        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !unique.contains(&canonical) {
            unique.push(canonical);
        }
    }
    let mut guard = STREAM.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.as_ref().is_some_and(|stream| stream.watched == unique) {
        return;
    }
    let Some(array) = cf_array_for_paths(&unique) else { return };
    let new_stream = fsevent_stream_create(
        std::ptr::null(),
        watcher_callback,
        std::ptr::null_mut(),
        array,
        K_FSEVENT_STREAM_EVENT_ID_SINCE_NOW,
        0.2,
        K_FSEVENT_STREAM_CREATE_FLAG_USE_CF_TYPES
            | K_FSEVENT_STREAM_CREATE_FLAG_IGNORE_SELF
            | K_FSEVENT_STREAM_CREATE_FLAG_FILE_EVENTS,
    );
    cf_release(array);
    if new_stream.is_null() {
        return;
    }
    let old = guard.take();
    let queue = guard.as_ref().map(|stream| stream._queue.clone()).unwrap_or_else(|| DispatchQueue::new("view.watcher", None));
    fsevent_stream_set_dispatch_queue(new_stream, DispatchRetained::as_ptr(&queue).as_ptr().cast::<c_void>());
    fsevent_stream_start(new_stream);
    // Start the new stream before stopping the old one, so events are
    // not lost between the two watch sets.
    if let Some(old) = old {
        fsevent_stream_stop(old.ptr);
        fsevent_stream_invalidate(old.ptr);
        fsevent_stream_release(old.ptr);
    }
    *guard = Some(Stream { _queue: queue, ptr: new_stream, watched: unique });
}

/// Whether a watcher batch was deferred by an active trim operation.
/// Consumed by `trim` when it finishes, to replay a full rescan.
pub(crate) fn take_deferred() -> bool {
    WATCHER_DEFERRED.swap(false, Ordering::SeqCst)
}

/// Whether a watcher batch is pending behind an active trim operation.
#[allow(dead_code)]
pub(crate) fn deferred() -> bool {
    WATCHER_DEFERRED.load(Ordering::SeqCst)
}

fn cf_array_for_paths(paths: &[PathBuf]) -> Option<*const c_void> {
    let strings: Vec<*const c_void> = paths
        .iter()
        .filter_map(|path| cf_string_create_with_file_system_representation(path))
        .collect();
    if strings.len() != paths.len() {
        for string in &strings {
            cf_release(*string);
        }
        return None;
    }
    let array = unsafe { CFArrayCreate(std::ptr::null(), strings.as_ptr(), strings.len() as isize, &kCFTypeArrayCallBacks) };
    for string in &strings {
        cf_release(*string);
    }
    if array.is_null() { None } else { Some(array) }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFStringCreateWithFileSystemRepresentation(allocator: *const c_void, buffer: *const c_char, buf_len: isize) -> *const c_void;
    fn CFArrayCreate(allocator: *const c_void, values: *const *const c_void, num_values: isize, call_backs: *const c_void) -> *const c_void;
    fn CFArrayGetCount(the_array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
    fn CFStringGetBytes(
        the_string: *const c_void,
        range: CFRange,
        encoding: u32,
        loss_byte: u8,
        is_external_representation: bool,
        buffer: *mut u8,
        max_buf_len: isize,
        used_buf_len: *mut isize,
    ) -> isize;
    fn CFStringGetLength(the_string: *const c_void) -> isize;
    static kCFTypeArrayCallBacks: c_void;
}

fn cf_string_create_with_file_system_representation(path: &Path) -> Option<*const c_void> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let string = unsafe { CFStringCreateWithFileSystemRepresentation(std::ptr::null(), bytes.as_ptr() as *const c_char, bytes.len() as isize) };
    if string.is_null() { None } else { Some(string) }
}

fn cf_array_get_count(array: *const c_void) -> isize {
    unsafe { CFArrayGetCount(array) }
}

fn cf_array_get_value_at_index(array: *const c_void, index: isize) -> Option<*const c_void> {
    let value = unsafe { CFArrayGetValueAtIndex(array, index) };
    if value.is_null() { None } else { Some(value) }
}

#[repr(C)]
struct CFRange {
    location: isize,
    length: isize,
}

fn cf_string_to_path(string: *const c_void) -> Option<PathBuf> {
    let length = unsafe { CFStringGetLength(string) } as usize;
    if length == 0 {
        return None;
    }
    // UTF-8 conversion can expand a UTF-16 unit by up to four bytes.
    let mut buffer = Vec::with_capacity(length.saturating_mul(4) + 1);
    let mut used_len: isize = 0;
    // kCFStringEncodingUTF8 = 0x0800_0100.
        let written = unsafe {
        CFStringGetBytes(
            string,
            CFRange { location: 0, length: length as isize },
            0x0800_0100,
            0,
            false,
            buffer.as_mut_ptr(),
            buffer.capacity() as isize,
            &mut used_len,
        )
    };
    if written < 0 || used_len < 0 || used_len as usize > buffer.capacity() {
        return None;
    }
    // SAFETY: CFStringGetBytes wrote `used_len` bytes into the allocation.
    unsafe { buffer.set_len(used_len as usize) };
    // SAFETY: `CFStringGetBytes` with kCFStringEncodingUTF8 produces
    // valid UTF-8 bytes for the source string.
    Some(PathBuf::from(unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(buffer) }))
}

fn cf_release(cf: *const c_void) {
    unsafe { CFRelease(cf) }
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(
        allocator: *const c_void,
        callback: extern "C" fn(FSEventStreamRef, *mut c_void, usize, *mut c_void, *const u32, *const u64),
        context: *mut c_void,
        paths_to_watch: *const c_void,
        since_when: u64,
        latency: f64,
        flags: u32,
    ) -> FSEventStreamRef;
    fn FSEventStreamSetDispatchQueue(stream_ref: FSEventStreamRef, queue: *mut c_void);
    fn FSEventStreamStart(stream_ref: FSEventStreamRef);
    fn FSEventStreamStop(stream_ref: FSEventStreamRef);
    fn FSEventStreamInvalidate(stream_ref: FSEventStreamRef);
    fn FSEventStreamRelease(stream_ref: FSEventStreamRef);
}

fn fsevent_stream_create(
    allocator: *const c_void,
    callback: extern "C" fn(FSEventStreamRef, *mut c_void, usize, *mut c_void, *const u32, *const u64),
    context: *mut c_void,
    paths_to_watch: *const c_void,
    since_when: u64,
    latency: f64,
    flags: u32,
) -> FSEventStreamRef {
    unsafe { FSEventStreamCreate(allocator, callback, context, paths_to_watch, since_when, latency, flags) }
}

fn fsevent_stream_set_dispatch_queue(stream: FSEventStreamRef, queue: *mut c_void) {
    unsafe { FSEventStreamSetDispatchQueue(stream, queue) }
}

fn fsevent_stream_start(stream: FSEventStreamRef) {
    unsafe { FSEventStreamStart(stream) }
}

fn fsevent_stream_stop(stream: FSEventStreamRef) {
    unsafe { FSEventStreamStop(stream) }
}

fn fsevent_stream_invalidate(stream: FSEventStreamRef) {
    unsafe { FSEventStreamInvalidate(stream) }
}

fn fsevent_stream_release(stream: FSEventStreamRef) {
    unsafe { FSEventStreamRelease(stream) }
}
