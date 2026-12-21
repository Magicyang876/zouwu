//! Read UI Automation text selections without changing any clipboard format.
//!
//! The COM slots below follow UIAutomationClient.h. `windows` 0.62's generated
//! imports conflict with the Windows GNU linker in this workspace, so use the
//! system COM ABI directly.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{SysFreeString, SysStringLen};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

type Ptr = *mut c_void;
const CUI_AUTOMATION: GUID = GUID::from_u128(0xff48dba4_60ef_4201_aa87_54103eef594e);
const IID_AUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
const IID_TEXT_PATTERN: GUID = GUID::from_u128(0x32eba289_3583_42c9_9c59_3b6d9a1e9b6a);

struct Com(Ptr);
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(Ptr) -> u32 =
                std::mem::transmute(slot(self.0, 2));
            release(self.0);
        }
    }
}
unsafe fn slot(object: Ptr, index: usize) -> *const c_void {
    *(*(object as *const *const *const c_void)).add(index)
}
unsafe fn object_method(object: &Com, index: usize) -> Option<Com> {
    let f: unsafe extern "system" fn(Ptr, *mut Ptr) -> i32 =
        std::mem::transmute(slot(object.0, index));
    let mut out = null_mut();
    (f(object.0, &mut out) >= 0 && !out.is_null()).then(|| Com(out))
}

pub fn selected_text() -> Option<String> {
    unsafe {
        if CoInitializeEx(null(), COINIT_MULTITHREADED as u32) < 0 {
            return None;
        }
        let result = (|| {
            let mut raw = null_mut();
            if CoCreateInstance(
                &CUI_AUTOMATION,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_AUTOMATION,
                &mut raw,
            ) < 0
                || raw.is_null()
            {
                return None;
            }
            let automation = Com(raw);
            let element = object_method(&automation, 8)?;
            // CurrentIsPassword is slot 35; fail closed if the provider cannot answer.
            let password: unsafe extern "system" fn(Ptr, *mut i32) -> i32 =
                std::mem::transmute(slot(element.0, 35));
            let mut protected = 1;
            if password(element.0, &mut protected) < 0 || protected != 0 {
                return None;
            }
            let pattern_as: unsafe extern "system" fn(Ptr, i32, *const GUID, *mut Ptr) -> i32 =
                std::mem::transmute(slot(element.0, 14));
            let mut pattern = null_mut();
            if pattern_as(element.0, 10014, &IID_TEXT_PATTERN, &mut pattern) < 0
                || pattern.is_null()
            {
                return None;
            }
            let pattern = Com(pattern);
            let ranges = object_method(&pattern, 5)?;
            let length: unsafe extern "system" fn(Ptr, *mut i32) -> i32 =
                std::mem::transmute(slot(ranges.0, 3));
            let mut count = 0;
            if length(ranges.0, &mut count) < 0 {
                return None;
            }
            let get_range: unsafe extern "system" fn(Ptr, i32, *mut Ptr) -> i32 =
                std::mem::transmute(slot(ranges.0, 4));
            let mut pieces = Vec::new();
            for i in 0..count.min(64) {
                let mut raw = null_mut();
                if get_range(ranges.0, i, &mut raw) < 0 || raw.is_null() {
                    continue;
                }
                let range = Com(raw);
                let get_text: unsafe extern "system" fn(Ptr, i32, *mut *mut u16) -> i32 =
                    std::mem::transmute(slot(range.0, 12));
                let mut value = null_mut();
                if get_text(range.0, 100_000, &mut value) >= 0 && !value.is_null() {
                    let text = String::from_utf16_lossy(std::slice::from_raw_parts(
                        value,
                        SysStringLen(value) as usize,
                    ));
                    SysFreeString(value);
                    if !text.trim().is_empty() {
                        pieces.push(text);
                    }
                }
            }
            (!pieces.is_empty()).then(|| pieces.join("\n"))
        })();
        CoUninitialize();
        result
    }
}
