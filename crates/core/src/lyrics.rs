//! The words of a song and when each line of them is sung.
use crate::search::encode;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Seconds from the start.
    pub at: f64,
    /// Empty while nobody sings.
    pub text: String,
}
/// One recording of a song.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub duration: f64,
    pub lines: Vec<Line>,
}

/// Seconds in `mm:ss`, `mm:ss.xx` or `mm:ss:xx`.
fn time(s: &str) -> Option<f64> {
    let (m, rest) = s.split_once(':')?;
    let m: u32 = m.trim().parse().ok()?;
    let s: f64 = rest.trim().replacen(':', ".", 1).parse().ok()?;
    (s.is_finite() && (0.0..60.0).contains(&s)).then_some(m as f64 * 60.0 + s)
}
/// Lines like `[01:02.50] words`, with several times in front if they are sung again.
pub fn parse(lrc: &str) -> Vec<Line> {
    let (mut out, mut offset) = (vec![], 0.0);
    for l in lrc.lines() {
        let (mut rest, mut times) = (l.trim(), vec![]);
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = time(tag) {
                times.push(t);
            } else if let Some(ms) = tag.strip_prefix("offset:").and_then(|o| o.trim().parse::<i32>().ok()) {
                offset = ms as f64 / 1000.0;
            } else {
                break;
            }
            rest = after.trim_start();
        }
        out.extend(times.into_iter().map(|at| Line { at, text: rest.trim().to_string() }));
    }
    // A positive offset means the words come sooner.
    out.iter_mut().for_each(|l| l.at = (l.at - offset).max(0.0));
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

/// The title without what shops and video sites add to it.
fn plain(title: &str) -> String {
    const EXTRA: [&str; 14] = ["feat", "ft.", "official", "video", "vídeo", "clipe", "audio", "áudio", "lyric", "remaster", "visuali", "explicit", "4k", " hd"];
    let extra = |s: &str| EXTRA.iter().any(|x| format!(" {}", s.to_lowercase()).contains(x));
    let mut t = title.trim().to_string();
    while let Some(open) = t.char_indices().filter(|c| matches!(c.1, '(' | '[')).map(|c| c.0).find(|i| extra(t[*i..].split([')', ']']).next().unwrap_or(""))) {
        let end = t[open..].find([')', ']']).map_or(t.len(), |e| open + e + 1);
        t.replace_range(open..end, "");
    }
    if let Some((song, more)) = t.rsplit_once(" - ") {
        if extra(more) {
            t = song.to_string();
        }
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        title.trim().to_string()
    } else {
        t
    }
}
/// What to look for.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub song: String,
    pub artist: String,
    pub duration: f64,
}
/// What to ask for when this plays; `None` for what is hardly a song.
pub fn ask(title: &str, artist: &str, duration: f64) -> Option<Ask> {
    let artist = artist.trim().trim_end_matches(" - Topic").trim_end_matches("VEVO").trim();
    if title.trim().is_empty() || artist.is_empty() || duration > 0.0 && !(40.0..1200.0).contains(&duration) {
        return None;
    }
    let mut song = plain(title);
    // Video sites put the artist in front.
    if let Some((a, t)) = song.split_once(" - ") {
        if a.to_lowercase() == artist.to_lowercase() {
            song = t.to_string();
        }
    }
    Some(Ask { song, artist: artist.to_string(), duration })
}
/// Where LRCLIB answers.
pub fn address(ask: &Ask) -> String {
    format!("https://lrclib.net/api/search?track_name={}&artist_name={}", encode(&ask.song), encode(&ask.artist))
}
/// The recordings in an answer that say when each line is sung.
pub fn songs(json: &str) -> Vec<Song> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let song = |x: &Value| {
        let lines = parse(x["syncedLyrics"].as_str()?);
        (lines.len() > 1).then_some(Song { duration: x["duration"].as_f64()?, lines })
    };
    v.as_array().into_iter().flatten().filter_map(song).collect()
}
/// Seconds between two copies of the same recording.
const NEAR: f64 = 3.0;
/// The recording that is as long as what is playing. In another one the words would come at the wrong time.
pub fn pick(songs: &[Song], duration: f64) -> Option<&Song> {
    let off = |s: &Song| (s.duration - duration).abs();
    songs.iter().filter(|s| duration > 0.0 && off(s) <= NEAR).min_by(|a, b| off(a).total_cmp(&off(b)))
}
/// The line at `t`, unless the first one is still to come.
pub fn line_at(lines: &[Line], t: f64) -> Option<usize> {
    lines.partition_point(|l| l.at <= t).checked_sub(1)
}

