//! Drawing the MCP servers agents in crabsim's chat get beside crabsim's own (spec issue 417, PR
//! M2): their list in Settings and each one's window. What they say and do is worked out in
//! `crabsim_ui::mcp_servers`.

use crate::{above_the_bar, answers, c32, canvas_with_bar, focus_if_wanted, pal, plural, prose_in, spinner, theme, want_focus, Ui};
use bevy_egui::egui;
use crabsim_ui::mcp_servers::{McpServers, Said, Server, ServerWindow, Variable};

/// What the user asked for about the servers.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The window of the server named, or of a new one.
    Open(Option<String>),
    Close(u64),
    Switch(String, bool),
    GiveTool(String, String, bool),
    GiveAll(String, bool),
    /// Saves what is typed in a window, then tries the server if asked.
    Save(u64, bool),
    Try(String),
    StopTrying(String),
    /// Asks whether to remove it.
    Remove(String),
}

/// Does what was asked, but for the catalogue's part, which `McpServers::next` gives.
pub fn does(ctx: &egui::Context, servers: &mut McpServers, asked: Ask) {
    match asked {
        Ask::Open(server) => {
            if servers.open(server.as_deref())
                && let Some(new) = servers.windows().last().filter(|window| window.server.is_none())
            {
                want_focus(ctx, &name_field(new.id));
            }
        }
        Ask::Close(window) => servers.close(window),
        Ask::Switch(server, on) => servers.switch(&server, on),
        Ask::GiveTool(server, tool, give) => servers.give_tool(&server, &tool, give),
        Ask::GiveAll(server, all) => servers.give_all(&server, all),
        Ask::Save(window, then_try) => servers.save(window, then_try),
        Ask::Try(server) => servers.try_server(&server),
        Ask::StopTrying(server) => servers.stop_trying(&server),
        Ask::Remove(server) => servers.removing = Some(server),
    }
}

/// The Name of the server in window `id`, to give the keyboard to: each window's its own, or the
/// first one drawn would take it.
fn name_field(id: u64) -> String {
    format!("mcp server name {id}")
}

/// The name of the variable just added in window `id`.
fn variable_field(id: u64) -> String {
    format!("mcp server variable {id}")
}

/// The room kept for the × after a variable's fields.
const TAKE_AWAY: f32 = 26.0;

/// The least height a server's window scrolls in, however small the canvas is.
const LEAST_HEIGHT: f32 = 260.0;

/// The room kept beside what scrolls, so the bar covers no field's edge.
const SCROLL_BAR: f32 = 8.0;

/// How tall the list of a server's tools gets before it scrolls.
const TOOLS_HEIGHT: f32 = 260.0;

/// How a server is doing in a few words, and the colour they are in.
fn standing(servers: &McpServers, server: &Server) -> (String, egui::Color32) {
    if let Some(since) = servers.trying(&server.name) {
        return (format!("Starting, {} s", since.as_secs()), c32(pal().accent));
    }
    match servers.said(&server.name) {
        Some(Said::Failed(_)) => ("Didn't start".to_string(), c32(pal().problem)),
        Some(Said::Refused(_)) => ("Not changed".to_string(), c32(pal().problem)),
        None => (server.tools_words(), c32(pal().muted)),
    }
}

/// Settings' section: the servers, each with its switch, its name to open its window by and how it
/// is doing, and adding one.
pub fn section(panel: &mut egui::Ui, servers: &McpServers, has_folder: bool) -> Option<Ask> {
    let mut asked = None;
    panel.add_space(10.0);
    panel.label(egui::RichText::new("MCP servers").strong());
    panel.label(egui::RichText::new("Programs that give the agents in the chat more tools, beside crabsim's own. The same for every models folder.").weak());
    if !has_folder {
        panel.weak("Open a models folder to see them.");
        return None;
    }
    if let Some((note, problem)) = servers.reach().and_then(|reach| reach.note()) {
        panel.add_space(2.0);
        prose_in(panel, &note, c32(if problem { pal().problem } else { pal().note }));
    }
    match servers.list() {
        // Read within a few milliseconds: nothing worth saying so.
        None => {}
        Some(Err(why)) => {
            prose_in(panel, why, c32(pal().problem));
            return asked;
        }
        Some(Ok(list)) => {
            for server in list {
                panel.horizontal(|row| {
                    let mut on = server.on;
                    let hint = if on { "On: agents get it in a new conversation" } else { "Off: agents don't get it" };
                    if row.checkbox(&mut on, "").on_hover_text(hint).changed() {
                        asked = Some(Ask::Switch(server.name.clone(), on));
                    }
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        let (words, colour) = standing(servers, server);
                        row.add(egui::Label::new(egui::RichText::new(words).color(colour)).selectable(false));
                        row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                            let name = egui::Button::selectable(false, server.name.as_str()).truncate();
                            if row.add(name).on_hover_text(format!("{}. Click for its command, environment and tools.", server.name)).clicked() {
                                asked = Some(Ask::Open(Some(server.name.clone())));
                            }
                        });
                    });
                });
            }
        }
    }
    if panel.button("Add a server\u{2026}").on_hover_text("A program on this PC that speaks MCP, such as one that reads CAD layouts. It stays off until you switch it on.").clicked() {
        asked = Some(Ask::Open(None));
    }
    asked
}

