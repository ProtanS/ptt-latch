//! League process names and install-dir rules. Pure.

pub const LEAGUE_EXES: [&str; 3] = ["League of Legends.exe", "LeagueClientUx.exe", "LeagueClient.exe"];
pub const FALLBACK_DIR: &str = "C:\\Riot Games\\League of Legends";

/// Test hook: `PTT_LATCH_EXES=a.exe;b.exe` in the environment replaces the three League names, so a test
/// can run with only its own helper process counting as "League" while the real client is open.
static OVERRIDE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub fn parse_exe_list(s: &str) -> Vec<String> {
    s.split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

pub fn init_from_env() {
    if let Ok(v) = std::env::var("PTT_LATCH_EXES") {
        let l = parse_exe_list(&v);
        if !l.is_empty() {
            let _ = OVERRIDE.set(l);
        }
    }
}

pub fn override_active() -> bool {
    OVERRIDE.get().is_some()
}

pub fn is_league_exe(name: &str) -> bool {
    match OVERRIDE.get() {
        Some(l) => l.iter().any(|e| e.eq_ignore_ascii_case(name)),
        None => LEAGUE_EXES.iter().any(|e| e.eq_ignore_ascii_case(name)),
    }
}

/// Last path component, either slash.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Install dir from a League process image path: `...\League of Legends\Game\League of Legends.exe` and
/// `...\League of Legends\LeagueClientUx.exe` both give `...\League of Legends`.
pub fn install_dir_from_image(path: &str) -> Option<String> {
    let cut = path.rfind(['\\', '/'])?;
    let dir = &path[..cut];
    let dcut = dir.rfind(['\\', '/'])?;
    if dir[dcut + 1..].eq_ignore_ascii_case("game") {
        Some(dir[..dcut].to_string())
    } else {
        Some(dir.to_string())
    }
}

/// League install dirs from Riot's `RiotClientInstalls.json` (`associated_client` keys such as
/// `"C:/Riot Games/League of Legends/"`; PBE ignored). Backslash form, no trailing slash.
pub fn dirs_from_installs_json(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('"') {
        let after = &rest[i + 1..];
        let Some(j) = after.find('"') else { break };
        let s = &after[..j];
        rest = &after[j + 1..];
        let l = s.to_ascii_lowercase();
        if l.contains("league of legends") && !l.contains("pbe") && (s.contains('/') || s.contains('\\')) {
            let d = s.replace('/', "\\").trim_end_matches('\\').to_string();
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// `product_install_full_path: "C:/Riot Games/League of Legends"` from the product settings yaml.
pub fn dir_from_product_yaml(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(v) = line.trim().strip_prefix("product_install_full_path:") {
            let d = v.trim().trim_matches('"').trim_matches('\'').replace('/', "\\");
            let d = d.trim_end_matches('\\').to_string();
            if !d.is_empty() {
                return Some(d);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exes() {
        assert!(is_league_exe("leagueclientux.EXE"));
        assert!(is_league_exe("League of Legends.exe"));
        assert!(!is_league_exe("chrome.exe"));
        assert_eq!(file_name("C:\\a\\b\\LeagueClient.exe"), "LeagueClient.exe");
    }

    #[test]
    fn exe_list() {
        assert_eq!(parse_exe_list(" a.exe; b.exe ;;"), vec!["a.exe", "b.exe"]);
        assert!(parse_exe_list("").is_empty());
    }

    #[test]
    fn riot_installs() {
        let j = r#"{ "associated_client": { "": "C:/Riot Games/Riot Client/RiotClientServices.exe",
          "C:/Riot Games/League of Legends (PBE)/": "x", "D:/Games/League of Legends/": "x", "C:/Riot Games/VALORANT/live/": "x" } }"#;
        assert_eq!(dirs_from_installs_json(j), vec!["D:\\Games\\League of Legends".to_string()]);
        assert!(dirs_from_installs_json("{}").is_empty());
    }

    #[test]
    fn product_yaml() {
        let y = "foo: 1\nproduct_install_full_path: \"E:/Riot Games/League of Legends\"\n";
        assert_eq!(dir_from_product_yaml(y).as_deref(), Some("E:\\Riot Games\\League of Legends"));
        assert_eq!(dir_from_product_yaml("a: b"), None);
    }

    #[test]
    fn dirs() {
        assert_eq!(
            install_dir_from_image("C:\\Riot Games\\League of Legends\\Game\\League of Legends.exe").as_deref(),
            Some("C:\\Riot Games\\League of Legends")
        );
        assert_eq!(
            install_dir_from_image("D:\\LoL\\LeagueClientUx.exe").as_deref(),
            Some("D:\\LoL")
        );
        assert_eq!(install_dir_from_image("nodir.exe"), None);
    }
}
