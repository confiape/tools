//! ggml links to libvulkan. Here it is loaded by hand, so that the program also starts in computers without it:
//! then ggml sees an old Vulkan, leaves it, and the processor is used.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use whisper_rs::whisper_rs_sys as sys;

pub struct Gpu {
    /// Its place among the graphics cards, as whisper.cpp counts them.
    pub index: i32,
    pub name: String,
}

/// The first dedicated card. Those inside the processor do not count: they are slower than it.
pub fn dedicated_gpu() -> Option<Gpu> {
    let mut index = 0;
    for i in 0..unsafe { sys::ggml_backend_dev_count() } {
        let (kind, name) = unsafe {
            let dev = sys::ggml_backend_dev_get(i);
            (sys::ggml_backend_dev_type(dev), CStr::from_ptr(sys::ggml_backend_dev_description(dev)))
        };
        match kind {
            sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU => {
                return Some(Gpu { index, name: name.to_string_lossy().into_owned() });
            }
            sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU => index += 1,
            _ => {}
        }
    }
    None
}

#[cfg(windows)]
fn open() -> usize {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    // The driver of the graphics card puts it there.
    unsafe { LoadLibraryExW(windows::core::w!("vulkan-1.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_or(0, |lib| lib.0 as usize)
}

#[cfg(windows)]
unsafe fn find(lib: usize, name: &CStr) -> *mut c_void {
    use windows::Win32::{Foundation::HMODULE, System::LibraryLoader::GetProcAddress};
    let found = unsafe { GetProcAddress(HMODULE(lib as _), windows::core::PCSTR(name.as_ptr().cast())) };
    found.map_or(std::ptr::null_mut(), |function| function as *mut c_void)
}

#[cfg(unix)]
fn open() -> usize {
    unsafe { libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) as usize }
}

#[cfg(unix)]
unsafe fn find(lib: usize, name: &CStr) -> *mut c_void {
    unsafe { libc::dlsym(lib as _, name.as_ptr()) }
}

/// Function of libvulkan, or null if the system does not have it.
fn symbol(name: &CStr) -> *mut c_void {
    static LIB: OnceLock<usize> = OnceLock::new();
    let lib = *LIB.get_or_init(open);
    if lib == 0 { std::ptr::null_mut() } else { unsafe { find(lib, name) } }
}

/// Defines a function of Vulkan that calls the one of the system.
macro_rules! forward {
    ($name:ident, $symbol:literal, ($($arg:ident: $type:ty),*)) => {
        #[unsafe(no_mangle)]
        unsafe extern "system" fn $name($($arg: $type),*) {
            static REAL: OnceLock<usize> = OnceLock::new();
            let real = *REAL.get_or_init(|| symbol($symbol) as usize);
            // Only called with an open device, so the library is there.
            assert!(real != 0, "a function of Vulkan is missing");
            let real: unsafe extern "system" fn($($type),*) = unsafe { std::mem::transmute(real) };
            unsafe { real($($arg),*) }
        }
    };
}

forward!(vkGetPhysicalDeviceFeatures2, c"vkGetPhysicalDeviceFeatures2", (device: *mut c_void, features: *mut c_void));
forward!(vkCmdCopyBuffer, c"vkCmdCopyBuffer", (cmd: *mut c_void, src: u64, dst: u64, count: u32, regions: *const c_void));

extern "system" fn old_version(version: *mut u32) -> i32 {
    unsafe { *version = 1 << 22 }; // 1.0
    0
}

#[unsafe(no_mangle)]
unsafe extern "system" fn vkGetInstanceProcAddr(instance: *mut c_void, name: *const c_char) -> *const c_void {
    type GetProc = unsafe extern "system" fn(*mut c_void, *const c_char) -> *const c_void;
    let real = symbol(c"vkGetInstanceProcAddr");
    if !real.is_null() {
        let real: GetProc = unsafe { std::mem::transmute(real) };
        return unsafe { real(instance, name) };
    }
    if unsafe { CStr::from_ptr(name) } == c"vkEnumerateInstanceVersion" {
        return old_version as *const c_void;
    }
    std::ptr::null()
}
