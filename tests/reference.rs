//! The same answers as the older JavaScript version gave, on made-up terrain. The script that asked it for them went with it:
//! rust/tools/gen-reference.js at the tag v0.1.4.

use std::io::Read;
use std::rc::Rc;
use std::time::Duration;

use base64::Engine;
use bedrock_bot::game::kind::{Axis, Half, Kind, boxes_at, kind_of};
use bedrock_bot::game::physics::{Body, EYE, Effort, Ground};
use bedrock_bot::game::world::World;
use bedrock_bot::path::router::{Move, Options, Own, Search, Turn, step_into};
use bedrock_bot::path::{goal_near, guess_to};
use bedrock_bot::proto::{pos, vec3};
use flate2::read::{DeflateDecoder, GzDecoder};
use serde_json::Value;

fn reference() -> Value {
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference.json.gz")).unwrap();
    serde_json::from_reader(GzDecoder::new(file)).unwrap()
}

fn list(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap()
}

fn int(v: &Value) -> i32 {
    v.as_i64().unwrap() as i32
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn worlds(r: &Value) -> Vec<World> {
    let (width, base) = (int(&r["width"]), int(&r["base"]));
    let read = |packed: &Value| {
        let packed = base64::engine::general_purpose::STANDARD.decode(packed.as_str().unwrap()).unwrap();
        let mut cells = Vec::new();
        DeflateDecoder::new(&packed[..]).read_to_end(&mut cells).unwrap();
        let mut world = World::new(0, true);
        for i in 0..(width * width) >> 8 {
            world.add_empty(i % (width >> 4), i / (width >> 4));
        }
        for (i, state) in cells.as_chunks().0.iter().enumerate() {
            let i = i as i32;
            world.set(pos(i % width, base + i / width / width, i / width % width), u16::from_le_bytes(*state));
        }
        world
    };
    list(&r["worlds"]).iter().map(read).collect()
}

/// Outside of the made-up part the JavaScript version knew nothing, and neither may we.
struct Edged<'a>(&'a World, i32, i32);

impl Ground for Edged<'_> {
    fn kind(&self, x: i32, y: i32, z: i32) -> Option<&'static Kind> {
        if y < self.1 || y >= self.1 + self.2 { None } else { self.0.kind(x, y, z) }
    }
}

#[test]
fn blocks_mean_the_same() {
    let r = reference();
    let table = list(&r["kindTable"]);
    for (state, index) in list(&r["kinds"]).iter().enumerate() {
        let k = kind_of(state as u16);
        let flags = [
            k.water,
            k.danger,
            k.lava,
            k.climb,
            k.open,
            k.solid,
            k.leaves,
            k.full,
            k.door == Some(Half::Door),
            k.door == Some(Half::Gate),
            k.upper,
            k.is_open,
            k.axis == Axis::X,
            k.opens,
            k.natural,
            k.falling,
            k.built,
            k.maybe_built,
            k.replaceable,
            k.web,
        ];
        let flags: String = flags.iter().map(|&f| if f { '1' } else { '0' }).collect();
        let mut boxes = Vec::new();
        boxes_at(|p| (p.y == 0).then_some(k), k, pos(0, 0, 0), |b| boxes.push(b.to_vec()));
        let expected = table[int(index) as usize].as_str().unwrap();
        let mut parts = expected.splitn(4, ' ');
        assert_eq!(parts.next().unwrap(), flags, "{} (state {state})", k.name);
        assert_eq!(parts.next().unwrap().parse::<f64>().unwrap(), k.low, "{}", k.name);
        assert_eq!(parts.next().unwrap().parse::<f64>().unwrap(), k.under, "{}", k.name);
        assert_eq!(serde_json::from_str::<Vec<Vec<f64>>>(parts.next().unwrap()).unwrap(), boxes, "{}", k.name);
    }
}

