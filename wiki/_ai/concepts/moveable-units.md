---
title: Moveable Units (AI context)
for: concepts/moveable-units.md
section: concepts
---

## Facts
- `MoveableUnit` is 16 bytes (ADR 0027): `id: u32`, `step: u16` (its work plan step, ADR 0026), `detour: DestinationId`, and one `u64` packing when it left its Source (48 bits of ms) and its kind (16 bits); read with `left_source()` and `kind()`
- 48 bits of ms are about 8,900 years: a run refuses to go further (`RunError::BeyondTimeLimit`)
- An MU class (model file) has `length`, `width` and `booking_point` (0 front, 1 rear); the engine holds them as `MuKind`s, the built-in MU (0.6 × 0.4 m, booked at its centre) first; a Source makes every MU of its kind (`set_mu_kind`)
- A kind can have a work plan (`add_mu_kind_with_plan`); a Source gives each MU its first step; alike classes still get separate kinds (`add_separate_mu_kind`)
- Ids are unique across the run, from `EventContext::new_mu_id`, starting above the highest configured starting MU id
- A Source creates its first MU at Init, ready to leave after one interval; a Station holds one MU (capacity 1) or up to its capacity (`MultiStation`); a Buffer holds MUs in entry order; a Conveyor holds its belt's MUs front first; a Drain keeps none
- Occurrences along the way: `MuCreated` (with its kind) → `MuMoved` → `WorkStarted` → `WorkFinished` → ... → `MuLeft { lead_time }`; onto and off conveyors also `MotionPlanned` and `Reserved`

## Invariants
- Per-MU data of MUs that left exists only through recorded occurrences (ADR 0004); for those in the run, `MuLocations` keeps which object holds each, so memory follows the MUs in the model, not the run's length
- An MU stays 16 bytes: a size test keeps it there

## Code locations
- `MoveableUnit`, `MuKindId` — `src/materialflow_objects/flows.rs`
- `MuKind`, `add_mu_kind`, `add_mu_kind_with_plan`, `set_mu_kind` — `src/model.rs`
- `Routing`, `PlanStep` — `src/routing.rs`
- `Source::create_mu` — `src/materialflow_objects/source.rs`
- `Drain::process_mu_entrance` — `src/materialflow_objects/drain.rs`
- `MuLocations` — `src/locations.rs`
