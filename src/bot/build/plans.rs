//! The folder of building plans. Only plain file names are taken, so nobody reads a file outside it by asking.

use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{rooms, todo};
use crate::bot::bag::spaced;
use crate::game::blueprint::Blueprint;

/// The kinds of file that hold a building.
pub const KINDS: [&str; 4] = ["schem", "litematic", "mcstructure", "schematic"];
/// The biggest file we read.
pub const LARGEST: u64 = 256 << 20;

/// The most a page sends: a plan, with its name in front.
pub const LONGEST_UPLOAD: usize = LARGEST as usize + 1000;

/// What a page sends: the name of a plan to hear about, or a new one. Then the file follows on the next line as it is.
/// Written as text it would take a third more, and be in memory several times over.
#[derive(Deserialize)]
struct Wish {
    name: String,
}

/// A plan that's in use, and the file it was read from.
struct Known {
    file: PathBuf,
    saved: SystemTime,
    size: u64,
    /// For one that goes into the ground, how much of it does.
    ground: Option<i32>,
    plan: Weak<Blueprint>,
}

/// The plans in use, so that bots with the same one share it. Held while reading a file too: a big one takes so much
/// memory for a moment that only one is read at a time.
static IN_USE: Mutex<Vec<Known>> = Mutex::new(Vec::new());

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
    const MOST: usize = 20;
    let mut bill: Vec<(&str, u32)> = todo::bill_of(plan).into_iter().collect();
    bill.sort_by_key(|c| Reverse(c.1));
    let mut materials: Vec<String> = bill.iter().take(MOST).map(|(item, n)| format!("{n} {}", spaced(item))).collect();
    if bill.len() > MOST {
        materials.push(format!("and {} more kinds", bill.len() - MOST));
    }
    let (rooms, outside) = rooms::count(plan);
    let s = plan.size;
    let mut text = format!(
        "{} x {} x {}, {} blocks. Of its empty space, {rooms} blocks are rooms and {outside} are outside. Underground, only the rooms get dug out. It takes {}.",
        s.x,
        s.y,
        s.z,
        plan.count(),
        materials.join(", ")
    );
    let unknown: u32 = plan.unknown.values().sum();
    if unknown > 0 {
        text += &format!(" {unknown} blocks in it I don't know.");
    }
    json!({ "name": name, "blocks": plan.count(), "rooms": rooms, "outside": outside, "size": [s.x, s.y, s.z], "text": text })
}

/// Does what a page asks, away from the thread that asks for it: a big plan takes seconds. None: the page makes no sense.
pub async fn answer(folder: PathBuf, sent: Vec<u8>) -> Option<Result<Value, String>> {
    let end = sent.iter().position(|&b| b == b'\n');
    let wish: Wish = serde_json::from_slice(&sent[..end.unwrap_or(sent.len())]).ok()?;
    let work = move || match end {
        Some(end) => keep(&folder, wish.name.trim(), &sent[end + 1..]),
        None => {
            let (name, plan) = read(&folder, &wish.name).map_err(|why| format!("I can't read that: {why}."))?;
            Ok(summary(&name, &plan))
        }
    };
    Some(tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| Err("Reading that plan went wrong.".into())))
}

/// Keeps a new plan, once it reads as one, and tells about it.
fn keep(folder: &Path, name: &str, bytes: &[u8]) -> Result<Value, String> {
    if !is_plain(name) || kind_of_name(name).is_none() {
        return Err("Choose a .schem, .schematic, .litematic or .mcstructure file.".into());
    }
    let _one_at_a_time = IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    let plan = parse(bytes).map_err(|why| format!("I can't read {name}: {why}."))?;
    let saved = fs::create_dir_all(folder).and_then(|()| crate::replace_file(&folder.join(name), bytes));
    saved.map_err(|e| format!("I can't keep {name}: {e}"))?;
    Ok(summary(name, &plan))
}

