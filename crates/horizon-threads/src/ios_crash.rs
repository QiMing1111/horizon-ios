//! iOS: native crash capture. Rust panics have the panic hook (`crash.rs`) and get a report;
//! crashes it never sees do not: an uncaught Objective-C exception, a fatal signal, or a main
//! loop the system ends after it stops answering. Each of those writes a small report into
//! `home/crash-reports/` (where the launcher's Export Logs lists it), with the end of
//! `latest.log` beside it.

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// The game home, where `crash-reports/` and `logs/` are.
static HOME: OnceLock<PathBuf> = OnceLock::new();
/// Process start, for the main loop's heartbeat.
static START: OnceLock<Instant> = OnceLock::new();
/// The main loop's last beat, in milliseconds since [`START`]; 0 until its first frame.
static BEAT_MS: AtomicU64 = AtomicU64::new(0);
/// The stalled main loop was already reported (cleared by the next beat).
static HANG_REPORTED: AtomicBool = AtomicBool::new(false);
/// A signal handler is already writing its report.
static IN_SIGNAL: AtomicBool = AtomicBool::new(false);

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    /// `NSSetUncaughtExceptionHandler`: called for an Objective-C exception nothing caught.
    fn NSSetUncaughtExceptionHandler(handler: extern "C" fn(*mut AnyObject));
}

/// Milliseconds since the process started.
fn millis() -> u64 {
    START
        .get()
        .map_or(0, |start| start.elapsed().as_millis() as u64)
}

/// The main loop's heartbeat: once a frame, on the main thread.
pub fn beat() {
    BEAT_MS.store(millis(), Ordering::Relaxed);
    HANG_REPORTED.store(false, Ordering::Relaxed);
}

/// `yyyy-MM-dd_HH.mm.ss`, local time.
fn stamp() -> String {
    // SAFETY: libc's time and localtime_r with a tm of this process's stack.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        format!(
            "{:04}-{:02}-{:02}_{:02}.{:02}.{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

/// The last lines of `latest.log` (the log writer writes each line straight to the file).
fn log_tail() -> String {
    let Some(home) = HOME.get() else {
        return String::new();
    };
    let Ok(text) = std::fs::read_to_string(home.join("logs").join("latest.log")) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(40);
    lines[from..].join("\n")
}

/// Writes `text` to `home/crash-reports/native-<kind>-<stamp>.txt`.
fn write_report(kind: &str, text: &str) -> Option<PathBuf> {
    let home = HOME.get()?;
    let dir = home.join("crash-reports");
    let path = dir.join(format!("native-{kind}-{}.txt", stamp()));
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, text);
    Some(path)
}

/// An `NSString` (or nil) as a Rust string.
///
/// # Safety
/// `value` is nil or an `NSString`.
unsafe fn text_of(value: *mut AnyObject) -> String {
    if value.is_null() {
        return String::new();
    }
    // SAFETY: NSString's UTF8String, read before the autoreleased string goes away.
    unsafe {
        let utf8: *const std::os::raw::c_char = msg_send![value, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }
}

/// The uncaught Objective-C exception handler.
extern "C" fn uncaught_exception(exception: *mut AnyObject) {
    // SAFETY: NSException's documented properties and NSThread's callStackSymbols, called on
    // the thread the exception is unwinding.
    unsafe {
        if exception.is_null() {
            return;
        }
        let name: *mut AnyObject = msg_send![exception, name];
        let reason: *mut AnyObject = msg_send![exception, reason];
        let thread: *mut AnyObject = msg_send![class!(NSThread), currentThread];
        let symbols: *mut AnyObject = msg_send![thread, callStackSymbols];
        let mut stack = String::new();
        if !symbols.is_null() {
            let count: usize = msg_send![symbols, count];
            for i in 0..count {
                let line: *mut AnyObject = msg_send![symbols, objectAtIndex: i];
                stack.push_str(&text_of(line));
                stack.push('\n');
            }
        }
        let mut text = format!(
            "Horizon iOS: uncaught Objective-C exception\nTime: {}\nName: {}\nReason: {}\n\nCall stack:\n{stack}\n--- latest.log (end) ---\n",
            stamp(),
            text_of(name),
            text_of(reason),
        );
        text.push_str(&log_tail());
        let _ = write_report("objc", &text);
    }
}

/// The signal's name.
fn signal_name(signal: libc::c_int) -> &'static str {
    match signal {
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGFPE => "SIGFPE",
        libc::SIGTRAP => "SIGTRAP",
        _ => "signal",
    }
}

/// Writes what is known of a fatal signal, then lets the system's default action run, so its
/// own crash log still happens.
extern "C" fn fatal_signal(signal: libc::c_int) {
    if IN_SIGNAL.swap(true, Ordering::SeqCst) {
        // A fault while writing the report: end it here.
        // SAFETY: _exit ends the process at once.
        unsafe { libc::_exit(128 + signal) };
    }
    let text = format!(
        "Horizon iOS: fatal signal {signal} ({})\nTime: {}\n\n--- latest.log (end) ---\n{}",
        signal_name(signal),
        stamp(),
        log_tail()
    );
    let _ = write_report("signal", &text);
    // SAFETY: the default disposition, then raising it again ends the process as it would
    // have without this handler (and the system writes its crash log).
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
        libc::_exit(128 + signal);
    }
}

/// Starts the native crash capture in `home`: the Objective-C exception handler, the fatal
/// signal handlers and the main loop's hang watchdog. Call once, after the log is open.
pub fn install(home: &Path) {
    let _ = HOME.set(home.to_path_buf());
    let _ = START.set(Instant::now());
    // SAFETY: installing handlers for this process; the handler functions take what the C
    // library passes them.
    unsafe {
        NSSetUncaughtExceptionHandler(uncaught_exception);
        let handler: extern "C" fn(libc::c_int) = fatal_signal;
        for signal in [
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGABRT,
            libc::SIGILL,
            libc::SIGFPE,
            libc::SIGTRAP,
        ] {
            libc::signal(signal, handler as libc::sighandler_t);
        }
    }
    // The watchdog: while the main loop's heartbeat stops, a frame or the event loop is
    // hanging; if the system ends the app for it, the report says so and carries the log.
    let _ = std::thread::Builder::new()
        .name("ios-crash-watch".into())
        .spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let last = BEAT_MS.load(Ordering::Relaxed);
                if last == 0 {
                    // No frame yet: still loading.
                    continue;
                }
                let now = millis();
                if now.saturating_sub(last) > 20_000
                    && !HANG_REPORTED.swap(true, Ordering::Relaxed)
                {
                    let text = format!(
                        "Horizon iOS: the main loop stopped answering for {} s\nTime: {}\n\n--- latest.log (end) ---\n{}",
                        now.saturating_sub(last) / 1000,
                        stamp(),
                        log_tail()
                    );
                    let _ = write_report("hang", &text);
                }
            }
        });
}
