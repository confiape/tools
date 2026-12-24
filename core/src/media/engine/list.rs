//! Which links are of a list of videos.

use telluride::extractor::youtube::ids::{self, Target};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListLink {
    /// A playlist, a channel, an album or a search.
    Only,
    /// A video opened from a playlist, which is at this address.
    Around(Url),
}

fn target(url: &Url) -> Option<Target> {
    ids::classify(&telluride::url::Url::parse(url.as_str()).ok()?)
}

pub fn is_youtube_video(url: &Url) -> bool {
    matches!(target(url), Some(Target::Video(_)))
}

/// None for a link of a single video.
pub fn list_link(url: &Url) -> Option<ListLink> {
    match target(url) {
        Some(Target::Video(_)) => {
            let id = url.query_pairs().find(|(name, _)| name == "list")?.1;
            // The mixes have no end, and the others belong to an account.
            let is_public = ids::is_playlist_id(&id) && !["RD", "WL", "LL", "LM", "UL", "TL"].iter().any(|start| id.starts_with(start));
            let list = Url::parse_with_params("https://www.youtube.com/playlist", [("list", &*id)]).ok()?;
            is_public.then_some(ListLink::Around(list))
        }
        Some(_) => Some(ListLink::Only),
        None => {
            let host = url.host_str()?;
            let is_list = match host.trim_start_matches("www.").trim_start_matches("m.") {
                "soundcloud.com" => url.path().contains("/sets/"),
                host if host.ends_with(".bandcamp.com") => url.path().starts_with("/album/"),
                _ => false,
            };
            is_list.then_some(ListLink::Only)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_list_from_a_video() {
        let link = |text: &str| list_link(&Url::parse(text).unwrap());
        for text in [
            "https://www.youtube.com/playlist?list=PL6B3937A5D230E335",
            "https://www.youtube.com/@blender/videos",
            "https://www.youtube.com/results?search_query=rust",
            "https://soundcloud.com/someone/sets/some",
            "https://someone.bandcamp.com/album/some",
        ] {
            assert_eq!(link(text), Some(ListLink::Only), "{text}");
        }
        let list = Url::parse("https://www.youtube.com/playlist?list=PL6B3937A5D230E335").unwrap();
        for text in ["https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=PL6B3937A5D230E335&index=2", "https://youtu.be/aqz-KE-bpKQ?list=PL6B3937A5D230E335"] {
            assert_eq!(link(text), Some(ListLink::Around(list.clone())), "{text}");
        }
        for text in ["https://youtu.be/aqz-KE-bpKQ", "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=RDaqz-KE-bpKQ&start_radio=1", "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=WL", "https://vimeo.com/1", "https://soundcloud.com/someone/song"] {
            assert_eq!(link(text), None, "{text}");
        }
    }
}
