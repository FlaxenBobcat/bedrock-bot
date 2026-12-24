//! What a bot looks like: one of the skins inside the program, or a picture of its own. The console keeps which one, or the
//! pixels of the picture, in `skin.json` in the bot's folder. The bot reads that whenever it joins.

use std::io::Cursor;
use std::path::Path;
use std::sync::LazyLock;

use png::{ColorType, Decoder, Limits, Transformations};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::net::identity::{b64, from_b64};

/// A real one is under 20 kB.
pub const LARGEST_FILE: usize = 256 * 1024;
const SIZE: usize = 64;
const BROKEN: &str = "That picture is damaged. Save it again as a PNG and retry.";
const DAMAGED: &str = "The saved skin is damaged.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arms {
    Wide,
    Slim,
}

impl Arms {
    pub fn name(self) -> &'static str {
        match self {
            Arms::Wide => "wide",
            Arms::Slim => "slim",
        }
    }
}

/// The skins inside the program, drawn for it. The first is the default.
const PICTURES: [(&str, &[u8]); 10] = [
    ("robot", include_bytes!("../assets/skins/robot.png")),
    ("miner", include_bytes!("../assets/skins/miner.png")),
    ("lumberjack", include_bytes!("../assets/skins/lumberjack.png")),
    ("farmer", include_bytes!("../assets/skins/farmer.png")),
    ("beekeeper", include_bytes!("../assets/skins/beekeeper.png")),
    ("wizard", include_bytes!("../assets/skins/wizard.png")),
    ("diver", include_bytes!("../assets/skins/diver.png")),
    ("fox", include_bytes!("../assets/skins/fox.png")),
    ("frog", include_bytes!("../assets/skins/frog.png")),
    ("astronaut", include_bytes!("../assets/skins/astronaut.png")),
];

static BUILT_IN: LazyLock<Vec<Skin>> = LazyLock::new(|| {
    let read = |&(name, png)| Skin { built_in: Some(name), ..Skin::from_png(png, None).expect("the skins inside the program are skins") };
    PICTURES.iter().map(read).collect()
});

/// 64 by 64 pixels: red, green, blue and how solid each is.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    /// What it's called, if it's one of the program's.
    pub built_in: Option<&'static str>,
    pub arms: Arms,
    rgba: Vec<u8>,
}

/// How it's written down.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Saved {
    BuiltIn {
        #[serde(rename = "builtIn")]
        name: String,
    },
    Own {
        arms: Arms,
        rgba: String,
    },
}

/// A part of the picture: from x, y, so wide and so high.
type Part = (usize, usize, usize, usize);

fn pixels((x, y, w, h): Part) -> impl Iterator<Item = usize> {
    (y..y + h).flat_map(move |j| (x..x + w).map(move |i| (j * SIZE + i) * 4))
}

