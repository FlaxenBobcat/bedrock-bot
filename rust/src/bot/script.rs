//! Jobs read top to bottom, as `async fn`s that hand out one step for every tick and simply pause while the bot does
//! something more urgent. Nothing here waits for a clock or a wire: whoever runs a script asks it for its next step.

use std::cell::Cell;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use crate::game::physics::Push;
use crate::proto::send::BlockAction;

/// The way we look, in degrees. Yaw 0 is towards +z, 90 towards -x. Pitch is negative when looking up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub yaw: f64,
    pub pitch: f64,
}

/// What to do in one tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub push: Option<Push>,
    pub look: Option<Look>,
    pub jump: bool,
    pub sprint: bool,
    /// Sneaking raises the shield.
    pub sneak: bool,
    /// Starts using what's in the hand.
    pub using: bool,
    /// Lets us sink instead of staying up in water.
    pub dive: bool,
    /// Below 1 while something slows us down.
    pub slow: f64,
    pub actions: Vec<BlockAction>,
}

impl Default for Step {
    fn default() -> Self {
        Step { push: None, look: None, jump: false, sprint: false, sneak: false, using: false, dive: false, slow: 1.0, actions: Vec::new() }
    }
}

impl Step {
    pub fn look(look: Look) -> Step {
        Step { look: Some(look), ..Default::default() }
    }
}

thread_local! {
    /// The step on its way from the script to whoever runs it.
    static STEP: Cell<Option<Step>> = const { Cell::new(None) };
}

/// Does this in the current tick, and goes on in the next.
pub fn turn(step: Step) -> impl Future<Output = ()> {
    let mut step = Some(step);
    poll_fn(move |_| match step.take() {
        Some(step) => {
            STEP.set(Some(step));
            Poll::Pending
        }
        None => Poll::Ready(()),
    })
}

pub async fn wait(ticks: u32) {
    for _ in 0..ticks {
        turn(Step::default()).await;
    }
}

/// Waits for something to become true, for so many ticks at most. Returns whether it did.
pub async fn until(ticks: u32, mut test: impl FnMut() -> bool) -> bool {
    for _ in 0..ticks {
        if test() {
            return true;
        }
        turn(Step::default()).await;
    }
    test()
}

pub struct Script<T>(Pin<Box<dyn Future<Output = T>>>);

pub enum Next<T> {
    Step(Step),
    Done(T),
}

impl<T> Script<T> {
    pub fn new(run: impl Future<Output = T> + 'static) -> Self {
        Script(Box::pin(run))
    }

    pub fn step(&mut self) -> Next<T> {
        match self.0.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(result) => Next::Done(result),
            Poll::Pending => Next::Step(STEP.take().expect("a script only ever waits for its next turn")),
        }
    }
}

/// Inside another script, all steps simply go to whoever runs that one.
impl<T> Future for Script<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<T> {
        self.0.as_mut().poll(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_inside_a_script_keeps_its_steps_apart() {
        let mut outer = Script::new(async {
            let mut inner = Script::new(async {
                turn(Step { slow: 0.5, ..Default::default() }).await;
                7
            });
            let Next::Step(first) = inner.step() else { panic!("it had a step to make") };
            turn(Step { jump: true, ..first }).await;
            let Next::Done(seven) = inner.step() else { panic!("it was done") };
            seven
        });
        let Next::Step(step) = outer.step() else { panic!("it had a step to make") };
        assert!(step.jump && step.slow == 0.5);
        assert!(matches!(outer.step(), Next::Done(7)));
    }
}
