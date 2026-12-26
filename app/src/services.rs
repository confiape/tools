//! What the tools ask from the application: settings, files, downloads and the
//! alarm. They call it from their own threads.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use tools_core::env::{Access, Env, SavedFile};
#[cfg(target_os = "android")]
use tools_core::env::Published;
use tools_core::media::MediaError;

use crate::platform::{self, SILENT};
use crate::settings::Settings;

const RATE: u32 = 22_050;
/// One ring lasts a second.
const RINGS: u32 = 40;

pub struct Services {
    pub settings: Settings,
    /// Shows a notice over any tool, or hides it when it is empty.
    pub notify: fn(tool: &'static str, message: String),
}

impl Env for Services {
    fn setting(&self, key: &str) -> Option<String> {
        self.settings.get(key)
    }

    fn set_setting(&self, key: &str, value: &str) {
        self.settings.set(key, value);
    }

    fn alarm(&self, tool: &'static str, message: &str) {
        platform::play(ring(), RATE, RINGS);
        (self.notify)(tool, message.to_owned());
    }

    fn dismiss_alarm(&self) {
        platform::stop_sound();
        (self.notify)("", String::new());
    }

    fn test_sound(&self) {
        platform::play(ring(), RATE, 1);
    }

    fn is_silent(&self) -> bool {
        SILENT.load(Ordering::Relaxed)
    }

    fn cache_folder(&self) -> Option<PathBuf> {
        platform::cache_folder()
    }

    fn save_download(&self, file: &Path, name: &str, folder: Option<&str>) -> Result<SavedFile, MediaError> {
        platform::save_download(file, name, folder)
    }

    #[cfg(target_os = "android")]
    fn can_save(&self) -> bool {
        platform::saves_to_downloads()
    }

    fn set_downloading(&self, active: bool) {
        platform::set_downloading(active);
    }

    fn set_transferring(&self, active: bool) {
        platform::set_transferring(active);
    }

    fn download_folder(&self) -> Option<PathBuf> {
        platform::download_folder()
    }

    fn local_network(&self, ask: bool) -> Access {
        platform::local_network(ask)
    }

    fn set_multicast(&self, active: bool) {
        platform::set_multicast(active);
    }

    fn device_name(&self) -> String {
        platform::device_name()
    }

    fn dns_servers(&self) -> Vec<IpAddr> {
        platform::dns_servers()
    }

    fn open_saved(&self, file: &SavedFile) -> Result<(), String> {
        platform::open_saved(file)
    }

    fn show_saved(&self, file: &SavedFile) -> Result<(), String> {
        platform::show_saved(file)
    }

    fn trash(&self, path: &Path) -> Result<(), String> {
        tools_core::files::trash::send(path)
    }

    #[cfg(target_os = "android")]
    fn can_share(&self) -> bool {
        true
    }

    #[cfg(target_os = "android")]
    fn share_saved(&self, files: &[SavedFile]) -> Result<(), String> {
        platform::share_saved(files)
    }

    #[cfg(target_os = "android")]
    fn finished(&self, title: &str, files: &[SavedFile]) {
        platform::finished(title, files);
    }

    #[cfg(not(target_os = "android"))]
    fn has_clipboard_images(&self) -> bool {
        true
    }

    #[cfg(not(target_os = "android"))]
    fn clipboard_image(&self) -> Result<Vec<u8>, String> {
        platform::clipboard_image().ok_or_else(|| "No hay una imagen copiada".into())
    }

    fn worker(&self) -> Option<std::process::Command> {
        platform::worker()
    }

    fn has_folders(&self) -> bool {
        platform::HAS_FOLDERS
    }

    #[cfg(target_os = "android")]
    fn publish(&self, from: &Path, name: &str, folder: &str) -> Result<Published, String> {
        platform::publish(from, name, folder)
    }

    #[cfg(target_os = "android")]
    fn unpublish(&self, file: &Published) {
        platform::unpublish(file);
    }

    #[cfg(target_os = "android")]
    fn free_folder(&self, name: &str) -> String {
        platform::free_folder(name)
    }

    #[cfg(target_os = "android")]
    fn open_uri(&self, uri: &str) -> std::io::Result<std::fs::File> {
        platform::open_uri(uri)
    }

    #[cfg(target_os = "android")]
    fn decode_image(&self, uri: &str, to: &Path) -> Result<(), String> {
        platform::decode_image(uri, to)
    }
}

/// Two short tones, and silence for the rest of the second.
fn ring() -> Vec<i16> {
    const TONES: [(f32, f32); 2] = [(0.0, 880.0), (0.22, 1175.0)];
    let sample = |at: u32| {
        let time = at as f32 / RATE as f32;
        let sound = TONES.iter().map(|&(start, pitch)| {
            let time = time - start;
            // Short fades avoid clicks.
            let volume = (time / 0.015).min((0.2 - time) / 0.05).clamp(0.0, 1.0);
            volume * (std::f32::consts::TAU * pitch * time).sin()
        });
        (sound.sum::<f32>() * 0.35 * f32::from(i16::MAX)) as i16
    };
    (0..RATE).map(sample).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_lasts_a_second_and_fades() {
        let ring = ring();
        assert_eq!(ring.len(), RATE as usize);
        assert_eq!((ring[0], ring[RATE as usize - 1]), (0, 0));
        let loudest = ring.iter().map(|sample| sample.unsigned_abs()).max().unwrap();
        assert!((11_000..11_500).contains(&loudest), "{loudest}");
        assert!(ring[(RATE / 2) as usize..].iter().all(|&sample| sample == 0));
    }
}