impl Skin {
    /// All the skins inside the program.
    pub fn all_built_in() -> &'static [Skin] {
        &BUILT_IN
    }

    pub fn built_in(name: &str) -> Option<&'static Skin> {
        BUILT_IN.iter().find(|s| s.built_in == Some(name))
    }

    /// For a bot that hasn't got one: the one that the fewest of the others wear.
    pub fn least_worn(others: &[Skin]) -> &'static Skin {
        let worn = |skin: &&Skin| others.iter().filter(|o| o.built_in == skin.built_in).count();
        BUILT_IN.iter().min_by_key(worn).expect("there are skins inside the program")
    }

    /// The PNG of a skin inside the program.
    pub fn file(name: &str) -> Option<&'static [u8]> {
        PICTURES.iter().find(|p| p.0 == name).map(|p| p.1)
    }

    /// Reads a PNG. The arms are guessed unless it's said which.
    pub fn from_png(file: &[u8], arms: Option<Arms>) -> Result<Skin, String> {
        let (height, picture) = read_png(file)?;
        let mut skin = Skin { built_in: None, arms: arms.unwrap_or(Arms::Wide), rgba: vec![0; SIZE * SIZE * 4] };
        skin.rgba[..picture.len()].copy_from_slice(&picture);
        if height < SIZE {
            // The layer over the head used to be solid when it wasn't used.
            if skin.all((32, 0, 32, 16), |a| a == 255) {
                skin.paint((32, 0, 32, 16), |p| p.fill(0));
            }
            skin.mirror((0, 16), (16, 48));
            skin.mirror((40, 16), (32, 48));
            skin.arms = Arms::Wide; // the only kind there was
        }
        if skin.all((8, 8, 8, 8), |a| a == 0) && skin.all((20, 20, 8, 12), |a| a == 0) {
            return Err("That picture has no face or body where a skin has them, so it isn't a skin.".into());
        }
        // Slim arms are 3 wide, which leaves this strip empty.
        if height == SIZE && arms.is_none() && skin.all((54, 20, 2, 12), |a| a == 0) {
            skin.arms = Arms::Slim;
        }
        Ok(skin)
    }

    fn all(&self, part: Part, test: impl Fn(u8) -> bool) -> bool {
        pixels(part).all(|at| test(self.rgba[at + 3]))
    }

    fn paint(&mut self, part: Part, how: impl Fn(&mut [u8])) {
        pixels(part).for_each(|at| how(&mut self.rgba[at..at + 4]));
    }

    /// Copies a limb's picture, mirrored: old skins have one arm and one leg for both sides.
    fn mirror(&mut self, from: (usize, usize), to: (usize, usize)) {
        // Where each part is and where it goes. The outer and inner side change places.
        for ((x, y, w, h), into) in
            [((4, 0, 4, 4), 4), ((8, 0, 4, 4), 8), ((0, 4, 4, 12), 8), ((4, 4, 4, 12), 4), ((8, 4, 4, 12), 0), ((12, 4, 4, 12), 12)]
        {
            for (j, i) in (0..h).flat_map(|j| (0..w).map(move |i| (j, i))) {
                let source = ((from.1 + y + j) * SIZE + from.0 + x + i) * 4;
                self.rgba.copy_within(source..source + 4, ((to.1 + y + j) * SIZE + to.0 + into + w - 1 - i) * 4);
            }
        }
    }

    /// The saved skin. None: there's none.
    pub fn read(file: &Path) -> Result<Option<Skin>, String> {
        let text = match std::fs::read(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other.map_err(|e| e.to_string())?,
        };
        match serde_json::from_slice(&text).map_err(|_| DAMAGED)? {
            Saved::BuiltIn { name } => Ok(Some(Skin::built_in(&name).ok_or("There's no built-in skin of that name.")?.clone())),
            Saved::Own { arms, rgba } => {
                let rgba = from_b64(&rgba).filter(|p| p.len() == SIZE * SIZE * 4).ok_or(DAMAGED)?;
                Ok(Some(Skin { built_in: None, arms, rgba }))
            }
        }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let saved = match self.built_in {
            Some(name) => Saved::BuiltIn { name: name.into() },
            None => Saved::Own { arms: self.arms, rgba: self.picture() },
        };
        crate::replace_file(file, json!(saved).to_string())
    }

    /// The pixels as text.
    pub fn picture(&self) -> String {
        b64(&self.rgba)
    }

    pub fn for_page(&self) -> Value {
        json!({ "built_in": self.built_in, "arms": self.arms, "rgba": self.picture() })
    }

    /// The skin's part of the login, in place of the default one.
    pub fn for_login(&self) -> Map<String, Value> {
        let mut solid = self.clone();
        // The body itself can't be see-through, or a bot could be invisible. The layer over it can.
        let (arm, shape) = match self.arms {
            Arms::Slim => (14, "geometry.humanoid.customSlim"),
            Arms::Wide => (16, "geometry.humanoid.custom"),
        };
        let body = [
            (8, 0, 16, 8),
            (0, 8, 32, 8),
            (4, 16, 8, 4),
            (0, 20, 16, 12),
            (20, 16, 16, 4),
            (16, 20, 24, 12),
            (44, 16, arm - 8, 4),
            (40, 20, arm, 12),
            (20, 48, 8, 4),
            (16, 52, 16, 12),
            (36, 48, arm - 8, 4),
            (32, 52, arm, 12),
        ];
        body.into_iter().for_each(|part| solid.paint(part, |p| p[3] = 255));
        let digest = Sha256::new().chain_update(self.arms.name()).chain_update(&solid.rgba).finalize();
        let id: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
        let Value::Object(fields) = json!({
            "SkinId": format!("custom.{id}"),
            "SkinData": solid.picture(),
            "SkinImageWidth": SIZE,
            "SkinImageHeight": SIZE,
            "ArmSize": self.arms,
            // The game has both of these body shapes built in.
            "SkinResourcePatch": b64(json!({ "geometry": { "default": shape } }).to_string()),
            "SkinGeometryData": "",
            "SkinGeometryDataEngineVersion": b64("0.0.0"),
            "SkinAnimationData": "",
            "SkinColor": "#0",
            "AnimatedImageData": [],
            "PersonaSkin": false,
            "PersonaPieces": [],
            "PieceTintColors": [],
            "PremiumSkin": false,
            "CapeId": "",
            "CapeData": "",
            "CapeImageWidth": 0,
            "CapeImageHeight": 0,
            "CapeOnClassicSkin": false,
        }) else {
            unreachable!("that is an object")
        };
        fields
    }
}