/// Draws the window of each server open, and the question before one is removed.
pub fn windows(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) {
    let with_bar = canvas_with_bar(ui);
    let raise = ui.servers.take_raise();
    let ids: Vec<u64> = ui.servers.windows().iter().map(|window| window.id).collect();
    let mut asked = None;
    for (index, id) in ids.into_iter().enumerate() {
        let egui_id = window_id(id);
        let step = 28.0 * (index % 8) as f32;
        // Under the Paths bar, which stays in sight.
        let at = egui::pos2(canvas.left() + 10.0 + step, canvas.top() + 56.0 + step);
        let window = egui::Window::new("MCP server").title_bar(false).id(egui_id).default_pos(at).default_width(460.0).resizable([true, false]);
        let shown = above_the_bar(ctx, window, egui_id, with_bar).vscroll(false).show(ctx, |area| {
            // As tall as what is in it, which grows once a server is tried, down to the canvas's
            // foot and then scrolling.
            let room = (canvas.bottom() - area.cursor().top() - 24.0).max(LEAST_HEIGHT);
            contents(area, &mut ui.servers, id, room)
        });
        if let Some(shown) = shown {
            if raise == Some(id) {
                ctx.move_to_top(shown.response.layer_id);
            }
            asked = shown.inner.flatten().or(asked);
        }
    }
    if let Some(asked) = asked {
        does(ctx, &mut ui.servers, asked);
    }
    if let Some(server) = ui.servers.removing.clone()
        && let Some(remove) = confirm_removing(ctx, &server)
    {
        ui.servers.removing = None;
        if remove {
            ui.servers.remove(&server);
        }
    }
}

/// The egui id of a server's window.
pub fn window_id(id: u64) -> egui::Id {
    egui::Id::new(("mcp server window", id))
}

fn confirm_removing(ctx: &egui::Context, server: &str) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm removing a server")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Remove the MCP server {server}?"));
        modal.label("Agents in new conversations don't get it any more, in any models folder. The values of its environment go with it and can't be brought back.");
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &["Remove", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// A server's window: its title row, and under it, scrolling, whether agents get it, how it is
/// started and its tools. It takes at most `room` in height.
pub fn contents(area: &mut egui::Ui, servers: &mut McpServers, id: u64, room: f32) -> Option<Ask> {
    let title = servers.windows().iter().find(|window| window.id == id)?.title();
    let mut asked = None;
    area.horizontal(|row| {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            if row.small_button("\u{d7}").on_hover_text("Close this window. What is typed and not saved is lost.").clicked() {
                asked = Some(Ask::Close(id));
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(title).strong().size(theme::TEXT_SIZE + 2.0)).truncate().selectable(false));
            });
        });
    });
    area.separator();
    let room = room - area.min_rect().height();
    egui::ScrollArea::vertical().id_salt(("mcp server", id)).max_height(room).min_scrolled_height(room).show(area, |inside| {
        inside.set_max_width(inside.available_width() - SCROLL_BAR);
        // Its name before what is typed in the window, which may be another.
        let server = servers.windows().iter().find(|window| window.id == id).and_then(|window| window.server.clone());
        if let Some(server) = &server {
            asked = given_to_agents(inside, servers, server).or(asked.take());
        }
        let trying = server.as_ref().and_then(|server| servers.trying(&server.name));
        if let Some(window) = servers.window_mut(id) {
            asked = started_by(inside, window, trying.is_some()).or(asked.take());
        }
        if let Some(server) = &server {
            if let Some(since) = trying {
                inside.horizontal_wrapped(|row| {
                    spinner(row);
                    let stopping = servers.stopping(&server.name);
                    if row.add_enabled(!stopping, egui::Button::new(if stopping { "Stopping" } else { "Stop" })).on_hover_text("Ends the program and stops waiting for it").clicked() {
                        asked = Some(Ask::StopTrying(server.name.clone()));
                    }
                    row.label(format!("Starting {}, {} s.", server.name, since.as_secs()));
                    row.weak("The first time can take minutes, while it is downloaded.");
                });
            } else if let Some(said) = servers.said(&server.name) {
                // As it is said, its lines and signs kept.
                inside.add(egui::Label::new(egui::RichText::new(said.why()).color(c32(pal().problem))).wrap());
            }
            asked = tools(inside, server).or(asked.take());
        }
    });
    asked
}

