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
