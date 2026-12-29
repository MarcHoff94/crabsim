//! Files several tests read.

use serde_json::{json, Value};

/// Files the reader accepts, covering every field and every kind of value.
pub fn valid_files() -> Vec<Value> {
    let demo: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../models/demo.json")).unwrap()).unwrap();
    let everything = json!({
        "$schema": "https://example.com/model-file.schema.json",
        "format_version": 3,
        "description": "every field there is",
        "classes": [
            { "name": "Mill", "parent": "Station", "attributes": {
                "process_time": "1:30",
                "failures": { "availability": 0.9, "repair_time": { "erlang": { "mean": "2d 06:00:00", "k": 3 } } },
                "starting_mus": 1,
                "dimensions": { "length": 2.5, "width": 1, "height": 1.5, "rotation_degrees": 90 },
                "description": "a mill",
                "distribution": { "weighted": { "by": "process_time", "order": "largest", "rank": "successor", "drains": ["Out"] } } } },
            { "name": "Shaky mill", "parent": "Mill", "attributes": {
                "failures": { "availability": 0.5, "repair_time": { "uniform": { "min": "10", "max": "0:00:20.5" } } } } },
            { "name": "Odd mill", "parent": "Mill", "attributes": {
                "failures": { "availability": 0.99, "repair_time": { "normal": { "mean": "1:00", "std": "0" } } } } },
            { "name": "Steady mill", "parent": "Mill", "attributes": {
                "failures": { "availability": 0.8, "repair_time": { "constant": "3d" } } } },
            { "name": "Worn mill", "parent": "Mill", "attributes": { "failures": [
                { "name": "Shaped", "availability": 0.9, "repair_time": { "exponential": { "mean": "1:00" } }, "time_between_failures": "constant" },
                { "name": "Phased", "availability": 0.9, "repair_time": { "constant": "1:00" }, "time_between_failures": { "erlang": { "k": 2 } } },
                { "name": "Default", "availability": 0.9, "repair_time": { "constant": "1:00" }, "time_between_failures": "exponential" },
                { "name": "Given", "repair_time": { "constant": "1:00" }, "time_between_failures": { "normal": { "mean": "8h", "std": "1h" } } },
                { "name": "Given exponential", "repair_time": { "constant": "1:00" }, "time_between_failures": { "exponential": { "mean": "8h" } } }
            ] } },
            { "name": "Store", "parent": "Buffer", "attributes": { "capacity": 4, "dwelling_time": "0:30", "exit_strategy": "last_in_first_out", "starting_mus": 3,
                "state_notes": { "holding": "cooling down" } } },
            { "name": "Open store", "parent": "Store", "attributes": { "capacity": "unlimited", "exit_strategy": "first_in_first_out" } },
            { "name": "MU", "attributes": { "width": 0.5 } },
            { "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8, "booking_point": 0, "description": "a pallet" } },
        ],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": -1.5, "y": 2, "z": 0.5 }, "attributes": { "interval": "0", "distribution": { "weighted": { "by": "interval" } }, "mu_class": "Pallet", "mu_values": { "length": 1.4, "booking_point": 1 } } },
            { "name": "Plain", "class": "Station", "attributes": { "distribution": "round_robin" } },
            { "name": "A", "class": "Mill" },
            { "name": "B", "class": "Shaky mill", "attributes": { "starting_mus": 0 } },
            { "name": "C", "class": "Odd mill" },
            { "name": "D", "class": "Steady mill" },
            { "name": "S", "class": "Store" },
            { "name": "Out", "class": "Drain", "attributes": { "description": "the end" } },
            { "name": "Yard", "class": "Open store", "attributes": { "capacity": -1 } },
            { "name": "Belt", "class": "Conveyor", "attributes": { "path": [{ "straight": 6 }, { "straight": { "length": 1.5, "rise": 0.25 } }, { "transition": { "length": 1, "to_radius": 2 } },
                { "arc": { "radius": 2, "angle": -90, "rise": 0.1 } }, { "transition": { "length": 1, "to_radius": "straight" } }, { "helix": { "radius": 1.5, "turns": -1.5, "rise": -1 } }],
                "width": 0.8, "speed": 0.75, "gap": 0.05, "direction": "backward", "min_radius": 1, "max_incline": 25,
                "state_notes": { "blocked": "the end waits" } } },
        ],
        "connections": [
            { "from": "In", "to": "A", "exit": 1, "entrance": 1 },
            { "from": "In", "to": "B", "exit": 2, "entrance": 1, "description": "the long way" },
            { "from": "In", "to": "C", "exit": 3, "entrance": 1 },
            { "from": "In", "to": "D", "exit": 4, "entrance": 1 },
            { "from": "A", "to": "S", "exit": 1, "entrance": 4 },
            { "from": "B", "to": "S", "exit": 1, "entrance": 3 },
            { "from": "C", "to": "S", "exit": 1, "entrance": 2 },
            { "from": "D", "to": "S", "exit": 1, "entrance": 1 },
            { "from": "S", "to": "Belt", "exit": 1, "entrance": 1 },
            { "from": "Belt", "to": "Out", "exit": 1, "entrance": 1 },
        ],
    });
    let mut everything = everything;
    everything["layout"] = json!({ "name": "hall 3", "position": { "x": -4, "y": "250 cm" }, "rotation_degrees": 90 });
    everything["stages"] = json!({ "verification": { "length": "2d" }, "validation": { "length": "30d", "warm_up": "1d", "observations": 20 } });
    everything["requests"] = json!([
        { "id": "r1", "words": "keep the mills busy", "agent": "claude-code", "restatement": "every Mill working at least half the time",
          "drafts": [{ "id": "busy", "text": "every Mill.working_share since start >= 50%", "assumptions": "two shifts", "source": "the plant manager", "length": "8:00:00", "warm_up": "1:00:00", "observations": 3 }],
          "thread": [{ "at": "2026-11-28T10:00:00Z", "by": "user", "answer": "accept" }], "state": "accepted" },
        { "id": "r2", "reason": "the Store fills", "agent": "claude-code",
          "drafts": [{ "id": "store", "text": "S.mus always <= 4", "stage": "validation", "replaces": "busy" }, { "removes": "out" }],
          "thread": [{ "at": "2026-11-28T11:00:00Z", "by": "user", "answer": "ask_for_changes", "comment": "less" }, { "at": "2026-11-28T11:05:00Z", "by": "claude-code", "comment": "changed store" }] },
        { "id": "r3", "words": "faster", "state": "declined", "thread": [{ "at": "2026-11-28T12:00:00Z", "by": "user", "answer": "decline", "comment": "not now" }] },
        { "id": "r4", "reason": "share the routing", "agent": "claude-code", "publish": { "module": "routing", "library": "sorting", "version": 1 } },
        { "id": "r5", "reason": "the newer belts", "agent": "claude-code", "use_library": { "library": "conveyors", "version": 4, "versions": { "pallets": "keep", "rails": 2 } } },
        { "id": "r6", "reason": "faster belts", "agent": "claude-code", "grant": { "library": "conveyors" } },
        { "id": "r8", "reason": "robots for the cell", "agent": "claude-code", "import_library": { "file": "robots-v2.crablib", "clashes": [{ "library": "conveyors", "version": 3, "choice": "keep_both" }] } },
        { "id": "r7", "reason": "the faster belts are done", "agent": "claude-code", "publish": { "library": "conveyors", "version": 5 } },
        { "id": "r9", "reason": "the belts were fast enough", "agent": "claude-code", "discard_library_draft": { "library": "conveyors" } }
    ]);
    everything["expectations"] = json!([
        { "id": "busy", "text": "every Mill.working_share since start >= 50%", "request": "r1", "assumptions": "two shifts", "source": "the plant manager", "length": "8:00:00", "warm_up": "1:00:00", "observations": 3 },
        { "id": "out", "text": "Out.throughput_per_hour since start = 100/h ± 3%", "stage": "validation", "source": "MES" },
        { "id": "pallets-only", "text": "S.entering_mu.class in Pallet, MU" },
        { "id": "no-mu", "text": "Belt.entering_mu.class != MU" },
        { "id": "quick", "text": "Out.entering_mu.lead_time_s <= 1h" },
        { "id": "older", "text": "every Mill.class always in Pallet" }
    ]);
    // A file of the older version, whose lines each had a state and whose requests listed them.
    let older = json!({
        "format_version": 2,
        "instances": [{ "name": "In", "class": "Source", "attributes": { "interval": "10" } }, { "name": "Out", "class": "Drain" }],
        "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }],
        "requests": [{ "id": "r1", "words": "ship", "restatement": "one at least", "expectations": ["out", "more"], "accepted": true, "state": "built" }, { "id": "r2", "words": "more", "state": "open" }],
        "expectations": [
            { "id": "out", "text": "Out.mus_in since start >= 1", "state": "accepted" },
            { "id": "more", "text": "Out.mus_in since start >= 2", "state": "questioned", "question": "why?" },
            { "id": "most", "text": "Out.mus_in since start >= 3", "state": "proposed" }
        ]
    });
    let cross: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../models/cross-line.json")).unwrap()).unwrap();
    let mut code: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../code-examples/routing/every-nth.json")).unwrap()).unwrap();
    code["instances"][2]["attributes"]["on_entry"] = json!({ "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "0:30" } }, "at": ["front", "rear"] });
    code["instances"][3]["attributes"]["on_exit"] = json!({ "code": { "function": "routing.shortest_queue" } });
    code["instances"][3]["attributes"]["distribution"] = json!({ "code": { "function": "routing.shortest_queue" }, "default": { "weighted": { "by": "process_time" } }, "asked_on_entry": "booking_point" });
    code["hooks"]["before_reset"] = json!({ "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00" } } });
    code["classes"] = json!([{ "name": "Press", "parent": "Station", "attributes": { "on_change": { "failed": { "function": "routing.watch", "with": {} }, "state": { "function": "lines.react", "with": { "limit": 3 } } } } }]);
    code["instances"][2]["class"] = json!("Press");
    code["instances"][2]["attributes"]["on_change"] = json!({ "failed": "off", "busy": { "function": "routing.watch" } });
    // Classes in folders, named by their paths, and a folder kept empty (ADR 0040).
    let folders = json!({
        "format_version": 3,
        "classes": [
            { "name": "Parts/Frames/Frame", "parent": "MU" },
            { "name": "Welding/Spot welding", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Parts/Frames/Frame then 30s"], "default": "20" } } },
            { "name": "Welding/Station", "parent": "Station" }
        ],
        "folders": ["Welding/Robots"],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60", "mu_class": "Parts/Frames/Frame" } },
            { "name": "Weld 1", "class": "Welding/Spot welding" },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Weld 1", "exit": 1, "entrance": 1 }, { "from": "Weld 1", "to": "Out", "exit": 1, "entrance": 1 }],
        "expectations": [{ "id": "busy", "text": "every Welding/Spot welding.working_share since start <= 100%" }],
        // Where versions of a library meet, the choices (ADR 0040, PR M4).
        "libraries": { "conveyors": { "version": 4, "kept": [3] }, "robots": { "version": 2, "uses": { "conveyors": 4 } }, "paint": 1 }
    });
    // Layout rules (ADR 0046), which count in no scenario: agreed, and one a request proposes.
    let layout_rules = json!({
        "format_version": 5,
        "classes": [{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.8 } }],
        "instances": [{ "name": "In", "class": "Source", "attributes": { "interval": "10", "mu_class": "Pallet" } }, { "name": "Out", "class": "Drain" }],
        "connections": [{ "from": "In", "to": "Out", "exit": 1, "entrance": 1 }],
        "requests": [{ "id": "r1", "words": "keep it small", "agent": "claude-code", "drafts": [{ "id": "small", "text": "model.floor_space_m2 <= 2000", "replaces": "straight" }] }],
        "expectations": [{ "id": "straight", "text": "model.curves = 0" }, { "id": "pallets", "text": "Pallet.length = 1800 mm", "assumptions": "Euro pallets lengthwise", "source": "the specification" }]
    });
    // Carriers, joining and MU attributes (ADR 0036), and an Indexing table (ADR 0034).
    let joining = json!({
        "format_version": 3,
        "classes": [
            { "name": "Pallet", "parent": "MU", "attributes": { "capacity": { "x": 2, "y": 1, "z": 1 }, "mu_attributes": { "order": { "type": "int" } } } },
            { "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "order": { "type": "int" }, "colour": { "type": "text", "default": "red" }, "baked": { "type": "time", "default": "1:30" } } } }
        ],
        "instances": [
            { "name": "Pallets", "class": "Source", "attributes": { "limit": 3, "mu_class": "Pallet", "mu_values": { "width": 0.8, "work_plan": [{ "at": "Assembly", "process_time": "0:20" }, { "at": "Disassembly" }], "order": { "from": "sequence" } } } },
            { "name": "Parts", "class": "Source", "attributes": { "interval": "10", "mu_class": "Part", "mu_values": { "order": { "from": "sequence" }, "colour": "blue" } } },
            { "name": "Assembly", "class": "AssemblyStation", "attributes": { "process_time": "20", "start": "each_part", "main": { "class": "Pallet" }, "parts": [{ "class": "Part", "count": 2, "process_time": "5", "match": "order" }] } },
            { "name": "Table", "class": "IndexingTable", "attributes": { "places": [{ "process_time": "0" }, { "process_time": "40s" }, { "process_time": "0" }], "load_place": 1, "unload_place": 3, "index_time": "1" } },
            { "name": "Disassembly", "class": "DisassemblyStation", "attributes": { "process_time": "5", "unload": [{ "where": { "attribute": "colour", "equals": "blue" }, "count": "up to 3", "exit": 1 }, { "class": "Part", "count": 1, "exit": 1 }] } },
            { "name": "Shipping", "class": "Drain" },
            { "name": "Return", "class": "Buffer" }
        ],
        "connections": [
            { "from": "Pallets", "to": "Assembly", "exit": 1, "entrance": 1 },
            { "from": "Parts", "to": "Assembly", "exit": 1, "entrance": 2 },
            { "from": "Assembly", "to": "Table", "exit": 1, "entrance": 1 },
            { "from": "Table", "to": "Disassembly", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Shipping", "exit": 1, "entrance": 1 },
            { "from": "Disassembly", "to": "Return", "exit": 2, "entrance": 1 },
            { "from": "Return", "to": "Assembly", "exit": 1, "entrance": 3 }
        ]
    });
    // Version 5's own forms: enums, shares as percentages, measures with a unit, attributes of the
    // user's own on objects and process times by code (ADR 0044).
    let typed = json!({
        "format_version": 5,
        "enums": { "Size": ["small", "big"], "Colour": ["red", "light blue"] },
        "classes": [{ "name": "Tote", "parent": "MU", "attributes": { "length": "60 cm", "width": 0.4, "booking_point": "25%",
            "own_attributes": { "size": { "type": "Size" }, "colour": { "type": "Colour", "default": "light blue" }, "layers": { "type": "Int" }, "note": { "type": "String" }, "weight": { "type": "Float", "default": 2.5 } } } },
            { "name": "Press", "parent": "Station", "attributes": { "process_time": { "rules": ["when this.tool_wear >= 80% or mu.weight > this.most_weight then 20s"], "default": "4" },
                "own_attributes": { "tool_wear": { "type": "Share", "default": "5%" }, "most_weight": { "type": "Float", "default": 10 }, "spare": { "type": "Object<Press>" }, "checked": { "type": "Bool" }, "every": { "type": "Time", "default": "0:30" },
                    "reach": { "type": "Length", "default": "80 cm" }, "feed": { "type": "Speed", "default": "3 m/min" }, "tilt": { "type": "Angle", "default": "90°" }, "feeds": { "type": "Object", "default": "Belt" }, "holds": { "type": "Colour" } } } },
            { "name": "Big press", "parent": "Press", "attributes": { "own_attributes": { "strokes": { "type": "Int" } }, "most_weight": 20, "every": "1min" } }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10", "mu_class": "Tote", "mu_values": { "length": "600 mm", "booking_point": "0%", "size": "big" } } },
            { "name": "Belt", "class": "Conveyor", "attributes": { "path": [{ "straight": "600 mm" }, { "arc": { "radius": "2 m", "angle": "90°", "rise": "0.1 m" } }], "speed": "30 m/min", "gap": "5 cm", "max_incline": "10 deg",
                "failures": [{ "name": "Jam", "availability": "97.3%", "repair_time": { "constant": "60" } }] } },
            { "name": "Press 1", "class": "Press", "attributes": { "process_time": { "code": { "function": "presses.time_for", "with": { "slower": "10%" } }, "default": "4" }, "tool_wear": "12.5%", "spare": "Press 2", "checked": true } },
            { "name": "Press 2", "class": "Big press", "attributes": { "strokes": 3, "holds": "light blue" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": { "rules": ["when mu.colour = light blue then 5s"], "default": "3" }, "dimensions": { "length": "2 m", "width": "80 cm", "height": 1, "rotation_degrees": "90°" } } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Belt", "exit": 1, "entrance": 1 }, { "from": "Belt", "to": "Mill", "exit": 1, "entrance": 1 }, { "from": "Mill", "to": "Press 1", "exit": 1, "entrance": 1 },
            { "from": "Press 1", "to": "Press 2", "exit": 1, "entrance": 1 }, { "from": "Press 2", "to": "Out", "exit": 1, "entrance": 1 }],
        "expectations": [{ "id": "worn", "text": "every Press.tool_wear now <= 80%", "scenarios": ["Normal"] }, { "id": "spare", "text": "Press 1.spare now = Press 2", "scenarios": ["Normal"] }],
        "scenarios": [{ "name": "Normal" }, { "name": "Worn", "changes": [
            { "classes": ["Press"], "attribute": "tool_wear", "value": "75%" }, { "all": true, "attribute": "every", "value": "+10%" }, { "objects": ["Press 1"], "attribute": "spare", "value": "Press 1" },
            { "objects": ["Press 1"], "attribute": "holds", "value": "light blue" }, { "objects": ["Press 1"], "attribute": "checked", "value": false }, { "objects": ["In"], "attribute": "mu_class", "value": "Tote" }] }]
    });
    // Tables and lists as objects, attributes and cells, and lines that read them (ADR 0044).
    let tables = json!({
        "format_version": 5,
        "enums": { "Colour": ["red", "light blue"] },
        "classes": [
            { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "order": { "type": "Int", "default": 1 }, "colour": { "type": "Colour" } } } },
            { "name": "Parts/Frame", "parent": "Part" },
            { "name": "Welder", "parent": "Station", "attributes": { "own_attributes": {
                "limits": { "type": "List<Time>", "csv_writes": "never", "reset_to_default": false, "default": ["30s", "45s"] },
                "times": { "type": "Table", "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }], "row_index": "Part", "row_limit": 20, "default": [["Part", "10s"], ["Parts/Frame", null]] }
            } } },
            { "name": "Tables/Orders", "parent": "Table", "attributes": { "columns": [{ "name": "Order", "type": "Int" }, { "class": "Part", "type": "Colour" }], "rows": [[1, "red"]] } }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "60", "mu_class": "Parts/Frame" } },
            { "name": "Weld 1", "class": "Welder", "attributes": { "process_time": { "table": "Cycle times[this, mu.class]", "default": "20" }, "times": [["Part", "1min"]],
                "distribution": { "rules": ["when Orders[Part, mu.order] = light blue then to Weld 3", "otherwise to Weld 2"], "default": "round_robin" } } },
            { "name": "Weld 2", "class": "Welder", "attributes": { "process_time": { "rules": ["when Orders[Part, #1] = red then this.times[Time, Part]", "when mu.order > 3 then Limits[#2]", "otherwise default"], "default": "20" }, "limits": [] } },
            { "name": "Weld 3", "class": "Station" },
            { "name": "Out", "class": "Drain" },
            { "name": "Cycle times", "class": "Table", "position": { "x": 2, "y": 8 }, "attributes": {
                "columns": [{ "name": "Part", "type": "Class<MU>" }, { "object": "Weld 1", "type": "Time" }, { "class": "Welder", "type": "Object<Welder>" },
                    { "name": "Steps", "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "Colour", "type": "Colour" }], "row_index": "none" }, { "name": "Waits", "type": "List<Time>" }],
                "row_index": "Part", "csv_file": "data/times.csv", "csv_writes": "always", "reset_to_default": false, "row_limit": 500, "description": "how long each part takes",
                "rows": [["Part", "45s", "Weld 2", [["Weld 1", "red"], ["Out", null]], ["1min", null]], ["Parts/Frame", 50, null, null, []]] } },
            { "name": "Orders", "class": "Tables/Orders", "attributes": { "rows": [[1, "red"], [2, "light blue"]] } },
            { "name": "Limits", "class": "List", "attributes": { "value_type": "Time", "rows": ["11s", 12] } }
        ],
        "connections": [{ "from": "In", "to": "Weld 1", "exit": 1, "entrance": 1 }, { "from": "Weld 1", "to": "Weld 2", "exit": 1, "entrance": 1 }, { "from": "Weld 1", "to": "Weld 3", "exit": 2, "entrance": 1 },
            { "from": "Weld 2", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "Weld 3", "to": "Out", "exit": 1, "entrance": 2 }]
    });
    let orders = json!({
        "format_version": 5,
        "classes": [
            { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "order": { "type": "Int", "default": 1 }, "station": { "type": "Object<Station>" } } } },
            { "name": "Parts/Frame", "parent": "Part" },
            { "name": "Feeder", "parent": "Source", "attributes": { "interval": "30s", "orders": "Week 1", "mu_values": { "order": { "from": "sequence" } } } },
            { "name": "Lists/Week", "parent": "Order list", "attributes": {
                "columns": [{ "name": "Product", "type": "Class<Part>" }, { "name": "Count", "type": "Int" }, { "name": "Start", "type": "Time" }, { "name": "order", "type": "Int" }, { "name": "station", "type": "Object<Station>" }, { "name": "Customer", "type": "String" }] } }
        ],
        "instances": [
            { "name": "In 1", "class": "Feeder", "attributes": { "repeat_orders": true } },
            { "name": "In 2", "class": "Feeder", "attributes": { "orders": "Rest", "repeat_orders": false } },
            { "name": "In 3", "class": "Feeder", "attributes": { "mu_class": "Parts/Frame", "limit": 3 } },
            { "name": "Press", "class": "Station", "attributes": { "process_time": "10s" } },
            { "name": "Out", "class": "Drain" },
            { "name": "Week 1", "class": "Lists/Week", "attributes": { "rows": [["Part", 20, null, 7, "Press", "Miller"], ["Parts/Frame", 5, "8h", null, null, null]] } },
            { "name": "Rest", "class": "Order list", "position": { "x": 2, "y": 8 }, "attributes": { "csv_file": "data/rest.csv", "reset_to_default": false, "rows": [["Parts/Frame", 1, "10s"], ["MU", 0, null]] } }
        ],
        "connections": [{ "from": "In 1", "to": "Press", "exit": 1, "entrance": 1 }, { "from": "In 2", "to": "Press", "exit": 1, "entrance": 2 }, { "from": "In 3", "to": "Press", "exit": 1, "entrance": 3 }, { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }]
    });
    vec![demo, everything, cross, code, older, folders, joining, typed, layout_rules, tables, orders]
}
