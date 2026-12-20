//! Maven coordinates (`group:artifact:version[:classifier][@ext]`).

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MavenCoord {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub extension: String,
}

impl MavenCoord {
    pub fn parse(s: &str) -> Option<Self> {
        let (coords, extension) = match s.split_once('@') {
            Some((c, e)) => (c, e.to_string()),
            None => (s, "jar".to_string()),
        };
        let mut parts = coords.split(':');
        let group = parts.next()?.to_string();
        let artifact = parts.next()?.to_string();
        let version = parts.next()?.to_string();
        let classifier = parts.next().map(str::to_string);
        if parts.next().is_some() || group.is_empty() || artifact.is_empty() || version.is_empty() {
            return None;
        }
        Some(Self { group, artifact, version, classifier, extension })
    }

    /// Path relative to a Maven repository root, using `/`.
    pub fn path(&self) -> String {
        let classifier = self.classifier.as_ref().map(|c| format!("-{c}")).unwrap_or_default();
        format!(
            "{}/{}/{}/{}-{}{}.{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version,
            self.artifact,
            self.version,
            classifier,
            self.extension
        )
    }

    /// Identity used to detect the same library at different versions
    /// (`group:artifact[:classifier]`).
    pub fn key(&self) -> String {
        match &self.classifier {
            Some(c) => format!("{}:{}:{}", self.group, self.artifact, c),
            None => format!("{}:{}", self.group, self.artifact),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let c = MavenCoord::parse("org.lwjgl:lwjgl:3.3.3:natives-windows").unwrap();
        assert_eq!(c.path(), "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar");
        let c = MavenCoord::parse("net.fabricmc:intermediary:1.21.4@zip").unwrap();
        assert_eq!(c.path(), "net/fabricmc/intermediary/1.21.4/intermediary-1.21.4.zip");
        assert!(MavenCoord::parse("broken").is_none());
    }
}
