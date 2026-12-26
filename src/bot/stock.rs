//! Filling the chests at home together: `fill iron_ingot 128`. Bots with the same home each go for a part of what's
//! missing, and for another one when that's in the chest, until it's all there.

use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use super::Bot;
use super::bag::spaced;
use super::planner::Token;
use super::script::wait;
use super::stores::away;
use super::work::{GiveUp, Outcome};
use crate::proto::Pos;

/// Chests this close together are one home.
const SAME_HOME: f64 = 32.0;
/// A trip for fewer than this isn't worth the walk, and with more than this the others would run out of work.
const SMALLEST: i32 = 8;
const LARGEST: i32 = 64;
/// Ticks for the others to join in.
const GATHERING: u32 = 60;
/// So many trips in a row may come to nothing.
const FRUITLESS: u32 = 2;

/// What a bot is out getting for the chests.
#[derive(Clone, PartialEq)]
struct Load {
    server: String,
    home: Pos,
    token: Token,
    by: String,
    count: i32,
}

/// Who fills which chests with what. A bot that's between two trips is on it with nothing.
static LOADS: Mutex<Vec<Load>> = Mutex::new(Vec::new());

fn loads() -> MutexGuard<'static, Vec<Load>> {
    LOADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many to go for when there are `missing` and nobody is getting them yet, with so many bots to share them.
fn part_of(missing: i32, bots: usize) -> i32 {
    let fair = (missing + bots as i32 - 1) / bots.max(1) as i32;
    fair.clamp(SMALLEST, LARGEST).min(missing.max(0))
}

/// We're at it until this is dropped.
struct Hand(Load);

impl Hand {
    fn lend(server: String, home: Pos, token: Token, by: String) -> Hand {
        let load = Load { server, home, token, by, count: 0 };
        loads().push(load.clone());
        Hand(load)
    }

    fn is_with_us(&self, other: &Load) -> bool {
        other.server == self.0.server && other.token == self.0.token && away(other.home, self.0.home) <= SAME_HOME
    }

    /// Takes on the next part. `missing`: what isn't in the chests. Returns how many, and how many the others are getting.
    fn take(&self, missing: i32) -> (i32, i32) {
        let mut all = loads();
        let others = all.iter().filter(|l| self.is_with_us(l) && l.by != self.0.by);
        let (idle, coming) = others.fold((1, 0), |(idle, coming), l| (idle + usize::from(l.count == 0), coming + l.count));
        let part = part_of(missing - coming, idle);
        self.set(&mut all, part);
        (part, coming)
    }

    fn set(&self, all: &mut [Load], count: i32) {
        if let Some(l) = all.iter_mut().find(|l| self.is_with_us(l) && l.by == self.0.by) {
            l.count = count;
        }
    }

    /// It's in the chests now, or we've given up on it.
    fn put_down(&self) {
        self.set(&mut loads(), 0);
    }
}

impl Drop for Hand {
    fn drop(&mut self) {
        loads().retain(|l| !(self.is_with_us(l) && l.by == self.0.by));
    }
}

impl Bot {
    /// `fill <item> <how many>`: until there are so many in the chests at home.
    pub(super) fn order_fill(self: &Rc<Self>, args: &[&str]) {
        let Some((token, count)) = self.wanted_for_chests(args).filter(|w| w.1 > 0) else { return self.usage("fill <item> <how many>") };
        if self.home().is_none() {
            return self.refuse("I have no chest at home yet. Say settle, or show me a chest and say home.");
        }
        if let Err(why) = self.explain(token, 1) {
            return self.refuse(why);
        }
        self.stand_down("starting a job");
        self.say(format!("I'll help get {count} {} into the chests at home.", spaced(token)));
        self.start_job(format!("filling the chests up to {count} {}", spaced(token)), false, move |bot| async move { bot.fill_up(token, count).await });
    }

    async fn fill_up(self: &Rc<Self>, token: Token, count: i32) -> Outcome {
        self.go_to_chests().await?;
        self.look_in_chests(0).await;
        let Some(home) = self.home() else { return GiveUp::because("I have no chest at home any more") };
        let hand = Hand::lend(self.life.settings.server(), home, token, self.life.player().to_string());
        let mut fruitless = 0;
        // By then the others have said that they're in on it too, and it's shared out evenly.
        wait(GATHERING).await;
        loop {
            // What we have already goes in first.
            if self.count(token) > 0 {
                self.go_to_chests().await?;
                self.put_away(Some(token)).await;
                if self.count(token) > 0 {
                    return GiveUp::because("the chests are full");
                }
            }
            let (part, coming) = hand.take(count - self.in_stock(token));
            if part > 0 {
                let result = self.restock(home, token, part).await;
                hand.put_down();
                match result {
                    Ok(true) => fruitless = 0,
                    result => {
                        fruitless += 1;
                        if let (Err(why), true) = (result, fruitless >= FRUITLESS) {
                            return Err(why);
                        }
                        if fruitless >= FRUITLESS {
                            return GiveUp::because(format!("I can't find more {}", spaced(token)));
                        }
                    }
                }
                continue;
            }
            if coming == 0 {
                return Ok(());
            }
            // They may not manage, and then there's more for us to do.
            self.now("Waiting for what the others bring");
            let _patient = self.work.watch.patiently();
            wait(100).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    fn hand(x: i32, by: &str) -> Hand {
        Hand::lend("stock.test:1".into(), pos(x, 64, 0), "iron_ingot", by.into())
    }

    #[test]
    fn each_gets_a_part_until_nothing_is_left() {
        let hands: Vec<Hand> = ["Ann", "Bob", "Cid", "Dot"].map(|n| hand(0, n)).into();
        let parts: Vec<i32> = hands.iter().map(|h| h.take(100).0).collect();
        assert_eq!(parts, [25; 4]);
        hands[0].put_down();
        assert_eq!(hands[0].take(75), (0, 75), "the others are bringing the rest");
        // Another home has a list of its own.
        assert_eq!(hand(500, "Eve").take(20), (20, 0));
        // Somebody left, so what they were to bring is up again.
        drop(hands);
        assert_eq!(hand(0, "Ann").take(10), (10, 0));
    }

    #[test]
    fn parts_are_worth_the_walk() {
        assert_eq!(part_of(128, 1), LARGEST);
        assert_eq!(part_of(128, 5), 26);
        assert_eq!(part_of(12, 5), SMALLEST);
        assert_eq!((part_of(3, 5), part_of(-4, 5)), (3, 0));
    }
}
