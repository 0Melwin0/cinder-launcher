//! Turn the game's console output into readable lines.
//!
//! Mojang's logging configs (passed for security: they disable the Log4Shell
//! lookups in old versions) make the console emit log4j XML events. This
//! decoder turns those into `[HH:MM:SS] [thread/LEVEL]: message` lines and
//! passes anything else through unchanged.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
    Unknown,
}

impl Level {
    fn parse(s: &str) -> Self {
        match s {
            "TRACE" => Level::Trace,
            "DEBUG" => Level::Debug,
            "INFO" => Level::Info,
            "WARN" => Level::Warn,
            "ERROR" => Level::Error,
            "FATAL" => Level::Fatal,
            _ => Level::Unknown,
        }
    }

    /// Best-effort level for a plain line like `[12:00:00] [main/WARN]: …`.
    fn guess(line: &str) -> Self {
        for (tag, level) in [
            ("/FATAL]", Level::Fatal),
            ("/ERROR]", Level::Error),
            ("/WARN]", Level::Warn),
            ("/INFO]", Level::Info),
            ("/DEBUG]", Level::Debug),
        ] {
            if line.contains(tag) {
                return level;
            }
        }
        if line.starts_with("Exception") || line.starts_with("\tat ") || line.starts_with("Caused by:") {
            return Level::Error;
        }
        Level::Unknown
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub level: Level,
    pub text: String,
}

#[derive(Default)]
pub struct LogDecoder {
    pending: Option<String>,
}

impl LogDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw console line; returns zero or more decoded lines.
    pub fn push(&mut self, raw: &str) -> Vec<LogLine> {
        if let Some(buf) = self.pending.as_mut() {
            buf.push('\n');
            buf.push_str(raw);
            if raw.contains("</log4j:Event>") {
                let event = self.pending.take().unwrap();
                return decode_event(&event);
            }
            return vec![];
        }
        let trimmed = raw.trim_start();
        if trimmed.starts_with("<log4j:Event") {
            if trimmed.contains("</log4j:Event>") {
                return decode_event(trimmed);
            }
            self.pending = Some(trimmed.to_string());
            return vec![];
        }
        vec![LogLine { level: Level::guess(raw), text: raw.to_string() }]
    }

    /// Flush an unterminated event (process exited mid-event).
    pub fn finish(&mut self) -> Vec<LogLine> {
        self.pending
            .take()
            .map(|p| vec![LogLine { level: Level::Unknown, text: p }])
            .unwrap_or_default()
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let start = tag.find(&key)? + key.len();
    let end = tag[start..].find('"')?;
    Some(&tag[start..start + end])
}

fn cdata<'a>(event: &'a str, element: &str) -> Option<&'a str> {
    let open = format!("<{element}>");
    let start = event.find(&open)? + open.len();
    let body = &event[start..];
    let body = body.trim_start();
    let inner = body.strip_prefix("<![CDATA[")?;
    let end = inner.find("]]>")?;
    Some(&inner[..end])
}

fn decode_event(event: &str) -> Vec<LogLine> {
    let head_end = event.find('>').unwrap_or(event.len());
    let head = &event[..head_end];
    let level = Level::parse(attr(head, "level").unwrap_or(""));
    let thread = unescape(attr(head, "thread").unwrap_or("?"));
    let time = attr(head, "timestamp")
        .and_then(|t| t.parse::<i64>().ok())
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".into());
    let level_name = attr(head, "level").unwrap_or("?");

    let mut lines = Vec::new();
    let message = cdata(event, "log4j:Message").unwrap_or("");
    let mut msg_lines = message.lines();
    let first = msg_lines.next().unwrap_or("");
    lines.push(LogLine { level, text: format!("[{time}] [{thread}/{level_name}]: {first}") });
    for l in msg_lines {
        lines.push(LogLine { level, text: l.to_string() });
    }
    if let Some(throwable) = cdata(event, "log4j:Throwable") {
        for l in throwable.lines() {
            lines.push(LogLine { level, text: l.to_string() });
        }
    }
    lines
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_multiline_event() {
        let mut d = LogDecoder::new();
        assert!(d.push(r#"<log4j:Event logger="ewp" timestamp="1700000000000" level="WARN" thread="Render thread">"#).is_empty());
        assert!(d.push("  <log4j:Message><![CDATA[line one").is_empty());
        assert!(d.push("line two]]></log4j:Message>").is_empty());
        let out = d.push("</log4j:Event>");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].level, Level::Warn);
        assert!(out[0].text.ends_with("[Render thread/WARN]: line one"), "{}", out[0].text);
        assert_eq!(out[1].text, "line two");
    }

    #[test]
    fn passes_plain_lines() {
        let mut d = LogDecoder::new();
        let out = d.push("[12:00:00] [main/ERROR]: boom");
        assert_eq!(out, vec![LogLine { level: Level::Error, text: "[12:00:00] [main/ERROR]: boom".into() }]);
    }
}
