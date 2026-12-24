//! Window, navigation and platform services. The tools are in `tools-core`.

mod app;
mod host;
#[cfg(all(feature = "inspect", any(target_os = "linux", target_os = "android")))]
mod inspect;
mod platform;
mod screen;
mod services;
mod settings;

/// Code generated from `ui/main.slint`.
#[allow(clippy::all)]
mod generated {
    slint::include_modules!();
}
use generated as ui;

pub fn run() -> Result<(), slint::PlatformError> {
    app::run()
}

/// Where android/launcher.c starts the process that works with files.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "C" fn tools_worker_main() {
    tools_core::files::worker::main();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(activity: slint::android::AndroidApp) {
    platform::start(&activity);
    slint::android::init(activity).expect("Slint starts");
    if let Err(error) = run() {
        eprintln!("tools-slint: {error}");
    }
}
