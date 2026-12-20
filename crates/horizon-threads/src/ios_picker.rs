//! iOS: the system file picker (`UIDocumentPickerViewController`) for Touch Studio's layout
//! files. The picker opens at the game folder (Documents, where the Files app shows the app),
//! lets the player choose any file, and the chosen file is copied over `layout-import.json`
//! there: the same file "Import File" reads.

use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{ClassType, class, define_class, msg_send};
use std::ffi::{CStr, CString, c_char};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the picker handed back a file: `layout-import.json` in the game folder is new.
static PICKED: AtomicBool = AtomicBool::new(false);
/// The picker is on screen (a second tap must not present another one).
static OPEN: AtomicBool = AtomicBool::new(false);

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no ivars.
    #[unsafe(super(NSObject))]
    #[name = "HorizonLayoutPickerDelegate"]
    struct LayoutPickerDelegate;

    impl LayoutPickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _picker: *mut AnyObject, urls: *mut AnyObject) {
            // SAFETY: UIKit's documented method; `urls` is the NSArray of NSURL it passes.
            unsafe { picked(urls) };
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn cancelled(&self, _picker: *mut AnyObject) {
            OPEN.store(false, Ordering::Relaxed);
        }
    }
);

/// The one delegate for every picker: the picker's `delegate` is a weak reference, so it
/// lives for the whole run (its address, as `Retained` would work the same and leak once).
static DELEGATE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn delegate() -> *mut AnyObject {
    let held = DELEGATE.load(Ordering::Acquire);
    if held != 0 {
        return held as *mut AnyObject;
    }
    // SAFETY: a plain NSObject subclass, made once on the main thread; init leaves it
    // allocated (count 1) for the whole run.
    unsafe {
        // Registers the class, then allocates it by name like any other class.
        let _ = LayoutPickerDelegate::class();
        let allocated: *mut AnyObject = msg_send![class!(HorizonLayoutPickerDelegate), alloc];
        let object: *mut AnyObject = msg_send![allocated, init];
        DELEGATE.store(object as usize, Ordering::Release);
        object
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

/// The view controller to present the picker from: the key window's, else any window's.
unsafe fn root_view_controller() -> *mut AnyObject {
    // SAFETY: UIKit's documented properties; nil results end the path before use.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return std::ptr::null_mut();
        }
        let key: *mut AnyObject = msg_send![app, keyWindow];
        if !key.is_null() {
            let root: *mut AnyObject = msg_send![key, rootViewController];
            if !root.is_null() {
                return root;
            }
        }
        let windows: *mut AnyObject = msg_send![app, windows];
        if !windows.is_null() {
            let count: usize = msg_send![windows, count];
            for i in 0..count {
                let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
                if window.is_null() {
                    continue;
                }
                let root: *mut AnyObject = msg_send![window, rootViewController];
                if !root.is_null() {
                    return root;
                }
            }
        }
        std::ptr::null_mut()
    }
}

/// The picked file: copied over `layout-import.json` in the game folder, and the flag set
/// for the game to import it.
///
/// # Safety
/// `urls` is the NSArray of NSURLs UIKit passes to `documentPicker:didPickDocumentsAtURLs:`.
unsafe fn picked(urls: *mut AnyObject) {
    // SAFETY: Foundation's documented methods on the array and URL UIKit handed over; the
    // URL's path is read before the access ends.
    unsafe {
        OPEN.store(false, Ordering::Relaxed);
        if urls.is_null() {
            return;
        }
        let url: *mut AnyObject = msg_send![urls, firstObject];
        if url.is_null() {
            return;
        }
        let scoped: Bool = msg_send![url, startAccessingSecurityScopedResource];
        let path: *mut AnyObject = msg_send![url, path];
        if !path.is_null() {
            let utf8: *const c_char = msg_send![path, UTF8String];
            if !utf8.is_null() {
                let source = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                if std::fs::copy(&source, "layout-import.json").is_ok() {
                    PICKED.store(true, Ordering::Release);
                }
            }
        }
        if scoped.as_bool() {
            let _: () = msg_send![url, stopAccessingSecurityScopedResource];
        }
    }
}

/// Opens the system file picker, starting at the game folder (Documents: the Files app's
/// "On My iPhone > Horizon", where the layout files live). The player may pick any file;
/// it is copied over `layout-import.json` and [`take_picked`] turns true once it is.
/// Returns false when there is no window to present it from (call `import` another way).
pub fn pick_layout() -> bool {
    if OPEN.swap(true, Ordering::AcqRel) {
        return true;
    }
    // SAFETY: UIKit's and Foundation's documented methods with the types they take; nil
    // results end the path and open nothing. Called on the main thread (the event loop's).
    unsafe {
        let root = root_view_controller();
        if root.is_null() {
            OPEN.store(false, Ordering::Relaxed);
            return false;
        }
        let types: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        if types.is_null() {
            OPEN.store(false, Ordering::Relaxed);
            return false;
        }
        for name in ["public.json", "public.text", "public.data"] {
            let one = ns_string(name);
            if !one.is_null() {
                let _: () = msg_send![types, addObject: one];
            }
        }
        let allocated: *mut AnyObject =
            msg_send![class!(UIDocumentPickerViewController), alloc];
        // UIDocumentPickerModeImport (0): the system hands over a copy of the file.
        let picker: *mut AnyObject =
            msg_send![allocated, initWithDocumentTypes: types, inMode: 0usize];
        if picker.is_null() {
            OPEN.store(false, Ordering::Relaxed);
            return false;
        }
        // The game folder, where layout-import.json is read from.
        if let Ok(dir) = std::env::current_dir()
            && let Some(dir) = dir.to_str()
        {
            let path = ns_string(dir);
            if !path.is_null() {
                let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: path];
                if !url.is_null() {
                    let _: () = msg_send![picker, setDirectoryURL: url];
                }
            }
        }
        let _: () = msg_send![picker, setDelegate: delegate()];
        let _: () = msg_send![
            root,
            presentViewController: picker,
            animated: Bool::new(true),
            completion: std::ptr::null_mut::<AnyObject>()
        ];
    }
    // While the picker covers the app the game loop may stop drawing: keep the hang
    // watchdog's heartbeat going until the picker is gone.
    let _ = std::thread::Builder::new()
        .name("ios-picker-beat".into())
        .spawn(|| {
            while OPEN.load(Ordering::Relaxed) {
                crate::ios_crash::beat();
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
    true
}

/// Whether the picker handed a layout file back since the last call (clears the flag).
pub fn take_picked() -> bool {
    PICKED.swap(false, Ordering::AcqRel)
}
