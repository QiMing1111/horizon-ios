//! iOS: the system web authentication sheet (`ASWebAuthenticationSession`), which signs in to
//! Microsoft: the sheet shows Microsoft's page and, once the player is done, hands back the
//! address it redirected to (the `code` is in its query).
//!
//! [`start`] opens the sheet and must be called on the main thread; [`wait`] waits for the
//! answer and may be called from any thread.

use block2::RcBlock;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{ClassType, class, define_class, msg_send};
use std::ffi::{CStr, CString, c_char};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// The sheet's answer: the address it redirected to, or why it ended without one.
enum Outcome {
    Done(String),
    Failed(String),
}

static OUTCOME: Mutex<Option<Outcome>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

/// The AuthenticationServices framework's classes (`ASWebAuthenticationSession`) are found
/// by name at run time; naming one of its constants links the framework in first.
#[link(name = "AuthenticationServices", kind = "framework")]
unsafe extern "C" {
    static ASWebAuthenticationSessionErrorDomain: *const std::ffi::c_void;
}

/// The object `ASWebAuthenticationSession` asks for the window to present the sheet over.
define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no ivars.
    #[unsafe(super(NSObject))]
    #[name = "HorizonWebAuthPresenter"]
    struct Presenter;

    impl Presenter {
        #[unsafe(method(presentationAnchorForWebAuthenticationSession:))]
        fn anchor(&self, _session: *mut AnyObject) -> *mut AnyObject {
            // SAFETY: UIKit's documented properties; nil results end the path before use.
            unsafe { key_window() }
        }
    }
);

/// The presenter, kept for the whole run (the sheet holds it weakly); its address as a number.
static PRESENTER: AtomicUsize = AtomicUsize::new(0);
/// The session on screen, kept alive by its address until the sheet is answered.
static SESSION: AtomicUsize = AtomicUsize::new(0);

fn presenter() -> *mut AnyObject {
    let held = PRESENTER.load(Ordering::Acquire);
    if held != 0 {
        return held as *mut AnyObject;
    }
    // SAFETY: a plain NSObject subclass, made once on the main thread.
    unsafe {
        let _ = Presenter::class();
        let allocated: *mut AnyObject = msg_send![class!(HorizonWebAuthPresenter), alloc];
        let object: *mut AnyObject = msg_send![allocated, init];
        PRESENTER.store(object as usize, Ordering::Release);
        object
    }
}

/// The application's key window (else the first one): the sheet presents over it.
unsafe fn key_window() -> *mut AnyObject {
    // SAFETY: UIKit's documented properties; nil results end the path before use.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return std::ptr::null_mut();
        }
        let key: *mut AnyObject = msg_send![app, keyWindow];
        if !key.is_null() {
            return key;
        }
        let windows: *mut AnyObject = msg_send![app, windows];
        if windows.is_null() {
            return std::ptr::null_mut();
        }
        msg_send![windows, firstObject]
    }
}

/// An `NSString` from `text` (nil when it has a NUL).
unsafe fn ns_string(text: &str) -> *mut AnyObject {
    let Ok(text) = CString::new(text) else {
        return std::ptr::null_mut();
    };
    // SAFETY: Foundation's documented class method; `text` outlives the call.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// An `NSString` (or nil) as a Rust string.
unsafe fn text_of(value: *mut AnyObject) -> String {
    if value.is_null() {
        return String::new();
    }
    // SAFETY: NSString's UTF8String, read before the autoreleased string goes away.
    unsafe {
        let utf8: *const c_char = msg_send![value, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        CStr::from_ptr(utf8).to_string_lossy().into_owned()
    }
}

fn answer(outcome: Outcome) {
    let mut out = OUTCOME.lock().unwrap_or_else(|e| e.into_inner());
    *out = Some(outcome);
    WAKE.notify_all();
}

/// Opens the sign-in sheet for `url`; when the player is done the sheet hands back the
/// `callback_scheme` address (the code is in its query). Call on the main thread.
pub fn start(url: &str, callback_scheme: &str) -> Result<(), String> {
    {
        let mut out = OUTCOME.lock().unwrap_or_else(|e| e.into_inner());
        *out = None;
    }
    // SAFETY: UIKit's and AuthenticationServices' documented methods with the types they
    // take; nil results end the path before use. The sheet copies the completion block.
    unsafe {
        let _ = ASWebAuthenticationSessionErrorDomain;
        let address_text = ns_string(url);
        let scheme_text = ns_string(callback_scheme);
        if address_text.is_null() || scheme_text.is_null() {
            return Err("The sign-in address is not valid.".into());
        }
        let address: *mut AnyObject = msg_send![class!(NSURL), URLWithString: address_text];
        if address.is_null() {
            return Err("The sign-in address is not valid.".into());
        }
        let handler = RcBlock::new(move |callback: *mut AnyObject, error: *mut AnyObject| {
            // SAFETY: the system passes the URL it redirected to, or an NSError (either nil).
            unsafe {
                if !callback.is_null() {
                    let text: *mut AnyObject = msg_send![callback, absoluteString];
                    answer(Outcome::Done(text_of(text)));
                } else if !error.is_null() {
                    // ASWebAuthenticationSessionErrorCodeCanceledLogin (1): the player closed
                    // the sheet; anything else is the session failing.
                    let code: isize = msg_send![error, code];
                    if code == 1 {
                        answer(Outcome::Failed("The sign-in was cancelled.".into()));
                    } else {
                        let text: *mut AnyObject = msg_send![error, localizedDescription];
                        answer(Outcome::Failed(text_of(text)));
                    }
                } else {
                    answer(Outcome::Failed("The sign-in ended without an answer.".into()));
                }
            }
        });
        let allocated: *mut AnyObject = msg_send![class!(ASWebAuthenticationSession), alloc];
        let session: *mut AnyObject = msg_send![
            allocated,
            initWithURL: address,
            callbackURLScheme: scheme_text,
            completionHandler: &**handler
        ];
        if session.is_null() {
            return Err("The sign-in sheet could not be opened.".into());
        }
        let _: () = msg_send![session, setPresentationContextProvider: presenter()];
        let _: () = msg_send![
            session,
            setPrefersEphemeralWebBrowserSession: Bool::new(true)
        ];
        let started: Bool = msg_send![session, start];
        SESSION.store(session as usize, Ordering::Release);
        if !started.as_bool() {
            return Err("The sign-in sheet could not be opened.".into());
        }
    }
    Ok(())
}

/// Waits for the sheet's answer, at most `timeout`: the address it redirected to, or why it
/// ended without one. Call from a thread of its own (not the main thread).
pub fn wait(timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    let mut out = OUTCOME.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(answer) = out.take() {
            return match answer {
                Outcome::Done(callback) => Ok(callback),
                Outcome::Failed(why) => Err(why),
            };
        }
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return Err("The sign-in timed out.".into());
        };
        let one_second = left.min(Duration::from_secs(1));
        let (guard, _) = WAKE
            .wait_timeout(out, one_second)
            .unwrap_or_else(|e| e.into_inner());
        out = guard;
    }
}
