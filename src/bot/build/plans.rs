//! The folder of building plans. Only plain file names are taken, so nobody reads a file outside it by asking.

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};

use super::todo;
use crate::bot::bag::spaced;
use crate::game::blueprint::Blueprint;

/// The kinds of file that hold a building.
pub const KINDS: [&str; 4] = ["schem", "litematic", "mcstructure", "schematic"];
/// The biggest file we read.
pub const LARGEST: u64 = 4 << 20;

/// The most a page sends: a plan written as text.
pub const LONGEST_UPLOAD: usize = LARGEST as usize / 3 * 4 + 1000;

/// What a page sends: a new plan, or just the name of one to hear about.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Wish {
    name: String,
    /// The file, in base64.
    data: Option<String>,
}

/// A name of a file in the folder, and nowhere else.
pub fn is_plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control) && name.len() <= 100
}

fn kind_of_name(name: &str) -> Option<&'static str> {
    let end = name.rsplit_once('.')?.1.to_lowercase();
    KINDS.into_iter().find(|&k| k == end)
}

/// The plans in a folder, by name.
pub fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> =
        entries.filter_map(|e| e.file_name().into_string().ok()).filter(|n| is_plain(n) && kind_of_name(n).is_some()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The file behind a name, which may leave off its ending, and what stands between its words.
pub fn find(folder: &Path, name: &str) -> Option<(String, PathBuf)> {
    if !is_plain(name) {
        return None;
    }
    let wanted = name.to_lowercase();
    let all = names(folder);
    let exact = all.iter().find(|n| n.to_lowercase() == wanted);
    let by_stem = || all.iter().find(|n| n.rsplit_once('.').is_some_and(|(stem, _)| stem.to_lowercase() == wanted));
    let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let nearly = || all.iter().find(|n| n.rsplit_once('.').is_some_and(|(stem, _)| letters(stem) == letters(name)));
    exact.or_else(by_stem).or_else(nearly).map(|n| (n.clone(), folder.join(n)))
}

/// Reads the bytes of a plan.
pub fn parse(bytes: &[u8]) -> Result<Blueprint, String> {
    if bytes.len() as u64 > LARGEST {
        return Err(format!("the file is bigger than {} MB", LARGEST >> 20));
    }
    Blueprint::read(bytes)
}

/// What a page shows of a plan: how big it is, and what it takes.
fn summary(name: &str, plan: &Blueprint) -> Value {
    let bill = todo::bill(plan.cells().map(|c| c.1));
    let materials: Vec<String> = bill.iter().map(|(item, n)| format!("{n} {}", spaced(item))).collect();
    let s = plan.size;
    let mut text = format!("{} x {} x {}, {} blocks. It takes {}.", s.x, s.y, s.z, plan.count(), materials.join(", "));
    let unknown: u32 = plan.unknown.values().sum();
    if unknown > 0 {
        text += &format!(" {unknown} blocks in it I don't know.");
    }
    json!({ "name": name, "blocks": plan.count(), "size": [s.x, s.y, s.z], "text": text })
}

/// Keeps a plan that a page sends, once it reads as one, and tells about it. Without data, tells about one we have.
pub fn take(folder: &Path, wish: Wish) -> Result<Value, String> {
    let Some(data) = wish.data else {
        let (name, plan) = read(folder, &wish.name).map_err(|why| format!("I can't read that: {why}."))?;
        return Ok(summary(&name, &plan));
    };
    let name = wish.name.trim();
    if !is_plain(name) || kind_of_name(name).is_none() {
        return Err("Choose a .schem, .schematic, .litematic or .mcstructure file.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "That file didn't arrive whole.")?;
    let plan = parse(&bytes).map_err(|why| format!("I can't read {name}: {why}."))?;
    let saved = fs::create_dir_all(folder).and_then(|()| crate::replace_file(&folder.join(name), &bytes));
    saved.map_err(|e| format!("I can't keep {name}: {e}"))?;
    Ok(summary(name, &plan))
}

/// Reads the plan of a name in a folder. Returns its full name too.
pub fn read(folder: &Path, name: &str) -> Result<(String, Blueprint), String> {
    let (name, file) = find(folder, name).ok_or_else(|| format!("there's no plan called {name}"))?;
    let size = fs::metadata(&file).map_err(|e| format!("{name} can't be read: {e}"))?.len();
    if size > LARGEST {
        return Err(format!("{name} is bigger than {} MB", LARGEST >> 20));
    }
    let bytes = fs::read(&file).map_err(|e| format!("{name} can't be read: {e}"))?;
    let plan = parse(&bytes).map_err(|why| format!("{name}: {why}"))?;
    Ok((name, plan))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_names_in_the_folder() {
        for bad in ["", "..", "../hut.schem", "a/b.schem", "a\\b.schem", "c:x.schem", ".hidden.schem"] {
            assert!(!is_plain(bad), "{bad}");
        }
        assert!(is_plain("My house (2).schem"));
    }

    #[test]
    fn keeps_only_what_reads_as_a_plan() {
        let folder = std::env::temp_dir().join(format!("bot-plans-{}", std::process::id()));
        let hut = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hut-2.schem")).unwrap();
        let sent = |name: &str, bytes: &[u8]| Wish { name: name.into(), data: Some(base64::engine::general_purpose::STANDARD.encode(bytes)) };
        let told = take(&folder, sent("My hut.schem", &hut)).unwrap();
        assert_eq!((told["blocks"].as_u64(), told["size"][0].as_u64()), (Some(28), Some(4)));
        assert_eq!(names(&folder), ["My hut.schem"]);
        for bad in [sent("../hut.schem", &hut), sent("hut.txt", &hut), sent("junk.schem", b"junk")] {
            assert!(take(&folder, bad).is_err());
        }
        assert_eq!(take(&folder, Wish { name: "my hut".into(), data: None }).unwrap()["name"], "My hut.schem");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn reads_a_plan_by_name_with_or_without_its_ending() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        assert!(names(&folder).contains(&"hut-2.schem".to_string()));
        let (name, plan) = read(&folder, "HUT-2").unwrap();
        assert_eq!((name.as_str(), plan.count()), ("hut-2.schem", 28));
        assert!(read(&folder, "no-such-plan").is_err() && read(&folder, "../../Cargo.toml").is_err());
    }
}
