//! What each block means to a walker, how a body moves and which routes are planned, on made-up terrain. The answers have to
//! stay as they were when `reference.json.gz` was made. After a change that's meant to give other answers, make it again:
//! cargo test --release --test reference -- --ignored make_reference

use std::io::{Read, Write};
use std::rc::Rc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bedrock_bot::game::data::data;
use bedrock_bot::game::kind::{Axis, Half, Kind, boxes_at, kind_of};
use bedrock_bot::game::physics::{Body, EYE, Effort};
use bedrock_bot::game::world::World;
use bedrock_bot::path::router::{Goal, Options, Own, Search, Turn, step_into};
use bedrock_bot::path::{goal_near, guess_to};
use bedrock_bot::proto::{Pos, pos, vec3};
use flate2::Compression;
use flate2::read::{DeflateDecoder, GzDecoder};
use flate2::write::{DeflateEncoder, GzEncoder};
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{Rng, SeedableRng};
use serde_json::{Value, json};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference.json.gz");
const WIDTH: i32 = 48;
const HEIGHT: i32 = 32;
const BASE: i32 = 60;

// ---- The answers ----

/// What a block means, as text: its flags, how high it is, and its boxes.
fn meaning(state: u16) -> String {
    let k = kind_of(state);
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
    format!("{} {flags} {} {} {}", k.name, k.low, k.under, json!(boxes))
}

/// Where a body is after each tick. Every ten ticks it does something else.
fn walk(world: &World, asked: &Value) -> Value {
    let start = list(&asked["start"]);
    let mut p = vec3(num(&start[0]), num(&start[1]), num(&start[2]));
    let mut body = Body::default();
    let mut ticks = Vec::new();
    for way in list(&asked["ways"]) {
        let push = way["push"].as_array().map(|p| (num(&p[0]), num(&p[1])));
        let on = |name: &str| way[name] == true;
        let how = Effort { jump: on("jump"), sprint: on("sprint"), floating: on("floating"), diving: false, holding: false, flat: false, slow: num(&way["slow"]) };
        for _ in 0..10 {
            p = body.step(world, p, push, how);
            ticks.push(json!([round(p.x), round(p.y), round(p.z), round(body.vel.y), body.on_ground]));
        }
    }
    json!(ticks)
}

fn route(world: &World, asked: &Value) -> Value {
    let own = Own::default();
    let (start, goal, o) = (list(&asked["start"]), list(&asked["goal"]), &asked["options"]);
    let start = pos(int(&start[0]), int(&start[1]), int(&start[2]));
    let (x, y, z) = (int(&goal[0]), goal[1].as_i64().map(|y| y as i32), int(&goal[2]));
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
    let goal = Goal { reached: goal_near(x, y, z, int(&asked["range"])), guess: guess_to(x, y, z) };
    let dig = Rc::new(|k: &'static Kind| match k.block.hardness {
        Some(h) if h >= 0.0 => (h * 30.0 / 4.0).ceil().max(1.0),
        _ => f64::INFINITY,
    });
    let mut search = Search::new(start, goal, options, dig);
    let Turn::Done(found) = search.run(world, &own, Duration::from_secs(600)) else { panic!("this took too long: {asked}") };
    let found = found.map(|found| {
        let steps = found.steps.iter().map(|s| {
            let place = s.more.place.as_ref().map(|p| [p.on.x, p.on.y, p.on.z, p.at.x, p.at.y, p.at.z, p.side.into()]);
            json!([format!("{:?}", s.kind), s.at.x, s.at.y, s.at.z, round(s.cost), s.dig, place])
        });
        json!({ "partial": found.partial, "left": round(found.left), "steps": steps.collect::<Vec<_>>() })
    });
    let into = list(&asked["into"]);
    let into = step_into(world, &own, start, int(&into[0]), int(&into[1])).map(|s| json!([format!("{:?}", s.kind), s.at.x, s.at.y, s.at.z]));
    json!({ "found": found, "into": into })
}

// ---- Comparing ----

fn reference() -> Value {
    serde_json::from_reader(GzDecoder::new(std::fs::File::open(FILE).unwrap())).unwrap()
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

fn round(n: f64) -> f64 {
    (n * 1e6).round() / 1e6
}

/// Numbers may differ by a hair, since not every computer rounds the same.
fn is_same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 1e-5,
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_same(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| is_same(v, w))),
        _ => a == b,
    }
}

