//! Chromium asks NSApp whether an event is being handled. winit owns NSApp's
//! class, so the two methods are added to it at run time.
use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use std::sync::atomic::{AtomicBool, Ordering};

static HANDLING: AtomicBool = AtomicBool::new(false);

extern "C-unwind" fn is_handling(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::new(HANDLING.load(Ordering::Relaxed))
}
extern "C-unwind" fn set_handling(_this: &AnyObject, _cmd: Sel, value: Bool) {
    HANDLING.store(value.as_bool(), Ordering::Relaxed);
}

pub fn prepare_application() {
    // SAFETY: runs on the main thread before Chromium starts; the signatures match the encodings.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let class = (*app).class() as *const AnyClass as *mut AnyClass;
        let get: Imp = std::mem::transmute(is_handling as extern "C-unwind" fn(_, _) -> _);
        let set: Imp = std::mem::transmute(set_handling as extern "C-unwind" fn(_, _, _));
        // BOOL is `B` on Apple silicon and `c` on Intel.
        let (g, s) = if cfg!(target_arch = "aarch64") { (c"B@:", c"v@:B") } else { (c"c@:", c"v@:c") };
        class_addMethod(class, sel!(isHandlingSendEvent), get, g.as_ptr());
        class_addMethod(class, sel!(setHandlingSendEvent:), set, s.as_ptr());
    }
}

/// Asks macOS to use this app for web addresses; macOS then asks the user.
pub fn make_default() {
    // SAFETY: plain AppKit calls on the main thread; a nil completion handler is allowed.
    unsafe {
        let space: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let url: *mut AnyObject = msg_send![bundle, bundleURL];
        for scheme in [c"http", c"https"] {
            let name: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: scheme.as_ptr()];
            let none: *mut AnyObject = std::ptr::null_mut();
            let none: *const block2::Block<dyn Fn(*mut AnyObject)> = none.cast();
            let _: () = msg_send![space, setDefaultApplicationAtURL: url, toOpenURLsWithScheme: name, completionHandler: none];
        }
    }
}

thread_local! {
    static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Addresses other programs asked us to open since the last call.
pub fn opened() -> Vec<String> {
    OPENED.take()
}

extern "C-unwind" fn open_url(_this: &AnyObject, _cmd: Sel, event: *mut AnyObject, _reply: *mut AnyObject) {
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
    // SAFETY: AppKit passes a valid event; messages to nil return nil.
    unsafe {
        let item: *mut AnyObject = msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT];
        if item.is_null() { return }
        let text: *mut AnyObject = msg_send![item, stringValue];
        if text.is_null() { return }
        let bytes: *const std::ffi::c_char = msg_send![text, UTF8String];
        if !bytes.is_null() {
            let url = std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned();
            OPENED.with_borrow_mut(|o| o.push(url));
        }
    }
}

/// macOS hands over addresses as Apple events, not as arguments.
pub fn listen_for_urls() {
    const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    // SAFETY: as in `prepare_application`; NSApp lives as long as the program.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let class = (*app).class() as *const AnyClass as *mut AnyClass;
        let handler: Imp = std::mem::transmute(open_url as extern "C-unwind" fn(_, _, _, _));
        class_addMethod(class, sel!(shizukuOpen:reply:), handler, c"v@:@@".as_ptr());
        let manager: *mut AnyObject = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let _: () = msg_send![manager, setEventHandler: app, andSelector: sel!(shizukuOpen:reply:),
                              forEventClass: GET_URL, andEventID: GET_URL];
    }
}