/// Whether agents get the server, and from when.
fn given_to_agents(ui: &mut egui::Ui, servers: &McpServers, server: &Server) -> Option<Ask> {
    let mut on = server.on;
    let mut asked = None;
    if ui.checkbox(&mut on, "Agents in the chat get it").changed() {
        asked = Some(Ask::Switch(server.name.clone(), on));
    }
    prose_in(ui, "A change here reaches a new conversation. One already open keeps the tools it started with.", c32(pal().muted));
    if let Some(how) = servers.reach().and_then(|reach| reach.how_to_name(&server.name)) {
        prose_in(ui, &how, c32(pal().note));
    }
    ui.add_space(8.0);
    asked
}

/// A server's name, command and environment, with what saves, tries and removes it.
fn started_by(ui: &mut egui::Ui, window: &mut ServerWindow, trying: bool) -> Option<Ask> {
    let id = window.id;
    let width = f32::INFINITY;
    ui.label("Name");
    let name = egui::TextEdit::singleline(&mut window.name).id_salt(("server name", id)).hint_text("layout-reader").desired_width(width);
    let name = ui.add(name).on_hover_text("Agents see its tools under this name: letters, digits, - and _.");
    focus_if_wanted(ui, &name, &name_field(id));
    ui.add_space(4.0);
    ui.label("Command");
    // One line, wrapped so that all of a long one is in sight: Enter starts no other.
    let line = egui::TextEdit::multiline(&mut window.line).id_salt(("server command", id)).font(egui::TextStyle::Monospace).hint_text("npx -y some-server").desired_rows(1).return_key(None);
    ui.add(line.desired_width(width));
    prose_in(ui, "As you would type it in a terminal, with double quotes around a part that has spaces. A password or key goes under Environment, since a command is shown.", c32(pal().muted));
    ui.add_space(4.0);
    ui.label("Environment");
    let (mut removed, count) = (None, window.env.len());
    for (at, variable) in window.env.iter_mut().enumerate() {
        ui.push_id(("server variable", id, at), |ui| {
            let height = ui.spacing().interact_size.y;
            let fields = ui.available_width() - 2.0 * ui.spacing().item_spacing.x - TAKE_AWAY;
            let (first, second) = (egui::vec2(fields * 0.42, height), egui::vec2(fields * 0.58, height));
            ui.horizontal(|row| {
                if variable.saved {
                    row.allocate_ui_with_layout(first, egui::Layout::left_to_right(egui::Align::Center), |name| {
                        name.set_min_width(first.x);
                        name.add(egui::Label::new(egui::RichText::new(&variable.name).monospace()).truncate());
                    });
                } else {
                    let name = row.add_sized(first, egui::TextEdit::singleline(&mut variable.name).font(egui::TextStyle::Monospace).hint_text("NAME").vertical_align(egui::Align::Center));
                    if at + 1 == count {
                        focus_if_wanted(row, &name, &variable_field(id));
                    }
                }
                let hint = if variable.saved { "saved: type to replace it" } else { "its value" };
                row.add_sized(second, egui::TextEdit::singleline(&mut variable.value).hint_text(hint).vertical_align(egui::Align::Center))
                    .on_hover_text("Shown only until you save it. It is kept in crabsim's own folder on this PC, never with a model, a run or the chat's recording.");
                if row.small_button("\u{d7}").on_hover_text("Takes the variable away, its value with it, once you save").clicked() {
                    removed = Some(at);
                }
            });
        });
    }
    if let Some(at) = removed {
        window.env.remove(at);
    }
    if ui.button("Add a variable").on_hover_text("Such as a key the server needs.").clicked() {
        window.env.push(Variable { name: String::new(), value: String::new(), saved: false });
        want_focus(ui.ctx(), &variable_field(id));
    }
    ui.add_space(6.0);
    let mut asked = None;
    let (new, changed) = (window.server.is_none(), window.changed());
    let can_save = window.can_save() && !trying;
    ui.horizontal_wrapped(|row| {
        let wait = if trying { "Stop trying it first" } else if changed { "It needs a name and a command" } else { "Nothing is changed" };
        let (save, and_try) = if new { ("Add", "Add and try") } else { ("Save", if changed { "Save and try" } else { "Try it" }) };
        if row.add_enabled(can_save, egui::Button::new(save)).on_hover_text("Keeps it in crabsim's own folder on this PC.").on_disabled_hover_text(wait).clicked() {
            asked = Some(Ask::Save(id, false));
        }
        let can_try = if new || changed { can_save } else { !trying && !window.saving };
        let tries = "Starts the program on this PC, asks which tools it has and ends it.";
        if row.add_enabled(can_try, egui::Button::new(and_try)).on_hover_text(tries).on_disabled_hover_text(wait).clicked() {
            asked = Some(match &window.server {
                Some(server) if !changed => Ask::Try(server.name.clone()),
                _ => Ask::Save(id, true),
            });
        }
        if let Some(server) = &window.server {
            row.separator();
            if row.add_enabled(!trying, egui::Button::new("Remove\u{2026}")).on_hover_text("Takes the server off the list, asking first.").on_disabled_hover_text("Stop trying it first").clicked() {
                asked = Some(Ask::Remove(server.name.clone()));
            }
        }
    });
    if let Some(why) = &window.refused {
        prose_in(ui, why, c32(pal().problem));
    }
    asked
}

