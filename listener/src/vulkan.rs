//! ggml enlaza con libvulkan. Aquí se carga a mano para que la app también arranque en equipos
//! que no la tienen: en ese caso ggml ve un Vulkan antiguo, lo descarta y se usa la CPU.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use whisper_rs::whisper_rs_sys as sys;

pub struct Gpu {
    /// Su posición entre las gráficas, como las cuenta whisper.cpp.
    pub index: i32,
    pub name: String,
}

/// La primera tarjeta dedicada. Las integradas no cuentan: tardan más que el procesador.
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

/// Función de libvulkan, o nulo si no está en el sistema.
fn symbol(name: &CStr) -> *mut c_void {
    static LIB: OnceLock<usize> = OnceLock::new();
    let lib = *LIB.get_or_init(|| unsafe {
        libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) as usize
    });
    if lib == 0 { std::ptr::null_mut() } else { unsafe { libc::dlsym(lib as _, name.as_ptr()) } }
}

/// Define una función de Vulkan que llama a la del sistema.
macro_rules! forward {
    ($name:ident, $symbol:literal, ($($arg:ident: $type:ty),*)) => {
        #[unsafe(no_mangle)]
        unsafe extern "system" fn $name($($arg: $type),*) {
            static REAL: OnceLock<usize> = OnceLock::new();
            let real = *REAL.get_or_init(|| symbol($symbol) as usize);
            // Solo se llama con un dispositivo ya abierto, así que la librería está.
            assert!(real != 0, "falta una función de Vulkan");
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
