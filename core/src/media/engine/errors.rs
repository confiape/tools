//! Messages of the crate, which are those of the sites or of yt-dlp, to the
//! app's own errors.

use telluride::Error;

use super::super::{ErrorCode, MediaError};

pub fn translate(error: &Error) -> MediaError {
    let text = error.to_string();
    let code = match error {
        // Vimeo answers this for the videos that it does not let others show.
        Error::Http { status: 401 | 403, url } if url.contains("player.vimeo.com") => ErrorCode::OnlyThere,
        Error::Http { status, .. } => status_code(*status),
        Error::Network(_) => ErrorCode::Network,
        Error::InvalidUrl(_) | Error::Unsupported(_) => ErrorCode::Unsupported,
        Error::Io(_) if is_full(&text) => ErrorCode::DiskFull,
        Error::Io(_) => ErrorCode::CannotSave,
        Error::Extractor { .. } | Error::Download(_) => from_text(&text),
        _ => ErrorCode::Outdated,
    };
    MediaError::with_detail(code, text)
}

fn status_code(status: u16) -> ErrorCode {
    match status {
        401 | 407 => ErrorCode::Login,
        404 | 410 => ErrorCode::NotFound,
        429 => ErrorCode::RateLimited,
        451 => ErrorCode::Region,
        _ => ErrorCode::Rejected,
    }
}

fn is_full(text: &str) -> bool {
    text.contains("No space left") || text.contains("(os error 28)") || text.contains("(os error 112)")
}

/// In order: the first that matches wins, so the more specific ones go first.
const PHRASES: [(ErrorCode, &[&str]); 14] = [
    (ErrorCode::BotCheck, &["not a bot", "captcha", "bot check"]),
    (ErrorCode::RateLimited, &["rate-limit", "rate limit", "too many requests"]),
    (ErrorCode::Age, &["your age", "age-restricted", "age restricted", "nsfw"]),
    (ErrorCode::Members, &["members-only", "members only", "join this channel", "premium", "subscriber"]),
    (ErrorCode::Private, &["is private", "private video", "protected tweet", "private account"]),
    (ErrorCode::Region, &["in your country", "your region", "geo restriction", "geo-restrict"]),
    (ErrorCode::Protected, &["drm"]),
    (ErrorCode::Live, &["live stream", "live event", "premieres in"]),
    (ErrorCode::Login, &["sign in", "log in", "login", "logged-in", "logged in", "authentication"]),
    (ErrorCode::Network, &["read error", "incomplete read", "unable to download webpage", "server does not answer"]),
    (ErrorCode::NotFound, &["unavailable", "not available", "isn't available", "removed", "does not exist", "not found", "no longer", "terminated", "blocked from accessing", "http error 404", "http error 410"]),
    (ErrorCode::NoMedia, &["no video", "no media", "no audio", "web page, not a video"]),
    (ErrorCode::Rejected, &["http error"]),
    (ErrorCode::Unsupported, &["unsupported url", "cannot be downloaded"]),
];

fn from_text(text: &str) -> ErrorCode {
    let text = text.to_ascii_lowercase().replace('\u{2019}', "'");
    let found = PHRASES.iter().find(|(_, phrases)| phrases.iter().any(|phrase| text.contains(phrase)));
    found.map_or(ErrorCode::Outdated, |(code, _)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_why_a_site_refused() {
        for (message, code) in [
            ("x: Private video. Sign in if you've been granted access to this video", ErrorCode::Private),
            ("x: Sign in to confirm you\u{2019}re not a bot. Use --cookies", ErrorCode::BotCheck),
            ("x: Sign in to confirm your age. This video may be inappropriate for some users.", ErrorCode::Age),
            ("x: Join this channel to get access to members-only content", ErrorCode::Members),
            ("x: The uploader has not made this video available in your country", ErrorCode::Region),
            ("x: This is a live stream, and live streams are not supported", ErrorCode::Live),
            ("x: Video unavailable", ErrorCode::NotFound),
            ("x: This video has been removed by the uploader", ErrorCode::NotFound),
            ("The webpage request was redirected to the login page", ErrorCode::Login),
            ("This video is DRM protected", ErrorCode::Protected),
            ("x: No video formats found", ErrorCode::NoMedia),
            ("something new", ErrorCode::Outdated),
        ] {
            let error = translate(&Error::extractor("youtube", message));
            assert_eq!(error.code, code, "{message}");
            assert!(error.detail.unwrap().contains(message));
        }
    }

    #[test]
    fn explains_technical_failures() {
        let http = |status| translate(&Error::Http { status, url: String::new() }).code;
        assert_eq!([404, 429, 403, 500, 401].map(http), [ErrorCode::NotFound, ErrorCode::RateLimited, ErrorCode::Rejected, ErrorCode::Rejected, ErrorCode::Login]);
        let vimeo = Error::Http { status: 403, url: "https://player.vimeo.com/video/1/config".into() };
        assert_eq!(translate(&vimeo).code, ErrorCode::OnlyThere);
        assert_eq!(translate(&Error::Network("dns".into())).code, ErrorCode::Network);
        assert_eq!(translate(&Error::Io("No space left on device (os error 28)".into())).code, ErrorCode::DiskFull);
        assert_eq!(translate(&Error::Parse("x".into())).code, ErrorCode::Outdated);
        let download = |text: &str| translate(&Error::Download(text.into())).code;
        assert_eq!(download("unable to download video data: HTTP Error 403: Forbidden"), ErrorCode::Rejected);
        assert_eq!(download("unable to download video data: read error: timed out"), ErrorCode::Network);
    }
}
