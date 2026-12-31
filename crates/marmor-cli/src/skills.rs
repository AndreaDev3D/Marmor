//! `marmor skills`: the guides for AI agents that ship with Marmor, listed, printed or installed.

use std::path::{Path, PathBuf};

macro_rules! skill {
    ($name:literal) => {
        ($name, include_str!(concat!("../../../skills/", $name, "/SKILL.md")))
    };
}

/// The core skill lives at the root of the repository, the others in `skills/`.
pub const SKILLS: &[(&str, &str)] = &[
    ("marmor", include_str!("../../../SKILL.md")),
    skill!("marmor-modeling"),
    skill!("marmor-organic"),
    skill!("marmor-animals"),
    skill!("marmor-feathers"),
    skill!("marmor-plants"),
    skill!("marmor-reference"),
    skill!("marmor-topology"),
    skill!("marmor-uv"),
    skill!("marmor-texturing"),
    skill!("marmor-environments"),
    skill!("marmor-game-assets"),
    skill!("marmor-hard-surface"),
    skill!("marmor-vehicles"),
    skill!("marmor-weapons-props"),
    skill!("marmor-characters"),
    skill!("marmor-faces"),
    skill!("marmor-hair"),
    skill!("marmor-facial-hair"),
    skill!("marmor-materials"),
    skill!("marmor-rendering"),
    skill!("marmor-animation"),
    skill!("marmor-modular-kits"),
    skill!("marmor-film-assets"),
    skill!("marmor-engines"),
    skill!("marmor-performance"),
];

pub const USAGE: &str = "marmor skills [NAME] | marmor skills --install [DIR]";

/// The first sentence of a skill's description.
fn summary(text: &str) -> &str {
    let d = text.lines().find_map(|l| l.strip_prefix("description: ")).unwrap_or("");
    d.split_once(". ").map_or(d, |(first, _)| first)
}

/// Where agents look for skills in this folder: Claude Code in `.claude/skills`, most others in
/// `.agents/skills`.
fn default_dir(here: &Path) -> PathBuf {
    if here.join(".claude").is_dir() { ".claude/skills".into() } else { ".agents/skills".into() }
}

/// Write every skill to `DIR/<name>/SKILL.md`; nothing else in the folder is touched.
fn install(dir: &Path) -> Result<String, String> {
    for (name, text) in SKILLS {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let file = folder.join("SKILL.md");
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(format!("OK: {} skills installed in {}\nStart a new agent session there so that it finds them.", SKILLS.len(), dir.display()))
}

/// Run the subcommand on what follows `skills`. An error carries the exit code: 1 for a file that
/// cannot be written, 2 for a usage mistake.
pub fn run(args: &[String]) -> Result<String, (i32, String)> {
    match args {
        [] => {
            let mut out = String::from("Skills for AI agents (read one: marmor skills NAME; install all: marmor skills --install):\n");
            for (name, text) in SKILLS {
                out.push_str(&format!("  {name:<20} {}\n", summary(text)));
            }
            Ok(out.trim_end().into())
        }
        [flag] if flag == "--install" => install(&default_dir(Path::new("."))).map_err(|e| (1, e)),
        [flag, dir] if flag == "--install" && !dir.starts_with('-') => install(Path::new(dir)).map_err(|e| (1, e)),
        [name] if !name.starts_with('-') => SKILLS
            .iter()
            .find(|(n, _)| n == name || n.strip_prefix("marmor-") == Some(name.as_str()))
            .map(|(_, text)| text.trim_end().to_string())
            .ok_or_else(|| (2, format!("unknown skill '{name}' (one of {})", SKILLS.iter().map(|s| s.0).collect::<Vec<_>>().join(", ")))),
        _ => Err((2, format!("usage: {USAGE}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules of the Agent Skills format: the name is the folder's, the description at most
    /// 1024 characters, the file under 500 lines.
    #[test]
    fn every_skill_is_listed_and_well_formed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
        let mut folders: Vec<String> = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        folders.push("marmor".into());
        folders.sort();
        let mut listed: Vec<&str> = SKILLS.iter().map(|s| s.0).collect();
        listed.sort_unstable();
        assert_eq!(folders, listed);
        for (name, text) in SKILLS {
            let mut lines = text.lines();
            assert_eq!(lines.next(), Some("---"), "{name}");
            assert_eq!(lines.next(), Some(format!("name: {name}").as_str()));
            let d = text.lines().find_map(|l| l.strip_prefix("description: ")).unwrap();
            assert!((50..=1024).contains(&d.chars().count()) && d.contains("Use when"), "{name}: {d}");
            assert!(text.lines().count() < 500, "{name} is too long");
            // Skills name each other; those names have to exist.
            for other in text.split('`').filter(|w| w.starts_with("marmor-") && w.chars().all(|c| c.is_ascii_lowercase() || c == '-')) {
                assert!(SKILLS.iter().any(|s| s.0 == other) || ["marmor-mcp", "marmor-server"].contains(&other), "{name} mentions `{other}`");
            }
        }
    }

    #[test]
    fn lists_prints_and_installs() {
        let a = |s: &[&str]| run(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        let list = a(&[]).unwrap();
        assert!(SKILLS.iter().all(|s| list.contains(s.0)), "{list}");
        assert!(a(&["uv"]).unwrap().contains("name: marmor-uv") && a(&["marmor-uv"]).is_ok());
        assert!(a(&["nope"]).unwrap_err().1.contains("marmor-topology"));
        assert!(a(&["--install", "x", "y"]).is_err());
        let dir = std::env::temp_dir().join(format!("marmor-skills-{}", std::process::id()));
        a(&["--install", dir.to_str().unwrap()]).unwrap();
        assert!(SKILLS.iter().all(|s| std::fs::read_to_string(dir.join(s.0).join("SKILL.md")).unwrap() == s.1));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
