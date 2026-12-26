//! Calls MainActivity.kt, and receives its answers.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

use jni::objects::{JByteArray, JLongArray, JObject, JObjectArray, JString, JValue};
use jni::refs::Global;
use jni::{Env, EnvUnowned, JavaVM, jni_sig, jni_str};
use slint::android::AndroidApp;
use tools_core::env::{Access, Published, SavedFile};
use tools_core::media::{ErrorCode, MediaError};
use tools_core::ui::{File, Pick, Picked, PickedSource};

use super::{SILENT, Saved};
use crate::app::Shared;

pub const TOUCH: bool = true;
/// The results go to Downloads.
pub const HAS_FOLDERS: bool = false;
/// About what fits in the clipboard.
pub const MAX_COPY: usize = 500_000;

type JniResult<T> = Result<T, jni::errors::Error>;
type Answer<T> = Mutex<Option<Box<dyn FnOnce(T) + Send>>>;

/// The current activity, which can be another one after the app is closed and opened again.
struct Activity {
    vm: JavaVM,
    object: Global<JObject<'static>>,
    files: Option<PathBuf>,
}

static ACTIVITY: Mutex<Option<Arc<Activity>>> = Mutex::new(None);
static PICKED: Answer<Vec<Picked>> = Mutex::new(None);
static SAVED: Answer<Saved> = Mutex::new(None);
/// What was shared, until the window exists.
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
/// Of a file whose text is looked at.
const MAX_TEXT: u64 = 2_000_000;

