//! How a `chad/activity` line is shown: its verb becomes an icon (D116).

/// What an activity is, for its icon and color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Game,
    Music,
    Video,
    Screen,
}

/// The verb desktop shares while streaming a game it detected.
pub const STREAMING: &str = "Streaming ";
/// The line desktop shares while sharing anything else.
pub const SHARING: &str = "Sharing their screen";

/// `line` without its verb. `short`, for lists, leaves only a song's artist:
/// `artist` (`chad/artist`) when the sender set it, else split from the line.
pub fn shown<'a>(line: &'a str, artist: Option<&'a str>, short: bool) -> (Kind, &'a str) {
    let verbs = [
        ("Playing ", Kind::Game),
        ("Listening to ", Kind::Music),
        ("Watching ", Kind::Video),
        (STREAMING, Kind::Screen),
    ];
    if line == SHARING {
        return (Kind::Screen, line);
    }
    let Some((rest, kind)) = verbs
        .iter()
        .find_map(|(v, k)| line.strip_prefix(v).map(|r| (r, *k)))
    else {
        return (Kind::Game, line);
    };
    if !short || kind != Kind::Music {
        return (kind, rest);
    }
    let guess = || {
        // Senders without `chad/artist`: "Title by Artist[ on Player]", so an
        // artist named "X on Y" loses " on Y" here.
        rest.rsplit_once(" by ")
            .map_or(rest, |(_, a)| a.rsplit_once(" on ").map_or(a, |(a, _)| a))
    };
    (kind, artist.filter(|a| !a.is_empty()).unwrap_or_else(guess))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_become_kinds() {
        let p = |l, short| shown(l, None, short);
        assert_eq!(p("Playing Destiny 2", true), (Kind::Game, "Destiny 2"));
        let song = "Listening to Stand by Me by Bring Me The Horizon on Spotify";
        assert_eq!(p(song, true), (Kind::Music, "Bring Me The Horizon"));
        assert_eq!(
            p(song, false),
            (
                Kind::Music,
                "Stand by Me by Bring Me The Horizon on Spotify"
            )
        );
        let hands = "Listening to Song by Hands on Fire";
        assert_eq!(shown(hands, Some("Hands on Fire"), true).1, "Hands on Fire");
        assert_eq!(
            shown(hands, Some("Hands on Fire"), false).1,
            "Song by Hands on Fire"
        );
        assert_eq!(p("Listening to Radio", true), (Kind::Music, "Radio"));
        assert_eq!(p("Streaming Destiny 2", true), (Kind::Screen, "Destiny 2"));
        assert_eq!(p(SHARING, true), (Kind::Screen, SHARING));
        assert_eq!(p("Watching Y", true), (Kind::Video, "Y"));
        assert_eq!(p("Competing in Z", true), (Kind::Game, "Competing in Z"));
    }
}
