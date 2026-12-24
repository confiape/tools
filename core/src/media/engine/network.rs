//! Network access for the crate: cancellable at any moment, and with a limit
//! on which YouTube apps it may present itself as.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use telluride::extractor::youtube::{clients, ids};
use telluride::http::{Fetcher, Request, Response, Stream, UreqFetcher};
use telluride::js::{ChallengeCache, ChallengeKind, ChallengeRequest, PlayerInput, Solver, SOLVER_VERSION};
use telluride::model::Format;
use telluride::{Error, Result};

use super::super::Job;

/// Without any data for this long, the connection counts as lost.
const STALL: Duration = Duration::from_secs(30);
/// For a whole file. The crate allows one minute, too little without resuming.
const TRANSFER: Duration = Duration::from_secs(6 * 60 * 60);
/// The crate gives its script engine 30 seconds and forgets the work if it
/// takes longer, which can happen on a slow phone.
const SOLVER: Duration = Duration::from_secs(5 * 60);
/// An answer that the crate does not retry.
const CANCELLED: u16 = 499;
/// The name this app gives of itself where the crate would give that of another service.
const AGENT: &str = concat!("ToolsSlint/", env!("CARGO_PKG_VERSION"));
const TICK: Duration = Duration::from_millis(100);

/// Which way to ask YouTube for a video.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Only with the app identity that needs no scripts: one second and little memory.
    Light,
    /// Also with the one that needs the player script solved.
    Full,
}

pub struct Network {
    job: Job,
    route: Route,
}

/// Waits for a result while the job is alive. `limit` is for each wait.
pub fn wait<T>(receive: &Receiver<T>, job: &Job, limit: Option<Duration>) -> Option<T> {
    let start = Instant::now();
    while !job.is_cancelled() && limit.is_none_or(|limit| start.elapsed() < limit) {
        match receive.recv_timeout(TICK) {
            Ok(value) => return Some(value),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

/// The crate says that it is the robot of Facebook to get past some checks of
/// Facebook and TikTok. This app does not pretend that; they also answer to its own name.
fn identify(request: &mut Request) {
    let is_robot = request.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("user-agent") && value.contains("facebookexternalhit"));
    if is_robot || telluride::url::Url::parse(&request.url).is_ok_and(|url| wants_own_name(&url.host, &url.path)) {
        request.headers.retain(|name, _| !name.eq_ignore_ascii_case("user-agent"));
        request.headers.insert("User-Agent".into(), AGENT.into());
    }
    // The page for phones asks to log in where the other one shows the video.
    if let Some(rest) = request.url.strip_prefix("https://m.facebook.com/share/") {
        request.url = format!("https://www.facebook.com/share/{rest}");
    }
}

/// TikTok, and the short links of Facebook. The crate asks for those as a browser, but
/// without all that a browser sends, and Facebook answers with an error 400.
fn wants_own_name(host: &str, path: &str) -> bool {
    let is_of = |site: &str| host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
    is_of("tiktok.com") || is_of("fb.watch") || (is_of("facebook.com") && path.starts_with("/share/"))
}

fn client() -> Arc<UreqFetcher> {
    static CLIENT: OnceLock<Arc<UreqFetcher>> = OnceLock::new();
    CLIENT.get_or_init(|| Arc::new(UreqFetcher::new(false))).clone()
}

impl Network {
    pub fn new(job: &Job, route: Route) -> Self {
        Network { job: job.clone(), route }
    }

    fn is_allowed(&self, request: &Request) -> bool {
        let identity = request.headers.get("X-YouTube-Client-Name").and_then(|id| id.parse::<u32>().ok());
        // The crate uses this one to open age-restricted videos without an
        // account. This app shows the restriction instead.
        if identity == Some(clients::WEB_EMBEDDED.id) {
            return false;
        }
        // Only saves a download that the page itself makes unnecessary.
        if request.url.ends_with("youtube.com/iframe_api") {
            return false;
        }
        self.route == Route::Full || !(identity == Some(clients::TV_SAMSUNG.id) || is_player(&request.url))
    }

    /// Whether the site refuses the last byte of this stream.
    pub fn refuses_the_end(&self, format: &Format) -> bool {
        let Some(last) = format.filesize.filter(|size| *size > 1).map(|size| size - 1) else { return false };
        let mut request = Request::get(&format.url);
        request.headers = format.http_headers.clone();
        request.headers.insert("Range".into(), format!("bytes={last}-{last}"));
        self.open(&request).is_ok_and(|stream| (400..500).contains(&stream.status))
    }
}

impl Fetcher for Network {
    fn persist_cache(&self) -> bool {
        true
    }

    fn fetch(&self, request: &Request) -> Result<Response> {
        if !self.is_allowed(request) {
            return Err(Error::Network("Not used by this app".into()));
        }
        let (send, receive) = mpsc::channel();
        let mut owned = request.clone();
        identify(&mut owned);
        std::thread::spawn(move || {
            let _ = send.send(client().fetch(&owned));
        });
        let response = wait(&receive, &self.job, None).unwrap_or_else(|| Err(Error::Network("Cancelled".into())))?;
        if response.status == 200 && is_player(&request.url) {
            solve_ahead(&request.url, &response, &ChallengeCache::system());
        }
        Ok(response)
    }

    /// Reads on another thread, so cancelling does not wait for a slow server.
    fn open(&self, request: &Request) -> Result<Stream> {
        let mut request = request.clone();
        identify(&mut request);
        request.timeout = request.timeout.or(Some(TRANSFER));
        let (send_head, receive_head) = mpsc::channel();
        // A few blocks: a slow disk must not make the memory grow.
        let (send_block, receive_block) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            let stream = match client().open(&request) {
                Ok(stream) => stream,
                Err(error) => return drop(send_head.send(Err(error))),
            };
            if send_head.send(Ok((stream.status, stream.headers))).is_ok() {
                pump(stream.reader, &send_block);
            }
        });
        match wait(&receive_head, &self.job, Some(STALL)) {
            Some(head) => {
                let (status, headers) = head?;
                let reader = Blocks { receive: receive_block, job: self.job.clone(), block: Vec::new(), read: 0 };
                Ok(Stream { status, headers, reader: Box::new(reader) })
            }
            None if self.job.is_cancelled() => Ok(Stream { status: CANCELLED, headers: BTreeMap::new(), reader: Box::new(io::empty()) }),
            None => Err(Error::Network("The server does not answer".into())),
        }
    }
}