/// The tools of a server, with which agents get. A server can have hundreds, so only the rows in
/// view are drawn.
fn tools(ui: &mut egui::Ui, server: &Server) -> Option<Ask> {
    let mut asked = None;
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal_wrapped(|row| {
        row.label(egui::RichText::new("Tools agents get").strong());
        if server.found.is_some() {
            row.weak(server.tools_words());
        }
    });
    let Some(found) = &server.found else {
        let given = server.tools.as_ref().map(|tools| format!(" Until then agents get only {}.", tools.join(", "))).unwrap_or_default();
        prose_in(ui, &format!("Try it to see its tools and choose which ones agents get.{given}"), c32(pal().muted));
        return None;
    };
    if found.is_empty() {
        prose_in(ui, "It started, and said that it has no tools.", c32(pal().note));
    }
    let mut all = server.tools.is_none();
    let words = "All of them, also those a later version brings";
    if ui.add_enabled(!all || !found.is_empty(), egui::Checkbox::new(&mut all, words)).changed() {
        asked = Some(Ask::GiveAll(server.name.clone(), all));
    }
    ui.add_space(2.0);
    let gone = server.gone();
    let height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical().id_salt("its tools").max_height(TOOLS_HEIGHT).auto_shrink([false, true]).show_rows(ui, height, found.len() + gone.len(), |list, rows| {
        for at in rows {
            let (name, about, hover) = match found.get(at) {
                Some(tool) => (tool.name.as_str(), tool.about.as_str(), tool.description.as_str()),
                None => (gone[at - found.len()], "it has no such tool any more", ""),
            };
            let size = egui::vec2(list.available_width(), height);
            list.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.set_min_height(height);
                let mut given = server.gives(name);
                if row.checkbox(&mut given, name).changed() {
                    asked = Some(Ask::GiveTool(server.name.clone(), name.to_string(), given));
                }
                let about = row.add(egui::Label::new(egui::RichText::new(about).weak()).truncate().selectable(false));
                if !hover.is_empty() {
                    about.on_hover_text(hover);
                }
            });
        }
    });
    if !gone.is_empty() {
        let words = format!("{} tool{} you chose {} gone since it was last tried.", gone.len(), plural(gone.len()), if gone.len() == 1 { "is" } else { "are" });
        prose_in(ui, &words, c32(pal().note));
    }
    asked
}