/// Places that know more songs than LRCLIB, Chinese ones above all. They have no public interface, so each is only asked if somebody wants it.
/// All work alike: a search, then the words of one of the songs it found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Kugou,
    NetEase,
}
/// One song in the answer to a search.
struct Hit {
    song: String,
    artist: String,
    duration: f64,
    words: String,
}
impl Source {
    pub fn search(self, ask: &Ask) -> String {
        match self {
            // Without the dash it misses many songs.
            Source::Kugou => {
                let what = encode(&format!("{} - {}", ask.artist, ask.song));
                format!("https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword={what}&duration={:.0}", ask.duration * 1000.0)
            }
            Source::NetEase => format!("https://music.163.com/api/search/get?type=1&limit=20&s={}", encode(&format!("{} {}", ask.song, ask.artist))),
        }
    }
    fn hits(self, json: &str) -> Vec<Hit> {
        let v: Value = serde_json::from_str(json).unwrap_or_default();
        let hit = |x: &Value| {
            let (song, artist, words) = match self {
                Source::Kugou => {
                    let words = format!("https://lyrics.kugou.com/download?ver=1&client=pc&fmt=lrc&charset=utf8&id={}&accesskey={}", encode(&text(&x["id"])?), encode(x["accesskey"].as_str()?));
                    (&x["song"], x["singer"].as_str()?.to_string(), words)
                }
                Source::NetEase => {
                    let artists: Vec<_> = x["artists"].as_array()?.iter().filter_map(|a| a["name"].as_str()).collect();
                    (&x["name"], artists.join("/"), format!("https://music.163.com/api/song/lyric?lv=-1&id={}", encode(&text(&x["id"])?)))
                }
            };
            Some(Hit { song: song.as_str()?.to_string(), artist, duration: x["duration"].as_f64()? / 1000.0, words })
        };
        let list = match self {
            Source::Kugou => &v["candidates"],
            Source::NetEase => &v["result"]["songs"],
        };
        list.as_array().into_iter().flatten().filter_map(hit).collect()
    }
    /// How long the song is in the answer to a search, and where its words are. The artist has to be the right one: there are covers of
    /// the same length. `simple` turns traditional Chinese into simplified, since players and sources differ in what they write.
    pub fn choose(self, json: &str, ask: &Ask, simple: impl Fn(&str) -> String) -> Option<(f64, String)> {
        let (song, artist) = (simple(&ask.song), simple(&ask.artist));
        let off = |h: &Hit| (h.duration - ask.duration).abs();
        let same = |h: &Hit| off(h) <= NEAR && same_song(&simple(&h.song), &song) && same_artist(&simple(&h.artist), &artist);
        self.hits(json).into_iter().filter(same).min_by(|a, b| off(a).total_cmp(&off(b))).map(|h| (h.duration, h.words))
    }
    /// The words in the second answer; none for a song without a singer.
    pub fn words(self, json: &str) -> Vec<Line> {
        let v: Value = serde_json::from_str(json).unwrap_or_default();
        let lrc = match self {
            Source::Kugou => v["content"].as_str().and_then(base64).and_then(|b| String::from_utf8(b).ok()),
            Source::NetEase => v["lrc"]["lyric"].as_str().map(String::from),
        };
        let lines = parse(lrc.unwrap_or_default().trim_start_matches('\u{feff}'));
        // "Pure music", which both write in place of the words.
        if lines.len() < 2 || lines.iter().any(|l| l.text.starts_with("纯音乐")) {
            return vec![];
        }
        lines
    }
}
/// A number or a text, as text.
fn text(v: &Value) -> Option<String> {
    v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string()))
}
/// Letters and digits only.
fn bare(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
/// Is it the same title, apart from what stands in brackets? A concert or a remix is another song: its words come at other times.
fn same_song(a: &str, b: &str) -> bool {
    const OTHER: [&str; 9] = ["live", "现场", "mix", "dj", "demo", "acoustic", "cover", "翻唱", "伴奏"];
    let name = |s: &str| {
        let short = bare(s.split(['(', '（', '[', '【']).next().unwrap_or(""));
        if short.is_empty() {
            bare(s)
        } else {
            short
        }
    };
    let kind = |s: &str| OTHER.map(|x| s.to_lowercase().contains(x));
    !name(a).is_empty() && name(a) == name(b) && kind(a) == kind(b)
}
/// Have they somebody in common? Every place writes several artists in its own way.
fn same_artist(a: &str, b: &str) -> bool {
    let each = |s: &str| s.split(['/', '、', ',', '，', ';', '&', '(', ')', '（', '）']).map(bare).filter(|n| !n.is_empty()).collect::<Vec<_>>();
    let b = each(b);
    each(a).iter().any(|n| b.contains(n))
}
fn base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        (bits, n) = (bits << 6 | v as u32, n + 6);
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wanted(song: &str, artist: &str, duration: f64) -> Ask {
        Ask { song: song.into(), artist: artist.into(), duration }
    }
    #[test]
    fn reads_lines_in_order() {
        let l = parse("[ar:Somebody]\n[00:12.50] First\n[01:02.00][00:30:25] Again \n[00:20.00]\nno time\n[99] [00:61.0] odd\n[00:01.5");
        let want = [(12.5, "First"), (20.0, ""), (30.25, "Again"), (62.0, "Again")];
        assert_eq!(l, want.map(|(at, text)| Line { at, text: text.into() }));
        assert_eq!(parse("[offset:500]\n[00:02.00]a\n[00:00.10]b").iter().map(|l| l.at).collect::<Vec<_>>(), [0.0, 1.5]);
        assert_eq!([0.0, 12.5, 29.0, 500.0].map(|t| line_at(&l, t)), [None, Some(0), Some(1), Some(3)]);
    }
    #[test]
    fn asks_for_the_song_itself() {
        for (title, want) in [
            ("Song (feat. Other) [Official Video]", "Song"),
            ("Song - 2011 Remaster", "Song"),
            ("Song (Part 2)", "Song (Part 2)"),
            ("Song - Live", "Song - Live"),
            ("Canção (Clipe Oficial", "Canção"),
            ("(Official Video)", "(Official Video)"),
        ] {
            assert_eq!(plain(title), want);
        }
        assert_eq!(address(&ask("Band - A Song (Official Audio)", "Band - Topic", 200.0).unwrap()), "https://lrclib.net/api/search?track_name=A%20Song&artist_name=Band");
        assert_eq!((ask("Talk", "", 200.0), ask("Talk", "Channel", 5000.0), ask(" ", "x", 200.0)), (None, None, None));
    }
    #[test]
    fn takes_the_recording_of_the_same_length() {
        let s = songs(
            r#"[{"duration":200.0,"syncedLyrics":"[00:01.00]a\n[00:02.00]b"},{"duration":203.4,"syncedLyrics":"[00:03.00]c\n[00:04.00]d"},{"duration":201,"syncedLyrics":null},{"duration":201,"syncedLyrics":""}]"#,
        );
        assert_eq!(s.len(), 2);
        assert_eq!([199.0, 202.9, 210.0, 0.0].map(|d| pick(&s, d).map(|s| s.lines[0].text.as_str())), [Some("a"), Some("c"), None, None]);
        assert!(songs("<html>").is_empty());
    }
    #[test]
    fn finds_words_at_kugou() {
        let ask = wanted("晴天", "周杰倫", 269.0);
        assert!(Source::Kugou.search(&wanted("A", "B", 200.4)).ends_with("&keyword=B%20-%20A&duration=200400"));
        let json = r#"{"candidates":[
            {"id":"1","accesskey":"K1","singer":"Somebody","song":"晴天","duration":269000},
            {"id":"2","accesskey":"K2","singer":"周杰伦","song":"晴天 (Live)","duration":269000},
            {"id":"3","accesskey":"K3","singer":"周杰伦","song":"晴天","duration":275000},
            {"id":4,"accesskey":"K 4","singer":"周杰伦、Somebody","song":"晴天（电影插曲）","duration":267500}]}"#;
        let simple = |s: &str| s.replace('倫', "伦");
        let (duration, url) = Source::Kugou.choose(json, &ask, simple).unwrap();
        assert_eq!((duration, url.as_str()), (267.5, "https://lyrics.kugou.com/download?ver=1&client=pc&fmt=lrc&charset=utf8&id=4&accesskey=K%204"));
        assert_eq!(Source::Kugou.choose("<html>", &ask, simple), None);
        // "[00:01.00]a\r\n[00:02.00]b" behind a byte order mark.
        let l = Source::Kugou.words(r#"{"content":"77u/WzAwOjAxLjAwXWENClswMDowMi4wMF1i"}"#);
        assert_eq!(l, [(1.0, "a"), (2.0, "b")].map(|(at, text)| Line { at, text: text.into() }));
        assert!(Source::Kugou.words(r#"{"content":"%"}"#).is_empty());
    }
    #[test]
    fn finds_words_at_netease() {
        let json = r#"{"result":{"songs":[
            {"id":1,"name":"Song","artists":[{"name":"Cover Band"}],"duration":200000},
            {"id":2,"name":"Song (伴奏)","artists":[{"name":"One"}],"duration":200000},
            {"id":3,"name":"Song","artists":[{"name":"Two"},{"name":"X(One)"}],"duration":201000}]},"code":200}"#;
        let find = |a: &Ask| Source::NetEase.choose(json, a, str::to_string);
        assert_eq!(find(&wanted("SONG", "One, Three", 200.0)), Some((201.0, "https://music.163.com/api/song/lyric?lv=-1&id=3".into())));
        assert_eq!([find(&wanted("Song", "Four", 200.0)), find(&wanted("Song", "One", 210.0)), find(&wanted("Song 2", "One", 200.0))], [None, None, None]);
        assert_eq!(Source::NetEase.choose(r#"{"result":{},"code":200}"#, &wanted("Song", "One", 200.0), str::to_string), None);
        let l = Source::NetEase.words(r#"{"lrc":{"lyric":"{\"t\":0}\n[00:01.000] a\n[00:02.500]b\n"}}"#);
        assert_eq!(l, [(1.0, "a"), (2.5, "b")].map(|(at, text)| Line { at, text: text.into() }));
        assert!(Source::NetEase.words(r#"{"lrc":{"lyric":"[00:00.00] 作曲 : One\n[00:05.00]纯音乐，请欣赏"}}"#).is_empty());
    }
}
