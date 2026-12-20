//! `${placeholder}` substitution and argument list assembly.

use launcher_mc::rules::Environment;
use launcher_mc::version::Argument;
use std::collections::HashMap;

/// Replace every `${key}` found in `vars`; unknown placeholders are left as is.
pub fn substitute(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => {
                        tracing::debug!(%key, "unresolved launch placeholder");
                        out.push_str(&rest[start..start + 2 + end + 1]);
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Expand structured (1.13+) arguments for `env`.
pub fn expand(args: &[Argument], env: &Environment, vars: &HashMap<&str, String>) -> Vec<String> {
    args.iter()
        .flat_map(|a| a.values(env))
        .map(|v| substitute(v, vars))
        .collect()
}

/// Expand a legacy `minecraftArguments` string.
pub fn expand_legacy(s: &str, vars: &HashMap<&str, String>) -> Vec<String> {
    s.split_whitespace().map(|v| substitute(v, vars)).collect()
}

/// Drop `--flag ""` pairs whose value substituted to nothing (e.g. `--xuid`
/// for offline sessions): an empty value can break the game's option parser.
pub fn drop_empty_flag_values(args: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    for a in args {
        if a.is_empty() && out.last().is_some_and(|p| p.starts_with("--")) {
            out.pop();
            continue;
        }
        out.push(a);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes() {
        let vars = HashMap::from([("a", "1".to_string()), ("natives_directory", "/n".to_string())]);
        assert_eq!(substitute("x${a}y${a}", &vars), "x1y1");
        assert_eq!(substitute("-Dp=${natives_directory}/java", &vars), "-Dp=/n/java");
        assert_eq!(substitute("${missing}", &vars), "${missing}");
        assert_eq!(substitute("${unterminated", &vars), "${unterminated");
    }

    #[test]
    fn drops_empty_values() {
        let v = vec!["--xuid".into(), "".into(), "--name".into(), "a".into()];
        assert_eq!(drop_empty_flag_values(v), vec!["--name", "a"]);
    }
}