/// Sends the content in blocks until it ends, fails or nobody listens. An
/// empty block marks the end.
fn pump(mut reader: impl Read, send: &mpsc::SyncSender<io::Result<Vec<u8>>>) {
    loop {
        let mut block = vec![0; 64 * 1024];
        let result = match reader.read(&mut block) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result,
        };
        let last = !matches!(result, Ok(size) if size > 0);
        let message = result.map(|size| {
            block.truncate(size);
            block
        });
        if send.send(message).is_err() || last {
            return;
        }
    }
}

struct Blocks {
    receive: Receiver<io::Result<Vec<u8>>>,
    job: Job,
    block: Vec<u8>,
    read: usize,
}

impl Read for Blocks {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.job.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        if self.read == self.block.len() {
            self.block = wait(&self.receive, &self.job, Some(STALL)).unwrap_or_else(|| Err(io::ErrorKind::TimedOut.into()))?;
            self.read = 0;
        }
        let size = buffer.len().min(self.block.len() - self.read);
        buffer[..size].copy_from_slice(&self.block[self.read..self.read + size]);
        self.read += size;
        Ok(size)
    }
}

fn is_player(url: &str) -> bool {
    ids::player_id(url).is_some()
}

/// The name the crate gives to an analyzed player in its cache.
fn player_key(url: &str) -> Option<String> {
    let variant = if ids::is_tcl_player(url) { "-tcl" } else { "" };
    Some(format!("{}{variant}-ejs{SOLVER_VERSION}", ids::player_id(url)?))
}