pub fn start(app: &AndroidApp) {
    // SAFETY: android-activity guarantees both pointers while `app` lives.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let object = vm.attach_current_thread(|env| -> JniResult<_> {
        let reference = app.activity_as_ptr().cast();
        // SAFETY: as above. The reference belongs to android-activity, so it is not released here.
        let activity = unsafe { env.as_cast_raw::<JObject>(&reference) }?;
        env.new_global_ref(&*activity)
    });
    match object {
        Ok(object) => *lock(&ACTIVITY) = Some(Arc::new(Activity { vm, object, files: app.internal_data_path() })),
        Err(error) => eprintln!("tools-slint: {error}"),
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `action` with the activity. A Java exception becomes an error, without its message.
fn call<R>(action: impl FnOnce(&mut Env, &JObject) -> JniResult<R>) -> Result<R, String> {
    let activity = lock(&ACTIVITY).clone().ok_or("no activity")?;
    let result = activity.vm.attach_current_thread(|env| {
        let result = action(env, &activity.object);
        env.exception_clear();
        result
    });
    result.map_err(|error| error.to_string())
}

fn report(result: Result<(), String>) {
    if let Err(error) = result {
        eprintln!("tools-slint: {error}");
    }
}

pub fn config_file() -> Option<PathBuf> {
    Some(lock(&ACTIVITY).as_ref()?.files.as_ref()?.join("settings"))
}

pub fn cache_folder() -> Option<PathBuf> {
    Some(lock(&ACTIVITY).as_ref()?.files.as_ref()?.parent()?.join("cache"))
}

/// Without this, Android stops a download soon after the app leaves the screen.
pub fn set_downloading(active: bool) {
    report(call(|env, activity| env.call_method(activity, jni_str!("setDownloading"), jni_sig!("(Z)V"), &[JValue::Bool(active)]).map(drop)));
}

pub fn set_transferring(active: bool) {
    report(call(|env, activity| env.call_method(activity, jni_str!("setTransferring"), jni_sig!("(Z)V"), &[JValue::Bool(active)]).map(drop)));
}

/// From Android 17, the user decides which applications reach the local network.
pub fn local_network(ask: bool) -> Access {
    match call(|env, activity| env.call_method(activity, jni_str!("localNetwork"), jni_sig!("(Z)I"), &[JValue::Bool(ask)])?.i()) {
        Ok(1) => Access::Missing,
        Ok(2) => Access::Denied,
        // If it cannot be known, trying it will tell.
        _ => Access::Granted,
    }
}

pub fn set_multicast(active: bool) {
    report(call(|env, activity| env.call_method(activity, jni_str!("setMulticast"), jni_sig!("(Z)V"), &[JValue::Bool(active)]).map(drop)));
}

pub fn device_name() -> String {
    let name = call(|env, activity| {
        let name = env.call_method(activity, jni_str!("deviceName"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        Ok(env.cast_local::<JString>(name)?.to_string())
    });
    name.unwrap_or_else(|_| "Android".into())
}

pub fn dns_servers() -> Vec<IpAddr> {
    let servers = call(|env, activity| {
        let servers = env.call_method(activity, jni_str!("dnsServers"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        Ok(env.cast_local::<JString>(servers)?.to_string())
    });
    servers.inspect_err(|error| eprintln!("tools-slint: {error}")).unwrap_or_default().lines().filter_map(|line| line.parse().ok()).collect()
}

/// It is only known to the system.
pub fn download_folder() -> Option<PathBuf> {
    None
}

pub fn save_download(file: &Path, name: &str, folder: Option<&str>) -> Result<SavedFile, MediaError> {
    let saved = publish(file, name, folder.unwrap_or_default());
    saved.map(SavedFile::from).map_err(|error| MediaError::with_detail(ErrorCode::CannotSave, error))
}

/// Calls something that returns why it failed, or null.
fn attempt(action: impl FnOnce(&mut Env, &JObject) -> JniResult<Option<String>>) -> Result<(), String> {
    match call(action) {
        Ok(None) => Ok(()),
        Ok(Some(reason)) => Err(reason),
        Err(error) => {
            eprintln!("tools-slint: {error}");
            Err("el sistema no lo permitió".into())
        }
    }
}

fn reason(env: &mut Env, value: JObject) -> JniResult<Option<String>> {
    Ok(text(&env.cast_local::<JString>(value)?))
}

pub fn open_saved(file: &SavedFile) -> Result<(), String> {
    let uri = file.uri.as_deref().ok_or("no se sabe dónde está")?;
    attempt(|env, activity| {
        let uri = JString::new(env, uri)?;
        let result = env.call_method(activity, jni_str!("openSaved"), jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&uri)])?.l()?;
        reason(env, result)
    })
}

/// Android has a single place for what is saved.
pub fn show_saved(_file: &SavedFile) -> Result<(), String> {
    attempt(|env, activity| {
        let result = env.call_method(activity, jni_str!("showDownloads"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        reason(env, result)
    })
}

pub fn share_saved(files: &[SavedFile]) -> Result<(), String> {
    attempt(|env, activity| {
        let uris: Vec<&str> = files.iter().filter_map(|file| file.uri.as_deref()).collect();
        let array = JObjectArray::<JString>::new(env, uris.len(), JString::null())?;
        for (at, uri) in uris.iter().enumerate() {
            let uri = JString::new(env, uri)?;
            array.set_element(env, at, &uri)?;
        }
        let result = env.call_method(activity, jni_str!("shareSaved"), jni_sig!("([Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&array)])?.l()?;
        reason(env, result)
    })
}

/// A notification, if the user is in another application. Pressing it opens the only file.
pub fn finished(title: &str, files: &[SavedFile]) {
    let (detail, uri) = match files {
        [file] => (file.name.clone(), file.uri.as_deref().filter(|_| !tools_core::files::names::is_program(&file.name))),
        _ => (format!("{} archivos en Descargas", files.len()), None),
    };
    report(call(|env, activity| {
        let args = [JString::new(env, title)?, JString::new(env, detail)?, match uri {
            Some(uri) => JString::new(env, uri)?,
            None => JString::null(),
        }];
        let args = [JValue::Object(&args[0]), JValue::Object(&args[1]), JValue::Object(&args[2])];
        env.call_method(activity, jni_str!("finished"), jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"), &args).map(drop)
    }));
}

pub fn mono_font() -> String {
    // The generic name "monospace" does not reach the renderer.
    "Droid Sans Mono".into()
}

pub fn pick(pick: Pick, deliver: impl FnOnce(Vec<Picked>) + Send + 'static) {
    *lock(&PICKED) = Some(Box::new(deliver));
    report(call(|env, activity| {
        let Pick::Files { extensions, several } = pick else {
            return env.call_method(activity, jni_str!("pickFile"), jni_sig!("()V"), &[]).map(drop);
        };
        let kind = match extensions {
            [] => "*/*",
            ["pdf"] => "application/pdf",
            _ => {
                let has = |kinds: &[&str]| extensions.iter().any(|extension| kinds.contains(extension));
                match (has(&["mp4"]), has(&["mp3"])) {
                    (true, true) => "video/*,audio/*",
                    (true, false) => "video/*",
                    (false, true) => "audio/*",
                    _ => "image/*",
                }
            }
        };
        let kind = JString::new(env, kind)?;
        let args = [JValue::Object(&kind), JValue::Bool(several)];
        env.call_method(activity, jni_str!("pickFiles"), jni_sig!("(Ljava/lang/String;Z)V"), &args).map(drop)
    }));
}

/// A small program that loads this library again, in another process. Android
/// only lets an application run programs that came with it, as libraries.
pub fn worker() -> Option<std::process::Command> {
    let folder = call(|env, activity| {
        let folder = env.call_method(activity, jni_str!("libraryFolder"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        Ok(PathBuf::from(env.cast_local::<JString>(folder)?.to_string()))
    });
    let folder = folder.inspect_err(|error| eprintln!("tools-slint: {error}")).unwrap_or_default();
    let mut command = std::process::Command::new(folder.join("libtools_worker.so"));
    command.arg(folder.join("libtools_slint.so"));
    Some(command)
}

/// Copies a file to Downloads, or to a folder inside.
pub fn publish(from: &Path, name: &str, folder: &str) -> Result<Published, String> {
    if !saves_to_downloads() {
        return Err("Guardar en Descargas necesita Android 10 o posterior".into());
    }
    let saved = call(|env, activity| {
        let args = [JString::new(env, from.to_string_lossy())?, JString::new(env, name)?, JString::new(env, folder)?];
        let args = [JValue::Object(&args[0]), JValue::Object(&args[1]), JValue::Object(&args[2])];
        let saved = env.call_method(activity, jni_str!("publish"), jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"), &args)?.l()?;
        Ok(env.cast_local::<JString>(saved)?.to_string())
    });
    let saved = saved.map_err(|error| {
        eprintln!("tools-slint: {error}");
        "No se pudo guardar en Descargas. Revisa si queda espacio."
    })?;
    // The address first: names can have any letter.
    let (uri, name) = saved.split_once('\n').unwrap_or((&saved, name));
    Ok(Published { name: name.to_owned(), uri: uri.to_owned() })
}

pub fn unpublish(file: &Published) {
    report(call(|env, activity| {
        let uri = JString::new(env, &file.uri)?;
        env.call_method(activity, jni_str!("unpublish"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&uri)]).map(drop)
    }));
}

pub fn free_folder(name: &str) -> String {
    let free = call(|env, activity| {
        let name = JString::new(env, name)?;
        let free = env.call_method(activity, jni_str!("freeFolder"), jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"), &[JValue::Object(&name)])?.l()?;
        Ok(env.cast_local::<JString>(free)?.to_string())
    });
    free.unwrap_or_else(|_| name.to_owned())
}

/// Opens a file of another application, without copying it.
pub fn open_uri(uri: &str) -> std::io::Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    let number = call(|env, activity| {
        let uri = JString::new(env, uri)?;
        env.call_method(activity, jni_str!("openFile"), jni_sig!("(Ljava/lang/String;)I"), &[JValue::Object(&uri)])?.i()
    });
    match number {
        // SAFETY: Java gave up this descriptor, so it is only of this file.
        Ok(number) if number >= 0 => Ok(unsafe { std::fs::File::from_raw_fd(number) }),
        Ok(_) => Err(std::io::ErrorKind::NotFound.into()),
        Err(error) => Err(std::io::Error::other(error)),
    }
}

/// Android has decoders that this program does not, such as HEIC.
pub fn decode_image(uri: &str, to: &Path) -> Result<(), String> {
    call(|env, activity| {
        let args = [JString::new(env, uri)?, JString::new(env, to.to_string_lossy())?];
        let args = [JValue::Object(&args[0]), JValue::Object(&args[1])];
        env.call_method(activity, jni_str!("decodeImage"), jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"), &args).map(drop)
    })
}

pub fn save_file(file: Arc<File>, deliver: impl FnOnce(Saved) + Send + 'static) {
    *lock(&SAVED) = Some(Box::new(deliver));
    let started = call(|env, activity| {
        let name = JString::new(env, &file.name)?;
        let bytes = env.byte_array_from_slice(file.content.bytes())?;
        let args = [JValue::Object(&name), JValue::Object(&bytes)];
        env.call_method(activity, jni_str!("saveFile"), jni_sig!("(Ljava/lang/String;[B)V"), &args).map(drop)
    });
    if let Err(error) = started
        && let Some(deliver) = lock(&SAVED).take()
    {
        deliver(Saved::Failed(error));
    }
}

/// From Android 10. If it cannot be known, trying it will tell.
pub fn saves_to_downloads() -> bool {
    call(|env, activity| env.call_method(activity, jni_str!("savesToDownloads"), jni_sig!("()Z"), &[])?.z()).unwrap_or(true)
}

pub fn open_url(url: &str) {
    report(call(|env, activity| {
        let url = JString::new(env, url)?;
        env.call_method(activity, jni_str!("openUrl"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&url)]).map(drop)
    }));
}

pub fn play(samples: Vec<i16>, rate: u32, times: u32) {
    let played = call(|env, activity| {
        let array = env.new_short_array(samples.len())?;
        array.set_region(env, 0, &samples)?;
        let args = [JValue::Object(&array), JValue::Int(rate as i32), JValue::Int(times as i32)];
        env.call_method(activity, jni_str!("play"), jni_sig!("([SII)V"), &args).map(drop)
    });
    SILENT.store(played.is_err(), Ordering::Relaxed);
    report(played);
}

pub fn stop_sound() {
    report(call(|env, activity| env.call_method(activity, jni_str!("stopSound"), jni_sig!("()V"), &[]).map(drop)));
}

/// Fails with texts of around a million letters, which Android does not take.
pub fn copy(text: &str) -> Result<(), ()> {
    let copied = call(|env, activity| {
        let text = JString::new(env, text)?;
        env.call_method(activity, jni_str!("copy"), jni_sig!("(Ljava/lang/String;)Z"), &[JValue::Object(&text)])?.z()
    });
    if copied == Ok(true) { Ok(()) } else { Err(()) }
}

/// Something is on the screen, so the start screen of the system can go.
pub fn ready() {
    report(call(|env, activity| env.call_method(activity, jni_str!("ready"), jni_sig!("()V"), &[]).map(drop)));
}

fn text(value: &JString) -> Option<String> {
    (!value.is_null()).then(|| value.to_string())
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_warren_tools_slint_MainActivity_filePicked<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    name: JString<'local>,
    mime: JString<'local>,
    bytes: JByteArray<'local>,
    error: JString<'local>,
) {
    env.with_env(|env| -> JniResult<()> {
        let source = match text(&error) {
            Some(error) => PickedSource::Failed(error),
            None => PickedSource::Bytes(env.convert_byte_array(&bytes)?.into()),
        };
        let picked = Picked { name: text(&name).unwrap_or_default(), mime: text(&mime).unwrap_or_default(), source };
        if let Some(deliver) = lock(&PICKED).take() {
            deliver(vec![picked]);
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

/// Files that stay where they are: only their address comes. A size of -1 is unknown.
#[unsafe(no_mangle)]
extern "system" fn Java_com_warren_tools_slint_MainActivity_filesPicked<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    uris: JObjectArray<'local, JString<'local>>,
    names: JObjectArray<'local, JString<'local>>,
    sizes: JLongArray<'local>,
) {
    env.with_env(|env| -> JniResult<()> {
        let count = uris.len(env)?;
        let mut lengths = vec![0; count];
        sizes.get_region(env, 0, &mut lengths)?;
        let mut picked = Vec::with_capacity(count);
        for (at, &size) in lengths.iter().enumerate() {
            let (uri, name) = (uris.get_element(env, at)?.to_string(), names.get_element(env, at)?.to_string());
            picked.push(Picked { name, mime: String::new(), source: PickedSource::Uri { uri, size: size.try_into().ok() } });
        }
        if let Some(deliver) = lock(&PICKED).take() {
            deliver(picked);
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_warren_tools_slint_MainActivity_fileSaved<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    file: JString<'local>,
    error: JString<'local>,
) {
    env.with_env(|_| -> JniResult<()> {
        let saved = match (text(&file), text(&error)) {
            (_, Some(error)) => Saved::Failed(error),
            (None, None) => Saved::Cancelled,
            (Some(file), None) => {
                let (uri, name) = file.split_once('\n').unwrap_or(("", &file));
                let file = SavedFile { name: name.to_owned(), path: None, uri: Some(uri.to_owned()).filter(|uri| !uri.is_empty()) };
                if saves_to_downloads() { Saved::InDownloads(file) } else { Saved::Done(file) }
            }
        };
        if let Some(deliver) = lock(&SAVED).take() {
            deliver(saved);
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

pub fn take_shared() -> Option<Shared> {
    lock(&SHARED).take()
}

/// The text of a file, when it has a reasonable size and is text.
fn content(file: &Picked) -> Option<String> {
    use std::io::Read;
    let PickedSource::Uri { uri, size } = &file.source else { return None };
    if size.is_some_and(|size| size > MAX_TEXT) || !tools_core::detect::may_be_text(&file.name, &file.mime) {
        return None;
    }
    let mut bytes = Vec::new();
    // The size can be a lie.
    open_uri(uri).ok()?.take(MAX_TEXT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_TEXT || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Another application shared something. It comes in a thread of its own when it has something to read.
#[unsafe(no_mangle)]
extern "system" fn Java_com_warren_tools_slint_MainActivity_shared<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JObject<'local>,
    shared_text: JString<'local>,
    uris: JObjectArray<'local, JString<'local>>,
    names: JObjectArray<'local, JString<'local>>,
    types: JObjectArray<'local, JString<'local>>,
    sizes: JLongArray<'local>,
    problem: JString<'local>,
) {
    env.with_env(|env| -> JniResult<()> {
        let mut lengths = vec![0; uris.len(env)?];
        sizes.get_region(env, 0, &mut lengths)?;
        let mut files = Vec::with_capacity(lengths.len());
        for (at, &size) in lengths.iter().enumerate() {
            let source = PickedSource::Uri { uri: uris.get_element(env, at)?.to_string(), size: size.try_into().ok() };
            let name = tools_core::files::names::received(&names.get_element(env, at)?.to_string());
            files.push(Picked { name, mime: types.get_element(env, at)?.to_string(), source });
        }
        let content = if let [file] = &files[..] { content(file) } else { None };
        *lock(&SHARED) = Some(Shared { text: text(&shared_text), files, content, problem: text(&problem) });
        // Fails before the window exists, which looks for it.
        let _ = slint::invoke_from_event_loop(crate::app::receive_shared);
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}