/// Spread over the processor's cores, since the routes take minutes on one.
fn check(what: &str, answer: fn(&World, &Value) -> Value) {
    let r = &reference();
    let asked = list(&r[what]);
    assert!(!asked.is_empty());
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for core in 0..cores {
            s.spawn(move || {
                let worlds: Vec<World> = list(&r["worlds"]).iter().map(|w| unpack(w.as_str().unwrap())).collect();
                for (n, t) in asked.iter().enumerate().skip(core).step_by(cores) {
                    let (got, want) = (answer(&worlds[int(&t["world"]) as usize], &t["asked"]), &t["answer"]);
                    assert!(is_same(&got, want), "{what} {n}, {}:\n{got}\nbut it was\n{want}", t["asked"]);
                }
            });
        }
    });
}

#[test]
fn blocks_mean_the_same() {
    let r = reference();
    let meanings = list(&r["meanings"]);
    assert_eq!(meanings.len(), data().states.len(), "the game's data has changed, so make the reference again");
    for (state, want) in meanings.iter().enumerate() {
        assert_eq!(meaning(state as u16), want.as_str().unwrap(), "state {state}");
    }
}

#[test]
fn bodies_move_the_same() {
    check("walks", walk);
}

#[test]
fn routes_are_the_same() {
    check("routes", route);
}

// ---- Making the reference ----

struct Terrain {
    cells: Vec<u16>,
    waves: Vec<[f64; 4]>,
}

impl Terrain {
    /// The highest block of the ground.
    fn top(&self, x: i32, z: i32) -> i32 {
        let sum: f64 = self.waves.iter().map(|[a, b, c, d]| (f64::from(x) * a + f64::from(z) * b + c).sin() * d).sum();
        BASE + 6 + sum.round() as i32
    }

    fn set(&mut self, x: i32, y: i32, z: i32, state: u16) {
        if (0..WIDTH).contains(&x) && (0..WIDTH).contains(&z) && (BASE..BASE + HEIGHT).contains(&y) {
            self.cells[(((y - BASE) * WIDTH + z) * WIDTH + x) as usize] = state;
        }
    }