/// Analyzes the player with more time than the crate allows and leaves the
/// result in its cache, where the crate looks first.
fn solve_ahead(url: &str, response: &Response, cache: &ChallengeCache) {
    let Some(key) = player_key(url).filter(|key| !cache.contains("player", key)) else { return };
    let request = ChallengeRequest { kind: ChallengeKind::N, challenges: vec!["warmup".into()] };
    let solution = Solver::new().with_deadline(SOLVER).solve_player(&PlayerInput::Raw(&response.text()), true, &[request]);
    if let Some(player) = solution.ok().and_then(|solution| solution.preprocessed_player) {
        cache.store_text("player", &key, &player);
        cache.prune("player", 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(route: Route) -> Network {
        Network::new(&Job::default(), route)
    }

    #[test]
    fn never_opens_age_restricted_videos() {
        let request = clients::WEB_EMBEDDED.player_request("aqz-KE-bpKQ", None, None);
        assert!(!network(Route::Light).is_allowed(&request));
        assert!(!network(Route::Full).is_allowed(&request));
    }

    #[test]
    fn opens_the_short_links_of_facebook_with_its_own_name() {
        assert!(wants_own_name("www.facebook.com", "/share/v/1AscGLNPh2/"));
        assert!(wants_own_name("facebook.com", "/share/r/abc/"));
        assert!(wants_own_name("fb.watch", "/abc/"));
        assert!(wants_own_name("vm.tiktok.com", "/abc/"));
        assert!(!wants_own_name("www.facebook.com", "/reel/1740568487505385/"));
        assert!(!wants_own_name("notfacebook.com", "/share/v/abc/"));
        let mut request = Request::get("https://m.facebook.com/share/v/abc/");
        identify(&mut request);
        assert_eq!((request.url.as_str(), request.headers["User-Agent"].as_str()), ("https://www.facebook.com/share/v/abc/", AGENT));
    }

    #[test]
    fn does_not_pretend_to_be_the_robot_of_a_site() {
        let sent = |url: &str, agent: &str| {
            let mut request = Request::get(url).header("User-Agent", agent);
            identify(&mut request);
            request.headers["User-Agent"].clone()
        };
        assert_eq!(sent("https://video.xx.fbcdn.net/a.mp4", "facebookexternalhit/1.1"), AGENT);
        assert_eq!(sent("https://vm.tiktok.com/ZM1", "x"), AGENT);
        assert_eq!(sent("https://example.com/", "x"), "x");
    }

    #[test]
    fn the_light_route_needs_no_scripts() {
        let tv = clients::TV_SAMSUNG.player_request("aqz-KE-bpKQ", None, None);
        let vision = clients::VISIONOS.player_request("aqz-KE-bpKQ", None, None);
        let player = Request::get("https://www.youtube.com/s/player/e03ac44d/player_es6.vflset/en_US/base.js");
        let page = Request::get("https://www.youtube.com/watch?v=aqz-KE-bpKQ");
        let allowed = |route| [&tv, &player, &vision, &page].map(|request| network(route).is_allowed(request));
        assert_eq!(allowed(Route::Light), [false, false, true, true]);
        assert_eq!(allowed(Route::Full), [true; 4]);
    }

    #[test]
    fn keeps_the_cache_names_of_the_crate() {
        use telluride::extractor::youtube::challenges::needs_player_download;
        let folder = std::env::temp_dir().join(format!("tools-core-player-{}", std::process::id()));
        let cache = ChallengeCache::at(&folder);
        for variant in ["player_es6.vflset/en_US/base.js", "player_es6_tcl.vflset/en_US/base.js"] {
            let url = format!("https://www.youtube.com/s/player/e03ac44d/{variant}");
            assert!(needs_player_download(&cache, &url));
            cache.store_text("player", &player_key(&url).unwrap(), "x");
            assert!(!needs_player_download(&cache, &url), "{variant}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_every_block_in_order_and_stops_when_cancelled() {
        let job = Job::default();
        let content: Vec<u8> = (0..200_000_u32).map(|value| value as u8).collect();
        let open = |content: Vec<u8>| {
            let (send, receive) = mpsc::sync_channel(4);
            std::thread::spawn(move || pump(io::Cursor::new(content), &send));
            Blocks { receive, job: job.clone(), block: Vec::new(), read: 0 }
        };
        let mut read = Vec::new();
        open(content.clone()).read_to_end(&mut read).unwrap();
        assert_eq!(read, content);

        let mut reader = open(content);
        reader.read_exact(&mut [0; 10]).unwrap();
        job.cancel();
        assert!(reader.read(&mut [0; 10]).is_err());
    }

    #[test]
    fn waiting_ends_soon_after_cancelling() {
        let job = Job::default();
        let (_send, receive) = mpsc::channel::<()>();
        let start = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                job.cancel();
            });
            assert!(wait(&receive, &job, None).is_none());
        });
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    /// On a slow processor this takes longer than the 30 seconds of the crate.
    #[test]
    #[ignore = "uses the network"]
    fn analyzes_the_current_player() {
        use telluride::extractor::youtube::challenges::{fetch_iframe_player_id, needs_player_download, player_url_for_id};
        let folder = std::env::temp_dir().join(format!("tools-core-solve-{}", std::process::id()));
        let cache = ChallengeCache::at(&folder);
        let url = player_url_for_id(&fetch_iframe_player_id(client().as_ref()).unwrap());
        let response = client().fetch(&Request::get(&url)).unwrap();
        let start = Instant::now();
        solve_ahead(&url, &response, &cache);
        println!("{url} in {:.1?}", start.elapsed());
        assert!(!needs_player_download(&cache, &url));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
