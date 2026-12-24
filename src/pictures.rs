//! Pictures of the items, and the script that draws with them, for both kinds of page. The pictures are Mojang's, so this
//! program doesn't carry them. It gets each one from where Mojang publishes them when a page first shows it, and keeps it.
//! Without a connection the pages show the items' names.

use std::cell::Cell;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use hyper::body::Bytes;
use rustc_hash::FxHashSet;
use serde_json::Value;

use crate::net::Failure;
use crate::net::https::Https;
use crate::web::Reply;

/// Which picture shows which item. Made by tools/gen-pictures.js.
static PACKED: &[u8] = include_bytes!("../assets/data/pictures.json.gz");
/// After a failure we leave it for this long, or every new page would wait for each of its pictures.
const REST: Duration = Duration::from_secs(60);

struct Index {
    text: Bytes,
    /// The address that all of them start with.
    from: String,
    names: FxHashSet<String>,
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    fn collect(value: &Value, names: &mut FxHashSet<String>) {
        match value {
            // (what follows a "#" is the part of it to show)
            Value::String(name) => drop(names.insert(name.split('#').next().unwrap_or_default().to_owned())),
            Value::Array(list) => list.iter().for_each(|v| collect(v, names)),
            Value::Object(map) => map.values().for_each(|v| collect(v, names)),
            _ => {}
        }
    }
    let mut text = Vec::new();
    GzDecoder::new(PACKED).read_to_end(&mut text).expect("the list of pictures is packed well");
    let list: Value = serde_json::from_slice(&text).expect("the list of pictures is JSON");
    let mut names = FxHashSet::default();
    collect(&list["items"], &mut names);
    collect(&list["others"], &mut names);
    Index { text: text.into(), from: list["from"].as_str().unwrap_or_default().to_owned(), names }
});

pub struct Pictures {
    folder: PathBuf,
    web: Https,
    /// Until when we don't ask for any.
    resting: Cell<Option<Instant>>,
}

impl Pictures {
    /// They're kept in a folder of their own in this one.
    pub fn new(folder: &std::path::Path) -> Pictures {
        Pictures { folder: folder.join(".pictures"), web: Https::new(), resting: Cell::default() }
    }

    /// Answers what a page needs for drawing. None: this isn't about that.
    pub async fn answer(&self, path: &str) -> Option<Reply> {
        Some(match path {
            "bag.js" => Reply::text("text/javascript", include_str!("../assets/pages/bag.js")),
            "bag.css" => Reply::text("text/css", include_str!("../assets/pages/bag.css")),
            "pictures.json" => Reply::text("application/json", INDEX.text.clone()),
            _ => match self.get(path.strip_prefix("picture/")?).await {
                Some(png) => Reply::text("image/png", png).to_keep(),
                None => Reply::not_found(),
            },
        })
    }

    async fn get(&self, name: &str) -> Option<Bytes> {
        if !INDEX.names.contains(name) {
            return None;
        }
        let file = self.folder.join(format!("{}.png", name.trim_end_matches(".tga").replace('/', "-")));
        if let Ok(kept) = fs::read(&file) {
            return Some(kept.into());
        }
        if self.resting.get().is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let Ok(png) = self.fetch(name).await else {
            self.resting.set(Some(Instant::now() + REST));
            return None;
        };
        // One that can't be kept is fetched again the next time.
        let _ = fs::create_dir_all(&self.folder).and_then(|()| crate::replace_file(&file, &png));
        Some(png)
    }

    async fn fetch(&self, name: &str) -> Result<Bytes, Failure> {
        let is_tga = name.ends_with(".tga");
        let picture = self.web.get(&format!("{}{name}{}", INDEX.from, if is_tga { "" } else { ".png" })).await?;
        if is_tga { Ok(png_from_tga(&picture).ok_or("Not a TGA picture")?.into()) } else { Ok(picture) }
    }
}

/// Browsers don't show TGA pictures, which some of Mojang's are.
fn png_from_tga(tga: &[u8]) -> Option<Vec<u8>> {
    let (head, rest) = tga.split_at_checked(18)?;
    let size = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let (width, height, bytes, is_packed) = (size(12), size(14), usize::from(head[16]) / 8, head[2] == 10);
    if head[1] != 0 || !matches!(head[2], 2 | 10) || !matches!(bytes, 3 | 4) || width * height == 0 || width * height > 1 << 20 {
        return None;
    }
    let mut rest = rest.get(usize::from(head[0])..)?;
    let mut take = |n: usize| {
        let (taken, left) = rest.split_at_checked(n)?;
        rest = left;
        Some(taken)
    };
    let mut pixels: Vec<[u8; 4]> = Vec::with_capacity(width * height);
    // Leather marks what keeps its colour with hardly any alpha, but in a browser it would lose that colour then.
    let colour = |p: &[u8]| [p[2], p[1], p[0], p.get(3).map_or(255, |&a| if (1..16).contains(&a) { 254 } else { a })];
    while pixels.len() < width * height {
        // Packed: either one colour several times, or several colours.
        let run = if is_packed { take(1)?[0] } else { 0 };
        let count = usize::from(run & 127) + 1;
        if run & 128 != 0 {
            pixels.extend(std::iter::repeat_n(colour(take(bytes)?), count));
        } else {
            pixels.extend(take(bytes * count)?.chunks(bytes).map(colour));
        }
    }
    let mut rows: Vec<&[[u8; 4]]> = pixels[..width * height].chunks(width).collect();
    if head[17] & 32 == 0 {
        rows.reverse(); // the bottom row came first
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rows.concat().as_flattened()).ok()?;
    writer.finish().ok()?;
    Some(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_have_pictures() {
        let list: Value = serde_json::from_slice(&INDEX.text).unwrap();
        for item in ["cobblestone", "oak_log", "iron_pickaxe", "chest", "totem_of_undying", "leather_boots"] {
            assert!(list["items"].get(item).is_some(), "{item}");
        }
        assert!(INDEX.names.contains("blocks/cobblestone") && INDEX.names.contains("entity/steve"));
        assert!(INDEX.from.starts_with("https://"));
    }

    #[test]
    fn a_tga_becomes_a_png() {
        // Two by two, packed, bottom row first: two red ones, then a blue and a clear one.
        let mut tga = vec![0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 32, 8];
        tga.extend([129, 0, 0, 255, 255, 1, 255, 0, 0, 255, 0, 0, 0, 0]);
        let png = png_from_tga(&tga).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [0, 0, 255, 255, 0, 0, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255]);
        assert_eq!(png_from_tga(&tga[..20]), None);
    }
}
