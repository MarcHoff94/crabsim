//! Which press a blank goes to.

use crabsim_guest::*;

hook! {
    /// Sends a blank to the queue of the press that is to work on it.
    fn choose_press(call: Call, big: Object, small: Object, most_waiting: Int) -> Answer {
        let heavy = call.mu().and_then(|blank| blank.class()).is_some_and(|class| class == "Heavy blank");
        if heavy && (big.mus_held() as i64) < most_waiting {
            Answer::Successor(big)
        } else {
            Answer::Successor(small)
        }
    }
}
