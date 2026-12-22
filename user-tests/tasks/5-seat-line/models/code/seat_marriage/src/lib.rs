//! Marriage at M01: each frame carrier that enters the station takes exactly one trim set.
//!
//! The trim buffer ends in a Drain that stands for the trim set being lifted onto the frame.
//! That Drain is paused, so trim sets queue before it. A frame entering M01 pauses the station
//! and opens the Drain; the one trim set it takes closes it again and releases the station.
//! The station's `paused_share` is therefore the time M01 waited for a trim set (transfer
//! included), and the Drain's `mus_in` equals the frames married.

use crabsim_guest::*;

hook! {
    /// Model hook after Init: no trim set leaves the buffer until a frame asks for it.
    fn start(_call: Call, consumed: Object) -> Result<(), Refusal> {
        consumed.pause(true)
    }

    /// On entry of the marriage station: ask for one trim set and wait for it.
    fn marry(call: Call, consumed: Object) -> Result<(), Refusal> {
        call.this().pause(true)?;
        consumed.pause(false)
    }

    /// On entry of the trim-consumed Drain: close it again and let the station work.
    fn taken(call: Call, station: Object) -> Result<(), Refusal> {
        call.this().pause(true)?;
        station.pause(false)
    }
}