/// Reads the plan of a name in a folder, unless a bot has it already. Returns its full name too.
pub fn read(folder: &Path, name: &str) -> Result<(String, Arc<Blueprint>), String> {
    read_for(folder, name, None)
}

/// The same for a site where the ground reaches up to a height in the plan: see `rooms::in_the_ground`.
pub fn read_for(folder: &Path, name: &str, ground: Option<i32>) -> Result<(String, Arc<Blueprint>), String> {
    let (name, file) = find(folder, name).ok_or_else(|| format!("there's no plan called {name}"))?;
    let mut in_use = IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    let about = fs::metadata(&file).map_err(|e| format!("{name} can't be read: {e}"))?;
    let (size, saved) = (about.len(), about.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    if size > LARGEST {
        return Err(format!("{name} is bigger than {} MB", LARGEST >> 20));
    }
    in_use.retain(|k| k.plan.strong_count() > 0);
    let known = |ground| in_use.iter().find(|k| k.file == file && k.saved == saved && k.size == size && k.ground == ground)?.plan.upgrade();
    if let Some(plan) = known(ground) {
        return Ok((name, plan));
    }
    let whole = known(None).map_or_else(
        || {
            let bytes = fs::read(&file).map_err(|e| format!("{name} can't be read: {e}"))?;
            parse(&bytes).map(Arc::new).map_err(|why| format!("{name}: {why}"))
        },
        Ok,
    )?;
    let plan = ground.map_or_else(|| whole.clone(), |ground| Arc::new(rooms::in_the_ground(&whole, ground)));
    in_use.push(Known { file, saved, size, ground, plan: Arc::downgrade(&plan) });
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

    #[tokio::test]
    async fn keeps_only_what_reads_as_a_plan() {
        let folder = std::env::temp_dir().join(format!("bot-plans-{}", std::process::id()));
        let hut = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hut-2.schem")).unwrap();
        let ask = |name: &str| json!({ "name": name }).to_string().into_bytes();
        let send = |name: &str, bytes: &[u8]| answer(folder.clone(), [&ask(name), &b"\n"[..], bytes].concat());
        let told = send("My hut.schem", &hut).await.unwrap().unwrap();
        assert_eq!((told["blocks"].as_u64(), told["size"][0].as_u64()), (Some(28), Some(4)));
        assert_eq!(names(&folder), ["My hut.schem"]);
        assert_eq!(fs::read(folder.join("My hut.schem")).unwrap(), hut);
        for (name, bytes) in [("../hut.schem", &hut[..]), ("hut.txt", &hut), ("junk.schem", b"junk"), ("none.schem", b"")] {
            assert!(send(name, bytes).await.unwrap().is_err(), "{name}");
        }
        assert_eq!(answer(folder.clone(), ask("my hut")).await.unwrap().unwrap()["name"], "My hut.schem");
        assert!(answer(folder.clone(), b"junk".to_vec()).await.is_none());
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

    #[test]
    fn bots_with_the_same_plan_share_it() {
        let folder = std::env::temp_dir().join(format!("bot-shared-plans-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        fs::copy(fixtures.join("hut-2.schem"), folder.join("hut.schem")).unwrap();
        let (first, second) = (read(&folder, "hut").unwrap().1, read(&folder, "hut.schem").unwrap().1);
        assert!(Arc::ptr_eq(&first, &second));
        let dug = |ground| read_for(&folder, "hut", Some(ground)).unwrap().1;
        let low = dug(2);
        assert!(Arc::ptr_eq(&low, &dug(2)) && !Arc::ptr_eq(&low, &first) && !Arc::ptr_eq(&low, &dug(1)));
        // A new file under the old name is another plan.
        fs::write(folder.join("hut.schem"), fs::read(fixtures.join("hut-3.schem")).unwrap()).unwrap();
        assert!(!Arc::ptr_eq(&first, &read(&folder, "hut").unwrap().1));
        fs::remove_dir_all(&folder).unwrap();
    }
}
