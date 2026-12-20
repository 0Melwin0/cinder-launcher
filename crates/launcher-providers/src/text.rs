//! Turn project descriptions (Markdown from Modrinth, HTML from CurseForge)
//! into plain text. Remote markup is never rendered: in a desktop app with
//! native access that would be an injection risk, and plain text reads fine.

/// Strip HTML tags and Markdown syntax, keep paragraphs.
pub fn plain_text(input: &str) -> String {
    let mut s = strip_tags(input);
    for (from, to) in [("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&#x27;", "'")] {
        s = s.replace(from, to);
    }
    let mut out = String::new();
    let mut blank = 0;
    for line in s.lines() {
        let line = markdown_line(line.trim());
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(&line);
    }
    out
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let raw = &rest[start + 1..start + end];
        let closing = raw.starts_with('/');
        let tag = raw.trim_start_matches('/').to_ascii_lowercase();
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        // Block-level tags become line breaks so paragraphs survive.
        if matches!(name.as_str(), "p" | "br" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "ul" | "ol" | "hr") {
            out.push('\n');
        }
        rest = &rest[start + end + 1..];
        // Drop script/style contents entirely.
        if !closing && (name == "script" || name == "style") {
            let close = format!("</{name}");
            match rest.to_ascii_lowercase().find(&close) {
                Some(i) => rest = &rest[i..],
                None => rest = "",
            }
        }
    }
    out.push_str(rest);
    out
}

fn markdown_line(line: &str) -> String {
    let line = line.trim_start_matches('#').trim_start_matches('>').trim();
    let line = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).map(|l| format!("• {l}")).unwrap_or_else(|| line.to_string());
    if line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) {
        return String::new();
    }
    // Images first (they may sit inside links: [![badge](img)](url)).
    let line = strip_images(&line);
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // [text](url) → text
        if c == '[' {
            if let Some((text, next)) = link_at(&chars, i) {
                out.push_str(&markdown_line(&text));
                i = next;
                continue;
            }
        }
        if matches!(c, '*' | '_' | '`' | '~') {
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out.trim().to_string()
}

fn strip_images(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && chars.get(i + 1) == Some(&'[') {
            if let Some((_, next)) = link_at(&chars, i + 1) {
                i = next;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// `[text](url)` starting at `i`: the text and the index after `)`.
fn link_at(chars: &[char], i: usize) -> Option<(String, usize)> {
    let close = chars[i..].iter().position(|&c| c == ']')? + i;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = chars[close..].iter().position(|&c| c == ')')? + close;
    Some((chars[i + 1..close].iter().collect(), end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown() {
        let md = "# Sodium\n\n![banner](https://x/y.png)\n\nA **fast** [renderer](https://x).\n\n- one\n- two\n\n---\n";
        assert_eq!(plain_text(md), "Sodium\n\nA fast renderer.\n\n• one\n• two");
    }

    #[test]
    fn badges_inside_links() {
        let md = "Support me.\n\n[![Buy me a coffee](https://x/b.svg)](https://x/donate)\n[![Discord](https://x/d.svg)](https://x/d)\nEnd";
        assert_eq!(plain_text(md), "Support me.\n\nEnd");
    }

    #[test]
    fn html() {
        let html = "<p>Hello &amp; <b>welcome</b></p><script>alert(1)</script><p>Second<br>line</p>";
        assert_eq!(plain_text(html), "Hello & welcome\n\nSecond\nline");
    }
}
