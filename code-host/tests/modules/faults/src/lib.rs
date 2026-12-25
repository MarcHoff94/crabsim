//! Hooks that misbehave, each in its own way, for the sandbox's tests.

use crabsim_guest::*;

hook! {
    /// Never ends.
    fn spin(_call: Call) {
        let mut n: u64 = 0;
        loop {
            n = std::hint::black_box(n.wrapping_add(1));
        }
    }

    /// Takes `megabytes` of memory and keeps it.
    fn hog(_call: Call, megabytes: Int) {
        with_state(|kept: &mut Vec<Vec<u8>>| kept.push(vec![1u8; (megabytes as usize) << 20]));
    }

    /// Panics with its message.
    fn boom(_call: Call, message: Text) {
        panic!("{message}");
    }

    /// Answers a number that is no successor.
    fn nonsense(_call: Call) -> Answer {
        Answer::Successor(Object(9999))
    }

    /// Moves the call's MU to `to`, and logs whether it could.
    fn send(call: Call, to: Object) {
        if let Some(mu) = call.mu() {
            match mu.move_to(to) {
                Ok(()) => log!("moved MU {} to {}", mu.id(), to.name()),
                Err(refusal) => log!("refused: {refusal}"),
            }
        }
    }

    /// Counts its calls and logs the count, to see state kept and cleared.
    fn count(_call: Call) {
        let n = with_state(|n: &mut u32| {
            *n += 1;
            *n
        });
        log!("call {n}");
    }

    /// Logs an observer's call of a yes/no attribute as the module reads it.
    fn seen_bool(call: Call, change: Change<Bool>) {
        seen(call, change);
    }

    /// The same for a count, such as `mus`.
    fn seen_int(call: Call, change: Change<Int>) {
        seen(call, change);
    }

    /// The same for a time, such as `process_time`.
    fn seen_time(call: Call, change: Change<Time>) {
        seen(call, change);
    }

    /// The same for `state`, with a parameter of its own after the change.
    fn seen_state(call: Call, change: Change<State>, tag: String) {
        log!("{tag}");
        seen(call, change);
    }

    /// A process time no run can have.
    fn minus_a_second(_call: Call) -> Time {
        Time::from_secs(-1)
    }

    /// Gives back a number, which is no time.
    fn a_share(_call: Call) -> Share {
        Share(0.5)
    }

    /// Gives back a time, or an error that ends the run.
    fn a_time_or_not(call: Call, limit: Time) -> Result<Time, Refusal> {
        match call.mu() {
            Some(mu) if mu.id() < 3 => Ok(limit),
            _ => Err(Refusal("no more MUs".to_string())),
        }
    }

    /// Works for as long as `length` takes at `speed`, a `share` of it, logging them all.
    fn by_measures(_call: Call, length: Length, speed: Speed, share: Share, angle: Angle) -> Time {
        log!("{length:?} {speed:?} {share:?} {angle:?}");
        Time::from_secs_f64(length.metres() / speed.metres_per_second() * share.of_one())
    }

    /// Reads the called object's own attributes, each as its type, and sets them.
    fn own_attributes(call: Call) -> Result<(), Refusal> {
        let this = call.this();
        let (setup, reach) = (this.value::<Time>("setup"), this.value::<Length>("reach"));
        let (colour, open, next) = (this.value::<String>("colour"), this.value::<Bool>("open"), this.value::<Object>("next"));
        log!("{setup:?} {reach:?} {colour:?} {open:?} {:?}", next.map(Object::name));
        log!("{:?} {:?}", this.value::<Int>("weight"), this.value::<Int>("nothing"));
        this.set_value("setup", setup.unwrap_or_default() + Time::from_secs(1))?;
        this.set_value("reach", Length(reach.map_or(0.0, Length::metres) * 2.0))?;
        this.set_value("colour", format!("{}!", colour.unwrap_or_default()))?;
        this.set_value("open", !open.unwrap_or_default())?;
        this.set_value("next", this)?;
        if let Err(refusal) = this.set_value::<Int>("weight", 1) {
            log!("refused: {refusal}");
        }
        if let Err(refusal) = this.set_value::<Int>("nothing", 1) {
            log!("refused: {refusal}");
        }
        Ok(())
    }

    /// Reads and sets an MU's attributes as their types.
    fn mus_attributes(call: Call) -> Result<(), Refusal> {
        if let Some(mu) = call.mu() {
            log!("{:?} {:?}", mu.value::<Int>("weight"), mu.value::<String>("colour"));
            mu.set_value("weight", 7_i64)?;
            mu.set_value("colour", "green".to_string())?;
            log!("{:?} {:?}", mu.value::<Int>("weight"), mu.value::<String>("colour"));
        }
        Ok(())
    }

    /// The same as `seen_bool` for a length.
    fn seen_length(call: Call, change: Change<Length>) {
        seen(call, change);
    }

    /// The same for an object.
    fn seen_object(call: Call, change: Change<Object>) {
        seen(call, change);
    }
}

fn seen<T: std::fmt::Debug>(call: Call, change: Change<T>) {
    if let CallKind::Changed { attribute } = call.kind {
        log!("{} {attribute:?} {:?} {:?} {:?}", call.this().name(), change.old, change.new, call.mu().map(|mu| mu.id()));
    }
}