/// The height and pixels of a picture that has the size of a skin.
fn read_png(file: &[u8]) -> Result<(usize, Vec<u8>), String> {
    if file.is_empty() {
        return Err("Choose a PNG picture.".into());
    }
    if file.len() > LARGEST_FILE {
        return Err("That file is too big for a skin. A skin is a PNG of 64 by 64 pixels.".into());
    }
    if !file.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("That isn't a PNG picture. A skin is a PNG of 64 by 64 pixels.".into());
    }
    let mut decoder = Decoder::new_with_limits(Cursor::new(file), Limits { bytes: 1 << 20 });
    decoder.set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|_| BROKEN)?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width != 64 || !matches!(height, 32 | 64) {
        return Err(format!("That picture is {width} by {height} pixels. A skin has to be 64 by 64, or 64 by 32 for an old one."));
    }
    let mut picture = vec![0; reader.output_buffer_size().ok_or(BROKEN)?];
    let shape = reader.next_frame(&mut picture).map_err(|_| BROKEN)?;
    reader.finish().map_err(|_| BROKEN)?;
    picture.truncate(shape.buffer_size());
    let rgba = match shape.color_type {
        ColorType::Rgba => picture,
        ColorType::GrayscaleAlpha => picture.as_chunks().0.iter().flat_map(|&[grey, a]| [grey, grey, grey, a]).collect(),
        _ => return Err(BROKEN.into()),
    };
    Ok((height as usize, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, color: ColorType, data: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(color);
        encoder.write_header().unwrap().write_image_data(data).unwrap();
        file
    }

    #[test]
    fn arms_are_guessed_from_an_empty_strip() {
        let solid = vec![200; 64 * 64 * 4];
        assert_eq!(Skin::from_png(&png(64, 64, ColorType::Rgba, &solid), None).unwrap().arms, Arms::Wide);
        let mut slim = solid.clone();
        pixels((54, 20, 2, 12)).for_each(|at| slim[at + 3] = 0);
        let file = png(64, 64, ColorType::Rgba, &slim);
        assert_eq!(Skin::from_png(&file, None).unwrap().arms, Arms::Slim);
        assert_eq!(Skin::from_png(&file, Some(Arms::Wide)).unwrap().arms, Arms::Wide);
    }

    #[test]
    fn an_old_skin_gets_its_other_arm_and_leg() {
        // Each pixel's red says where it is across, and its green where it is down.
        let old: Vec<u8> = (0..32 * 64).flat_map(|i| [(i % 64) as u8, (i / 64) as u8, 7]).collect();
        let skin = Skin::from_png(&png(64, 32, ColorType::Rgb, &old), None).unwrap();
        let at = |x: usize, y: usize| &skin.rgba[(y * 64 + x) * 4..][..4];
        // The front of the right leg, seen from the other side.
        assert_eq!(at(20, 52), [7, 20, 7, 255]);
        assert_eq!(at(23, 63), [4, 31, 7, 255]);
        // What was solid over the head isn't a hat.
        assert_eq!(at(40, 8)[3], 0);
    }

    #[test]
    fn the_body_is_solid_when_joining() {
        let clear = vec![90; 64 * 64 * 4];
        let skin = Skin::from_png(&png(64, 64, ColorType::Rgba, &clear), None).unwrap();
        let fields = skin.for_login();
        let sent = from_b64(fields["SkinData"].as_str().unwrap()).unwrap();
        assert_eq!((sent[(8 * 64 + 8) * 4 + 3], sent[(8 * 64 + 40) * 4 + 3]), (255, 90));
        assert_eq!(fields["ArmSize"], "wide");
    }

    #[test]
    fn says_what_is_wrong_with_a_picture() {
        let says = |file: &[u8], part: &str| assert!(Skin::from_png(file, None).unwrap_err().contains(part), "{part}");
        says(b"", "Choose");
        says(b"GIF89a", "isn't a PNG");
        says(&png(16, 16, ColorType::Rgba, &[1; 16 * 16 * 4]), "16 by 16");
        says(&png(64, 64, ColorType::Rgba, &[0; 64 * 64 * 4]), "no face");
        let whole = png(64, 64, ColorType::Rgba, &[200; 64 * 64 * 4]);
        says(&whole[..whole.len() / 2], "damaged");
    }

    #[test]
    fn the_built_in_skins_are_ten_different_ones() {
        let all = Skin::all_built_in();
        let ids: std::collections::HashSet<String> = all.iter().map(|s| s.for_login()["SkinId"].to_string()).collect();
        assert_eq!((all.len(), ids.len()), (10, 10));
    }

    #[test]
    fn bots_are_spread_over_the_built_in_skins() {
        let mut worn: Vec<Skin> = Vec::new();
        for _ in 0..20 {
            worn.push(Skin::least_worn(&worn).clone());
        }
        assert!(Skin::all_built_in().iter().all(|skin| worn.iter().filter(|w| *w == skin).count() == 2));
        // Someone's own picture doesn't count.
        let own = Skin { built_in: None, ..worn[0].clone() };
        assert_eq!(Skin::least_worn(&[own]).built_in, worn[0].built_in);
    }

    #[test]
    fn is_the_same_after_saving() {
        let file = std::env::temp_dir().join(format!("bedrock-bot-skin-{}.json", std::process::id()));
        let skin = Skin::from_png(&png(64, 64, ColorType::Rgba, &[200; 64 * 64 * 4]), Some(Arms::Slim)).unwrap();
        skin.save(&file).unwrap();
        assert_eq!(Skin::read(&file), Ok(Some(skin)));
        let fox = Skin::built_in("fox").unwrap();
        fox.save(&file).unwrap();
        assert_eq!(Skin::read(&file).unwrap().as_ref(), Some(fox));
        std::fs::write(&file, r#"{"builtIn":"nobody"}"#).unwrap();
        assert!(Skin::read(&file).is_err());
        std::fs::write(&file, "{}").unwrap();
        assert!(Skin::read(&file).is_err());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(Skin::read(&file), Ok(None));
    }
}
