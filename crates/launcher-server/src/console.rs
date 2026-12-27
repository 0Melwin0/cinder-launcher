//! What a line of the server's console tells us.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The world is loaded and players can join.
    Ready,
    /// `save-all` finished.
    Saved,
    Joined(String),
    Left(String),
    /// It begins to save and shut down.
    Stopping,
}

/// Read one console line. Chat can't fake events: it starts with `<name>`,
/// `[name]` or `* name`, and names have no spaces.
pub fn read(line: &str) -> Option<Event> {
    // "[12:00:00] [Server thread/INFO]: text", with more brackets on Forge.
    let text = line.split_once("]: ").map(|(_, t)| t).or_else(|| line.split_once("[INFO] ").map(|(_, t)| t))?;
    // Since 26.x, messages from the server itself are marked.
    let text = text.strip_prefix("System chat: ").unwrap_or(text);
    if text.starts_with("Done (") && text.contains("help") {
        return Some(Event::Ready);
    }
    if text.starts_with("Saved the game") || text.starts_with("Saved the world") {
        return Some(Event::Saved);
    }
    if text == "Stopping server" {
        return Some(Event::Stopping);
    }
    let name = |suffix: &str| {
        text.strip_suffix(suffix).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')).map(str::to_string)
    };
    name(" joined the game").map(Event::Joined).or_else(|| name(" left the game").map(Event::Left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events() {
        let l = |t: &str| read(&format!("[12:00:00] [Server thread/INFO]: {t}"));
        assert_eq!(l("Done (3.142s)! For help, type \"help\""), Some(Event::Ready));
        assert_eq!(l("Saved the game"), Some(Event::Saved));
        assert_eq!(l("System chat: Saved the game"), Some(Event::Saved));
        assert_eq!(l("System chat: Steve joined the game"), Some(Event::Joined("Steve".into())));
        assert_eq!(l("Steve joined the game"), Some(Event::Joined("Steve".into())));
        assert_eq!(l("Steve left the game"), Some(Event::Left("Steve".into())));
        assert_eq!(
            read("[22Dec2026 13:05:36.123] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Alex_1 joined the game"),
            Some(Event::Joined("Alex_1".into()))
        );
        assert_eq!(l("Stopping server"), Some(Event::Stopping));
        assert_eq!(l(".Alex joined the game"), Some(Event::Joined(".Alex".into())));
        for chat in ["<Steve> Alex joined the game", "[Steve] Alex joined the game", "* Steve Alex left the game", "[Not Secure] <a> Saved the game"] {
            assert_eq!(l(chat), None, "{chat}");
        }
    }
}