    fn pack(&self) -> String {
        let mut packed = DeflateEncoder::new(Vec::new(), Compression::best());
        packed.write_all(&self.cells.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        STANDARD.encode(packed.finish().unwrap())
    }
}

fn unpack(packed: &str) -> World {
    let mut cells = Vec::new();
    DeflateDecoder::new(&STANDARD.decode(packed).unwrap()[..]).read_to_end(&mut cells).unwrap();
    let mut world = World::new(0, true);
    for i in 0..(WIDTH * WIDTH) >> 8 {
        world.add_empty(i % (WIDTH >> 4), i / (WIDTH >> 4));
    }
    for (i, state) in cells.as_chunks().0.iter().enumerate() {
        let i = i as i32;
        world.set(pos(i % WIDTH, BASE + i / WIDTH / WIDTH, i / WIDTH % WIDTH), u16::from_le_bytes(*state));
    }
    world
}

/// All states of a block.
fn states(name: &str) -> Vec<u16> {
    let all: Vec<u16> = (0..data().states.len() as u16).filter(|&s| data().block_at(s).name == name).collect();
    assert!(!all.is_empty(), "the game has no {name}");
    all
}

/// Hills and water with things on them, walls with doors and gates, ladders and shafts.
fn terrain(rng: &mut StdRng) -> Terrain {
    let one = |name: &str| states(name)[0];
    let ground = ["stone", "dirt", "grass_block", "sand", "gravel", "cobblestone", "oak_planks", "soul_sand", "ice", "oak_log"].map(one);
    let mut on_top =
        ["white_carpet", "oak_fence", "web", "oak_leaves", "cactus", "cobblestone_wall", "short_grass", "chest", "water", "lava", "torch"]
            .map(one)
            .to_vec();
    on_top.extend([states("oak_slab"), states("oak_stairs")].concat());
    let (doors, gates, ladders) = (states("wooden_door"), states("fence_gate"), states("ladder"));
    let (lower, upper): (Vec<u16>, Vec<u16>) = doors.iter().partition(|&&d| !kind_of(d).upper);

    let waves = (0..4).map(|_| [0.5, 0.5, 7.0, 2.5].map(|most| rng.random::<f64>() * most)).collect();
    let mut t = Terrain { cells: vec![one("air"); (WIDTH * WIDTH * HEIGHT) as usize], waves };
    for (x, z) in (0..WIDTH).flat_map(|x| (0..WIDTH).map(move |z| (x, z))) {
        let top = t.top(x, z);
        let usual = ground[if ((x >> 3) + (z >> 3)) & 1 == 1 { 0 } else { 2 }];
        let other = *ground.choose(rng).unwrap();
        for y in BASE..=top {
            t.set(x, y, z, if rng.random_bool(0.9) { usual } else { other });
        }
        for y in top + 1..=BASE + 4 {
            t.set(x, y, z, one("water"));
        }
        if rng.random_bool(0.06) {
            t.set(x, top + 1, z, *on_top.choose(rng).unwrap());
        }
        if rng.random_bool(0.02) {
            (BASE..=top).for_each(|y| t.set(x, y, z, one("air"))); // a shaft
        }
    }
    for _ in 0..6 {
        let (x, z) = (rng.random_range(4..WIDTH - 4), rng.random_range(4..WIDTH - 4));
        let is_along_x = rng.random_bool(0.5);
        for n in 0..rng.random_range(5..17) {
            let (a, b) = if is_along_x { (x + n, z) } else { (x, z + n) };
            let top = t.top(a, b);
            (1..4).for_each(|y| t.set(a, top + y, b, one("oak_planks")));
            if n % 5 == 2 && rng.random_bool(0.5) {
                let i = rng.random_range(0..lower.len());
                t.set(a, top + 1, b, lower[i]);
                t.set(a, top + 2, b, upper[i]);
            } else if n % 5 == 2 {
                t.set(a, top + 1, b, *gates.choose(rng).unwrap());
                (2..4).for_each(|y| t.set(a, top + y, b, one("air")));
            }
            if n % 7 == 4 {
                let (c, d) = if is_along_x { (a, b + 1) } else { (a + 1, b) };
                (1..5).for_each(|y| t.set(c, top + y, d, *ladders.choose(rng).unwrap()));
            }
        }
    }
    t
}

fn walk_to_try(t: &Terrain, rng: &mut StdRng) -> Value {
    let (x, z) = (rng.random_range(3..WIDTH - 3), rng.random_range(3..WIDTH - 3));
    let y = f64::from(t.top(x, z) + 1 + rng.random_range(0..3)) + EYE;
    let start = [round(f64::from(x) + rng.random::<f64>()), y, round(f64::from(z) + rng.random::<f64>())];
    let mut way = || {
        let angle: f64 = rng.random::<f64>() * 7.0;
        json!({
            "push": rng.random_bool(0.85).then(|| [round(angle.sin()), round(angle.cos())]),
            "jump": rng.random_bool(0.4), "sprint": rng.random_bool(0.5), "floating": rng.random_bool(0.5),
            "slow": if rng.random_bool(0.2) { 0.3 } else { 1.0 },
        })
    };
    json!({ "start": start, "ways": (0..8).map(|_| way()).collect::<Vec<_>>() })
}

fn route_to_try(t: &Terrain, rng: &mut StdRng) -> Value {
    let place = |rng: &mut StdRng| -> Pos {
        let (x, z) = (rng.random_range(1..WIDTH - 1), rng.random_range(1..WIDTH - 1));
        pos(x, t.top(x, z) + 1, z)
    };
    let (start, goal) = (place(rng), place(rng));
    let deep = if rng.random_bool(0.3) { 4 } else { 0 };
    let options = [
        json!({}),
        json!({ "dig": true, "blocks": 20 }),
        json!({ "dig": true, "careful": true, "digPenalty": 12, "placePenalty": 12, "blocks": 10 }),
        json!({ "dig": true, "blocks": 3, "maxDrop": 5 }),
        json!({ "blocks": 40 }),
        json!({ "dig": true, "section": 80 }),
    ];
    json!({
        "start": [start.x, start.y, start.z],
        "goal": [json!(goal.x), json!(rng.random_bool(0.8).then_some(goal.y - deep)), json!(goal.z)],
        "range": rng.random_range(0..2),
        "options": options.choose(rng).unwrap(),
        "into": [start.x + rng.random_range(-1..2), start.z + 1],
    })
}

#[test]
#[ignore = "it replaces the answers that the other tests compare with"]
fn make_reference() {
    let mut rng = StdRng::seed_from_u64(1);
    let (mut worlds, mut walks, mut routes) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..8 {
        let t = terrain(&mut rng);
        let packed = t.pack();
        let world = unpack(&packed);
        worlds.push(packed);
        for _ in 0..40 {
            let asked = walk_to_try(&t, &mut rng);
            walks.push(json!({ "world": n, "answer": walk(&world, &asked), "asked": asked }));
            let asked = route_to_try(&t, &mut rng);
            routes.push(json!({ "world": n, "answer": route(&world, &asked), "asked": asked }));
        }
    }
    let meanings: Vec<String> = (0..data().states.len() as u16).map(meaning).collect();
    let mut file = GzEncoder::new(std::fs::File::create(FILE).unwrap(), Compression::best());
    serde_json::to_writer(&mut file, &json!({ "meanings": meanings, "worlds": worlds, "walks": walks, "routes": routes })).unwrap();
    file.finish().unwrap();
}
