//! Jobs read top to bottom, as `async fn`s that hand out one step for every tick and simply pause while the bot does
//! something more urgent. Nothing here waits for a clock or a wire: whoever runs a script asks it for its next step.

use std::cell::Cell;
use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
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
    /// The head may take a few ticks to get there: nothing depends on it.
    pub gently: bool,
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
        Step {
            push: None,
            look: None,
            gently: false,
            jump: false,
            sprint: false,
            sneak: false,
            using: false,
            dive: false,
            slow: 1.0,
            actions: Vec::new(),
        }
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

/// Runs something for so many ticks at most. None: it wasn't done by then, and has been dropped.
pub async fn within<T>(ticks: u32, run: impl Future<Output = T>) -> Option<T> {
    let mut run = pin!(run);
    let mut left = ticks;
    poll_fn(|context| match run.as_mut().poll(context) {
        Poll::Ready(done) => Poll::Ready(Some(done)),
        Poll::Pending if left == 0 => Poll::Ready(None),
        Poll::Pending => {
            left -= 1;
            Poll::Pending
        }
    })
    .await
}

/// Runs something until there's a reason to stop. None: there was one, and it has been dropped.
pub async fn unless<T>(mut is_over: impl FnMut() -> bool, run: impl Future<Output = T>) -> Option<T> {
    let mut run = pin!(run);
    poll_fn(|context| if is_over() { Poll::Ready(None) } else { run.as_mut().poll(context).map(Some) }).await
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
    fn what_takes_too_long_is_given_up() {
        let mut script = Script::new(async {
            let quick = within(5, wait(2)).await;
            let slow = within(3, wait(100)).await;
            (quick, slow)
        });
        let mut ticks = 0;
        let done = loop {
            match script.step() {
                Next::Step(_) => ticks += 1,
                Next::Done(done) => break done,
            }
        };
        assert_eq!(done, (Some(()), None));
        assert!(ticks <= 7, "{ticks}");
    }

    #[test]
    fn a_script_is_dropped_when_there_is_a_reason_to_stop() {
        let left = Cell::new(3);
        let is_over = || left.replace(left.get() - 1) == 0;
        let mut script = Script::new(async {
            let quick = unless(|| false, wait(2)).await;
            let slow = unless(|| true, wait(100)).await;
            (quick, slow)
        });
        while let Next::Step(_) = script.step() {}
        let mut ticks = 0;
        let mut run = pin!(unless(is_over, wait(100)));
        while run.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending() {
            ticks += 1;
        }
        assert_eq!(ticks, 3);
    }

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
