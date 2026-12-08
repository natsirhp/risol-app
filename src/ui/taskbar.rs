//! The Windows taskbar identity. A program that sets its own application user
//! model id is grouped (and pinned) separately from other programs, so RiSol mode
//! does not share a taskbar button with plain FlowDraft. Other systems: nothing to do.

#[cfg(windows)]
pub fn set_app_user_model_id(id: &str) -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives for the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) >= 0 }
}

#[cfg(not(windows))]
pub fn set_app_user_model_id(_id: &str) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn app_user_model_id_can_be_set_and_read_back() {
        #[link(name = "shell32")]
        extern "system" {
            fn GetCurrentProcessExplicitAppUserModelID(app_id: *mut *mut u16) -> i32;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoTaskMemFree(p: *mut std::ffi::c_void);
        }
        assert!(super::set_app_user_model_id("RiSol.FlowDraft.RiSol.test"));
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: the call fills `p` with a CoTaskMem string that is read once and freed.
        let text = unsafe {
            assert!(GetCurrentProcessExplicitAppUserModelID(&mut p) >= 0 && !p.is_null());
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            CoTaskMemFree(p as *mut _);
            s
        };
        assert_eq!(text, "RiSol.FlowDraft.RiSol.test");
    }
}
