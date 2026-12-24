//! Safe HTTP detection for native rich text and its hit targets.
use windows_sys::Win32::Foundation::RECT;

#[derive(Clone,Debug)]
pub enum Kind{Url{hidden:bool},User(i64),Hashtag}
#[derive(Clone)]
pub struct Link {
    pub rect: RECT,
    pub url: String,
    pub kind:Kind,
}

struct Span<'a> {
    start: usize,
    end: usize,
    url: &'a str,
}

fn spans(text: &str) -> Vec<Span<'_>> {
    let mut out = Vec::new();
    let mut after = 0;
    let mut units = 0;
    for (pos, _) in text.match_indices(['h', 'H','t','T']) {
        if pos < after
            || text[..pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let rest = &text[pos..];
        let Some(scheme) = ["https://", "http://","tg://"].iter().find(|s| {
            rest.get(..s.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(s))
        }) else {
            continue;
        };
        let raw = rest
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '<' | '>' | '"' | '\'' | '«' | '»' | '“' | '”' | '‘' | '’'
                    )
            })
            .next()
            .unwrap_or("");
        let mut url = raw.trim_end_matches(['.', ',', ';', ':', '!', '?', '…']);
        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
            let extra = url
                .matches(close)
                .count()
                .saturating_sub(url.matches(open).count());
            for _ in 0..extra {
                if let Some(shorter) = url.strip_suffix(close) {
                    url = shorter;
                } else {
                    break;
                }
            }
        }
        let host = url[scheme.len()..]
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("");
        if host.is_empty() || host.contains('@') || url.len()>4096 || url.chars().any(|c| c.is_control() || matches!(c,'\\'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')) {continue;}
        if *scheme=="tg://"&&!crate::bot_social_data::safe_telegram_link(url){continue;}
        let start = units + text[after..pos].encode_utf16().count();
        let end = start + url.encode_utf16().count();
        if end > 8300 {
            break;
        }
        out.push(Span { start, end, url });
        units = end;
        after = pos + url.len();
    }
    out
}

pub(crate) fn safe_http(url: &str) -> bool {
    let parsed = spans(url);
    !url.starts_with("tg://")&&parsed.len() == 1 && parsed[0].start == 0 && parsed[0].url == url
}
pub(crate) fn http_ranges(text:&str) -> Vec<(std::ops::Range<usize>,String)> {
    spans(text).into_iter().map(|s|(s.start..s.end,s.url.to_owned())).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_urls_only() {
        let text = "📎 Пуск - https://kick.com/slaffneft, (http://test.org/a(b)).";
        let entries = spans(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].url, "https://kick.com/slaffneft");
        assert_eq!(entries[0].start, "📎 Пуск - ".encode_utf16().count());
        assert_eq!(entries[1].url, "http://test.org/a(b)");
        assert!(spans(
            "file:///C:/test ftp://test abcHTTP://bad https://a@b https://test\u{202e}org"
        )
        .is_empty());
    }
}
