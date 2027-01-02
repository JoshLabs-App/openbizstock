//! C ABI for the iOS shell. Intentionally tiny: start the embedded
//! OpenBizStock server (own thread, blocks inside) and report health.
//! This crate does not inherit the workspace clippy lints: the FFI
//! boundary needs `unsafe` by definition; all logic lives in
//! stock-server, which stays lint-clean.

use std::ffi::CStr;
use std::os::raw::c_char;

/// Start the embedded server serving `db_path` (UTF-8) on 127.0.0.1:`port`.
/// Returns 0 when the start request was accepted (server thread spawned),
/// -1 on a bad argument. The server seeds fictional demo data on first
/// run, exactly like the Android shell's first launch.
// Exported C symbols keep their snake_case names by design.
// Pointer validity is the C caller's contract (null is checked here);
// the Swift side passes a live C string for the duration of the call.
#[allow(non_snake_case)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[no_mangle]
pub extern "C" fn obs_start_server(db_path: *const c_char, port: u16) -> i32 {
    if db_path.is_null() {
        return -1;
    }
    let path = match unsafe { CStr::from_ptr(db_path) }.to_str() {
        Ok(s) => s.to_owned(),
        Err(_) => return -1,
    };
    std::thread::spawn(move || {
        if let Err(e) = stock_server::run_embedded(&path, port) {
            eprintln!("openbizstock embedded server failed: {e}");
        }
    });
    0
}
