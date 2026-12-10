//! 扫码 on iOS (pairing a device for end-to-end encryption, cloud-e2ee.md §6.3): a full-screen camera
//! (AVCaptureSession with a QR metadata output, its preview layer filling a view controller), a
//! close button and one line saying what to point it at. A `quietmd://` code it reads goes to the
//! app as a link does (UIApplication's openURL to our own scheme, back through the scene's URL
//! contexts), the same way as when the system Camera app opens one; anything else is let go.
//!
//! The classes come from the Objective-C runtime by name, as in `ios_auth`.

use objc2::encode::{Encode, Encoding};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, msg_send, sel};
use objc2_foundation::{NSArray, NSString};
use std::cell::RefCell;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeVideo: &'static NSString;
    static AVMetadataObjectTypeQRCode: &'static NSString;
    static AVLayerVideoGravityResizeAspectFill: &'static NSString;
}
unsafe extern "C" {
    /// The main dispatch queue (`dispatch_get_main_queue()` is this, inlined in C).
    static _dispatch_main_q: AnyObject;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point { x: f64, y: f64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Size { w: f64, h: f64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect { o: Point, s: Size }
#[repr(C)]
#[derive(Clone, Copy)]
struct Insets { top: f64, left: f64, bottom: f64, right: f64 }
unsafe impl Encode for Point { const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]); }
unsafe impl Encode for Size { const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]); }
unsafe impl Encode for Rect { const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]); }
unsafe impl Encode for Insets { const ENCODING: Encoding = Encoding::Struct("UIEdgeInsets", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]); }

/// What asking for the camera came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scan { Started, Denied, Unavailable }