/// Not in lava, though: the JavaScript version took that for water.
#[test]
fn bodies_move_the_same() {
    let r = reference();
    let worlds = worlds(&r);
    let mut compared = 0;
    for (n, t) in list(&r["traces"]).iter().enumerate() {
        let ground = Edged(&worlds[int(&t["world"]) as usize], int(&r["base"]), int(&r["height"]));
        let start = list(&t["start"]);
        let mut p = vec3(num(&start[0]), num(&start[1]), num(&start[2]));
        let mut body = Body::default();
        for (tick, s) in list(&t["steps"]).iter().enumerate() {
            if ground.kind(p.x.floor() as i32, (p.y - EYE + 0.4).floor() as i32, p.z.floor() as i32).is_some_and(|k| k.lava) {
                break;
            }
            compared += 1;
            let push = s[0].as_f64().zip(s[1].as_f64());
            let on = |i: usize| s[i] == 1;
            p = body.step(&ground, p, push, Effort { jump: on(2), sprint: on(3), floating: on(4), diving: false, holding: false, slow: num(&s[5]) });
            let same = [(p.x, 6), (p.y, 7), (p.z, 8), (body.vel.y, 9)].iter().all(|&(v, i)| (v - num(&s[i])).abs() < 1e-5);
            assert!(same && body.on_ground == on(10), "walk {n} tick {tick}: {p:?} {body:?}, but it was {s}");
        }
    }
    assert!(compared > 25_000);
}

#[test]
fn routes_are_the_same() {
    let r = reference();
    let worlds = worlds(&r);
    let own = Own::default();
    for (n, t) in list(&r["routes"]).iter().enumerate() {
        let world = &worlds[int(&t["world"]) as usize];
        let start = list(&t["start"]);
        let start = pos(int(&start[0]), int(&start[1]), int(&start[2]));
        let goal = list(&t["goal"]);
        let (x, y, z) = (int(&goal[0]), goal[1].as_i64().map(|y| y as i32), int(&goal[2]));
        let o = &t["options"];
        let usual = Options::default();
        let or = |name: &str, usual: f64| o[name].as_f64().unwrap_or(usual);
        let options = Options {
            dig: o["dig"] == true,
            careful: o["careful"] == true,
            dig_penalty: or("digPenalty", usual.dig_penalty),
            place_penalty: or("placePenalty", usual.place_penalty),
            blocks: or("blocks", 0.0) as u16,
            max_drop: or("maxDrop", f64::from(usual.max_drop)) as i32,
            section: or("section", usual.section),
            longest: Duration::MAX,
            ..usual
        };
        let goal = bedrock_bot::path::router::Goal { reached: goal_near(x, y, z, int(&t["range"])), guess: guess_to(x, y, z) };
        let dig = Rc::new(|k: &'static Kind| match k.block.hardness {
            Some(h) if h >= 0.0 => (h * 30.0 / 4.0).ceil().max(1.0),
            _ => f64::INFINITY,
        });
        let mut search = Search::new(start, goal, options, dig);
        let Turn::Done(found) = search.run(world, &own, Duration::from_secs(600)) else { panic!("route {n} took too long") };
        let name = |m: Move| format!("{m:?}").to_lowercase();
        assert_eq!(found.is_some(), t["steps"].is_array(), "route {n}: {}", t["goal"]);
        if let Some(found) = found {
            let expected = list(&t["steps"]);
            for (i, (got, want)) in found.steps.iter().zip(expected).enumerate() {
                let p = got.at;
                let same = want[0] == *name(got.kind)
                    && (int(&want[1]), int(&want[2]), int(&want[3])) == (p.x, p.y, p.z)
                    && (num(&want[4]) - got.cost).abs() < 1e-5
                    && int(&want[5]) as usize == got.dig;
                assert!(same, "route {n} step {i}: {got:?}, but it was {want}");
                match (&got.more.place, want[6].as_array()) {
                    (None, None) => {}
                    (Some(p), Some(w)) => {
                        assert_eq!(w.iter().map(int).collect::<Vec<_>>(), [p.on.x, p.on.y, p.on.z, p.at.x, p.at.y, p.at.z, p.side.into()]);
                    }
                    other => panic!("route {n} step {i}: {other:?}"),
                }
            }
            assert_eq!(found.steps.len(), expected.len(), "route {n}");
            assert_eq!(t["partial"] == true, found.partial, "route {n}");
            assert!((num(&t["left"]) - found.left).abs() < 1e-5, "route {n}: {} left, but it was {}", found.left, t["left"]);
        }
        if let Some(column) = t["intoColumn"].as_array() {
            let step =
                step_into(world, &own, start, int(&column[0]), int(&column[1])).unwrap_or_else(|| panic!("route {n}: no step into {column:?}"));
            let want = &t["into"];
            assert_eq!(
                (name(step.kind).as_str(), step.at),
                (want[0].as_str().unwrap(), pos(int(&want[1]), int(&want[2]), int(&want[3]))),
                "route {n}"
            );
        }
    }
}