thread_local! {
    /// The camera screen up now: its controller, the session and the delegate (held: the output keeps it weakly).
    static UP: RefCell<Option<(Retained<AnyObject>, Retained<AnyObject>, Retained<AnyObject>)>> = const { RefCell::new(None) };
    static DELEGATE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn delegate() -> Option<Retained<AnyObject>> {
    DELEGATE.with_borrow_mut(|d| {
        if d.is_none() { *d = unsafe { Retained::from_raw(msg_send![delegate_class(), new]) } }
        d.clone()
    })
}

/// Opens the camera screen; the first time, the system asks for the camera (Info.plist's
/// NSCameraUsageDescription) and the screen opens once it is allowed. Main thread only.
pub fn scan() -> Scan {
    let Some(dev) = AnyClass::get(c"AVCaptureDevice") else { return Scan::Unavailable };
    // AVAuthorizationStatus: 0 not asked yet, 1 restricted, 2 denied, 3 allowed.
    let status: isize = unsafe { msg_send![dev, authorizationStatusForMediaType: AVMediaTypeVideo] };
    match status {
        3 => if present() { Scan::Started } else { Scan::Unavailable },
        0 => {
            let Some(d) = delegate() else { return Scan::Unavailable };
            let d = d.clone();
            let answer = block2::RcBlock::new(move |granted: objc2::runtime::Bool| {
                if granted.as_bool() { unsafe { let _: () = msg_send![&*d, performSelectorOnMainThread: sel!(present), withObject: std::ptr::null::<AnyObject>(), waitUntilDone: false]; } }
            });
            unsafe { let _: () = msg_send![dev, requestAccessForMediaType: AVMediaTypeVideo, completionHandler: &*answer]; }
            Scan::Started
        }
        _ => Scan::Denied,
    }
}

/// The topmost view controller of the key window, to present over.
fn presenter() -> *mut AnyObject {
    let window = crate::ios_auth::key_window();
    if window.is_null() { return window }
    unsafe {
        let mut vc: *mut AnyObject = msg_send![window, rootViewController];
        loop {
            if vc.is_null() { return vc }
            let next: *mut AnyObject = msg_send![vc, presentedViewController];
            if next.is_null() { return vc }
            vc = next;
        }
    }
}

fn present() -> bool {
    if UP.with_borrow(|u| u.is_some()) { return true }
    let (Some(dev_cls), Some(input_cls), Some(session_cls), Some(output_cls), Some(layer_cls), Some(vc_cls), Some(color), Some(button_cls), Some(label_cls)) = (
        AnyClass::get(c"AVCaptureDevice"), AnyClass::get(c"AVCaptureDeviceInput"), AnyClass::get(c"AVCaptureSession"), AnyClass::get(c"AVCaptureMetadataOutput"),
        AnyClass::get(c"AVCaptureVideoPreviewLayer"), AnyClass::get(c"UIViewController"), AnyClass::get(c"UIColor"), AnyClass::get(c"UIButton"), AnyClass::get(c"UILabel"),
    ) else { return false };
    let host = presenter();
    let Some(d) = delegate() else { return false };
    if host.is_null() { return false }
    unsafe {
        let device: *mut AnyObject = msg_send![dev_cls, defaultDeviceWithMediaType: AVMediaTypeVideo];
        // The simulator has no camera.
        if device.is_null() { return false }
        let input: *mut AnyObject = msg_send![input_cls, deviceInputWithDevice: device, error: std::ptr::null_mut::<*mut AnyObject>()];
        if input.is_null() { return false }
        let Some(session) = Retained::<AnyObject>::from_raw(msg_send![session_cls, new]) else { return false };
        let ok: bool = msg_send![&*session, canAddInput: input];
        if !ok { return false }
        let _: () = msg_send![&*session, addInput: input];
        let Some(output) = Retained::<AnyObject>::from_raw(msg_send![output_cls, new]) else { return false };
        let ok: bool = msg_send![&*session, canAddOutput: &*output];
        if !ok { return false }
        let _: () = msg_send![&*session, addOutput: &*output];
        let _: () = msg_send![&*output, setMetadataObjectsDelegate: &*d, queue: &_dispatch_main_q];
        let types = NSArray::from_slice(&[AVMetadataObjectTypeQRCode]);
        let _: () = msg_send![&*output, setMetadataObjectTypes: &*types];

        let Some(vc) = Retained::<AnyObject>::from_raw(msg_send![vc_cls, new]) else { return false };
        let view: *mut AnyObject = msg_send![&*vc, view];
        let black: *mut AnyObject = msg_send![color, blackColor];
        let _: () = msg_send![view, setBackgroundColor: black];
        let window = crate::ios_auth::key_window();
        let bounds: Rect = msg_send![window, bounds];
        let safe: Insets = msg_send![window, safeAreaInsets];
        let _: () = msg_send![view, setFrame: bounds];

        let layer: *mut AnyObject = msg_send![layer_cls, layerWithSession: &*session];
        let _: () = msg_send![layer, setVideoGravity: AVLayerVideoGravityResizeAspectFill];
        let _: () = msg_send![layer, setFrame: bounds];
        let host_layer: *mut AnyObject = msg_send![view, layer];
        let _: () = msg_send![host_layer, addSublayer: layer];

        // UIButtonTypeClose (7): the system's round ✕, top left inside the safe area.
        let close: *mut AnyObject = msg_send![button_cls, buttonWithType: 7isize];
        let _: () = msg_send![close, setFrame: Rect { o: Point { x: 16., y: safe.top + 8. }, s: Size { w: 44., h: 44. } }];
        // UIControlEventTouchUpInside
        let _: () = msg_send![close, addTarget: &*d, action: sel!(close), forControlEvents: 1usize << 6];
        let _: () = msg_send![view, addSubview: close];

        let Some(label) = Retained::<AnyObject>::from_raw(msg_send![label_cls, new]) else { return false };
        let label = &*label;
        let words = crate::settings::tr("扫描另一台设备上的二维码", "Scan the QR code on your other device");
        let _: () = msg_send![label, setText: &*NSString::from_str(words)];
        let white: *mut AnyObject = msg_send![color, whiteColor];
        let _: () = msg_send![label, setTextColor: white];
        // NSTextAlignmentCenter
        let _: () = msg_send![label, setTextAlignment: 1isize];
        let _: () = msg_send![label, setNumberOfLines: 0isize];
        let _: () = msg_send![label, setFrame: Rect { o: Point { x: 24., y: bounds.s.h - safe.bottom - 96. }, s: Size { w: bounds.s.w - 48., h: 48. } }];
        let _: () = msg_send![view, addSubview: label];

        // UIModalPresentationFullScreen
        let _: () = msg_send![&*vc, setModalPresentationStyle: 0isize];
        let none: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![host, presentViewController: &*vc, animated: true, completion: none];
        // startRunning blocks while the camera comes up: off the main thread.
        let _: () = msg_send![&*session, performSelectorInBackground: sel!(startRunning), withObject: std::ptr::null::<AnyObject>()];
        UP.with_borrow_mut(|u| *u = Some((vc, session, output)));
    }
    true
}

/// Closes the camera screen (the ✕, or a code read).
fn dismiss() {
    let Some((vc, session, _)) = UP.with_borrow_mut(|u| u.take()) else { return };
    unsafe {
        let _: () = msg_send![&*session, performSelectorInBackground: sel!(stopRunning), withObject: std::ptr::null::<AnyObject>()];
        let none: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![&*vc, dismissViewControllerAnimated: true, completion: none];
    }
}

extern "C-unwind" fn read(_this: &AnyObject, _sel: Sel, _output: *mut AnyObject, objects: *mut AnyObject, _connection: *mut AnyObject) {
    if UP.with_borrow(|u| u.is_none()) { return }
    let code = unsafe {
        let n: usize = msg_send![objects, count];
        (0..n).find_map(|i| {
            let o: *mut AnyObject = msg_send![objects, objectAtIndex: i];
            let responds: bool = msg_send![o, respondsToSelector: sel!(stringValue)];
            if !responds { return None }
            let s: *mut NSString = msg_send![o, stringValue];
            s.as_ref().map(|s| s.to_string())
        })
    };
    let Some(code) = code.filter(|c| c.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("quietmd://"))) else { return };
    crate::phone::haptic(crate::phone::Haptic::Medium);
    dismiss();
    let Some(app_cls) = AnyClass::get(c"UIApplication") else { return };
    let Some(url_cls) = AnyClass::get(c"NSURL") else { return };
    unsafe {
        let url: *mut AnyObject = msg_send![url_cls, URLWithString: &*NSString::from_str(&code)];
        if url.is_null() { return }
        let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
        let options = objc2_foundation::NSDictionary::<NSString, AnyObject>::new();
        let none: Option<&block2::Block<dyn Fn(objc2::runtime::Bool)>> = None;
        let _: () = msg_send![app, openURL: url, options: &*options, completionHandler: none];
    }
}

extern "C-unwind" fn close(_this: &AnyObject, _sel: Sel) { dismiss() }
extern "C-unwind" fn present_now(_this: &AnyObject, _sel: Sel) { present(); }

/// `QuietScanDelegate`: the metadata output's delegate, the ✕'s target, and where the camera's
/// permission answer comes back to the main thread.
fn delegate_class() -> &'static AnyClass {
    if let Some(c) = AnyClass::get(c"QuietScanDelegate") { return c }
    let mut b = ClassBuilder::new(c"QuietScanDelegate", NSObject::class()).expect("QuietScanDelegate");
    if let Some(p) = AnyProtocol::get(c"AVCaptureMetadataOutputObjectsDelegate") { b.add_protocol(p); }
    // SAFETY: the signatures match: objects in, nothing out.
    unsafe {
        b.add_method(sel!(captureOutput:didOutputMetadataObjects:fromConnection:), read as extern "C-unwind" fn(_, _, _, _, _));
        b.add_method(sel!(close), close as extern "C-unwind" fn(_, _));
        b.add_method(sel!(present), present_now as extern "C-unwind" fn(_, _));
    }
    b.register()
}
