//! crabsim's UI: a Bevy application with egui panels (ADR 0006). It runs a model in a live session
//! and draws it in 2D, as flat meshes under an orthographic 3D camera, the way a 3D view will draw
//! it too. What to draw comes from `crabsim_ui::view`, and what the window works on from
//! `crabsim_ui::workspace`, both tested without a window. UI stage 1 is described in
//! docs/agents/handoff.md, "UI design", and stage 2 in spec issue 63.
//!
//! cargo run -p crabsim-ui --profile ui -- --models <folder>
//!
//! The window lists the folder's model files and runs the one clicked. The repository's `models`
//! folder holds the demo model, `demo.json`. Without `--models` it opens `crabsim-models` in the
//! user's Documents, made on the first start with the demo in it.
//!
//! Drag with any mouse button to pan, and use the wheel to zoom. Before Init or after Reset, a
//! left drag on an object moves it, saved to the model file when let go.

mod drawing_scene;
mod expectation_rows;
mod expected_section;
mod finding_window;
mod hall_scene;
mod hall_section;
mod layout_windows;
mod must_do;
mod pick_field;
mod scenario_grid;
mod server_windows;
mod csv_dialog;
mod table_window;

use must_do::{status_in_dock, StatusAsk};
use bevy::{
    camera::RenderTarget,
    ecs::schedule::ScheduleLabel,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit},
    log::LogPlugin,
    prelude::*,
    window::{ExitCondition, ExitSystems, Monitor, MonitorSelection, OnMonitor, PrimaryWindow, RequestRedraw, WindowCloseRequested, WindowPosition, WindowRef, WindowResolution},
    winit::{EventLoopProxyWrapper, UpdateMode, WinitSettings, WinitUserEvent},
};
use bevy_egui::{EguiContext, EguiContexts, EguiFullOutput, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass, EguiSchedule, egui, input::egui_wants_any_pointer_input};
use clap::Parser;
use crabsim::figures::Figure;
use crabsim::{LiveSession, SessionStatus, Side, SimTime, TimeMode, WallClock};
use crabsim_top_view::look;
use crabsim_ui::camera::Camera as ViewCamera;
use crabsim_ui::logo;
use crabsim_ui::theme::{self, Theme};
use crabsim_ui::pace::{Alarm, FRAME_INTERVAL, Frames, Repaint, SPINNER_FRAME};
use crabsim_ui::view::{
    Change, Control, DEFAULT_SPEED, Deletion, Details, EndTimeProblem, GoingOn, Inspection, Intervention, Interval, JumpProblem, Labels, MarkedOn, MAX_SPEED,
    MIN_PERIODS, MIN_SPEED, Mark, PERIOD_FAILURE_FACTOR, Point, Shade, StepBack, ViewState, format_time, format_time_exact, label_size, parse_time, rgb,
    wall_time_roughly,
};
use crabsim_ui::keys::{Command, Direction, Key, Keys, Opens, PromptKind};
use crabsim_catalogue::macros::{Author, Macro};
use crabsim_ui::paths::{Paths, Strategy, Weigh};
use crabsim_ui::dock::{BottomDock, DockTab};
use crabsim_ui::palette::{Action as PaletteAction, Enter as PaletteEnter, Opening, Palette};
use crabsim_ui::rail::{LeftPanel, Place, RAIL_WIDTH};
use crabsim_ui::runs::{RunRow, Runs, Shown, Table};
use crabsim_ui::badges::{Badge, Standing, VerdictBadges};
use crabsim_ui::code_writes::CodeWrites;
use crabsim_ui::stored::StoredRun;
use crabsim_ui::at_object::{About, What};
use crabsim_ui::attributes::{BetweenKind, Form, GivenBy, RepairKind};
use crabsim_ui::table_lookup::LookupForm;
use crabsim_ui::entry_rows::{EntryRows, Of};
use crabsim_ui::pick::{shown_as, Entries, Entry as Offered};
use crabsim_ui::rule_rows::{Gives, RuleRow, RuleRows, DEFAULT};
use crabsim_ui::value_types::{Drawn, Part};
use pick_field::{name_and_type, part_field, pick_field, type_tag, PickField};
use crabsim_ui::figures;
use crabsim_ui::groups::{Folds, Group};
use crabsim_ui::editing::{ActRefusal, Claim, EditAction, Editors};
use crabsim_ui::help;
use crabsim_ui::inspector::{AttributeChange, Inspector, Inspectors, ReadValues, Refused, Section, Unapplied};
use crabsim_ui::own_values::{self, OwnNow};
use crabsim_ui::history::{Entry, History, HistoryRow, Jump};
use crabsim_ui::status::{line_parts, Question, RequestLine, Status, StatusAction, StatusTab};
use crabsim_chat::{AgentCommand, Entry as ChatEntry, Phase, Waker};
use crabsim_ui::chat::{ChatPanel, Escape, Placement, Remembered, Screen, WindowPlace};
use crabsim_ui::window_bar::{BarWindow, Open as BarOpen, WindowBar};
use crabsim_model::{folder_of, own_name, MeetingChoice, NoKind};
use crabsim_ui::libraries::{self, Editing, RowKind, Whose};
use crabsim_ui::several::Several;
use crabsim_ui::shared_libraries::{clashes_answered, meetings_answered, AcceptedWith, Choice, Clash, ImportOutcome, Installed, Meeting, ModulePublishing, Offer, RequestChoices};
use crabsim_ui::code_window::{BuildRefused, Built, CodeKey, CodeWindow, CodeWindows, Listed};
use crabsim_ui::flaws::{placeholder_label, why_placeholder, Issue};
use crabsim_ui::workspace::{AttributeView, ClassEntry, ConnectionView, End, Came, ModelChange, DraftRefusal, Refusal, Stepped, ValueFrom, Workspace};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "crabsim-ui",
    about = "crabsim's window: runs model files live and draws them in 2D",
    after_help = "Example: crabsim-ui --models models"
)]
struct Opts {
    /// The models folder whose model files to list and run, such as the repository's `models`.
    /// It must not hold source code. Left out, `crabsim-models` in your Documents, made with the
    /// demo model in it the first time.
    #[arg(long)]
    models: Option<PathBuf>,
    /// The agent the chat hosts over the Agent Client Protocol, as a command started in the models
    /// folder, such as `npx -y @agentclientprotocol/claude-agent-acp@0.113.0`, which needs Node.js
    /// and the agent's own login, instead of the one you chose in the chat. Left out, the chat
    /// starts the agent you chose from the ACP registry, and offers the registry's agents until
    /// you have. Nothing starts until the chat is opened (t9).
    #[arg(long)]
    agent: Option<String>,
    /// The folder crabsim installs agents into and keeps the one you chose in, when not crabsim's
    /// own folder for you (`crabsim` in your local application data), such as to try the picker.
    #[arg(long, hide = true)]
    agents: Option<PathBuf>,
    /// Where the chat reads the agents it offers from, when not the ACP registry, such as a
    /// `file://` address of a registry of one's own, to try the picker.
    #[arg(long, hide = true)]
    registry: Option<String>,
    /// The `crabsim-mcp` the chat's agent starts on the models folder, when not the one built
    /// beside the window (`cargo build --release -p crabsim-mcp`).
    #[arg(long)]
    mcp: Option<PathBuf>,
    /// Records the chat's session, every line both ways, to this file, which crabsim-chat's fake
    /// agent replays in tests.
    #[arg(long)]
    chat_log: Option<PathBuf>,
}

/// The models folder used when none is given.
const DEFAULT_MODELS_FOLDER: &str = "crabsim-models";

/// The canvas's ground, the same in both themes, so a state keeps its colour (`theme::CANVAS`).
const BACKGROUND: Color = Color::srgb_u8(theme::CANVAS[0], theme::CANVAS[1], theme::CANVAS[2]);
const CONNECTION: Color = seen_through(look::CONNECTION);

const fn seen_through([r, g, b, solid]: look::Colour) -> Color {
    Color::srgba(r, g, b, solid)
}

fn shade_colour(shade: Shade) -> Color {
    let [r, g, b] = rgb(shade);
    Color::srgb(r, g, b)
}

fn shade_colour32(shade: Shade) -> egui::Color32 {
    let [r, g, b] = rgb(shade).map(|channel| (channel * 255.0).round() as u8);
    egui::Color32::from_rgb(r, g, b)
}

/// The theme in use, for drawing code that has no `Ui` at hand: set by `style_context`, which
/// every egui context runs first in each pass.
static THEME_IN_USE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The theme's colours (ADR 0037, spec issue 297, PR 1): every colour of the panels comes from
/// here, never written by hand.
fn pal() -> &'static theme::Palette {
    theme_in_use().palette()
}

/// The theme the window is drawn in now.
fn theme_in_use() -> Theme {
    if THEME_IN_USE.load(std::sync::atomic::Ordering::Relaxed) { Theme::Light } else { Theme::Dark }
}

/// Where crabsim's wordmark is drawn.
#[derive(Debug, Clone, Copy)]
enum Logo {
    /// In the top bar, for the theme's panel.
    Bar,
    /// On an empty canvas, which is dark in both themes, larger.
    Canvas,
}

/// crabsim's wordmark as a texture of `ctx`, for `theme` where it goes in the top bar, with its
/// width over its height. Decoded once per context and kept in its memory.
fn logo_texture(ctx: &egui::Context, theme: Theme, at: Logo) -> (egui::TextureHandle, f32) {
    let (name, png) = match at {
        Logo::Bar => (if theme == Theme::Light { "logo-bar-light" } else { "logo-bar-dark" }, logo::bar_wordmark(theme)),
        Logo::Canvas => ("logo-canvas", logo::CANVAS_WORDMARK),
    };
    let id = egui::Id::new(name);
    if let Some(kept) = ctx.data(|data| data.get_temp::<(egui::TextureHandle, f32)>(id)) {
        return kept;
    }
    let pixels = logo::decode(png).expect("the logo built into crabsim decodes");
    let image = egui::ColorImage::from_rgba_unmultiplied([pixels.width as usize, pixels.height as usize], &pixels.rgba);
    let kept = (ctx.load_texture(name, image, egui::TextureOptions::LINEAR), pixels.aspect());
    ctx.data_mut(|data| data.insert_temp(id, kept.clone()));
    kept
}

/// Gives each window crabsim's icon, in its title bar and the taskbar, once winit has made it:
/// Bevy has no setting for it. Runs on the main thread, where winit's windows are.
fn give_windows_the_icon(_main_thread: bevy::ecs::system::NonSendMarker, windows: Query<Entity, With<Window>>, mut given: Local<std::collections::HashSet<Entity>>) {
    for entity in &windows {
        if given.contains(&entity) {
            continue;
        }
        bevy::winit::WINIT_WINDOWS.with_borrow(|winit_windows| {
            let Some(window) = winit_windows.get_window(entity) else { return };
            let icon = logo::decode(logo::ICON).and_then(|pixels| winit::window::Icon::from_rgba(pixels.rgba, pixels.width, pixels.height).map_err(|error| error.to_string()));
            match icon {
                Ok(icon) => {
                    #[cfg(windows)]
                    {
                        use winit::platform::windows::WindowExtWindows;
                        window.set_taskbar_icon(Some(icon.clone()));
                    }
                    window.set_window_icon(Some(icon));
                }
                Err(error) => warn!("crabsim's icon: {error}"),
            }
            given.insert(entity);
        });
    }
}

/// A theme's colour as egui takes it.
fn c32(colour: theme::Rgb) -> egui::Color32 {
    egui::Color32::from_rgb(colour[0], colour[1], colour[2])
}

/// Gives an egui context crabsim's fonts once, and its look whenever the theme changes, keeping
/// which it has in the context's own memory, so each window's context is styled once.
fn style_context(ctx: &egui::Context, theme: Theme) {
    THEME_IN_USE.store(theme == Theme::Light, std::sync::atomic::Ordering::Relaxed);
    let id = egui::Id::new("crabsim theme");
    if ctx.data(|data| data.get_temp::<bool>(id)) == Some(theme == Theme::Light) {
        return;
    }
    if ctx.data(|data| data.get_temp::<bool>(id)).is_none() {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("Inter".into(), Arc::new(egui::FontData::from_static(include_bytes!("../fonts/Inter-Regular.ttf"))));
        fonts.font_data.insert("JetBrains Mono".into(), Arc::new(egui::FontData::from_static(include_bytes!("../fonts/JetBrainsMono-Regular.ttf"))));
        // First, with egui's own after them for what they lack, such as emoji.
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "Inter".into());
        fonts.families.entry(egui::FontFamily::Monospace).or_default().insert(0, "JetBrains Mono".into());
        // Hack, egui's monospace, has the small triangles (\u{25be} \u{25b8} \u{25c2}) the menus and folds
        // show, which neither Inter nor egui's other fonts have.
        fonts.families.entry(egui::FontFamily::Proportional).or_default().push("Hack".into());
        ctx.set_fonts(fonts);
    }
    ctx.data_mut(|data| data.insert_temp(id, theme == Theme::Light));
    let preference = if theme == Theme::Light { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(preference);
    ctx.set_visuals_of(preference, visuals(theme));
    ctx.style_mut_of(preference, |style| {
        use egui::{FontFamily, FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Small, FontId::new(theme::TEXT_SIZE, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(theme::TEXT_SIZE, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(theme::TEXT_SIZE, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(theme::HEADING_SIZE, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(theme::TEXT_SIZE, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.interact_size.y = 26.0;
    });
}

/// egui's look from a theme's palette.
fn visuals(theme: Theme) -> egui::Visuals {
    let palette = theme.palette();
    let mut visuals = if theme == Theme::Light { egui::Visuals::light() } else { egui::Visuals::dark() };
    let line = egui::Stroke::new(1.0, c32(palette.line));
    let outline = egui::Stroke::new(1.0, c32(palette.outline));
    let text = egui::Stroke::new(1.0, c32(palette.text));
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(c32(palette.muted));
    visuals.hyperlink_color = c32(palette.accent);
    visuals.panel_fill = c32(palette.panel);
    visuals.window_fill = c32(palette.raised);
    visuals.window_stroke = outline;
    visuals.faint_bg_color = c32(palette.raised);
    visuals.extreme_bg_color = c32(palette.window);
    visuals.text_edit_bg_color = Some(c32(palette.window));
    visuals.code_bg_color = c32(palette.raised);
    visuals.warn_fg_color = c32(palette.note);
    visuals.error_fg_color = c32(palette.problem);
    visuals.selection.bg_fill = c32(palette.selection);
    visuals.selection.stroke = egui::Stroke::new(1.0, c32(palette.selection_text));
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = c32(palette.panel);
    widgets.noninteractive.weak_bg_fill = c32(palette.panel);
    widgets.noninteractive.bg_stroke = line;
    widgets.noninteractive.fg_stroke = text;
    for (state, fill) in [(&mut widgets.inactive, palette.raised), (&mut widgets.hovered, palette.hover), (&mut widgets.active, palette.selection), (&mut widgets.open, palette.hover)] {
        state.bg_fill = c32(fill);
        state.weak_bg_fill = c32(fill);
        state.fg_stroke = text;
    }
    widgets.inactive.bg_stroke = outline;
    widgets.hovered.bg_stroke = egui::Stroke::new(1.0, c32(palette.accent));
    widgets.active.bg_stroke = egui::Stroke::new(1.0, c32(palette.accent));
    widgets.open.bg_stroke = outline;
    visuals
}

const SHADES: [Shade; 12] = [
    Shade::Unknown,
    Shade::Idle,
    Shade::Busy,
    Shade::Loading,
    Shade::Unloading,
    Shade::Table,
    Shade::Holding,
    Shade::Blocked,
    Shade::Receiving,
    Shade::Paused,
    Shade::Failed,
    Shade::Stopped,
];

fn main() {
    let opts = Opts::parse();
    let agent = match opts.agent.as_deref().map(AgentCommand::parse) {
        Some(Ok(command)) => Some(command),
        Some(Err(why)) => {
            eprintln!("The agent's command can't be read: {why}");
            std::process::exit(2);
        }
        None => None,
    };
    let mut workspace = match opts.models {
        Some(models) => Workspace::open(&models),
        None => match dirs::document_dir() {
            Some(documents) => Workspace::open_or_create(&documents.join(DEFAULT_MODELS_FOLDER)),
            None => {
                eprintln!("Your Documents folder can't be found, so give a models folder with --models.");
                std::process::exit(2);
            }
        },
    };
    if let Some(agent) = agent {
        workspace.set_agent(agent, None);
    }
    workspace.set_chat_log(opts.chat_log);
    // The agents the user installs and the one they chose are theirs, not a models folder's
    // (spec issue 174, PR 3). Without a folder for them, the chat starts Claude through npx.
    let home = opts.agents.or_else(|| dirs::data_local_dir().map(|data| data.join("crabsim")));
    if let Some(home) = &home {
        workspace.set_agents(crabsim_chat::install::Home::new(home), Arc::new(crabsim_ui::fetch::Https::default()));
    }
    // Whether the chat was out in a window of its own, and where that window was, kept beside the
    // agents (spec issue 174, PR 4).
    let remembered_file = home.map(|home| home.join(crabsim_ui::chat::REMEMBERED_FILE));
    // The theme the user chose, dark until they choose (ADR 0037).
    let theme = remembered_file.as_deref().map(Theme::read).unwrap_or_default();
    // The rail's open place and its panel's width (spec issue 297, PR 3).
    let left = remembered_file.as_deref().map(LeftPanel::read).unwrap_or_default();
    let chat = ChatPanel::with_remembered(remembered_file.as_deref().map(Remembered::read).unwrap_or_default());
    // Where the Status window was, kept beside the chat's (spec issue 172, PR 4).
    // The bottom dock's open tab, fold and height (spec issue 297, PR 4).
    let bottom = remembered_file.as_deref().map(BottomDock::read).unwrap_or_default();
    let verdicts = remembered_file.as_deref().map(VerdictBadges::read).unwrap_or_default();
    let expected = Expected { chosen: remembered_file.as_deref().map(crabsim_ui::at_object::Chosen::read).unwrap_or_default(), ..Expected::default() };
    // And the Performance window's (spec issue 156, PR 4b).
    let performance_place = remembered_file.as_deref().and_then(|file| crabsim_ui::chat::read_place(file, PERFORMANCE_REMEMBERED));
    if let Some(registry) = opts.registry {
        workspace.chat_agent_mut().set_registry_url(registry);
    }
    if let Some(mcp) = opts.mcp {
        workspace.set_mcp(mcp);
    }
    let mut view = ViewState::new(workspace.description());
    view.set_shapes(workspace.shapes());
    view.set_exit_lists(workspace.exit_lists());
    view.set_end_fits(workspace.end_fits());
    let session = workspace.session(WallClock::new());
    session.set_speed(DEFAULT_SPEED).expect("a positive speed");
    let seed_text = workspace.seed().to_string();
    let period_text = format_time(workspace.measuring_period());

    App::new()
        .insert_resource(ClearColor(BACKGROUND))
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "crabsim".into(),
                        // Narrower than this, the top bar's rows no longer fit.
                        resize_constraints: bevy::window::WindowResizeConstraints {
                            min_width: 1000.0,
                            min_height: 500.0,
                            ..default()
                        },
                        ..default()
                    }),
                    // `close_windows` closes them, the main one once every change is saved.
                    close_when_requested: false,
                    // crabsim ends with its main window, the chat's own window with it.
                    exit_condition: ExitCondition::OnPrimaryClosed,
                    ..default()
                })
                // The engine logs every event at info level, which Bevy's logger would print, the
                // graphics driver's Vulkan loader warns about duplicate layers on every start, and
                // Bevy warns of the events winit still sends a window it has closed, as the chat's
                // own window, every time it closes.
                .set(LogPlugin { filter: "warn,crabsim=warn,wgpu_hal=error,bevy_winit::state=error,egui_extras::loaders=error".into(), ..default() }),
        )
        .add_plugins(EguiPlugin::default())
        .insert_resource(WinitSettings::desktop_app())
        .insert_resource(Ui {
            view,
            camera: None,
            camera_moved: false,
            canvas: None,
            jump_text: String::new(),
            press: None,
            pending: None,
            long_trip: None,
            workspace,
            seed_text,
            period_text,
            end_text: String::new(),
            replacing: None,
            rebuild_scene: false,
            windows: Inspectors::default(),
            last_click: None,
            left,
            left_unsaved: false,
            paths_open: false,
            bottom,
            bottom_unsaved: false,
            editors: None,
            editors_stamp: None,
            editors_read: Duration::ZERO,
            editors_note: None,
            confirm_take: None,
            moving: None,
            confirm_move: None,
            unsaved_moves: Vec::new(),
            unsaved_adds: Vec::new(),
            unsaved_counted: 0,
            reads_counted: 0,
            windows_read: 0,
            save_refused: false,
            released: std::collections::VecDeque::new(),
            opens_next: None,
            run_waits: None,
            closing: false,
            to_group: false,
            keep_changes: false,
            confirm_reset: None,
            results_sort: SortBy::Model,
            log_saved: None,
            performance_open: false,
            performance_place,
            breakpoints: Vec::new(),
            row_breaks: Vec::new(),
            performance_asked: false,
            log_while_racing: false,
            confirm_building: None,
            new_model: None,
            duplicating: None,
            class_selected: None,
            dragging: None,
            tree: LibraryTree::default(),
            library_dialog: None,
            csv: csv_dialog::CsvAsk::default(),
            select_name: None,
            open_name: None,
            connecting: None,
            pointer_floor: None,
            boxing: None,
            description_text: (None, String::new()),
            asking: None,
            confirm_removal: None,
            class_window: None,
            several: Several::default(),
            build_error: None,
            validation: None,
            validate_again: false,
            servers: crabsim_ui::mcp_servers::McpServers::default(),
            tables: table_window::TableViews::default(),
            code_writes: CodeWrites::default(),
            layouts: crabsim_ui::layouts::Layouts::default(),
            out_of_place: crabsim_ui::hall::OutOfPlace::default(),
            layouts_drawn: 0,
            alone_shown: None,
            model_camera: None,
            placing_from: None,
            window_bar: WindowBar::default(),
            code: Code { editor: remembered_file.as_deref().and_then(crabsim_ui::code_window::read_editor), ..Code::default() },
            paths: Paths::default(),
            model_generation: 0,
            overlay: None,
            right_press: None,
            canvas_menu: None,
            over_egui: false,
            keys: Keys::default(),
            key_note: None,
            labels: Labels::default(),
            search: (Vec::new(), 0),
            steps_pending: (0, 0),
            keys_help: false,
            palette: Palette::default(),
            palette_chosen: None,
            dock_explained: false,
            field_had_keyboard: false,
            cursor: None,
            confirm_line: None,
            macros: Vec::new(),
            macros_stamp: None,
            recording: None,
            seen_macros: std::collections::HashSet::new(),
            confirm_macro: None,
            pending_lines: std::collections::VecDeque::new(),
            history: None,
            history_open: Vec::new(),
            runs: Runs::default(),
            verdicts,
            runs_read: None,
            status: None,
            status_tab: StatusTab::new(),
            confirm_undo: None,
            select_names: None,
            grouping: false,
            chat,
            markdown: egui_commonmark::CommonMarkCache::default(),
            waker: None,
            clock: std::time::Instant::now(),
            main_wanted: false,
            theme,
            expected,
            remembered_file,
        })
        .insert_resource(Session(Mutex::new(session)))
        .init_resource::<drawing_scene::DrawingScene>()
        .init_resource::<hall_scene::HallScene>()
        .insert_resource(WatchedFile(Arc::new(Mutex::new(Vec::new()))))
        .init_resource::<ChatWindow>()
        .init_resource::<PerformanceWindowOwn>()
        .init_resource::<EguiRepaint>()
        .add_systems(Startup, (setup, watch_the_open_file, set_the_repaint_alarm))
        .add_systems(First, cap_frames.before(bevy::time::TimeSystems))
        .add_systems(PostUpdate, (read_egui_repaints.after(EguiPostUpdateSet::EndPass).before(EguiPostUpdateSet::ProcessOutput), honour_egui_repaints.after(EguiPostUpdateSet::ProcessOutput)))
        .add_systems(
            Update,
            (
                pick_up_changes,
                rebuild_scene,
                drawing_scene::draw_drawings,
                drain_session,
                request_details,
                apply_shades,
                canvas_input.run_if(not(egui_wants_any_pointer_input)),
                leave_the_press.run_if(egui_wants_any_pointer_input),
                place_camera,
                hall_scene::draw_hall,
                judge_the_hall,
                draw_connections,
                place_mus,
            )
                .chain(),
        )
        .add_systems(Update, (chat_window, drop_a_drawing))
        // After what reads that a window is closing, in the same frame.
        .add_systems(Last, close_windows.before(ExitSystems))
        .add_systems(Update, give_windows_the_icon)
        .add_systems(Update, performance_window)
        .add_systems(EguiPrimaryContextPass, panels)
        .add_systems(ChatWindowPass, chat_window_pass)
        .add_systems(PerformanceWindowPass, performance_window_pass)
        .add_systems(Last, (pace_frames, remember_the_chat.after(ExitSystems), remember_the_performance_window.after(ExitSystems)))
        .run();
    // The window is gone, and its chat with it: an agent that doesn't end by itself is ended
    // before crabsim's threads end.
    crabsim_chat::wait_for_ended_agents();
}

/// The schedule the chat's own window's egui context runs in, as bevy_egui's `two_windows` example
/// runs a second window's (spec issue 174, PR 4).
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ChatWindowPass;

/// The chat's own window and the camera its egui context is on, while it is open.
#[derive(Resource, Default)]
struct ChatWindow(Option<(Entity, Entity)>);

/// The chat's own window's size the first time it pops out, in logical points.
const CHAT_WINDOW_SIZE: (f32, f32) = (480.0, 800.0);

/// The least height the chat's own window may be made, enough for its header and field.
const CHAT_WINDOW_LOWEST: f32 = 320.0;

/// Opens and closes the chat's own window as the chat pops out, hides and docks, docks it back when
/// the user closes that window, keeps where it is, and brings it or the main window to the front.
/// The window has a 2D camera, which draws none of the model's 3D meshes, carrying the egui context
/// `chat_window_pass` draws the chat in.
fn chat_window(
    mut commands: Commands,
    mut ui: ResMut<Ui>,
    mut own: ResMut<ChatWindow>,
    mut closing: MessageReader<WindowCloseRequested>,
    mut windows: Query<(Entity, &mut Window, Option<&OnMonitor>, Has<PrimaryWindow>)>,
    monitors: Query<(Entity, &Monitor)>,
) {
    let ui = &mut *ui;
    // Closing its window docks the chat back, the conversation going on. Bevy closes the window
    // itself; its camera goes with it.
    for request in closing.read() {
        if let Some((_, camera)) = own.0.filter(|(window, _)| *window == request.window) {
            commands.entity(camera).despawn();
            own.0 = None;
            if ui.chat.window_open() {
                ui.chat.dock();
                ui.chat.want_keyboard();
            }
        }
    }
    let screens: Vec<(Entity, Screen)> = monitors
        .iter()
        .map(|(entity, monitor)| {
            let screen = Screen { name: monitor.name.clone(), x: monitor.physical_position.x, y: monitor.physical_position.y, width: monitor.physical_width, height: monitor.physical_height };
            (entity, screen)
        })
        .collect();
    let screen_of = |on: Option<&OnMonitor>| on.and_then(|on| screens.iter().position(|(entity, _)| *entity == on.0));
    // Where its window is now, on which screen, kept for the next time it opens.
    if let Some((window, _)) = own.0
        && let Ok((_, window, on, _)) = windows.get(window)
        && let WindowPosition::At(at) = window.position
        && let Some(screen) = screen_of(on)
    {
        let place = WindowPlace::on(&screens[screen].1, at.x, at.y, window.width(), window.height());
        if ui.chat.place() != Some(&place) {
            ui.chat.moved_to(place);
        }
    }
    match (ui.chat.window_open(), own.0) {
        (true, None) => {
            let main = windows.iter().find(|(.., primary)| *primary).and_then(|(_, _, on, _)| screen_of(on));
            let listed: Vec<Screen> = screens.iter().map(|(_, screen)| screen.clone()).collect();
            let position = match crabsim_ui::chat::placement(ui.chat.place(), &listed, main) {
                Placement::At { x, y } => WindowPosition::At(IVec2::new(x, y)),
                Placement::CentredOn(at) => WindowPosition::Centered(MonitorSelection::Entity(screens[at].0)),
                Placement::Automatic => WindowPosition::Automatic,
            };
            let (width, height) = ui.chat.place().map_or(CHAT_WINDOW_SIZE, |place| (place.width, place.height));
            let window = commands
                .spawn(Window {
                    title: "crabsim: chat".into(),
                    position,
                    resolution: WindowResolution::new(width.round() as u32, height.round() as u32),
                    resize_constraints: bevy::window::WindowResizeConstraints { min_width: CHAT_NARROWEST, min_height: CHAT_WINDOW_LOWEST, ..default() },
                    // Brought to the front once it is there, below, as `t9` brings it later: Bevy
                    // takes a new window as focused already, so it would never ask to focus it.
                    focused: false,
                    ..default()
                })
                .id();
            let camera = commands.spawn((Camera2d, RenderTarget::Window(WindowRef::Entity(window)), EguiSchedule::new(ChatWindowPass))).id();
            own.0 = Some((window, camera));
        }
        // Hidden, or docked with Dock.
        (false, Some((window, camera))) => {
            commands.entity(camera).despawn();
            commands.entity(window).despawn();
            own.0 = None;
        }
        _ => {}
    }
    // t9, Pop out, Dock or closing its own window: the window the chat is in comes to the front, as
    // soon as there is one, a window opened this frame being there the next. Esc in its own window
    // gives the keys back to the canvas, in the main window.
    let primary = windows.iter().find(|(.., primary)| *primary).map(|(entity, ..)| entity);
    let chat_in = if ui.chat.window_open() { own.0.map(|(window, _)| window) } else { primary.filter(|_| ui.chat.docked()) };
    let mut to_front = None;
    match chat_in {
        Some(window) if windows.contains(window) => to_front = ui.chat.take_to_front().then_some(window),
        Some(_) => {}
        // Hidden, it has no window to come to the front.
        None => {
            ui.chat.take_to_front();
        }
    }
    if std::mem::take(&mut ui.main_wanted) {
        to_front = primary;
    }
    if let Some(entity) = to_front
        && let Ok((_, mut window, _, _)) = windows.get_mut(entity)
        && !window.focused
    {
        window.focused = true;
    }
}

/// Draws the chat in its own window's egui context, when it is out.
fn chat_window_pass(mut contexts: Query<&mut EguiContext>, own: Res<ChatWindow>, mut ui: ResMut<Ui>) -> Result {
    let Some((_, camera)) = own.0 else { return Ok(()) };
    let Ok(mut context) = contexts.get_mut(camera) else { return Ok(()) };
    let ctx = context.get_mut().clone();
    style_context(&ctx, ui.theme);
    let ui = &mut *ui;
    let mut root = egui::Ui::new(ctx.clone(), "chat window".into(), egui::UiBuilder::new().layer_id(egui::LayerId::background()).max_rect(ctx.viewport_rect()));
    let asked = {
        let selected = selected_names(&ui.view);
        let Ui { workspace, chat, markdown, .. } = &mut *ui;
        chat_in_window(&mut root, workspace, &selected, chat, markdown)
    };
    if let Some(asked) = asked {
        chat_asked(&ctx, ui, asked);
    }
    Ok(())
}

/// Writes what crabsim remembers of the chat into crabsim's own folder for the user: as it pops out
/// or docks, once its own window has closed, and as crabsim ends with it open, so moving that window
/// isn't written on every step of the move.
fn remember_the_chat(ui: Res<Ui>, mut saved: Local<Option<Remembered>>, mut exits: MessageReader<AppExit>, mut closing: MessageReader<WindowCloseRequested>, primary: Query<(), With<PrimaryWindow>>) {
    let Some(file) = &ui.remembered_file else { return };
    let ending = exits.read().count() > 0 || closing.read().any(|request| primary.contains(request.window));
    let now = ui.chat.remembered();
    let saved = saved.get_or_insert_with(|| now.clone());
    if *saved != now && (ending || saved.out != now.out || !ui.chat.window_open()) {
        if let Err(why) = now.write(file) {
            warn!("{why}");
        }
        *saved = now;
    }
}






/// A breakpoint's call in words: its function, where and which MU, as " at Fork" and ", MU 12", and
/// for an observer's row its attribute with its old and new value.
fn break_words(view: &ViewState, workspace: &Workspace, hit: &crabsim::BreakHit) -> (String, String, String) {
    let function = hit.function.clone().unwrap_or_else(|| "code".to_string());
    let name = |id: u32| view.objects().get(id as usize).map_or_else(|| id.to_string(), |object| object.name.clone());
    let (at, mu) = match &hit.call.kind {
        crabsim::CallKind::Entry { object, mu, .. } => (format!(" on entry to {}", name(*object)), format!(", MU {}", mu.id)),
        crabsim::CallKind::Exit { object, mu, .. } => (format!(" on exit from {}", name(*object)), format!(", MU {}", mu.id)),
        crabsim::CallKind::Distribution { object, mu } => (format!(", distributing at {}", name(*object)), format!(", MU {}", mu.id)),
        crabsim::CallKind::ProcessTime { object, mu } => (format!(", giving the process time at {}", name(*object)), format!(", MU {}", mu.id)),
        crabsim::CallKind::Timer { .. } => (", a timer".to_string(), String::new()),
        crabsim::CallKind::Lifecycle(_) => (String::new(), String::new()),
        // The row's attribute and its old and new value, as the decision record words them.
        crabsim::CallKind::Changed { object, mu, attribute, old, new } => {
            let words = workspace.decision_names().change(*object, *attribute, old, new);
            let whose = if mu.is_some() { format!("an MU's {} at {}", words.attribute, name(*object)) } else { format!("{}'s {}", name(*object), words.attribute) };
            (format!(", observing {whose} from {} to {}", words.old, words.new), mu.as_ref().map_or_else(String::new, |mu| format!(", MU {}", mu.id)))
        }
    };
    (function, at, mu)
}

/// The schedule the Performance window's egui context runs in (spec issue 156, PR 4).
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct PerformanceWindowPass;

/// The Performance window and the camera its egui context is on, while it is open.
#[derive(Resource, Default)]
struct PerformanceWindowOwn(Option<(Entity, Entity)>);

/// Opens and closes the Performance window, a window of its own on the system for a second
/// screen, there the first time if there is one. Closing it only closes it.
fn performance_window(
    mut commands: Commands,
    mut ui: ResMut<Ui>,
    mut own: ResMut<PerformanceWindowOwn>,
    mut closing: MessageReader<WindowCloseRequested>,
    windows: Query<(Entity, &Window, Option<&OnMonitor>, Has<PrimaryWindow>)>,
    monitors: Query<(Entity, &Monitor)>,
) {
    for request in closing.read() {
        if let Some((_, camera)) = own.0.filter(|(window, _)| *window == request.window) {
            commands.entity(camera).despawn();
            own.0 = None;
            ui.performance_open = false;
            ui.main_wanted = true;
        }
    }
    let screens: Vec<(Entity, Screen)> = monitors
        .iter()
        .map(|(entity, monitor)| {
            let screen = Screen { name: monitor.name.clone(), x: monitor.physical_position.x, y: monitor.physical_position.y, width: monitor.physical_width, height: monitor.physical_height };
            (entity, screen)
        })
        .collect();
    let screen_of = |on: Option<&OnMonitor>| on.and_then(|on| screens.iter().position(|(entity, _)| *entity == on.0));
    // Where it is now, as the Status window keeps its own.
    if let Some((window, _)) = own.0
        && let Ok((_, window, on, _)) = windows.get(window)
        && let WindowPosition::At(at) = window.position
        && let Some(screen) = screen_of(on)
    {
        let place = WindowPlace::on(&screens[screen].1, at.x, at.y, window.width(), window.height());
        if ui.performance_place.as_ref() != Some(&place) {
            ui.performance_place = Some(place);
        }
    }
    match (ui.performance_open, own.0) {
        (true, None) => {
            // Where it was, else the first time on a screen other than the main window's.
            let main_screen = windows.iter().find(|(.., primary)| *primary).and_then(|(_, _, on, _)| screen_of(on));
            let listed: Vec<Screen> = screens.iter().map(|(_, screen)| screen.clone()).collect();
            let position = match crabsim_ui::chat::placement_or(ui.performance_place.as_ref(), &listed, main_screen, Placement::Automatic) {
                Placement::At { x, y } => WindowPosition::At(IVec2::new(x, y)),
                Placement::CentredOn(at) => WindowPosition::Centered(MonitorSelection::Entity(screens[at].0)),
                Placement::Automatic => WindowPosition::Automatic,
            };
            let (width, height) = ui.performance_place.as_ref().map_or((620.0, 520.0), |place| (place.width, place.height));
            let window = commands
                .spawn(Window {
                    title: "crabsim: performance".into(),
                    position,
                    resolution: WindowResolution::new(width.round() as u32, height.round() as u32),
                    resize_constraints: bevy::window::WindowResizeConstraints { min_width: 380.0, min_height: 260.0, ..default() },
                    focused: false,
                    ..default()
                })
                .id();
            let camera = commands.spawn((Camera2d, RenderTarget::Window(WindowRef::Entity(window)), EguiSchedule::new(PerformanceWindowPass))).id();
            own.0 = Some((window, camera));
        }
        (false, Some((window, camera))) => {
            commands.entity(camera).despawn();
            commands.entity(window).despawn();
            own.0 = None;
        }
        _ => {}
    }
}

/// The functions the Performance window lists at most, the slowest.
const PERFORMANCE_FUNCTIONS: usize = 50;

/// Draws the Performance window: how fast the run computes over the latest seconds, how far it
/// has computed ahead of shown time, the model's code's share of the computing time apart from
/// crabsim's own, and each hook function's calls at each object.
fn performance_window_pass(mut contexts: Query<&mut EguiContext>, own: Res<PerformanceWindowOwn>, ui: Res<Ui>) -> Result {
    let Some((_, camera)) = own.0 else { return Ok(()) };
    let Ok(mut context) = contexts.get_mut(camera) else { return Ok(()) };
    let ctx = context.get_mut().clone();
    style_context(&ctx, ui.theme);
    let view = &ui.view;
    let mut root = egui::Ui::new(ctx.clone(), "performance window".into(), egui::UiBuilder::new().layer_id(egui::LayerId::background()).max_rect(ctx.viewport_rect()));
    egui::Frame::new().fill(root.visuals().panel_fill).inner_margin(12.0).show(&mut root, |panel| {
        let performance = view.performance();
        let Some(latest) = performance.latest() else {
            panel.label(egui::RichText::new("Start the model, and how fast it runs shows here: crabsim's own part and your code's.").weak());
            return;
        };
        egui::Grid::new("performance figures").num_columns(2).spacing([24.0, 4.0]).show(panel, |grid| {
            let mut row = |name: &str, value: String, hint: &str| {
                grid.label(name).on_hover_text(hint);
                grid.label(value);
                grid.end_row();
            };
            match performance.rates() {
                Some(rates) => {
                    row("Events a second", format!("{:.0}", rates.events_per_second), "Events the run processed a second, over the last two seconds");
                    row("Simulated time a second", format!("{:.0}×", rates.speed), "Simulated seconds computed a wall second, over the last two seconds");
                    row("Computing", format!("{:.0}% of the wall time", rates.busy_share * 100.0), "How much of the wall time the run spent computing rather than waiting for shown time");
                    row("Your code", format!("{:.1}% of the computing time", rates.code_share * 100.0), "The share of the computing time your code's calls took, the actions they made included; the rest is crabsim's own");
                    row("crabsim", format!("{:.1}% of the computing time", (1.0 - rates.code_share) * 100.0), "The share of the computing time crabsim's engine took");
                }
                None => row("Rates", "after a second of running".to_string(), "Rates are worked out over the last two seconds"),
            }
            row("Events", latest.events.to_string(), "Events the run has processed");
            row("Computed to", format_time(latest.computed_to), "The simulation time the run has computed to");
            if let Some(ahead) = performance.ahead() {
                row("Ahead of shown time", format_time(ahead), "How far the run has computed beyond what is shown");
            }
        });
        let functions = performance.functions();
        if functions.is_empty() {
            return;
        }
        panel.separator();
        panel.label(egui::RichText::new("Your code's functions, the most wall time first").strong());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(panel, |scroll| {
            egui::Grid::new("performance functions").num_columns(6).striped(true).spacing([16.0, 2.0]).show(scroll, |grid| {
                for heading in ["Function", "At", "Calls", "Fuel a call", "Wall time", "A call"] {
                    grid.label(egui::RichText::new(heading).strong());
                }
                grid.end_row();
                for figures in functions.iter().take(PERFORMANCE_FUNCTIONS) {
                    grid.label(&figures.function);
                    let at = figures.object.and_then(|id| view.objects().get(id as usize)).map_or("model", |object| object.name.as_str());
                    grid.label(at);
                    grid.label(figures.calls.to_string());
                    let calls = figures.calls.max(1);
                    grid.label(if figures.fuel > 0 { (figures.fuel / calls).to_string() } else { "native".to_string() });
                    grid.label(format!("{:.3} s", figures.wall.as_secs_f64()));
                    grid.label(format!("{:.0} ns", figures.wall.as_nanos() as f64 / calls as f64));
                    grid.end_row();
                }
            });
            if functions.len() > PERFORMANCE_FUNCTIONS {
                scroll.label(egui::RichText::new(format!("and {} more", functions.len() - PERFORMANCE_FUNCTIONS)).weak());
            }
        });
    });
    // Live while the run advances.
    if view.status() == SessionStatus::Advancing {
        ctx.request_repaint_after(Duration::from_millis(250));
    }
    Ok(())
}



/// Writes where the Performance window was, as the Status window's is written: once it closed, or
/// as crabsim ends with it open.
fn remember_the_performance_window(ui: Res<Ui>, mut saved: Local<Option<Option<WindowPlace>>>, mut exits: MessageReader<AppExit>, mut closing: MessageReader<WindowCloseRequested>, primary: Query<(), With<PrimaryWindow>>) {
    let Some(file) = &ui.remembered_file else { return };
    let ending = exits.read().count() > 0 || closing.read().any(|request| primary.contains(request.window));
    let now = ui.performance_place.clone();
    let saved = saved.get_or_insert_with(|| now.clone());
    if *saved != now && (ending || !ui.performance_open) {
        if let Some(place) = &now
            && let Err(why) = crabsim_ui::chat::write_place(file, PERFORMANCE_REMEMBERED, place)
        {
            warn!("{why}");
        }
        *saved = now;
    }
}

/// Where `window.json` keeps the Performance window's place.
const PERFORMANCE_REMEMBERED: &str = "performance";

/// Does what the Status window asked: an action, asking first where it must, the answer to its
/// question, or giving the keys back to the main window.
fn status_asked(ui: &mut Ui, asked: StatusAsk) {
    match asked {
        StatusAsk::GiveBack => ui.main_wanted = true,
        StatusAsk::Confirm(false) => ui.status_tab.asking = None,
        StatusAsk::Confirm(true) => {
            if let Some(question) = ui.status_tab.asking.take() {
                status_act(ui, question.action, true, question.take_over);
            }
        }
        StatusAsk::Act(action) => status_act(ui, *action, false, false),
    }
}

/// The agent holding the open model, as "agent-3 (claude-code)", if one does.
fn agent_holding(ui: &Ui) -> Option<String> {
    let path = ui.workspace.opened()?;
    ui.editors.as_ref()?.as_ref().ok()?.agent_holding(path).map(|claim| format!("{} ({})", claim.agent, claim.client))
}

/// Carries out what the user did in the Status window. A removal asks first; a change of the
/// user's own that an agent's claim refuses asks "Change anyway", as every other change of the
/// user's does. `confirmed` once asked, and `take_over` past an agent's claim.
fn status_act(ui: &mut Ui, action: StatusAction, confirmed: bool, take_over: bool) {
    if action.asks_first() && !confirmed {
        let held = agent_holding(ui);
        let text = match &action {
            StatusAction::RemoveRequests(ids) => {
                let status = ui.status.as_ref().and_then(|(status, _)| status.as_ref().ok());
                let theirs: Vec<String> = ids.iter().filter_map(|id| status.and_then(|status| status.request(id)).filter(|request| request.stands()).map(|request| request.lines.clone())).flatten().collect();
                let what = match ids.as_slice() {
                    [one] => one.clone(),
                    [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                    [] => String::new(),
                };
                let mut text = format!("Remove {what} from the record? The change history keeps it, so undo (u) brings it back.");
                if !theirs.is_empty() {
                    text += &format!(" The agreed lines {} become your own.", theirs.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", "));
                }
                text
            }
            StatusAction::RemoveLine(id) => format!("Remove your expectation `{id}`? Undo (u) brings it back."),
            StatusAction::RemoveScenario(name) => format!("Remove the scenario \"{name}\"? Its runs stay in Runs, and undo (u) brings it back."),
            _ => String::new(),
        };
        let (text, yes) = match &held {
            Some(agent) => (format!("{text} {agent} holds the model: this changes it past its claim, and the agent reads it again before its next change."), "Remove anyway"),
            None => (text, "Remove"),
        };
        ui.status_tab.asking = Some(Question { text, yes: yes.to_string(), action, take_over: held.is_some() });
        return;
    }
    // A request about a library may bring no line to agree on.
    let agrees = match (&action, &ui.status) {
        (StatusAction::Answer { request, .. }, Some((Ok(status), _))) => status.request(request).is_some_and(|request| !request.drafts.is_empty()),
        _ => false,
    };
    match &action {
        StatusAction::Run(names) => return run_scenarios(ui, names),
        StatusAction::Step { redo } => return step_history(ui, *redo, 1, false),
        StatusAction::ShowProblems => {
            validate(ui);
            ui.main_wanted = true;
            return;
        }
        StatusAction::OpenRun(run) => return open_run(ui, run),
        StatusAction::Select(name) => {
            if let Some(id) = ui.view.objects().iter().find(|object| &object.name == name).map(|object| object.id) {
                ui.view.select(Some(id));
                if let Some(camera) = ui.camera.as_mut() {
                    camera.centre = ui.view.objects()[id as usize].centre;
                    ui.camera_moved = true;
                }
            }
            return;
        }
        StatusAction::SelectAll(names) => {
            let names: HashSet<&str> = names.iter().map(String::as_str).collect();
            let ids: Vec<u32> = ui.view.objects().iter().filter(|object| names.contains(object.name.as_str())).map(|object| object.id).collect();
            ui.view.select_these(&ids);
            bring_into_view(ui);
            return;
        }
        StatusAction::Syntax => {
            ui.status_tab.syntax = Some(ui.workspace.syntax());
            return;
        }
        StatusAction::CheckMix { id, text } => {
            let found = ui.workspace.check_mix(id, text);
            ui.status_tab.mixes.insert(id.clone(), found);
            return;
        }
        _ => {}
    }
    let made = action.clone();
    save_change(ui, "The change in What the model must do", take_over, move |workspace| status_change(workspace, &made, agrees, take_over), move |ui, done| status_changed(ui, action, take_over, done));
}

/// Moves the view over the selected objects, further out where they don't all fit in it as it is.
fn bring_into_view(ui: &mut Ui) {
    let corners = |object: &crabsim_ui::view::ObjectView| {
        let reach = object.length.hypot(object.width) / 2.0;
        (Point { x: object.centre.x - reach, y: object.centre.y - reach }, Point { x: object.centre.x + reach, y: object.centre.y + reach })
    };
    let around = ui.view.selection().iter().map(|&id| corners(&ui.view.objects()[id as usize])).reduce(|(min, max), (low, high)| {
        (Point { x: min.x.min(low.x), y: min.y.min(low.y) }, Point { x: max.x.max(high.x), y: max.y.max(high.y) })
    });
    let (Some((min, max)), Some(canvas), Some(camera)) = (around, ui.canvas, ui.camera.as_mut()) else { return };
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let fitted = ViewCamera::fitting(crabsim_ui::view::Rect { min, max }, size);
    *camera = ViewCamera { centre: fitted.centre, pixels_per_metre: camera.pixels_per_metre.min(fitted.pixels_per_metre) };
    ui.camera_moved = true;
}

/// Makes a change the user asked for in the Status window, giving the note it leaves there.
fn status_change(workspace: &mut Workspace, action: &StatusAction, agrees: bool, take_over: bool) -> Result<String, DraftRefusal> {
    let done = match action {
        StatusAction::Answer { request, answer, comment, with } => workspace.answer_with(request, answer, comment.as_deref(), with).map(|()| match *answer {
            "accept" if agrees => format!("Accepted {request}: its lines are agreed, and only you change them now"),
            "accept" => format!("Accepted {request}"),
            "ask_for_changes" => format!("Asked for changes to {request}: its agent works them in, and it waits for you again"),
            _ => format!("Declined {request}: it stays, set aside, with your reason"),
        }),
        StatusAction::RunMore { scenario, runs } => workspace.set_scenario_runs(scenario, *runs, take_over).map(|()| String::new()),
        StatusAction::AddScenario(edit) => workspace.add_scenario(edit, take_over).map(|()| format!("Added the scenario \"{}\": it runs the model as it is until you add a changed value", edit.name.trim())),
        StatusAction::ChangeScenario { name, edit } => workspace.change_scenario(name, edit, take_over).map(|()| format!("Changed the scenario \"{}\"", edit.name.trim())),
        StatusAction::RemoveScenario(name) => workspace.remove_scenario(name, take_over).map(|()| format!("Removed the scenario \"{name}\"")),
        StatusAction::ChangeTable { scenario, change } => workspace.change_scenario_table(scenario, change, take_over).map(|()| String::new()),
        StatusAction::ChangeDraft { request, id, was, text } => return workspace.change_draft(request, id, was, text).map(|()| format!("Changed `{id}` of {request}: its agent is told")),
        StatusAction::RemoveDraft { request, id, was } => match workspace.remove_draft(request, id, was) {
            Ok(()) => Ok(format!("Took `{id}` out of {request}: its agent is told")),
            Err(DraftRefusal::Revised(_)) => Err(Refusal::Invalid(format!("The agent revised `{id}` since the window read it: look at it again before you take it out"))),
            Err(DraftRefusal::Refused(refusal)) => Err(refusal),
        },
        StatusAction::RemoveScenarioDraft { request, name } => match workspace.remove_scenario_draft(request, name) {
            Ok(()) => Ok(format!("Took the scenario \"{name}\" out of {request}: its agent is told")),
            Err(DraftRefusal::Revised(_)) => Err(Refusal::Invalid(format!("The agent revised {request} since the window read it: look at it again first"))),
            Err(DraftRefusal::Refused(refusal)) => Err(refusal),
        },
        StatusAction::AddLine(line) => workspace.add_line(line, take_over).map(|()| "Added your expectation: it is agreed".to_string()),
        StatusAction::ChangeLine { id, edit } => workspace.change_line(id, edit, take_over).map(|()| format!("Changed the expectation `{id}`")),
        StatusAction::AddRule(rule) => workspace.add_rule(rule, take_over).map(|()| "Added your layout rule: it is agreed, and agents are held to it".to_string()),
        StatusAction::ChangeRule { id, edit } => workspace.change_rule(id, edit, take_over).map(|()| format!("Changed the layout rule `{id}`")),
        StatusAction::RemoveLine(id) => workspace.remove_line(id, take_over).map(|()| format!("Removed your expectation `{id}`")),
        StatusAction::RemoveRequests(ids) => workspace.remove_requests(ids, take_over).map(|()| format!("Removed {} from the record", ids.join(", "))),
        StatusAction::Run(_) | StatusAction::Step { .. } | StatusAction::ShowProblems | StatusAction::OpenRun(_) | StatusAction::Select(_) | StatusAction::SelectAll(_) | StatusAction::Syntax | StatusAction::CheckMix { .. } => unreachable!("changes nothing in the model"),
    };
    done.map_err(DraftRefusal::Refused)
}

/// What follows a change made in the Status window, saved or refused.
fn status_changed(ui: &mut Ui, action: StatusAction, take_over: bool, done: Result<String, DraftRefusal>) {
    match done {
        Ok(note) => {
            ui.history = None;
            if let StatusAction::RunMore { scenario, .. } = &action {
                return run_scenarios(ui, std::slice::from_ref(scenario));
            }
            if matches!(action, StatusAction::Answer { .. } | StatusAction::ChangeDraft { .. } | StatusAction::RemoveDraft { .. } | StatusAction::RemoveScenarioDraft { .. }) {
                ui.workspace.tell_the_chat();
            }
            ui.status_tab.done(&action);
            // A table shows its changes itself, and a note would move it under the pointer.
            if !matches!(action, StatusAction::ChangeTable { .. }) {
                ui.status_tab.say(note);
            }
        }
        Err(DraftRefusal::Revised(now)) => {
            if let StatusAction::ChangeDraft { request, id, .. } = &action {
                ui.status_tab.revised(request, id, now);
                ui.status_tab.say(format!("The agent revised `{id}` since you began: its new text is above the field"));
            }
        }
        // An agent holds the model: as everywhere else, the user may change it anyway.
        Err(DraftRefusal::Refused(Refusal::NotEditor(_))) if action.takes_over() && !take_over => {
            ui.editors = Some(ui.workspace.editors());
            if let StatusAction::ChangeTable { scenario, change } = &action
                && let Some(table) = ui.status_tab.tables.get_mut(scenario)
            {
                table.dropped(change);
            }
            let holding = ui.workspace.opened().and_then(|path| ui.editors.as_ref()?.as_ref().ok()?.agent_holding(path).cloned());
            let agent = match holding {
                Some(claim) => format!("{} ({}) holds the model, with the goal \"{}\"", claim.agent, claim.client, claim.goal),
                None => "An agent holds the model".to_string(),
            };
            ui.status_tab.asking = Some(Question {
                text: format!("{agent}. Change it anyway? The agent keeps its claim, and reads the model again before its next change."),
                yes: "Change anyway".to_string(),
                action,
                take_over: true,
            });
        }
        Err(DraftRefusal::Refused(refusal)) => {
            // Said on the canvas too when the tab that says it isn't in sight.
            if !ui.bottom.showing(DockTab::MustDo) {
                ui.build_error = Some(refused_text(&refusal));
            }
            match &action {
                StatusAction::ChangeTable { scenario, change } => {
                    if let Some(table) = ui.status_tab.tables.get_mut(scenario) {
                        table.came(change, Some(refused_text(&refusal)));
                    }
                }
                _ => ui.status_tab.say(refused_text(&refusal)),
            }
        }
    }
    read_status_again(ui);
}

/// Runs these scenarios in the background: their blocks say so at once, and what came of it is
/// taken some frames later (`status_came`).
fn run_scenarios(ui: &mut Ui, names: &[String]) {
    if ui.workspace.saving() {
        let names = names.to_vec();
        after_saving(ui, move |ui| {
            if ui.save_refused {
                ui.status_tab.say("Nothing was run, since a change asked for before it wasn't made".to_string());
            } else {
                run_scenarios(ui, &names);
            }
        });
        return;
    }
    ui.status_tab.starting.extend(names.iter().cloned());
    ui.workspace.ask_to_run(names);
    ui.history = None;
}

/// Takes in where the open model stands and what a press on Run gave, worked out away from the
/// drawing thread.
fn status_came(ui: &mut Ui, session: &Session, wall: Duration) {
    for came in ui.workspace.came() {
        let status = match came {
            Came::Status(status) => status,
            Came::Validated(found) => {
                // Closed meanwhile, the window stays closed.
                if ui.validation.is_some() {
                    ui.validation = Some(Validation::Found(found));
                }
                continue;
            }
            Came::Built(built) => {
                code_built(ui, session, built, wall);
                continue;
            }
            Came::Read(read) => {
                (read.downcast::<Then>().expect("everything the window reads is answered by a `Then`").0)(ui);
                continue;
            }
            Came::Servers(answered) => {
                ui.servers.came(answered);
                continue;
            }
            Came::Ran(Ok((given, status))) => {
                ui.status_tab.run_given(&given, Some(&status));
                Ok(status)
            }
            Came::Ran(Err(why)) => {
                ui.status_tab.starting.clear();
                ui.status_tab.say(crabsim_ui::status::capitalised(&why));
                continue;
            }
        };
        if let Ok(status) = &status {
            ui.status_tab.follow_check(status);
            ui.expected.settings.retain(|_, setting| !setting.arrived(status));
        } else {
            ui.expected.settings.retain(|_, setting| !matches!(setting.saving, crabsim_ui::at_object::Saving::Saved(_)));
        }
        ui.status = Some((status, wall));
    }
}

/// The code a run on the canvas needs was built, or not: the window uses the model as read again,
/// and the run that waited for it goes on.
fn code_built(ui: &mut Ui, session: &Session, built: Result<(), BuildRefused>, wall: Duration) {
    let waits = ui.run_waits.take();
    let why = match built {
        Ok(()) => {
            if !ui.view.reloads_now() {
                ui.view.set_model_changed(ui.workspace.pending_runs_differently());
                return;
            }
            ui.workspace.apply_pending();
            replace_session(ui, session, false, wall);
            if ui.workspace.builds_first().is_empty() {
                // What else is wrong with the model is said as for any run.
                ui.run_waits = waits.map(|(request, _)| (request, WaitsFor::Nothing));
                return;
            }
            "the code built for it still isn't what the model calls".to_string()
        }
        Err(BuildRefused::RustNotAllowed) => {
            ui.run_waits = waits.map(|(request, _)| (request, WaitsFor::Rust));
            return;
        }
        Err(BuildRefused::Said(why)) => why,
    };
    ui.view.commanded(wall);
    if waits.is_some() {
        ui.build_error = Some(format!("The run didn't start: {why}"));
    }
}

/// What the Validate window shows.
enum Validation {
    /// The model is being checked for the first time since the window opened.
    Checking,
    Found(Result<Vec<Issue>, String>),
}

/// Opens the Validate window, or has it look again, what it found before staying until then.
fn validate(ui: &mut Ui) {
    ui.validate_again = false;
    ui.validation.get_or_insert(Validation::Checking);
    ui.workspace.ask_validation();
}

/// Works out what the rows of the scenarios are read with, away from the drawing thread, once for
/// each version of the model.
fn work_out_facts(ui: &mut Ui) {
    let Some(of) = ui.workspace.file_hash().map(str::to_string) else { return };
    if ui.status_tab.facts.is_of(Some(&of)) || ui.status_tab.facts_asked.as_ref() == Some(&of) {
        return;
    }
    ui.status_tab.facts_asked = Some(of.clone());
    let read = of.clone();
    let work = move |workspace: &Workspace| crabsim_ui::scenarios::Facts::worked_out(workspace.latest(), Some(&read));
    read_behind(ui, work, move |ui, facts| {
        if ui.status_tab.facts_asked.take_if(|asked| *asked == of).is_none() {
            return;
        }
        ui.status_tab.facts = facts;
        // The likely mistakes follow, which take longest on a large model.
        let work = move |workspace: &Workspace| (workspace.file_hash() == Some(&of)).then(|| (of, crabsim_ui::scenario_table::likely_mistakes(workspace.latest())));
        read_behind(ui, work, |ui, found| {
            if let Some((of, mistakes)) = found
                && ui.status_tab.facts.is_of(Some(&of))
            {
                ui.status_tab.facts.warn(mistakes);
            }
        });
    });
}

/// Reads away from the drawing thread who works off the order lists in the scenarios, while a list
/// is shown and a scenario gives a Source another one.
fn read_orders_in_scenarios(ui: &mut Ui) {
    let of = ui.workspace.file_hash().map(str::to_string);
    if ui.tables.in_scenarios.0 == of || !ui.tables.show_orders() {
        return;
    }
    ui.tables.in_scenarios.0 = of.clone();
    if !crabsim_ui::orders::InScenarios::any(ui.workspace.latest()) {
        ui.tables.in_scenarios.1 = crabsim_ui::orders::InScenarios::default();
        return;
    }
    read_behind(ui, |workspace| crabsim_ui::orders::InScenarios::of(workspace.latest()), move |ui, read| {
        if ui.tables.in_scenarios.0 == of {
            ui.tables.in_scenarios.1 = read;
        }
    });
}

/// Has the layout rules judged away from the drawing thread after each change of the model or the
/// hall it stands in, or of what a rule being written reads. A hall being dragged is judged once it
/// is let go.
fn judge_layout_rules(ctx: &egui::Context, ui: &mut Ui) {
    // A library's draft changes the model without changing its file.
    let model = ui.workspace.latest();
    let drafted = if model.libraries.is_empty() { 0 } else { ui.model_generation };
    let of = ui.workspace.file_hash().map(|hash| format!("{hash} {drafted}"));
    let sound = ui.workspace.opened().is_some() && ui.workspace.problem_count() == 0;
    let hall = ui.layouts.models_hall().map(|(hall, _)| hall);
    let reads = ui.status_tab.rule_reads();
    let rules = &mut ui.status_tab.rules;
    rules.read(reads);
    if ctx.input(|input| input.pointer.any_down()) {
        return;
    }
    rules.follow(of.as_deref(), model, hall, sound);
    let shown = ui.bottom.showing(DockTab::MustDo) || ui.verdicts.on();
    if shown && let Some(question) = rules.question() {
        read_behind(ui, move |workspace| workspace.judge_rules(question), |ui, answer| ui.status_tab.rules.came(answer));
    }
    if let Some(asked) = ui.status_tab.rules.asked_for() {
        ui.status_tab.behind |= asked >= STATUS_BEHIND;
        if asked < STATUS_BEHIND {
            ctx.request_repaint_after(STATUS_BEHIND);
        }
    }
}

/// The status is read again, what was read staying on screen meanwhile, so the tab keeps where it
/// was scrolled to.
fn read_status_again(ui: &mut Ui) {
    ui.workspace.ask_status();
}

/// The names of the objects selected on the canvas, which go with a message to the chat's agent.
fn selected_names(view: &ViewState) -> Vec<String> {
    view.selection().iter().map(|&id| view.objects()[id as usize].name.clone()).collect()
}

/// What the window knows beyond the session: the view state, and where the canvas is.
#[derive(Resource)]
struct Ui {
    view: ViewState,
    /// The folder's layouts and the drawings the canvas shows (`layout_windows`).
    layouts: crabsim_ui::layouts::Layouts,
    /// The objects that don't fit in the hall of the open model's layout.
    out_of_place: crabsim_ui::hall::OutOfPlace,
    /// `Layouts::revision` as the last frame left it.
    layouts_drawn: u64,
    /// The layout shown alone when the camera was last set for it, and the camera and whether it
    /// was moved as the model had them before.
    alone_shown: Option<String>,
    model_camera: Option<(Option<ViewCamera>, bool)>,
    /// Where the pointer was last while what is being placed in a layout is dragged.
    placing_from: Option<Point>,
    /// Set once the canvas's size is known, fitting the whole model.
    camera: Option<ViewCamera>,
    /// Whether the user has panned or zoomed. Until then the whole model stays fitted into the
    /// canvas, whose size can change over the first frames as the window settles.
    camera_moved: bool,
    /// The canvas between the panels, in logical pixels from the window's top-left corner.
    canvas: Option<egui::Rect>,
    /// What has been typed into the field for going back to a time.
    jump_text: String,
    /// Where the left button went down on the canvas, and how far the pointer has moved since,
    /// in logical pixels. A short enough press is a click, which selects.
    press: Option<(Vec2, f32)>,
    /// Going back that drops interventions, waiting for the user to confirm it.
    pending: Option<GoingBack>,
    /// Going on to a later time that would take long animated, waiting for the user to choose
    /// racing there or animating anyway, with how long animating would take.
    long_trip: Option<(SimTime, Duration)>,
    /// The models folder and the model open.
    workspace: Workspace,
    /// What has been typed into the seed field.
    seed_text: String,
    /// What has been typed into the measuring period field.
    period_text: String,
    /// What has been typed into the end time field.
    end_text: String,
    /// A model chosen while a run is in progress, waiting for the user to confirm replacing it.
    replacing: Option<String>,
    /// The view changed model or seed, so the objects are drawn afresh.
    rebuild_scene: bool,
    /// The object windows that are open (spec issue 116), each with what it keeps about its
    /// instance, named by the instance's stream.
    windows: Inspectors,
    /// The object last clicked and when, so a second click on it soon after is a double-click.
    last_click: Option<(u32, Duration)>,
    /// The icon rail's open place and its panel's width, kept in `remembered_file` (spec issue
    /// 297, PR 3).
    left: LeftPanel,
    /// The left panel's width changed by a drag not yet kept in `remembered_file`.
    left_unsaved: bool,
    /// Whether the Paths settings show under the canvas's Paths bar.
    paths_open: bool,
    /// The bottom dock's open tab, whether it is folded or maximized, and its height, kept in
    /// `remembered_file` (spec issue 297, PR 4).
    bottom: BottomDock,
    /// The dock's height changed by a drag not yet kept.
    bottom_unsaved: bool,
    /// Who holds each model file, as last read, while the Agents tab shows it.
    editors: Option<Result<Editors, String>>,
    /// The edit state file's size and modified time when it was read.
    editors_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// When the edit state was last read, in wall time since the window opened.
    editors_read: Duration,
    /// Why the last control did nothing, such as who holds the model having changed.
    editors_note: Option<String>,
    /// Taking the right from this agent, waiting for the user to confirm it.
    confirm_take: Option<(Claim, Editors)>,
    /// The object being dragged to a new place.
    moving: Option<Moving>,
    /// A move refused because an agent holds the file or it changed outside crabsim, waiting for
    /// the user to make it anyway or put the object back, with why it was refused.
    confirm_move: Option<(Moved, Refusal)>,
    /// The moves not saved yet, oldest first, drawn where they were let go meanwhile.
    unsaved_moves: Vec<(u64, Moved)>,
    /// The objects placed and not saved yet, by their class, drawn as outlines meanwhile.
    unsaved_adds: Vec<(u64, String, Point)>,
    /// How many of either there have been, which numbers them.
    unsaved_counted: u64,
    /// How many readings away from the drawing thread there have been, which numbers them.
    reads_counted: u64,
    /// The last of them for the object windows, whose answer alone counts.
    windows_read: u64,
    /// Whether a change was refused since everything was last saved: a run asked for after it
    /// doesn't start then.
    save_refused: bool,
    /// What was asked of the session while a change was being saved, for the next frames.
    released: std::collections::VecDeque<Request>,
    /// The model file to open once every change is saved.
    opens_next: Option<String>,
    /// A run asked for that waits for its libraries' code to be built.
    run_waits: Option<(Request, WaitsFor)>,
    /// The main window closes once every change is saved.
    closing: bool,
    /// The lines waiting are one step of undo, whose group begins with the first of them.
    to_group: bool,
    /// Whether Reset saves the values changed during the run to the model file. Off by default,
    /// and not remembered between windows.
    keep_changes: bool,
    /// A Reset waiting for the user: to drop the changes it names, or to keep them anyway while an
    /// agent holds the file.
    confirm_reset: Option<ResetAsk>,
    /// How the Results tab sorts its Stations.
    results_sort: SortBy,
    /// What saving the log to a file last said.
    log_saved: Option<String>,
    /// Whether the Performance window is open.
    performance_open: bool,
    /// Where the Performance window is, or was when last open, kept in `window.json`.
    performance_place: Option<WindowPlace>,
    /// Where user code halts the run: at objects, from their windows.
    breakpoints: Vec<crabsim::Breakpoint>,
    /// The rows of observers among `breakpoints`, by object id and the row's attribute, which
    /// the rows' toggles show.
    row_breaks: Vec<(u32, String)>,
    /// Whether the session was told to report its performance.
    performance_asked: bool,
    /// Whether the session was told to keep log lines while racing, as for an open log window.
    log_while_racing: bool,
    /// A building action refused because an agent holds the file or it changed outside crabsim,
    /// waiting for the user to make it anyway or leave it, with why it was refused.
    confirm_building: Option<(Building, Refusal)>,
    /// The name typed for a new model file, while the New model dialog is open.
    new_model: Option<String>,
    /// The model file being duplicated and the name typed for the copy, while asking for it.
    duplicating: Option<(String, String)>,
    /// The class selected in the Libraries panel, whose values the inspector shows instead of an
    /// object's, and those values as read.
    class_selected: Option<String>,
    /// The class or folder being dragged from the Libraries panel.
    dragging: Option<Dragged>,
    /// What is folded in the Libraries panel, and the newest installed versions it shows.
    tree: LibraryTree,
    /// The dialog about libraries that is open.
    library_dialog: Option<LibraryDialog>,
    /// Which CSV file to read into a table or write of one.
    csv: csv_dialog::CsvAsk,
    /// An instance to select once the model it was just saved into is drawn, by name.
    select_name: Option<String>,
    /// The object to open a window of once the model is drawn with it.
    open_name: Option<String>,
    /// The object a connection is being dragged from, by its connect handle.
    connecting: Option<u32>,
    /// Where the pointer is on the floor while it is over the canvas, for the handle and the
    /// connection being dragged.
    pointer_floor: Option<Point>,
    /// Where a rectangle to select with began on the floor, while it is being dragged.
    boxing: Option<Point>,
    /// What has been typed into the selected connection's description, and for which connection.
    description_text: (Option<(u32, u32)>, String),
    /// A name being asked for, such as for a new class, while its dialog is open.
    asking: Option<Asking>,
    /// A removal that takes more than it names, waiting for the user to confirm it.
    confirm_removal: Option<Removal>,
    /// The class window, where a class's values change, open on one class whatever is selected.
    class_window: Option<ClassWindow>,
    /// What is expected of the objects and classes whose windows are open (ADR 0045).
    expected: Expected,
    /// Why a building change was refused, to show once the frame's other commands are done.
    build_error: Option<String>,
    /// The objects selected together: the values they share and the fields for them.
    several: Several,
    /// What Validate found in the open model, shown until closed.
    validation: Option<Validation>,
    /// The Validate window looks again once every change is saved.
    validate_again: bool,
    /// The MCP servers agents get beside crabsim's own, and their windows (spec issue 417).
    servers: crabsim_ui::mcp_servers::McpServers,
    /// What the grids of tables keep, and the windows of tables that are attributes or lie in cells.
    tables: table_window::TableViews,
    /// The files the last run's code wrote, and writing them (spec issue 447).
    code_writes: CodeWrites,
    /// The windows open on the canvas in the order opened, for the window bar (issue 336).
    window_bar: WindowBar,
    /// The code windows, the code listing and the builds from the window (spec issue 339, F2).
    code: Code,
    /// The Paths tab's views and routes.
    paths: Paths,
    /// Counts the models the window has used, so what was worked out for an earlier one is
    /// worked out again.
    model_generation: u64,
    /// The Paths tab's weights and strategies on the canvas, and what they were worked out for:
    /// the model, the weight, and a live figure's values.
    overlay: Option<Overlay>,
    /// Where the right button went down on the canvas and how far it has moved, so letting go
    /// where it went down opens the object's menu rather than ending a pan.
    right_press: Option<(Vec2, f32)>,
    /// The menu of the object right-clicked, and where.
    canvas_menu: Option<(u32, egui::Pos2)>,
    /// The pointer was over a panel or window last frame, so a scroll there isn't the canvas's.
    over_egui: bool,
    /// What has been typed that isn't a command yet: a count, a sequence, a prompt.
    keys: Keys,
    /// A word on what the last key did, such as why it did nothing, shown on the key line.
    key_note: Option<String>,
    /// Which text the canvas shows: names to start with, never a conveyor's; `i` goes on to names
    /// with annotations, then to none.
    labels: Labels,
    /// The last search's matches, by id, and which of them is selected.
    search: (Vec<u32>, usize),
    /// Steps forward and back still to go, asked for with a count.
    steps_pending: (u32, u32),
    /// Whether the panel listing every key is open.
    keys_help: bool,
    /// The command palette (spec issue 297, PR 6): Ctrl K or the search field.
    palette: Palette,
    /// What the palette's Enter or click asked, done at the start of the next frame with the keys.
    palette_chosen: Option<PaletteEnter>,
    /// The dock's ? clicked: what its open tab is for shows under its tabs.
    dock_explained: bool,
    /// Whether a widget had the keyboard as the last frame ended. egui gives it up on Escape
    /// before a frame begins, so this is how Esc in a field is told from Esc on the canvas.
    field_had_keyboard: bool,
    /// The object the last key move landed on: in visual mode moves go from it.
    cursor: Option<u32>,
    /// A command line that removes something, waiting for the user to confirm it.
    confirm_line: Option<(Building, Vec<String>)>,
    /// The macros in the models folder, and the macros file's size and time when they were read.
    macros: Vec<Macro>,
    macros_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// The macro `q` is recording into, and the command lines given since.
    recording: Option<(String, Vec<String>)>,
    /// Agents' macros the user has seen the commands of, so they run without asking again.
    seen_macros: std::collections::HashSet<String>,
    /// A line running agents' macros not seen yet, waiting for the user, with their commands.
    confirm_macro: Option<(String, Vec<Unseen>)>,
    /// Lines of a macro still to carry out, one a frame, as a macro holding window commands runs.
    pending_lines: std::collections::VecDeque<String>,
    /// The open model's change history, as last read, while the Agents tab shows it. `None` reads
    /// it again.
    history: Option<Result<History, String>>,
    /// The agents' activities unfolded in the History panel, by `Activity::id`.
    history_open: Vec<i64>,
    /// The Runs tab: the runs as last read, the experiment whose table is open, and when they were
    /// read, in wall time, so they are read again while the tab shows them.
    runs: Runs,
    runs_read: Option<Duration>,
    /// The verdict badges on the canvas: whether they show, and each judging run's lines' subjects.
    verdicts: VerdictBadges,
    /// Where the open model stands, as last read while the Status window is open, and when, in
    /// wall time. `None` reads it again.
    status: Option<(Result<Status, String>, Duration)>,
    /// The Status window (spec issue 172, PR 4): open or closed, where it was, and what is typed
    /// and unfolded in it.
    status_tab: StatusTab,
    /// An undo or redo waiting for the user to confirm it.
    confirm_undo: Option<StepAsk>,
    /// The instances to select once the model an undo or redo just saved is drawn, by name,
    /// in place of what was selected.
    select_names: Option<Vec<String>>,
    /// The lines of a macro going one a frame are one step of undo, until the last has gone.
    grouping: bool,
    /// The chat panel (ADR 0031): shown or hidden, docked or out in a window of its own, and what
    /// is typed. Its conversation is the workspace's.
    chat: ChatPanel,
    /// What the agent's markdown needs between frames.
    markdown: egui_commonmark::CommonMarkCache,
    /// Wakes an idle window when the agent sends something, set on the first frame.
    waker: Option<Waker>,
    /// The window's own clock, which every wall time the view state is given reads: Bevy's
    /// `Time<Real>` is the instant the render world finished the frame before, so for the first
    /// frame after an idle spell it is seconds old, and a settle or a light timed from it would
    /// begin that much early (issue 205).
    clock: std::time::Instant,
    /// Esc in the popped-out chat's field: the main window comes to the front, the keys the canvas's.
    main_wanted: bool,
    /// Where crabsim remembers the chat between windows, in its own folder for the user, if it has one.
    remembered_file: Option<PathBuf>,
    /// The window's theme, dark by default, kept in `remembered_file` (spec issue 297, PR 1).
    theme: Theme,
}

/// An undo or redo the user is asked about first.
#[derive(Clone, Debug)]
struct StepAsk {
    redo: bool,
    steps: usize,
    /// The changes it takes back or brings back.
    entries: Vec<Entry>,
    /// Who holds the model, when the step is a take-over.
    held: Option<String>,
}

/// What the Paths tab's weights and strategies were worked out for: the model, by generation, the
/// weight, and a live figure's values.
type OverlayKey = (u64, Weigh, Option<Vec<Option<f64>>>);

/// The Paths tab's weights and strategies, by object id, and what they were worked out for.
struct Overlay {
    made_for: OverlayKey,
    weights: Vec<Option<f64>>,
    strategies: Vec<Option<Strategy>>,
}

/// A dialog asking for a name, and what the name is for.
#[derive(Clone, Debug)]
struct Asking {
    for_what: AskFor,
    typed: String,
}

/// What a name asked for is used for.
#[derive(Clone, Debug)]
enum AskFor {
    DeriveClass { parent: String, folder: Option<String> },
    DuplicateClass { name: String },
    RenameClass { name: String },
    MakeClass { instance: String },
    MakeClassFromAll { names: Vec<String> },
    /// A folder inside another, or at the model's top.
    NewFolder { inside: Option<String> },
    RenameFolder { folder: String },
}

impl AskFor {
    fn heading(&self) -> String {
        match self {
            AskFor::DeriveClass { parent, .. } => format!("A class derived from {}", own_name(parent)),
            AskFor::DuplicateClass { name } => format!("Duplicate {}", own_name(name)),
            AskFor::RenameClass { name } => format!("Rename {}", own_name(name)),
            AskFor::MakeClass { instance } => format!("Make a class from {instance}"),
            AskFor::MakeClassFromAll { names } => format!("Make a class from these {}", names.len()),
            AskFor::NewFolder { inside: None } => "New folder".to_string(),
            AskFor::NewFolder { inside: Some(folder) } => format!("New folder in {}", own_name(folder)),
            AskFor::RenameFolder { folder } => format!("Rename the folder {}", own_name(folder)),
        }
    }

    fn explanation(&self) -> &'static str {
        match self {
            AskFor::DeriveClass { .. } => "The new class's name. It gives what its parent gives until you set its own values.",
            AskFor::DuplicateClass { .. } => "The copy's name. It has the same parent and values, and isn't linked to the original.",
            AskFor::RenameClass { .. } => "Its new name, or a path such as Welding/Robot to move it to that folder too. Classes and instances of it follow it.",
            AskFor::MakeClassFromAll { .. } => {
                "The new class's name. It derives from the class they share and takes the values they all set alike, which they then follow."
            }
            AskFor::MakeClass { .. } => {
                "The new class's name. It derives from the instance's class and takes the values set on the instance, which then follows it and behaves as before."
            }
            AskFor::NewFolder { .. } => "Its name. Folders only organise classes: drag a class onto one to move it there.",
            AskFor::RenameFolder { .. } => "Its new name, or a path such as Line/Welding to move it. What is in it goes with it.",
        }
    }

    /// The folder a name typed without a path lands in.
    fn folder(&self) -> Option<&str> {
        match self {
            AskFor::DeriveClass { folder, .. } | AskFor::NewFolder { inside: folder } => folder.as_deref(),
            AskFor::DuplicateClass { name } | AskFor::RenameClass { name } | AskFor::RenameFolder { folder: name } => folder_of(name),
            AskFor::MakeClass { .. } | AskFor::MakeClassFromAll { .. } => None,
        }
    }

    /// What to build with the name typed, in `library`'s draft when what it is for is there.
    fn building(&self, typed: String, library: Option<&str>) -> Building {
        let name = match library {
            Some(library) => libraries::typed_path_in(library, self.folder(), &typed),
            None => libraries::typed_path(self.folder(), &typed),
        };
        match self {
            AskFor::DeriveClass { parent, .. } => Building::DeriveClass { parent: parent.clone(), name },
            AskFor::DuplicateClass { name: from } => Building::DuplicateClass { name: from.clone(), to: name },
            AskFor::RenameClass { name: from } => Building::RenameClass { name: from.clone(), to: name },
            AskFor::MakeClass { instance } => Building::MakeClass { instance: instance.clone(), name },
            AskFor::MakeClassFromAll { names } => Building::MakeClassFromAll { names: names.clone(), name },
            AskFor::NewFolder { .. } => Building::AddFolder { folder: name },
            AskFor::RenameFolder { folder } => Building::MoveFolder { folder: folder.clone(), to: name },
        }
    }
}

/// A removal that takes more with it, named before it goes ahead.
#[derive(Clone, Debug)]
enum Removal {
    /// An instance, with its connections as (from, to).
    Instance { name: String, connections: Vec<(String, String)> },
    /// Several instances, with their connections.
    Instances { names: Vec<String>, connections: Vec<(String, String)> },
    /// A class, with the classes deriving from it and the instances of any of them.
    Class { name: String, classes: Vec<String>, instances: Vec<String> },
}

/// A change to the model's structure, made with no run in progress, each one step of undo, all of
/// it or none.
#[derive(Clone, Debug)]
enum Building {
    /// An instance of the class at this point on the floor.
    AddInstance { class: String, at: crabsim::Position },
    /// A new order list beside a Source, which works it off.
    AddOrders { source: String },
    RenameInstance { name: String, to: String },
    /// Another class for an instance whose own can't be worked out.
    SetClass { name: String, class: String },
    /// Another parent for a class whose own can't be worked out.
    SetParent { name: String, parent: String },
    RemoveInstance { name: String },
    RemoveInstances { names: Vec<String> },
    SetAttributeOnAll { names: Vec<String>, attribute: String, value: serde_json::Value },
    MakeClassFromAll { names: Vec<String>, name: String },
    /// `from_side` and `to_side` where that end is a cross conveyor.
    Connect { from: String, to: String, from_side: Option<Side>, to_side: Option<Side> },
    /// The connection moved to another side of the cross conveyor at one end: `from`'s when `at_from`.
    ConnectionSide { from: String, to: String, at_from: bool, side: Side },
    Disconnect { from: String, to: String },
    /// A connection moved to another place among its object's exits or its successor's entrances.
    MoveConnection { from: String, to: String, end: End, place: u64 },
    DescribeConnection { from: String, to: String, description: String },
    DeriveClass { parent: String, name: String },
    DuplicateClass { name: String, to: String },
    /// A class given another path: renamed, moved to another folder, or both.
    RenameClass { name: String, to: String },
    AddFolder { folder: String },
    /// An empty folder.
    RemoveFolder { folder: String },
    /// A folder given another path, with everything in it.
    MoveFolder { folder: String, to: String },
    /// A library's class copied into the model, unlinked.
    CopyIntoModel { class: String },
    /// A library the model starts using, or another version of one, from the version it uses,
    /// with the user's answers where versions of a library then meet.
    UseLibrary { library: String, from: Option<u32>, to: u32, versions: BTreeMap<String, MeetingChoice> },
    /// The model's draft of a library, as its next version.
    PublishDraft { library: String, version: u32 },
    /// A module of the model's own code, as a version of a library.
    PublishModule { module: String, library: String, version: u32 },
    /// The model's draft of a library thrown away.
    DiscardDraft { library: String },
    /// A class, with everything depending on it.
    RemoveClass { name: String },
    MakeClass { instance: String, name: String },
    SetClassAttribute { class: String, attribute: String, value: serde_json::Value },
    RestoreAttribute { name: String, attribute: String },
    RestoreClassAttribute { class: String, attribute: String },
    /// A line of commands from the `:` line, read with the selection and where to place with
    /// nothing selected.
    Line { text: String, selected: Option<String>, at: (f64, f64) },
    /// The layout the model stands in, and where, or none.
    UseLayout { layout: Option<crabsim_model::LayoutUse> },
    /// A change to a layout itself, whatever model is open.
    Layout(crabsim_ui::layouts::LayoutChange),
    Table(crabsim_ui::tables::TableChange),
}

impl Building {
    /// What it does, for a question or an error, such as "Placing a Station".
    fn what(&self) -> String {
        match self {
            Building::AddInstance { class, .. } => format!("Placing a {}", own_name(class)),
            Building::AddOrders { source } => format!("Adding an order list for {source}"),
            Building::UseLayout { layout: Some(layout) } => format!("Putting the model in the layout {}", layout.name),
            Building::UseLayout { layout: None } => "Taking the model out of its layout".to_string(),
            Building::Layout(change) => change.what.clone(),
            Building::RenameInstance { name, to } => format!("Renaming {name} to {to}"),
            Building::SetClass { name, class } => format!("Making {name} a {}", own_name(class)),
            Building::SetParent { name, parent } => format!("Deriving {} from {}", own_name(name), own_name(parent)),
            Building::RemoveInstance { name } => format!("Removing {name}"),
            Building::RemoveInstances { names } => format!("Removing {} objects", names.len()),
            Building::SetAttributeOnAll { names, attribute, .. } => format!("Setting the {} of {} objects", attribute, names.len()),
            Building::MakeClassFromAll { name, .. } => format!("Making the class {}", own_name(name)),
            Building::Connect { from, to, .. } => format!("Connecting {from} to {to}"),
            Building::ConnectionSide { from, to, .. } => format!("Moving the connection from {from} to {to} to another side"),
            Building::Disconnect { from, to } => format!("Removing the connection from {from} to {to}"),
            Building::MoveConnection { from, to, .. } => format!("Moving the connection from {from} to {to}"),
            Building::DescribeConnection { from, to, .. } => format!("Describing the connection from {from} to {to}"),
            Building::DeriveClass { name, .. } => format!("Adding the class {}", own_name(name)),
            Building::DuplicateClass { name, .. } => format!("Duplicating the class {}", own_name(name)),
            Building::RenameClass { name, to } => renaming("class", name, to),
            Building::RemoveClass { name } => format!("Removing the class {}", own_name(name)),
            Building::MakeClass { name, .. } => format!("Making the class {}", own_name(name)),
            Building::SetClassAttribute { class, attribute, .. } => format!("Setting {}'s {}", own_name(class), attribute),
            Building::RestoreClassAttribute { class, attribute } => format!("Restoring {}'s {}", own_name(class), attribute),
            Building::RestoreAttribute { name, attribute } => format!("Restoring {name}'s {attribute}"),
            Building::Table(change) => change.what(),
            Building::AddFolder { folder } => format!("Adding the folder {}", own_name(folder)),
            Building::RemoveFolder { folder } => format!("Removing the folder {}", own_name(folder)),
            Building::MoveFolder { folder, to } => renaming("folder", folder, to),
            Building::CopyIntoModel { class } => format!("Copying {} into this model", own_name(class)),
            Building::UseLibrary { library, from: Some(from), to, .. } => format!("Upgrading {library} from v{from} to v{to}"),
            Building::UseLibrary { library, from: None, to, .. } => format!("Adding {library} v{to}"),
            Building::PublishDraft { library, version } => format!("Publishing {library} as v{version}"),
            Building::PublishModule { module, library, version } => format!("Publishing {module} as {library} v{version}"),
            Building::DiscardDraft { library } => format!("Throwing away the draft of {library}"),
            Building::Line { .. } => "The command line".to_string(),
        }
    }

    /// Makes the change, giving the instance to select once the model is drawn again, if any.
    fn apply(&self, workspace: &mut Workspace, take_over: bool) -> Result<Option<String>, Refusal> {
        match self {
            Building::AddInstance { class, at } => workspace.add_instance(class, *at, take_over).map(Some),
            Building::AddOrders { source } => workspace.add_orders(source, take_over).map(Some),
            Building::RenameInstance { name, to } => workspace.rename_instance(name, to, take_over).map(|()| Some(to.clone())),
            Building::RemoveInstance { name } => workspace.remove_instance(name, take_over).map(|()| None),
            Building::RemoveInstances { names } => workspace.remove_instances(names, take_over).map(|()| None),
            Building::SetAttributeOnAll { names, attribute, value } => workspace.set_attribute_on_all(names, attribute, value.clone(), take_over).map(|()| None),
            Building::MakeClassFromAll { names, name } => workspace.make_class_from_all(names, name, take_over).map(|()| None),
            Building::Connect { from, to, from_side, to_side } => workspace.connect_at(from, *from_side, to, *to_side, take_over).map(|()| None),
            Building::ConnectionSide { from, to, at_from, side } => workspace.set_connection_side(from, to, *at_from, *side, take_over).map(|()| None),
            Building::Disconnect { from, to } => workspace.disconnect(from, to, take_over).map(|()| None),
            Building::UseLayout { layout } => workspace.use_layout(layout.as_ref(), take_over).map(|()| None),
            Building::Layout(change) => workspace.change_layout(change, take_over).map(|()| None),
            Building::MoveConnection { from, to, end, place } => workspace.move_connection(from, to, *end, *place, take_over).map(|()| None),
            Building::DescribeConnection { from, to, description } => {
                workspace.describe_connection(from, to, description, take_over).map(|()| None)
            }
            Building::SetClass { name, class } => workspace.set_class(name, class, take_over).map(|()| Some(name.clone())),
            Building::SetParent { name, parent } => workspace.set_parent(name, parent, take_over).map(|()| None),
            Building::DeriveClass { parent, name } => workspace.derive_class(parent, name, take_over).map(|()| None),
            Building::DuplicateClass { name, to } => workspace.duplicate_class(name, to, take_over).map(|()| None),
            Building::RenameClass { name, to } => workspace.move_class(name, to, take_over).map(|()| None),
            Building::AddFolder { folder } => workspace.add_folder(folder, take_over).map(|()| None),
            Building::RemoveFolder { folder } => workspace.remove_folder(folder, take_over).map(|()| None),
            Building::MoveFolder { folder, to } => workspace.move_folder(folder, to, take_over).map(|()| None),
            Building::CopyIntoModel { class } => workspace.copy_into_model(class, take_over).map(|()| None),
            Building::UseLibrary { library, to, versions, .. } => workspace.use_library(library, *to, versions, take_over).map(|()| None),
            Building::PublishDraft { library, version } => workspace.publish_draft(library, *version, take_over).map(|()| None),
            Building::PublishModule { module, library, version } => workspace.publish_module(module, library, *version, take_over).map(|()| None),
            Building::DiscardDraft { library } => workspace.discard_draft(library, take_over).map(|()| None),
            Building::RemoveClass { name } => workspace.remove_class(name, take_over).map(|()| None),
            Building::MakeClass { instance, name } => workspace.make_class(instance, name, take_over).map(|()| Some(instance.clone())),
            Building::SetClassAttribute { class, attribute, value } => workspace.set_class_attribute(class, attribute, value.clone(), take_over).map(|()| None),
            Building::RestoreClassAttribute { class, attribute } => workspace.restore_class_attribute(class, attribute, take_over).map(|()| None),
            Building::RestoreAttribute { name, attribute } => workspace.restore(name, attribute, take_over).map(|()| None),
            Building::Table(change) => workspace.change_table(change, take_over).map(|_| None),
            // The last instance placed is selected, so `p` again places beside it.
            Building::Line { text, selected, at } => workspace.run_commands(text, selected.as_deref(), *at, take_over).map(|placed| placed.last().cloned()),
        }
    }
}

/// What giving a class or folder another path does, in words: moving it, when it keeps its name.
fn renaming(what: &str, from: &str, to: &str) -> String {
    match (own_name(from) == own_name(to), folder_of(to)) {
        (true, Some(folder)) => format!("Moving the {what} {} to the folder {folder}", own_name(from)),
        (true, None) => format!("Moving the {what} {} out of its folder", own_name(from)),
        (false, _) => format!("Renaming the {what} {} to {}", own_name(from), own_name(to)),
    }
}

/// What the Libraries panel remembers between frames.
#[derive(Default)]
struct LibraryTree {
    folds: libraries::Folds,
    /// The newest version installed of each library the model uses, and when it was read.
    newest: HashMap<String, u32>,
    newest_read: Option<std::time::Instant>,
    /// The libraries the user opened for editing in this model: the first change to one makes the
    /// model's draft of it.
    opened: BTreeSet<String>,
}

/// How often the installed versions are read again while the Libraries panel is open.
const NEWEST_READ_AGAIN: Duration = Duration::from_secs(10);

/// A class or folder dragged from the Libraries panel.
#[derive(Clone, Debug)]
struct Dragged {
    path: String,
    folder: bool,
    /// The model's own, which a folder dropped on takes.
    own: bool,
    /// An object's class, which is placed where it is dropped on the canvas.
    places: bool,
}

/// A class's own window, where its values change, as an object window is for an instance.
struct ClassWindow {
    class: String,
    /// Its Statistics section is open or closed, once the user said so.
    statistics: Option<bool>,
    widening: crabsim_ui::inspector::Widening,
    /// Its values as last read, none until they are.
    values: Option<Result<Vec<AttributeView>, String>>,
    /// They are to be read, as when it opens and after the model changed.
    to_read: bool,
    /// The number of the last reading asked for, whose answer alone counts.
    read: u64,
    forms: HashMap<String, Form>,
    /// The field to give the keyboard once it is drawn, as when opened at a value.
    focus: Option<String>,
    /// The last change refused, shown at its field, with the change to make anyway while an agent
    /// holds the file, as an object window keeps its own.
    refused: Option<Refused>,
    /// Which groups of its values are open: none when it opens.
    folds: Folds,
    /// Failure profiles not applied when the values were last to be read again.
    unapplied: Unapplied,
    /// It opened to add an attribute of one's own, which waits for its values.
    adds_own: bool,
}

impl ClassWindow {
    fn new(class: String, focus: Option<String>) -> ClassWindow {
        ClassWindow { class, statistics: None, widening: Default::default(), values: None, to_read: true, read: 0, forms: HashMap::new(), focus, refused: None, folds: Folds::default(), unapplied: Unapplied::default(), adds_own: false }
    }
}


/// What a Reset with changes asks before it goes ahead.
#[derive(Clone)]
enum ResetAsk {
    /// Keeping changes is off, so Reset drops these.
    Drop(Vec<Change>),
    /// Keeping them was refused, such as while an agent holds the file.
    Keep(Vec<Change>, Refusal),
}

/// An object dragged on the canvas, before Init or after Reset, and the others selected with it,
/// which move by as much.
#[derive(Clone)]
struct Moving {
    id: u32,
    /// Where the object's centre was when the drag began, to put it back if the move is refused.
    from: Point,
    /// The object's centre less the pointer, in metres, so the object keeps where it was gripped.
    grip: Point,
    /// Whether the pointer has gone far enough for a drag rather than a click.
    dragged: bool,
    /// The other objects selected, each with where its centre was when the drag began.
    others: Vec<(u32, Point)>,
}

impl Moving {
    /// Every object moving, with where its centre was when the drag began.
    fn all(&self) -> Vec<(u32, Point)> {
        std::iter::once((self.id, self.from)).chain(self.others.iter().copied()).collect()
    }
}


/// Where objects were let go, by name, and where each was drawn before.
#[derive(Clone)]
struct Moved {
    /// The object gripped, which names the move.
    name: String,
    moves: Vec<(String, crabsim::Position)>,
    back: Vec<(String, Point)>,
}

/// How a change is made: as any, or as the user confirmed one that was refused.
#[derive(Clone, Copy, Default)]
struct How {
    /// Past an agent's claim.
    take_over: bool,
    /// Adopting the file as it is first, since it changed outside crabsim.
    adopt: bool,
    /// Before the changes that still wait, having been asked for before them.
    first: bool,
}

impl How {
    /// As the user confirmed what was refused for `refusal`.
    fn anyway(refusal: &Refusal) -> How {
        let adopt = matches!(refusal, Refusal::ChangedOutside(_));
        How { take_over: !adopt, adopt, first: true }
    }
}

/// What the window does with what came of a change, once it is saved or refused.
struct Then(Box<dyn FnOnce(&mut Ui) + Send>);

/// Makes a change to the open model away from the drawing thread (`Workspace::save_behind`), and
/// does `then` with what came of it some frames later. `what` names it if saving it breaks off.
fn save_change<T: Send + 'static, E: Send + 'static>(
    ui: &mut Ui,
    what: &str,
    first: bool,
    work: impl FnOnce(&mut Workspace) -> Result<T, E> + Send + 'static,
    then: impl FnOnce(&mut Ui, Result<T, E>) + Send + 'static,
) {
    let work = move |workspace: &mut Workspace| -> crabsim_ui::saving::Answer {
        let came = work(workspace);
        Box::new(Then(Box::new(move |ui: &mut Ui| {
            // One confirmed and made is no refusal any more.
            ui.save_refused = came.is_err() || ui.save_refused && !first;
            then(ui, came);
        })))
    };
    if first {
        ui.workspace.save_first(what, work);
    } else {
        ui.workspace.save_behind(what, work);
    }
}

/// Reads something of the open model by `work` away from the drawing thread
/// (`Workspace::read_behind`), and does `then` with it some frames later.
fn read_behind<T: Send + 'static>(ui: &mut Ui, work: impl FnOnce(&Workspace) -> T + Send + 'static, then: impl FnOnce(&mut Ui, T) + Send + 'static) {
    ui.workspace.read_behind(move |workspace| {
        let read = work(workspace);
        Box::new(Then(Box::new(move |ui: &mut Ui| then(ui, read))))
    });
}

/// Reads something of the folder's layouts away from the drawing thread.
fn read_layouts_behind(ui: &mut Ui, next: crabsim_ui::layouts::Next) {
    ui.workspace.read_results_behind(move |catalogue| {
        let read = crabsim_ui::layouts::read(catalogue, &next);
        Box::new(Then(Box::new(move |ui: &mut Ui| ui.layouts.came(read))))
    });
}

/// A DXF dropped on the window is added to the layout shown, or to a new one.
fn drop_a_drawing(mut dropped: MessageReader<bevy::window::FileDragAndDrop>, mut ui: ResMut<Ui>) {
    for drop in dropped.read() {
        let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = drop else { continue };
        let ending = path_buf.extension().map(|ending| ending.to_string_lossy().to_lowercase());
        if !matches!(ending.as_deref(), Some("dxf" | "dwg")) || !ui.workspace.has_folder() {
            continue;
        }
        show_place(&mut ui, Place::Layout);
        ui.layouts.begin_adding();
        ui.layouts.choose_path(&path_buf.display().to_string());
    }
}

/// Does `then` once every change asked for until now is saved or refused.
fn after_saving(ui: &mut Ui, then: impl FnOnce(&mut Ui) + Send + 'static) {
    ui.workspace.after_saving(Box::new(Then(Box::new(then))));
}

/// Takes in one change that is saved or refused by now, if any. Whether there was one.
fn take_saved(ui: &mut Ui) -> bool {
    let Some(saved) = ui.workspace.saved() else { return false };
    match saved.map(|answer| answer.downcast::<Then>()) {
        Ok(Ok(then)) => {
            (then.0)(ui);
            follow_libraries(ui);
        }
        Ok(Err(_)) => unreachable!("every change the window makes is answered by a `Then`"),
        Err(what) => {
            ui.save_refused = true;
            ui.chat.answering = None;
            ui.unsaved_moves.clear();
            ui.unsaved_adds.clear();
            ui.rebuild_scene = true;
            ui.build_error = Some(format!("{what} broke off, by an error in crabsim: look whether it happened, and make it again if it didn't"));
        }
    }
    // It says so in the window, which closing would take away, and so would another model.
    ui.closing &= !ui.save_refused;
    if ui.save_refused || asked_about_a_change(ui) {
        ui.opens_next = None;
    }
    if !ui.workspace.saving() {
        ui.save_refused = false;
    }
    true
}

/// Has the class shown and its window follow where a published draft has it, and a library whose
/// draft was thrown away no longer open for editing, whoever asked for it (issue 380).
fn follow_libraries(ui: &mut Ui) {
    let changed = ui.workspace.take_libraries_changed();
    let shown = [ui.class_selected.as_mut(), ui.class_window.as_mut().map(|window| &mut window.class)];
    for class in shown.into_iter().flatten() {
        if let Some((_, to)) = changed.moved.iter().find(|(from, _)| from == class) {
            class.clone_from(to);
        }
    }
    for library in &changed.discarded {
        ui.tree.opened.remove(library);
    }
    if let Some(published) = changed.published {
        // The newest versions are other ones now, which the tree marks.
        ui.tree.newest_read = None;
        ui.key_note = Some(published);
    }
}

/// Whether the user is asked about a change that was refused, the ones after it waiting.
fn asked_about_a_change(ui: &Ui) -> bool {
    ui.confirm_move.is_some() || ui.confirm_building.is_some() || matches!(ui.confirm_reset, Some(ResetAsk::Keep(..)))
}

/// Closes a window the user closes: the chat's own at once, and the main one, with which crabsim
/// ends, once every change is saved. One refused, or that needs an answer, keeps it open, since
/// closing it would lose the change unsaid.
fn close_windows(mut commands: Commands, mut ui: ResMut<Ui>, mut requests: MessageReader<WindowCloseRequested>, primary: Query<Entity, With<PrimaryWindow>>, session: Res<Session>) {
    for request in requests.read() {
        if primary.contains(request.window) {
            ui.closing = true;
            if table_window::may_have_changed(&ui) {
                let wall = ui.clock.elapsed();
                table_window::reset_and_keep(&mut ui, &session, wall);
            }
        } else if let Ok(mut window) = commands.get_entity(request.window) {
            window.try_despawn();
        }
    }
    if !ui.closing {
        return;
    }
    if asked_about_a_change(&ui) {
        ui.closing = false;
    } else if ui.confirm_line.is_some() || ui.confirm_macro.is_some() {
        // The rest of a macro waits for an answer, as before it was closed.
        ui.closing = false;
    } else if !ui.workspace.saving() && ui.pending_lines.is_empty() {
        write_codes_files(&mut ui);
        ui.code_writes.finish();
        for window in &primary {
            commands.entity(window).despawn();
        }
    }
}

/// How often the Status window reads the status again while it is open, quicker while a check
/// runs.
const STATUS_READ_AGAIN: Duration = Duration::from_secs(3);
const STATUS_READ_CHECKING: Duration = Duration::from_millis(500);

/// How long reading it may take before the tab says so.
const STATUS_BEHIND: Duration = Duration::from_millis(700);

/// How long the values several selected objects share are read before their window says so, those
/// of the objects selected before showing until then.
const SEVERAL_BEHIND: Duration = Duration::from_millis(200);

/// What the Results tab's Stations are sorted by, most first, or model order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Model,
    Busy,
    Full,
    Blocked,
    Idle,
    Failed,
}

/// A way of going back that waits for confirmation, and the time it goes to.
#[derive(Clone, Copy)]
enum GoingBack {
    To(SimTime),
    /// Stepping back, to the instant before the one on screen.
    Step(SimTime),
}

/// How close to a connect handle a press must be to grip it, in logical pixels.
const HANDLE_PIXELS: f64 = 9.0;
/// How close to a connection's line a click must be to select it, in logical pixels.
const CLICK_PIXELS: f64 = 6.0;
const PLACEHOLDER: Color = seen_through(look::PLACEHOLDER);
const HANDLE_COLOUR: Color = Color::srgb(0.45, 0.75, 1.0);
/// Objects matching a search.
const SEARCHED: Color = Color::srgb(0.95, 0.85, 0.3);
/// What an agent changed, lit for a moment.
const LIT: Color = Color::srgb(0.45, 0.95, 0.75);
/// How often the window draws while something lit fades.
const LIT_FRAME: Duration = Duration::from_millis(33);
/// The highlighted route in the Paths tab.
const ROUTE: Color = Color::srgb(1.0, 0.62, 0.2);
/// How long a dash of a route's step is that depends on the run, in metres.
const ROUTE_DASH: f32 = 0.3;
/// A weighted object's preferred successors in the Paths tab's Strategies view.
const PREFERRED: Color = Color::srgb(0.55, 0.9, 0.55);

/// A press that moves less than this, in logical pixels, is a click rather than a drag.
const CLICK_SLOP: f32 = 4.0;
const SELECTION: Color = Color::srgb(1.0, 1.0, 1.0);
/// How long a frame may judge objects against the hall. A few hundred take one frame.
const JUDGING: std::time::Duration = std::time::Duration::from_millis(4);
const MISFIT: Color = seen_through(look::MISFIT);
const BELT_DIRECTION: Color = seen_through(look::BELT_DIRECTION);
const STRAIGHT_WAY: Color = seen_through(look::STRAIGHT_WAY);
const TABLE_GRID: Color = seen_through(look::TABLE_GRID);

/// The model file open and the edit state, which a thread of its own watches while the window is
/// idle.
#[derive(Resource)]
struct WatchedFile(Arc<Mutex<Vec<PathBuf>>>);

/// How often the watcher looks at the open file while the window is idle.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// Wakes the window when the open model file's size or modified time changes, such as when an
/// agent edits it, or the edit state's does, such as when an agent claims a model, so a halted
/// window stays idle until then. While the window draws frames, it checks them itself, each frame.
fn watch_the_open_file(watched: Res<WatchedFile>, proxy: Res<EventLoopProxyWrapper>) {
    let file = watched.0.clone();
    let proxy = (**proxy).clone();
    std::thread::spawn(move || {
        let mut seen = None;
        loop {
            std::thread::sleep(WATCH_INTERVAL);
            let paths = file.lock().expect("the watched paths' lock is never poisoned").clone();
            let stamp: Vec<_> = paths.iter().map(|path| stamp_of(path)).collect();
            let stamp = Some(stamp);
            if stamp != seen {
                seen = stamp;
                if proxy.send_event(WinitUserEvent::WakeUp).is_err() {
                    return;
                }
            }
        }
    });
}

/// How long a shown claim may go unread, since it can end without the edit state file changing.
const CLAIMS_READ_AGAIN: Duration = Duration::from_secs(3);

/// A file's size and modified time, which change whenever it is written.
fn stamp_of(path: &std::path::Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(path).ok().map(|metadata| (metadata.len(), metadata.modified().ok()))
}

/// Notices that the open model file changed. With no run in progress the window uses the new
/// model at once, and otherwise it says that Reset will.
fn pick_up_changes(mut ui: ResMut<Ui>, session: Res<Session>, watched: Res<WatchedFile>) {
    let wall = ui.clock.elapsed();
    let ui = &mut *ui;
    {
        // The open code windows' files too, so one changed by an agent shows at once (spec issue
        // 339, F2).
        let code: Vec<PathBuf> = ui.code.windows.keys().iter().filter_map(|key| ui.workspace.code_path(key)).collect();
        let files: Vec<PathBuf> = ui.workspace.watched_file().into_iter().chain(ui.workspace.editing_file()).chain(code).chain(ui.workspace.watched_beside()).chain(ui.layouts.watched()).collect();
        let mut watching = watched.0.lock().expect("the watched paths' lock is never poisoned");
        if *watching != files {
            *watching = files;
        }
    }
    // A drag holds what it started on by its place in the model drawn, so what was saved
    // meanwhile waits until it is let go.
    if ui.moving.is_none() && ui.connecting.is_none() && ui.boxing.is_none() {
        let said = ui.key_note.clone();
        if take_saved(ui) {
            ui.view.commanded(wall);
        }
        if ui.workspace.take_cant_be_undone() {
            // After what else the change has to say, such as the lines a rename didn't reach.
            let note = ui.key_note.take().filter(|note| said.as_ref() != Some(note)).map(|note| format!("{note}. ")).unwrap_or_default();
            ui.key_note = Some(format!("{note}{}", crabsim_ui::history::CANT_BE_UNDONE));
        }
        if !ui.workspace.saving() && let Some(path) = ui.opens_next.take() {
            open_model(ui, &session, &path, wall);
        }
    }
    let change = ui.workspace.check();
    let changed = change.is_some();
    match change {
        Some(ModelChange::Changed) if ui.view.reloads_now() => {
            // What an agent's change touched lights up for a moment (spec issue 174, PR 2).
            let touched = ui.workspace.apply_pending();
            replace_session(ui, &session, false, wall);
            ui.view.light_up(&touched, ui.clock.elapsed());
            // Nothing else wakes an idle window while the light fades, and egui's delayed repaint
            // doesn't either: the event loop is woken for each frame, as the chat's agent wakes it.
            if !touched.is_empty() && let Some(waker) = ui.waker.clone() {
                std::thread::spawn(move || {
                    let until = std::time::Instant::now() + crabsim_ui::view::LIT_FOR;
                    while std::time::Instant::now() < until {
                        std::thread::sleep(LIT_FRAME);
                        waker();
                    }
                });
            }
        }
        Some(ModelChange::Changed) => {
            // An expectation added while it runs changes nothing that Reset would use.
            let differs = ui.workspace.pending_runs_differently();
            ui.view.set_model_changed(differs);
            ui.history = None;
            ui.view.commanded(wall);
        }
        Some(ModelChange::CantBeRead) => {
            ui.history = None;
            say_unread(ui);
            ui.view.commanded(wall);
        }
        None => {}
    }
    // The next change is made on the model as this one left it.
    if !asked_about_a_change(ui) {
        ui.workspace.save_next();
    }
    // The Validate window follows the file while it is open, and the layout the model stands in.
    let layout_changed = ui.layouts.take_read_anew();
    if (changed || layout_changed) && ui.validation.is_some() {
        ui.validate_again = true;
    }
    if ui.validate_again && !ui.workspace.saving() {
        validate(ui);
    }
}

/// A `LiveSession` holds a `Receiver`, which can be sent between threads but not shared.
#[derive(Resource)]
struct Session(Mutex<LiveSession>);

/// The entity drawing each object, by id, and the shade it shows, so only changes touch the ECS.
#[derive(Resource)]
struct Scene {
    entities: Vec<Entity>,
    drawn: Vec<Shade>,
    materials: HashMap<Shade, Handle<StandardMaterial>>,
}

#[derive(Component)]
struct WorldCamera;

/// Entities drawing MUs, each a square of a metre scaled to the MU's footprint, reused from frame
/// to frame: the first `shown` are visible.
#[derive(Resource)]
struct MuPool {
    entities: Vec<Entity>,
    shown: usize,
    /// A framed square for each of `theme::MU_COLOURS`, for the MU kinds in turn.
    meshes: Vec<Handle<Mesh>>,
    material: Handle<StandardMaterial>,
}

/// A square of a metre in an MU colour, framed in `theme::MU_FRAME` so it shows on any state's
/// colour (spec issue 297, PR 1), its colours as the mesh's own, so one material serves all.
fn mu_mesh(colour: theme::Rgb) -> Mesh {
    const INNER: f32 = 0.38;
    let linear = |rgb: theme::Rgb| Color::srgb_u8(rgb[0], rgb[1], rgb[2]).to_linear().to_f32_array();
    let mut positions = Vec::with_capacity(8);
    let mut colours = Vec::with_capacity(8);
    for (half, z, rgb) in [(0.5, 0.0, theme::MU_FRAME), (INNER, 0.001, colour)] {
        positions.extend([[-half, -half, z], [half, -half, z], [half, half, z], [-half, half, z]]);
        colours.extend([linear(rgb); 4]);
    }
    Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 8])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0]; 8])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colours)
        .with_inserted_indices(bevy::mesh::Indices::U32(vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]))
}

fn setup(
    mut commands: Commands,
    ui: Res<Ui>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut material_assets: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Projection::Orthographic(OrthographicProjection::default_3d()),
        Transform::from_xyz(0.0, 0.0, 100.0).looking_at(Vec3::ZERO, Vec3::Y),
        // The states' colours as `view::rgb` gives them, which their contrast is tested on, not
        // shifted by a tone curve.
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        WorldCamera,
    ));
    let materials: HashMap<Shade, Handle<StandardMaterial>> = SHADES
        .iter()
        .map(|&shade| {
            (shade, material_assets.add(StandardMaterial { base_color: shade_colour(shade), unlit: true, ..default() }))
        })
        .collect();
    let entities = spawn_objects(&mut commands, &ui.view, &mut meshes, &materials);
    let count = ui.view.objects().len();
    commands.insert_resource(Scene { entities, drawn: vec![Shade::Unknown; count], materials });
    commands.insert_resource(MuPool {
        entities: Vec::new(),
        shown: 0,
        meshes: theme::MU_COLOURS.iter().map(|&colour| meshes.add(mu_mesh(colour))).collect(),
        material: material_assets.add(StandardMaterial { base_color: Color::WHITE, unlit: true, ..default() }),
    });
}

/// An entity for each object of the view, unshaded. Objects of the same size share a mesh, and a
/// conveyor has one of its own, a band along its path.
fn spawn_objects(
    commands: &mut Commands,
    view: &ViewState,
    meshes: &mut Assets<Mesh>,
    materials: &HashMap<Shade, Handle<StandardMaterial>>,
) -> Vec<Entity> {
    let mut sizes: HashMap<(u64, u64), Handle<Mesh>> = HashMap::new();
    view.objects()
        .iter()
        .map(|object| {
            let (mesh, rotation) = match &object.shape {
                Some(shape) => (meshes.add(band_mesh(shape)), 0.0),
                None => {
                    let mesh = sizes
                        .entry((object.length.to_bits(), object.width.to_bits()))
                        .or_insert_with(|| meshes.add(Rectangle::new(object.length as f32, object.width as f32)))
                        .clone();
                    (mesh, object.rotation_degrees)
                }
            };
            let transform = Transform::from_xyz(object.centre.x as f32, object.centre.y as f32, 0.0).with_rotation(Quat::from_rotation_z((rotation as f32).to_radians()));
            // One whose class can't be worked out is only an outline (`draw_connections`).
            let shows = if view.placeholder(object.id).is_some() { Visibility::Hidden } else { Visibility::Inherited };
            commands.spawn((Mesh3d(mesh), MeshMaterial3d(materials[&Shade::Unknown].clone()), transform, shows)).id()
        })
        .collect()
}

/// A flat band as wide as a conveyor along its path, relative to its centre: two triangles
/// between each two points of its centreline.
fn band_mesh(shape: &crabsim_ui::view::Shape) -> Mesh {
    let half = shape.width / 2.0;
    let mut positions = Vec::with_capacity(shape.points.len() * 2);
    for point in &shape.points {
        let (sin, cos) = point.heading_degrees.to_radians().sin_cos();
        for sign in [1.0, -1.0] {
            positions.push([(point.at.x - sin * half * sign) as f32, (point.at.y + cos * half * sign) as f32, 0.0]);
        }
    }
    let count = positions.len();
    let mut indices = Vec::with_capacity(shape.points.len().saturating_sub(1) * 6);
    for piece in 0..shape.points.len().saturating_sub(1) as u32 {
        let (left, right, next_left, next_right) = (piece * 2, piece * 2 + 1, piece * 2 + 2, piece * 2 + 3);
        indices.extend([left, right, next_right, left, next_right, next_left]);
    }
    Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0]; count])
        .with_inserted_indices(bevy::mesh::Indices::U32(indices))
}

/// Draws the objects afresh after the view changed model or seed: the old entities and MUs go.
fn rebuild_scene(
    mut commands: Commands,
    mut ui: ResMut<Ui>,
    mut scene: ResMut<Scene>,
    mut pool: ResMut<MuPool>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if !ui.rebuild_scene {
        return;
    }
    ui.rebuild_scene = false;
    for entity in scene.entities.drain(..).chain(pool.entities.drain(..)) {
        commands.entity(entity).despawn();
    }
    pool.shown = 0;
    let entities = spawn_objects(&mut commands, &ui.view, &mut meshes, &scene.materials);
    scene.drawn = vec![Shade::Unknown; entities.len()];
    scene.entities = entities;
}

/// Reads every output waiting, every frame: past a backlog the session stops releasing.
fn drain_session(session: Res<Session>, mut ui: ResMut<Ui>) {
    let wall = ui.clock.elapsed();
    let session = session.0.lock().expect("the session lock is never poisoned");
    for output in session.outputs().try_iter() {
        ui.view.observe(&output, wall);
    }
    drop(session);
    write_codes_files(&mut ui);
}

/// Has the files that code wrote by now written away from the drawing thread, and says which
/// couldn't be.
fn write_codes_files(ui: &mut Ui) {
    let written = ui.view.take_written();
    if let Some(folder) = ui.workspace.models_folder() {
        ui.code_writes.give(folder, written, ui.waker.clone());
    }
    for failed in ui.code_writes.take_in() {
        let why = failed.why_not.unwrap_or_default();
        ui.build_error = Some(format!("The model's code couldn't write {}: {why}", failed.file));
    }
}

fn apply_shades(ui: Res<Ui>, mut scene: ResMut<Scene>, mut drawn: Query<&mut MeshMaterial3d<StandardMaterial>>) {
    let scene = &mut *scene;
    for object in ui.view.objects() {
        let id = object.id as usize;
        let shade = ui.view.shade(object.id);
        if scene.drawn[id] != shade {
            scene.drawn[id] = shade;
            if let Ok(mut material) = drawn.get_mut(scene.entities[id]) {
                material.0 = scene.materials[&shade].clone();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn canvas_input(
    mut ui: ResMut<Ui>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    buttons: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    scene: Res<Scene>,
    mut transforms: Query<&mut Transform>,
) {
    let Some(canvas) = ui.canvas else { return };
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let ui = &mut *ui;
    let Some(camera) = ui.camera else { return };
    let floor = |at: Vec2| camera.to_world(Point { x: (at.x - canvas.min.x) as f64, y: (at.y - canvas.min.y) as f64 }, size);
    // A handle or a line is as easy to hit however close the view is.
    let within = |pixels: f64| pixels / camera.pixels_per_metre;
    ui.pointer_floor = window.cursor_position().filter(|at| canvas.contains(egui::pos2(at.x, at.y))).map(floor);
    // With a layout alone on it, or something being placed under the model, the canvas is theirs:
    // a press reaches no object.
    if ui.layouts.alone().is_some() || ui.layouts.moving().is_some() {
        ui.press = ui.press.take().filter(|_| buttons.pressed(MouseButton::Left)).map(|(at, travelled)| (at, travelled + motion.delta.length()));
        if buttons.just_pressed(MouseButton::Left)
            && let Some(at) = ui.pointer_floor
        {
            if ui.layouts.hall_is_held() {
                ui.layouts.press(at, within(CLICK_PIXELS));
            }
            if ui.layouts.moving().is_some() || ui.layouts.holds() {
                ui.press = window.cursor_position().map(|at| (at, 0.0));
                ui.placing_from = Some(at);
                // The view stays where it is, or it would follow what is dragged.
                ui.camera_moved = true;
            }
        }
        if let (Some(from), Some(to)) = (ui.placing_from, window.cursor_position().map(floor))
            && motion.delta != Vec2::ZERO
        {
            if !ui.layouts.holds() {
                ui.layouts.move_by(Point { x: to.x - from.x, y: to.y - from.y });
            } else if ui.press.is_some_and(|(_, travelled)| travelled >= CLICK_SLOP) {
                // A click only chooses it.
                ui.layouts.drag(to);
            }
            ui.placing_from = Some(to);
        }
        // Let go over a panel too, as a drag of an object.
        if !buttons.pressed(MouseButton::Left) && ui.placing_from.take().is_some() {
            layout_windows::placed(ui);
        }
        ui.pointer_floor = None;
        pan_and_zoom(ui, canvas, &motion, &scroll, &buttons, &window);
        return;
    }
    // Ctrl held, or pressed or let go this frame, as a quick Ctrl+click can be.
    let control = [KeyCode::ControlLeft, KeyCode::ControlRight];
    let ctrl = keys.any_pressed(control) || keys.any_just_pressed(control) || keys.any_just_released(control);
    // Right-clicking an object, without moving, opens its menu. Moving pans instead.
    if buttons.just_pressed(MouseButton::Right) {
        ui.right_press = window.cursor_position().filter(|at| canvas.contains(egui::pos2(at.x, at.y))).map(|at| (at, 0.0));
    }
    if let Some((_, travelled)) = ui.right_press.as_mut() {
        *travelled += motion.delta.length();
    }
    if buttons.just_released(MouseButton::Right)
        && let Some((at, travelled)) = ui.right_press.take()
    {
        ui.canvas_menu = (travelled < CLICK_SLOP).then(|| ui.view.object_at(floor(at))).flatten().map(|id| (id, egui::pos2(at.x, at.y)));
    }
    if buttons.just_pressed(MouseButton::Left) && ui.confirm_move.is_none() {
        // Only a press on the canvas is the canvas's: one on a panel, which egui may not have
        // claimed yet when the pointer arrived and pressed within one frame, leaves it alone.
        ui.press = window.cursor_position().filter(|at| canvas.contains(egui::pos2(at.x, at.y))).map(|at| (at, 0.0));
        // Pressing on an object's connect handle starts a connection from it.
        ui.connecting = ui.press.filter(|_| ui.workspace.opened().is_some()).and_then(|(at, _)| ui.view.handle_at(floor(at), within(HANDLE_PIXELS)));
        // Pressing on empty canvas starts a rectangle to select with.
        ui.boxing = ui
            .press
            .filter(|_| ui.connecting.is_none())
            .map(|(at, _)| floor(at))
            .filter(|&at| ui.view.object_at(at).is_none() && ui.view.connection_at(at, within(CLICK_PIXELS)).is_none());
        // Before Init or after Reset, pressing on an object grips it, to move it.
        let movable = ui.view.reloads_now() && ui.workspace.opened().is_some() && ui.connecting.is_none() && !ctrl;
        ui.moving = ui.press.filter(|_| movable).and_then(|(at, _)| {
            let pointer = floor(at);
            let id = ui.view.object_at(pointer)?;
            let from = ui.view.objects()[id as usize].centre;
            // Gripping one of several selected moves them all.
            let selection = ui.view.selection();
            let others = if selection.len() > 1 && selection.contains(&id) {
                selection.iter().filter(|&&other| other != id).map(|&other| (other, ui.view.objects()[other as usize].centre)).collect()
            } else {
                Vec::new()
            };
            Some(Moving { id, from, grip: Point { x: from.x - pointer.x, y: from.y - pointer.y }, dragged: false, others })
        });
    }
    if let Some((_, travelled)) = ui.press.as_mut() {
        *travelled += motion.delta.length();
    }
    if let (Some(moving), Some((_, travelled)), Some(cursor)) = (ui.moving.as_mut(), ui.press, window.cursor_position())
        && travelled >= CLICK_SLOP
        && motion.delta != Vec2::ZERO
    {
        moving.dragged = true;
        let pointer = floor(cursor);
        let centre = Point { x: pointer.x + moving.grip.x, y: pointer.y + moving.grip.y };
        let (dx, dy) = (centre.x - moving.from.x, centre.y - moving.from.y);
        for (id, start) in moving.all() {
            let at = Point { x: start.x + dx, y: start.y + dy };
            ui.view.move_object(id, at);
            place_object(&scene, &mut transforms, id, at);
        }
        if moving.others.is_empty() {
            ui.view.select(Some(moving.id));
        }
    }
    // A connection dragged from a handle ends on the object let go over, if any.
    if !buttons.pressed(MouseButton::Left)
        && let Some(from) = ui.connecting.take()
    {
        ui.press = None;
        ui.boxing = None;
        let to = ui.pointer_floor.and_then(|at| ui.view.object_at(at)).filter(|&to| to != from);
        if let (Some(to), Some(pointer)) = (to, ui.pointer_floor) {
            ui.view.commanded(ui.clock.elapsed());
            let names = |id: u32| ui.view.objects()[id as usize].name.clone();
            // At a cross conveyor, the free side nearest where it was let go: on the one let go
            // over, and on the one dragged from, the side facing it.
            let side = |id: u32| ui.view.objects()[id as usize].sides.is_some().then(|| ui.view.free_side_near(id, pointer));
            let (from_side, to_side) = (side(from), side(to));
            if let Some(full) = [(from, from_side), (to, to_side)].into_iter().find(|(_, side)| *side == Some(None)).map(|(id, _)| names(id)) {
                ui.build_error = Some(format!("Connecting {} to {} didn't happen: every side of {full} has a connection already", names(from), names(to)));
            } else {
                let building = Building::Connect { from: names(from), to: names(to), from_side: from_side.flatten(), to_side: to_side.flatten() };
                build(ui, building);
            }
        }
    }
    // A release over a panel never reaches the canvas, so a drag ends whenever the button is up.
    if !buttons.pressed(MouseButton::Left)
        && let Some(moving) = ui.moving.take().filter(|moving| moving.dragged)
    {
        ui.press = None;
        ui.view.commanded(ui.clock.elapsed());
        save_move(ui, &moving);
    }
    // So does a rectangle, or it would stay on the canvas, such as when a press beside a window's
    // edge began one and resized the window too.
    if !buttons.pressed(MouseButton::Left) && !buttons.just_released(MouseButton::Left) {
        ui.press = None;
        ui.boxing = None;
    }
    if buttons.just_released(MouseButton::Left)
        && let Some((at, travelled)) = ui.press.take()
    {
        let started = ui.boxing.take();
        if let (Some(start), Some(end)) = (started, ui.pointer_floor)
            && travelled >= CLICK_SLOP
        {
            // A rectangle dragged on empty canvas selects every object inside it.
            ui.view.select_within(start, end);
        } else if travelled < CLICK_SLOP && ctrl {
            // Ctrl+click adds an object to the selection, or takes it away.
            if let Some(id) = ui.view.object_at(floor(at)) {
                ui.view.toggle(id);
            }
        } else if travelled < CLICK_SLOP {
            let pointer = floor(at);
            match ui.view.object_at(pointer) {
                Some(id) => {
                    ui.view.select(Some(id));
                    // A second click on the same object soon after opens its window.
                    let now = ui.clock.elapsed();
                    if ui.last_click.is_some_and(|(last, at)| last == id && now.saturating_sub(at) < DOUBLE_CLICK) {
                        open_window(ui, id);
                        ui.last_click = None;
                    } else {
                        ui.last_click = Some((id, now));
                    }
                }
                // Off every object, a click near a connection's line selects the connection.
                None => match ui.view.connection_at(pointer, within(CLICK_PIXELS)) {
                    Some(connection) => ui.view.select_connection(Some(connection)),
                    None => ui.view.select(None),
                },
            }
        }
    }
    pan_and_zoom(ui, canvas, &motion, &scroll, &buttons, &window);
}

/// Ends what a press began on the canvas that was a window's or a panel's after all, as one is that
/// comes in the frame the pointer arrives in. It would last until the pointer is back on the canvas,
/// and nothing saved is taken in meanwhile (`pick_up_changes`).
fn leave_the_press(mut ui: ResMut<Ui>) {
    if ui.boxing.is_some() || ui.connecting.is_some() || ui.moving.as_ref().is_some_and(|moving| !moving.dragged) {
        (ui.press, ui.boxing, ui.connecting) = (None, None, None);
        ui.moving.take_if(|moving| !moving.dragged);
    }
}

/// Pans the canvas by dragging with the right or middle button, and zooms it with the wheel.
fn pan_and_zoom(ui: &mut Ui, canvas: egui::Rect, motion: &AccumulatedMouseMotion, scroll: &AccumulatedMouseScroll, buttons: &ButtonInput<MouseButton>, window: &Window) {
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let Some(camera) = ui.camera.as_mut() else { return };
    // The left button selects with a rectangle on empty canvas, so panning is on the others.
    let dragging = [MouseButton::Right, MouseButton::Middle].iter().any(|&b| buttons.pressed(b));
    if dragging && motion.delta != Vec2::ZERO {
        camera.pan(Point { x: motion.delta.x as f64, y: motion.delta.y as f64 });
        ui.camera_moved = true;
    }
    let notches = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
    };
    // Only a scroll over the canvas zooms it: one over a panel or a window on top scrolls that.
    if notches != 0.0
        && !ui.over_egui
        && let Some(cursor) = window.cursor_position().filter(|at| canvas.contains(egui::pos2(at.x, at.y)))
    {
        let pointer = Point { x: (cursor.x - canvas.min.x) as f64, y: (cursor.y - canvas.min.y) as f64 };
        camera.zoom_at(1.15f64.powf(notches as f64), pointer, size);
        ui.camera_moved = true;
    }
}

/// Draws the object at `centre`, keeping its rotation.
fn place_object(scene: &Scene, transforms: &mut Query<&mut Transform>, id: u32, centre: Point) {
    if let Some(&entity) = scene.entities.get(id as usize)
        && let Ok(mut transform) = transforms.get_mut(entity)
    {
        transform.translation = Vec3::new(centre.x as f32, centre.y as f32, transform.translation.z);
    }
}

/// Saves where the user dragged the objects to the model file. The view draws them there already.
/// While an agent holds the file, or when it changed outside crabsim, it asks whether to move
/// them anyway, and any other refusal puts them back and says why.
fn save_move(ui: &mut Ui, moving: &Moving) {
    let (moves, back) = moving
        .all()
        .into_iter()
        .map(|(id, from)| {
            let object = &ui.view.objects()[id as usize];
            let z = ui.workspace.description().position(id).map_or(0.0, |position| position.z);
            ((object.name.clone(), crabsim::Position { x: object.centre.x, y: object.centre.y, z }), (object.name.clone(), from))
        })
        .unzip();
    let name = ui.view.objects()[moving.id as usize].name.clone();
    make_move(ui, Moved { name, moves, back }, How::default());
}

fn make_move(ui: &mut Ui, moved: Moved, how: How) {
    ui.unsaved_counted += 1;
    let number = ui.unsaved_counted;
    ui.unsaved_moves.push((number, moved.clone()));
    let moves = moved.moves.clone();
    let work = move |workspace: &mut Workspace| {
        if how.adopt {
            workspace.adopt().map_err(Refusal::Invalid)?;
        }
        workspace.move_instances(&moves, how.take_over)
    };
    save_change(ui, &format!("Moving {}", moved.name), how.first, work, move |ui, done| {
        ui.unsaved_moves.retain(|(unsaved, _)| *unsaved != number);
        match done {
            Ok(()) => {}
            // Drawn where they were let go while it asks.
            Err(refusal @ (Refusal::NotEditor(_) | Refusal::ChangedOutside(_))) => ui.confirm_move = Some((moved, refusal)),
            Err(refusal) => {
                put_back(ui, &moved);
                ui.build_error = Some(format!("{} wasn't moved: {refusal}", moved.name));
            }
        }
    });
}

/// Draws objects whose move came to nothing where they were before, but for those moved again
/// since.
fn put_back(ui: &mut Ui, moved: &Moved) {
    draw_at(ui, moved.back.iter().map(|(name, from)| (name.as_str(), *from)).collect());
    draw_unsaved_moves(ui);
    // Nothing else says so to the objects' entities.
    ui.rebuild_scene = true;
}

/// Draws the objects moved and not saved yet where they were let go, in a view made of the file.
fn draw_unsaved_moves(ui: &mut Ui) {
    let asked = ui.confirm_move.iter().map(|(moved, _)| moved.clone());
    let unsaved: Vec<Moved> = asked.chain(ui.unsaved_moves.iter().map(|(_, moved)| moved.clone())).collect();
    for moved in &unsaved {
        draw_at(ui, moved.moves.iter().map(|(name, to)| (name.as_str(), Point { x: to.x, y: to.y })).collect());
    }
}

fn draw_at(ui: &mut Ui, places: HashMap<&str, Point>) {
    let found: Vec<(u32, Point)> = ui.view.objects().iter().filter_map(|object| Some((object.id, *places.get(object.name.as_str())?))).collect();
    for (id, centre) in found {
        ui.view.move_object(id, centre);
    }
}

/// Points the Bevy camera so that the view camera's centre sits in the middle of the canvas. The
/// camera covers the whole window, and the panels cover the rest.
fn place_camera(
    mut ui: ResMut<Ui>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<WorldCamera>>,
) {
    let Some(canvas) = ui.canvas else { return };
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    if size.x < 1.0 || size.y < 1.0 {
        return;
    }
    if !ui.camera_moved {
        // Drawings are fitted only where there is no model: under one they may be far larger.
        let drawings = if ui.layouts.alone().is_some() || ui.view.objects().is_empty() { ui.layouts.extent(None) } else { None };
        let fitted = ViewCamera::fitting(drawings.unwrap_or_else(|| ui.view.bounds()), size);
        if ui.camera != Some(fitted) {
            ui.camera = Some(fitted);
        }
    }
    let Some(view_camera) = ui.camera else { return };
    let (mut transform, mut projection) = camera.into_inner();
    let ppm = view_camera.pixels_per_metre;
    let offset = Vec2::new(
        (canvas.center().x - window.width() / 2.0) / ppm as f32,
        -(canvas.center().y - window.height() / 2.0) / ppm as f32,
    );
    let at = Vec2::new(view_camera.centre.x as f32, view_camera.centre.y as f32) - offset;
    if transform.translation.truncate() != at {
        transform.translation = at.extend(100.0);
    }
    if let Projection::Orthographic(ortho) = &mut *projection {
        let scale = (1.0 / ppm) as f32;
        if ortho.scale != scale {
            ortho.scale = scale;
        }
    }
}

/// Asks the session for a full state when the view wants one for the inspector.
fn request_details(session: Res<Session>, mut ui: ResMut<Ui>) {
    let wall = ui.clock.elapsed();
    // An open Performance window has the session report how fast it computes.
    if ui.performance_open != ui.performance_asked {
        let sent = session.0.lock().expect("the session lock is never poisoned").set_performance(ui.performance_open);
        ui.performance_asked = ui.performance_open;
        if let Err(error) = sent {
            ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
        }
    }
    // An open log window keeps code's lines coming while a run races with animation off.
    let log_shown = ui.bottom.showing(DockTab::Log);
    if log_shown != ui.log_while_racing {
        let sent = session.0.lock().expect("the session lock is never poisoned").set_log_while_racing(log_shown);
        ui.log_while_racing = log_shown;
        if let Err(error) = sent {
            ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
        }
    }
    if ui.view.wants_state(wall) {
        let sent = session.0.lock().expect("the session lock is never poisoned").request_state();
        ui.view.state_requested(wall);
        if let Err(error) = sent {
            ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
        }
    }
}


/// Draws each MU, when the view state says MUs are shown, as a rectangle of its footprint where it
/// is, the same shape wherever it is, reusing the entities from the frame before. Only what
/// changed touches the ECS.
fn place_mus(
    mut commands: Commands,
    ui: Res<Ui>,
    mut pool: ResMut<MuPool>,
    mut drawn: Query<(&mut Transform, &mut Visibility, &mut Mesh3d)>,
) {
    let markers = ui.camera.map(|camera| ui.view.mu_markers(&camera)).unwrap_or_default();
    let pool = &mut *pool;
    for (index, marker) in markers.iter().enumerate() {
        let wanted = Transform {
            // A carried MU a little above its carrier (ADR 0036), at most 16 levels up, all under
            // the outlines drawn over MUs from 0.22 (lit, the visual cursor, the box select).
            translation: Vec3::new(marker.at.x as f32, marker.at.y as f32, 0.2 + 0.001 * marker.depth.min(16) as f32),
            rotation: Quat::from_rotation_z((marker.rotation_degrees as f32).to_radians()),
            // A little short of its footprint, so MUs closed up still show apart.
            scale: Vec3::new((marker.length as f32 * 0.94).max(0.05), (marker.width as f32 * 0.94).max(0.05), 1.0),
        };
        // Its MU class's colour, by its kind.
        let mesh = &pool.meshes[marker.kind % pool.meshes.len()];
        match pool.entities.get(index) {
            Some(&entity) => {
                if let Ok((mut transform, mut visibility, mut drawn_mesh)) = drawn.get_mut(entity) {
                    if drawn_mesh.0 != *mesh {
                        drawn_mesh.0 = mesh.clone();
                    }
                    if *transform != wanted {
                        *transform = wanted;
                    }
                    if *visibility != Visibility::Inherited {
                        *visibility = Visibility::Inherited;
                    }
                }
            }
            None => {
                let entity = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(pool.material.clone()), wanted)).id();
                pool.entities.push(entity);
            }
        }
    }
    for &entity in pool.entities.iter().take(pool.shown).skip(markers.len()) {
        if let Ok((_, mut visibility, _)) = drawn.get_mut(entity) {
            *visibility = Visibility::Hidden;
        }
    }
    pool.shown = markers.len();
}
/// Finds the objects that don't fit in the hall as they are drawn now: every one after a change of
/// the model or the hall, and otherwise only those dragged.
fn judge_the_hall(mut ui: ResMut<Ui>) {
    let ui = &mut *ui;
    let drawn = crabsim_ui::hall::Drawn {
        model: ui.workspace.model(),
        description: ui.workspace.description(),
        objects: ui.view.objects(),
        generation: ui.model_generation,
        can_be_judged: ui.workspace.flaws().is_none(),
    };
    ui.out_of_place.follow(drawn, &ui.layouts, JUDGING);
}

fn draw_connections(mut gizmos: Gizmos, ui: Res<Ui>) {
    for (start, end) in ui.view.top().grids() {
        gizmos.line(Vec3::new(start.x as f32, start.y as f32, 0.05), Vec3::new(end.x as f32, end.y as f32, 0.05), TABLE_GRID);
    }
    // Each conveyor's direction, along its middle.
    for (start, end) in ui.view.top().belt_directions() {
        gizmos.arrow(Vec3::new(start.x as f32, start.y as f32, 0.05), Vec3::new(end.x as f32, end.y as f32, 0.05), BELT_DIRECTION).with_tip_length(0.3);
    }
    // Each cross conveyor's outline, so it stands out from the conveyors it meets in the same
    // colour, its entries and exits, and its ways straight across.
    for object in ui.view.objects().iter().filter(|object| object.sides.is_some()) {
        let outline = object.outline(0.0);
        gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| Vec3::new(point.x as f32, point.y as f32, 0.05)), BELT_DIRECTION);
    }
    // Each Indexing table as a ring, with its places round it, those it loads or unloads at ringed
    // twice.
    for (centre, radius) in ui.view.top().table_rings() {
        gizmos.circle(Isometry3d::from_translation(Vec3::new(centre.x as f32, centre.y as f32, 0.05)), radius as f32, BELT_DIRECTION);
    }
    for (spot, radius, role) in ui.view.top().table_places() {
        let at = Vec3::new(spot.x as f32, spot.y as f32, 0.05);
        gizmos.circle(Isometry3d::from_translation(at), radius as f32, STRAIGHT_WAY);
        if role != crabsim_ui::view::PlaceRole::Work {
            gizmos.circle(Isometry3d::from_translation(at), (radius * 0.8) as f32, BELT_DIRECTION);
        }
    }
    for (start, end) in ui.view.top().straight_ways() {
        gizmos.line(Vec3::new(start.x as f32, start.y as f32, 0.04), Vec3::new(end.x as f32, end.y as f32, 0.04), STRAIGHT_WAY);
    }
    for (start, end) in ui.view.top().side_arrows() {
        let tip = (((end.x - start.x).powi(2) + (end.y - start.y).powi(2)).sqrt() * 0.6) as f32;
        gizmos.arrow(Vec3::new(start.x as f32, start.y as f32, 0.05), Vec3::new(end.x as f32, end.y as f32, 0.05), BELT_DIRECTION).with_tip_length(tip);
    }
    // An object whose class can't be worked out, as a dashed outline.
    for &(id, _) in ui.view.placeholders() {
        for (start, end) in ui.view.objects()[id as usize].dashed_outline() {
            gizmos.line(Vec3::new(start.x as f32, start.y as f32, 0.05), Vec3::new(end.x as f32, end.y as f32, 0.05), PLACEHOLDER);
        }
    }
    for connection in ui.view.connections() {
        let start = Vec3::new(connection.start.x as f32, connection.start.y as f32, 0.0);
        let end = Vec3::new(connection.end.x as f32, connection.end.y as f32, 0.0);
        gizmos.arrow(start, end, CONNECTION).with_tip_length(0.4);
    }
    // What doesn't fit in the hall, close around it, inside the outline of what is selected.
    for object in ui.out_of_place.ids().filter_map(|id| ui.view.objects().get(id as usize)) {
        let outline = object.outline(0.0);
        gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| Vec3::new(point.x as f32, point.y as f32, 0.06)), MISFIT);
    }
    for &id in ui.view.selection() {
        let outline = ui.view.objects()[id as usize].outline(0.15);
        let corner = |point: Point| Vec3::new(point.x as f32, point.y as f32, 0.1);
        gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| corner(point)), SELECTION);
    }
    if let (Some(start), Some(end)) = (ui.boxing, ui.pointer_floor) {
        let corners = [start, Point { x: end.x, y: start.y }, end, Point { x: start.x, y: end.y }, start];
        gizmos.linestrip(corners.map(|point| Vec3::new(point.x as f32, point.y as f32, 0.3)), HANDLE_COLOUR);
    }
    let at = |point: Point, z: f32| Vec3::new(point.x as f32, point.y as f32, z);
    if let Some((from, to)) = ui.view.selected_connection()
        && let Some(connection) = ui.view.connections().iter().find(|connection| connection.from == from && connection.to == to)
    {
        gizmos.arrow(at(connection.start, 0.1), at(connection.end, 0.1), SELECTION).with_tip_length(0.5);
    }
    // The visual selection's cursor, where the next move starts.
    if ui.keys.visual()
        && let Some(object) = ui.cursor.and_then(|id| ui.view.objects().get(id as usize))
    {
        let outline = object.outline(0.3);
        gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| Vec3::new(point.x as f32, point.y as f32, 0.25)), HANDLE_COLOUR);
    }
    // What an agent changed, lit for a moment and fading.
    for (id, left) in ui.view.lit(ui.clock.elapsed()) {
        if let Some(object) = ui.view.objects().get(id as usize) {
            let outline = object.outline(0.45);
            gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| Vec3::new(point.x as f32, point.y as f32, 0.22)), LIT.with_alpha(left));
        }
    }
    // What a search found.
    for &id in &ui.search.0 {
        if let Some(object) = ui.view.objects().get(id as usize) {
            let outline = object.outline(0.35);
            gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| Vec3::new(point.x as f32, point.y as f32, 0.2)), SEARCHED);
        }
    }
    // The Paths tab's highlighted route, and each weighted object's preferred successors.
    let between = |from: u32, to: u32| ui.view.connections().iter().find(|connection| connection.from == from && connection.to == to).copied();
    if let Some(route) = ui.paths.highlighted() {
        for pair in route.windows(2) {
            let Some(connection) = between(pair[0], pair[1]) else { continue };
            let (start, end) = (at(connection.start, 0.15), at(connection.end, 0.15));
            if ui.paths.depends_on_run(pair[0], pair[1]).is_some() {
                // Dashed: MUs take this step only when the run lets a rule's line hold.
                let length = start.distance(end);
                let dashes = (length / ROUTE_DASH).floor().max(1.0) as usize;
                for dash in (0..dashes).step_by(2) {
                    let (a, b) = (dash as f32 / dashes as f32, (dash + 1) as f32 / dashes as f32);
                    gizmos.line(start.lerp(end, a), start.lerp(end, b), ROUTE);
                }
                let tip = start.lerp(end, (1.0 - 0.5 / length.max(0.5)).max(0.0));
                gizmos.arrow(tip, end, ROUTE).with_tip_length(0.5);
            } else {
                gizmos.arrow(start, end, ROUTE).with_tip_length(0.5);
            }
        }
        for &id in route {
            let outline = ui.view.objects()[id as usize].outline(0.25);
            gizmos.linestrip(outline.iter().chain(outline.first()).map(|&point| at(point, 0.15)), ROUTE);
        }
    }
    if ui.paths.strategies_on
        && let Some(Overlay { strategies, .. }) = &ui.overlay
    {
        for (from, strategy) in strategies.iter().enumerate() {
            let Some(strategy) = strategy.as_ref().filter(|strategy| strategy.weighted) else { continue };
            for &(to, place) in &strategy.places {
                if let (1, Some(connection)) = (place, between(from as u32, to)) {
                    // Three lines side by side read as one thick arrow.
                    for offset in [-0.04, 0.0, 0.04] {
                        let shift = |point: Point| Point { x: point.x + offset, y: point.y + offset };
                        gizmos.arrow(at(shift(connection.start), 0.12), at(shift(connection.end), 0.12), PREFERRED).with_tip_length(0.45);
                    }
                }
            }
        }
    }
    let Some(camera) = ui.camera else { return };
    let radius = (HANDLE_PIXELS / camera.pixels_per_metre) as f32 * 0.6;
    // The handle of the object under the pointer, or of the one a connection is dragged from.
    let hovered = ui.connecting.or_else(|| {
        let pointer = ui.pointer_floor?;
        ui.view.object_at(pointer).or_else(|| ui.view.handle_at(pointer, HANDLE_PIXELS / camera.pixels_per_metre))
    });
    if let Some(handle) = hovered.and_then(|id| ui.view.handle_of(id)) {
        gizmos.circle(Isometry3d::from_translation(at(handle, 0.2)), radius, HANDLE_COLOUR);
        if ui.connecting.is_some()
            && let Some(pointer) = ui.pointer_floor
        {
            gizmos.arrow(at(handle, 0.2), at(pointer, 0.2), HANDLE_COLOUR).with_tip_length(0.4);
        }
    }
}

fn panels(mut contexts: EguiContexts, mut ui: ResMut<Ui>, session: Res<Session>, proxy: Res<EventLoopProxyWrapper>) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    style_context(&ctx, ui.theme);
    if ui.waker.is_none() {
        let proxy = (**proxy).clone();
        let waker: Waker = Arc::new(move || {
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        });
        ui.workspace.set_waker(waker.clone());
        ui.waker = Some(waker);
    }
    // What the chat's agent sent since the last frame, and its requests as cards.
    if ui.workspace.poll_chat() | ui.workspace.sync_requests() {
        ctx.request_repaint();
    }
    // Objects still to be judged against the hall, a few in each frame.
    if ui.out_of_place.unfinished() {
        ctx.request_repaint();
    }
    // The runs the agent started, for their progress bars, read again each second while they go
    // on (spec issue 174, PR 6).
    let (runs_changed, runs_going) = ui.workspace.sync_runs(std::time::Instant::now());
    if runs_changed {
        ctx.request_repaint();
    }
    if runs_going {
        ctx.request_repaint_after(crabsim_ui::workspace::RUN_READ_EVERY);
    }

    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new().layer_id(egui::LayerId::background()).max_rect(ctx.viewport_rect()),
    );
    let ui = &mut *ui;
    let wall = ui.clock.elapsed();
    status_came(ui, &session, wall);
    layout_windows::follow(ui);
    // The keyboard (spec issue 99): every key is a command unless a widget has the keyboard or a
    // dialog is open. Keys are taken before anything is drawn, so egui's own handling of Tab,
    // Space or Enter never sees them, and its Ctrl zoom of the whole window is off: Ctrl + and -
    // zoom the canvas.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    let dialog_open = a_dialog_is_open(&ctx, ui);
    // Esc in a field only gives the keyboard back to the canvas: egui has already taken it from
    // the field, so the canvas mustn't read that Esc as unselecting too.
    let left_a_field = ui.field_had_keyboard && ctx.input(|input| input.key_pressed(egui::Key::Escape));
    // Esc in the chat stops the agent while it works, the cursor staying in the chat, and
    // otherwise gives the keys back to the canvas, as in any field. Out in its own window, that
    // window's keys are its own (`chat_in_window`).
    if ui.chat.docked() && ui.chat.had_keyboard && !dialog_open && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        let working = ui.workspace.chat().is_some_and(|chat| chat.conversation().working());
        if ChatPanel::escape(working) == Escape::Stop {
            stop_the_agent(ui);
            ui.chat.want_keyboard();
        }
    }
    // Esc lets go of what is dragged from the Libraries panel, before the canvas reads it.
    if ui.dragging.is_some() && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ui.dragging = None;
    }
    // Ctrl K opens the palette from anywhere but a dialog, or closes it.
    if !dialog_open && ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
        ui.palette.toggle();
    }
    let keyboard_free = !dialog_open && !left_a_field && ctx.memory(|memory| memory.focused().is_none());
    let key_request = if keyboard_free {
        let typed = read_keys(&ctx);
        // egui has already read Tab and the arrows as moves of the keyboard to another widget,
        // which happen as the widgets are drawn: they're the canvas's keys, so that's called off.
        ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        let commands: Vec<Command> = typed.into_iter().flat_map(|key| ui.keys.press(key)).collect();
        if !commands.is_empty() {
            ui.key_note = None;
        }
        let mut asked = None;
        for command in commands {
            asked = run_key(&ctx, ui, &session, command, wall).or(asked);
        }
        asked
    } else {
        None
    };
    // Esc in a field gives the keyboard back to the canvas.
    if !keyboard_free && ctx.input(|input| input.key_pressed(egui::Key::Escape)) && !dialog_open
        && let Some(focused) = ctx.memory(|memory| memory.focused()) {
            ctx.memory_mut(|memory| memory.surrender_focus(focused));
        }
    // What the palette asked for last frame, as its key would.
    let key_request = match ui.palette_chosen.take() {
        Some(enter) => palette_asked(&ctx, ui, &session, enter, wall).or(key_request),
        None => key_request,
    };
    // Steps asked for with a count go one a frame, each once the one before allows it.
    let key_request = key_request.or_else(|| pending_step(ui));
    // The next line of a macro that holds window commands.
    let key_request = match key_request {
        Some(request) => Some(request),
        // Each is read on the model as the one before left it.
        None if ui.confirm_line.is_none() && ui.confirm_macro.is_none() && !ui.workspace.saving() => match ui.pending_lines.pop_front() {
            Some(line) => {
                if std::mem::take(&mut ui.to_group) && !ui.grouping {
                    ui.workspace.begin_group();
                    ui.grouping = true;
                }
                run_line(ui, &session, &line, wall)
            }
            None => {
                // The macro's last line has gone: what follows is its own step of undo again.
                if std::mem::take(&mut ui.grouping) {
                    ui.workspace.end_group();
                }
                None
            }
        },
        None => None,
    };
    // The open model's history, for the History panel, read again after anything that may change it.
    // A change being saved holds the locks these reads would wait for, and changes what they say.
    let being_saved = ui.workspace.being_saved();
    if ui.left.open == Some(Place::History) && ui.history.is_none() && ui.workspace.opened().is_some() && !being_saved {
        ui.history = Some(ui.workspace.history());
    }
    // The runs, for the Runs tab, and the run or experiment it shows, read again every few seconds
    // on frames drawn anyway, and quickly while any shown is still going, which wakes the window.
    // A run that ended is read once and kept.
    if ui.bottom.showing(DockTab::Runs) {
        let again = if ui.runs.going() { STATUS_READ_CHECKING } else { STATUS_READ_AGAIN };
        let due = ui.runs_read.is_none_or(|read| wall.saturating_sub(read) >= again);
        if due || ui.runs.rows.is_none() {
            ui.runs.rows = Some(ui.workspace.runs());
        }
        if ui.runs.unread() || (due && ui.runs.wants_reading()) {
            match ui.runs.shown.clone() {
                Some(Shown::Run(id)) => {
                    // Away from the drawing thread, as every file its code read is looked at.
                    let ended = ui.runs.ended_of(&id);
                    if let Some(question) = ui.runs.ask(&id) {
                        ui.workspace.read_results_behind(move |catalogue| {
                            let read = StoredRun::read(catalogue, &id, ended);
                            Box::new(Then(Box::new(move |ui: &mut Ui| ui.runs.read_run(question, read))))
                        });
                    }
                }
                Some(Shown::Experiment(id)) => ui.runs.table = Some(ui.workspace.experiment_table(&id)),
                None => {}
            }
        }
        if due {
            ui.runs_read = Some(wall);
        }
        if ui.runs.going() {
            ctx.request_repaint_after(STATUS_READ_CHECKING);
        }
    }
    // Where the open model stands, for the Status window, read again every few seconds while it
    // is open, on frames drawn anyway, and quickly while a check runs, which wakes the window.
    // The verdict badges on the canvas read it too, while they show.
    // So does Results, beside the figures of the scenario played.
    let compares = ui.bottom.showing(DockTab::Results) && ui.workspace.playing().is_some();
    // And the windows of objects and classes, beside their figures.
    let expects = !ui.windows.is_empty() || ui.class_window.is_some();
    if (ui.bottom.showing(DockTab::MustDo) || ui.verdicts.on() || compares || expects) && ui.workspace.opened().is_some() {
        let checking = matches!(&ui.status, Some((Ok(status), _)) if status.checking());
        let again = if checking { STATUS_READ_CHECKING } else { STATUS_READ_AGAIN };
        if ui.status.as_ref().is_none_or(|(_, read)| wall.saturating_sub(*read) >= again) && ui.workspace.status_asked_for().is_none() {
            ui.workspace.ask_status();
        }
        // What each badged line is about, from the run that judged it, read once a run.
        if ui.verdicts.on()
            && let Some((Ok(status), _)) = &ui.status
        {
            for run in ui.verdicts.unread(&status.expectations) {
                // Empty until it comes, so that it is asked for once.
                ui.verdicts.judged.insert(run.clone(), HashMap::new());
                ui.workspace.read_results_behind(move |catalogue| {
                    let judged = crabsim_ui::badges::read_judged(catalogue, &run).unwrap_or_default();
                    Box::new(Then(Box::new(move |ui: &mut Ui| {
                        ui.verdicts.judged.insert(run, judged);
                    })))
                });
            }
        }
        // Worked out for longer than a glance, the tab says that what it shows may be older.
        let asked_for = ui.workspace.status_asked_for();
        ui.status_tab.behind = asked_for.is_some_and(|asked| asked >= STATUS_BEHIND);
        if asked_for.is_some() && !ui.status_tab.behind {
            ctx.request_repaint_after(STATUS_BEHIND);
        }
        if matches!(&ui.status, Some((Ok(status), _)) if status.checking()) {
            ctx.request_repaint_after(STATUS_READ_CHECKING);
        }
    }
    judge_layout_rules(&ctx, ui);
    read_orders_in_scenarios(ui);
    // The macros, read again when their file changes.
    if let Some(file) = ui.workspace.macros_file() {
        let stamp = stamp_of(&file);
        if ui.macros_stamp.is_none() || stamp != ui.macros_stamp {
            ui.macros = ui.workspace.macros().unwrap_or_default();
            ui.macros_stamp = stamp.or(Some((0, None)));
        }
    }
    // Who holds each model, for the marker and the Editing tab, read whenever the edit state
    // changes and when a tab opens. A claim also ends without the file changing, when its agent's
    // process ends or it times out, which only reading finds out. So while a claim is shown it's
    // read again every few seconds, on frames drawn anyway: an idle window isn't woken for it.
    if ui.workspace.has_folder() && !being_saved {
        let stamp = ui.workspace.editing_file().and_then(|file| stamp_of(&file));
        let claims_shown = matches!(&ui.editors, Some(Ok(editors)) if editors.files.iter().any(|file| file.claim.is_some()));
        let stale = claims_shown && wall.saturating_sub(ui.editors_read) >= CLAIMS_READ_AGAIN;
        if ui.editors.is_none() || stamp != ui.editors_stamp || stale {
            ui.editors = Some(ui.workspace.editors());
            ui.editors_stamp = ui.workspace.editing_file().and_then(|file| stamp_of(&file));
            ui.editors_read = wall;
        }
    }
    let mut request = None;
    let mut top_asked = TopAsk::default();
    let top = egui::Panel::top("top bar").show(&mut root, |panel| {
        let Ui { view, workspace, jump_text, seed_text, period_text, end_text, keep_changes, chat, .. } = &mut *ui;
        let texts = BarTexts { jump: jump_text, seed: seed_text, period: period_text, end: end_text };
        request = top_bar(panel, view, workspace, texts, keep_changes, chat.shown(), &mut top_asked);
    });
    if top_asked.chat && ui.chat.toggle() {
        open_the_chat(ui);
        ui.chat.want_keyboard();
    }
    if top_asked.palette && !ui.palette.is_open() {
        ui.palette.toggle();
    }
    // A model chosen from the model menu goes the way of one clicked in the models panel.
    let menu_chosen = top_asked.open.take();
    let mut bottom_of_bars = top.response.rect.bottom();
    // The notices, one strip under the bar, the most urgent first: an error, a breakpoint, the
    // folder, an agent's claim on the open model, Rust wanted and the model file changed.
    let marker = ui.workspace.opened().and_then(|path| ui.editors.as_ref()?.as_ref().ok()?.marker(path));
    let banner = ui.workspace.banner().map(str::to_string);
    let rust_wanted = ui.workspace.rust_wanted();
    let model_changed = ui.view.model_changed();
    let break_hit = ui.view.break_hit();
    let error = ui.view.error().map(str::to_string);
    let mut rust_answer = None;
    let building = ui.workspace.building().map(|what| what.join(" and "));
    let run_wants_rust = ui.run_waits.as_ref().is_some_and(|(_, waits)| *waits == WaitsFor::Rust && !ui.workspace.builds_first().is_empty()).then(|| ui.workspace.builds_first().join(" and "));
    let mut dont_run = false;
    let mut next_hook = false;
    if error.is_some() || break_hit.is_some() || banner.is_some() || marker.is_some() || rust_wanted.is_some() || model_changed || building.is_some() || run_wants_rust.is_some() {
        let strip = egui::Panel::top("notices").frame(egui::Frame::new().fill(c32(pal().panel))).show(&mut root, |panel| {
            panel.spacing_mut().item_spacing.y = 0.0;
            if let Some(error) = &error {
                notice(panel, pal().notices.error, |row| error_banner(row, error, ui.view.run_failed()));
            }
            if let Some(hit) = break_hit {
                let (function, at, mu) = break_words(&ui.view, &ui.workspace, hit);
                notice(panel, pal().notices.breakpoint, |row| {
                    row.horizontal(|row| {
                        let words = format!("Halted at a breakpoint at {}: {function}{at}{mu}.", format_time(hit.time));
                        row.colored_label(c32(pal().notice_text), words);
                        next_hook = row.button("Next hook").on_hover_text("Go on to the next call of any code, and halt there").clicked();
                    });
                });
            }
            if let Some(banner) = &banner {
                notice(panel, pal().notices.folder, |row| {
                    row.colored_label(c32(pal().notice_text), banner.as_str());
                });
            }
            if let Some(marker) = &marker {
                notice(panel, pal().notices.claim, |row| {
                    row.colored_label(c32(pal().notice_text), marker.as_str());
                });
            }
            if let Some(what) = &building {
                notice(panel, pal().notices.changed, |row| {
                    row.horizontal_wrapped(|row| {
                        spinner(row);
                        let doing = if ui.workspace.installing_rust_to_build() { "Installing Rust, which takes a few minutes, to build" } else { "Building" };
                        let waits = if ui.run_waits.is_some() { ". The run starts once it is built." } else { "." };
                        row.colored_label(c32(pal().notice_text), format!("{doing} the code of {what}, which the model calls{waits}"));
                        if ui.run_waits.is_some() {
                            dont_run = row.button("Don't run").on_hover_text("The build goes on, and nothing starts after it").clicked();
                        }
                    });
                });
            }
            let wish = match (&run_wants_rust, &rust_wanted) {
                (Some(what), _) => Some((format!("The run needs the code of {what} built, and that needs"), "Install it, build the code and start the run", "Nothing is built or started")),
                (None, Some(agent)) => Some((format!("{agent} wants to build code for a model, which needs"), "Install it when the agent next builds code in this models folder", "Hide this until crabsim starts again; the agent stays refused")),
                (None, None) => None,
            };
            if let Some((who, here, not_now)) = wish {
                notice(panel, pal().notices.rust, |row| {
                    row.horizontal_wrapped(|row| {
                        let words = format!(
                            "{who} Rust {} from static.rust-lang.org (about {} MB, checked by crabsim).",
                            crabsim_catalogue::rust::RUST_VERSION,
                            crabsim_catalogue::rust::download_megabytes()
                        );
                        row.colored_label(c32(pal().notice_text), words);
                        if row.button("Allow for this folder").on_hover_text(here).clicked() {
                            rust_answer = Some(Some(false));
                        }
                        if row.button("Allow for good").on_hover_text("Install it, and let every models folder build code with it").clicked() {
                            rust_answer = Some(Some(true));
                        }
                        if row.button("Not now").on_hover_text(not_now).clicked() {
                            rust_answer = Some(None);
                        }
                    });
                });
            }
            if model_changed {
                notice(panel, pal().notices.changed, |row| {
                    row.colored_label(c32(pal().notice_text), "The model file changed. The run carries on with the model it started with: Reset to use the new one.");
                });
            }
        });
        bottom_of_bars = strip.response.rect.bottom();
    }
    match rust_answer {
        Some(Some(for_good)) => {
            if let Err(error) = ui.workspace.allow_rust(for_good) {
                ui.build_error = Some(format!("Allowing Rust didn't happen: {error}"));
            } else if let Some((_, waits)) = ui.run_waits.as_mut().filter(|(_, waits)| *waits == WaitsFor::Rust) {
                *waits = WaitsFor::Build;
                ui.workspace.build_to_run();
            }
        }
        Some(None) if run_wants_rust.is_some() => ui.run_waits = None,
        Some(None) => ui.workspace.rust_not_now(),
        None => {}
    }
    if dont_run {
        ui.run_waits = None;
    }
    if next_hook {
        let sent = session.0.lock().expect("the session lock is never poisoned").next_hook();
        if let Err(error) = sent {
            ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
        }
    }
    let selected = ui.view.selected();
    let editable = ui.view.reloads_now();
    let mut editors_action = None;
    let mut history_clicked = None;
    let mut several_asked = None;
    read_several(ui);
    read_class_window(ui);
    read_object_windows(ui);
    let mut connection_asked = None;
    // What has been typed for a description belongs to the connection it was typed for.
    let shown_connection = ui.view.selected_connection();
    if ui.description_text.0 != shown_connection {
        let text = shown_connection
            .and_then(|(from, to)| {
                let names = (ui.view.objects()[from as usize].name.clone(), ui.view.objects()[to as usize].name.clone());
                ui.workspace.connection(&names.0, &names.1)?.description
            })
            .unwrap_or_default();
        ui.description_text = (shown_connection, text);
    }
    if shown_connection.is_some() {
        ui.class_selected = None;
    }
    if selected.is_some() {
        ui.class_selected = None;
    }
    // The chat, docked at the window's right edge beside the tabs, unless it is out in a window of
    // its own (`chat_window_pass`).
    ui.chat.holder = ui.workspace.opened().and_then(|path| Some(ui.editors.as_ref()?.as_ref().ok()?.holder(path)));
    let asked = {
        let selected = selected_names(&ui.view);
        let Ui { workspace, chat, markdown, .. } = &mut *ui;
        docked_chat(&mut root, workspace, &selected, chat, markdown)
    };
    if let Some(asked) = asked {
        chat_asked(&ctx, ui, asked);
    }
    // Where the canvas ends at the right: the chat's left edge, or the window's.
    let canvas_right = root.available_rect_before_wrap().right();
    // The icon rail and the panel of the place open on it (spec issue 297, PR 3).
    let mut chosen = None;
    let mut models_asked = None;
    let mut library_asked = None;
    let mut macros_asked = None;
    let mut theme_asked = None;
    let mut servers_asked = None;
    let mut layout_asked = None;
    let mut status_asked = false;
    let building = ui.view.allows_building();
    let rail_clicked = egui::Panel::left("rail")
        .exact_size(RAIL_WIDTH)
        .resizable(false)
        .frame(egui::Frame::new().fill(c32(pal().window)).inner_margin(egui::Margin::symmetric(6, 8)))
        .show(&mut root, |rail| icon_rail(rail, ui.left.open))
        .inner;
    let mut left_edge = ctx.viewport_rect().left() + RAIL_WIDTH;
    if let Some(place) = rail_clicked {
        ui.left.click(place);
        keep_left(ui);
    }
    if let Some(place) = ui.left.open {
        let shown = egui::Panel::left("left panel")
            .resizable(true)
            .default_size(ui.left.width())
            .size_range(LeftPanel::LEAST..=LeftPanel::MOST)
            .show(&mut root, |panel| {
                // Filling the width given, so the panel keeps it rather than shrinking to its words.
                panel.set_min_width(panel.available_width());
                if place != Place::Models {
                    panel.heading(place.name());
                    panel.add_space(4.0);
                }
                egui::ScrollArea::vertical().show(panel, |panel| match place {
                    Place::Study => status_asked = study_panel(panel, &ui.workspace),
                    Place::Models if ui.workspace.has_folder() => {
                        chosen = models_panel(panel, &mut ui.workspace, building, &mut models_asked);
                    }
                    Place::Models => {
                        panel.weak("No models folder is open.");
                    }
                    Place::Libraries => {
                        // Its rows touch, which nothing after it should.
                        library_asked = panel.scope(|tree| libraries_tree(tree, ui, building)).inner;
                        macros_asked = macros_panel(panel, &ui.macros);
                    }
                    Place::Layout => {
                        // The scroll bar lies beside its fields rather than over them.
                        let beside = egui::Frame::new().inner_margin(egui::Margin { right: 8, ..Default::default() });
                        layout_asked = beside.show(panel, |panel| layout_windows::panel(panel, ui)).inner;
                    }
                    Place::History if ui.workspace.opened().is_some() => {
                        history_clicked = history_section(panel, ui.history.as_ref(), &mut ui.history_open, building);
                    }
                    Place::History => {
                        panel.weak("Open a model to see its changes.");
                    }
                    Place::Settings => {
                        theme_asked = settings_panel(panel, ui.theme, &mut ui.keys_help);
                        editor_setting(panel, ui);
                        listing_setting(panel, ui);
                        servers_asked = server_windows::section(panel, &ui.servers, ui.workspace.has_folder());
                        panel.add_space(10.0);
                        editors_action = agents_tab(panel, ui.workspace.opened(), ui.editors.as_ref(), ui.editors_note.as_deref());
                    }
                });
            });
        left_edge = shown.response.rect.right();
        if ui.left.set_width(shown.response.rect.width()) {
            ui.left_unsaved = true;
        }
    }
    // The width is kept once the drag that changed it ends.
    if ui.left_unsaved && !ctx.input(|input| input.pointer.any_down()) {
        ui.left_unsaved = false;
        keep_left(ui);
    }
    if let Some(theme) = theme_asked {
        set_theme(ui, theme);
    }
    if let Some(asked) = layout_asked {
        layout_windows::does(&ctx, ui, asked);
    }
    if let Some(asked) = servers_asked {
        server_windows::does(&ctx, &mut ui.servers, asked);
    }
    if status_asked {
        open_status(ui);
    }
    // What the right-hand column's Inspector showed for a connection or several objects is a
    // window of its own while they're selected, at the canvas's top right.
    let at = egui::pos2(canvas_right - WINDOW_WIDTH - 16.0, bottom_of_bars + 48.0);
    if let (None, Some((from, to))) = (selected, ui.view.selected_connection()) {
        let names = (ui.view.objects()[from as usize].name.clone(), ui.view.objects()[to as usize].name.clone());
        let mut open = true;
        let id = egui::Id::new("connection window");
        let window = egui::Window::new("Selected connection").id(id).default_pos(at).default_width(WINDOW_WIDTH);
        above_the_bar(&ctx, window, id, canvas_with_bar(ui)).open(&mut open).show(&ctx, |window| {
            match ui.workspace.connection(&names.0, &names.1) {
                Some(view) => {
                    if let Some(flaws) = ui.workspace.flaws() {
                        problem_lines(window, &flaws.of_connection(from, to));
                    }
                    connection_asked = connection_view(window, &view, &mut ui.description_text.1, editable);
                }
                None => {
                    window.label("This connection isn't in the model file any more.");
                }
            }
        });
        if !open {
            ui.view.select_connection(None);
        }
    }
    if ui.view.selection().len() > 1 {
        let names: Vec<String> = ui.view.selection().iter().map(|&id| ui.view.objects()[id as usize].name.clone()).collect();
        let mut open = true;
        let id = egui::Id::new("selection window");
        let window = egui::Window::new("Selected objects").id(id).default_pos(at).default_width(WINDOW_WIDTH);
        above_the_bar(&ctx, window, id, canvas_with_bar(ui)).open(&mut open).show(&ctx, |window| {
            egui::ScrollArea::vertical().show(window, |window| {
                several_asked = several_view(window, &names, &mut ui.several, editable);
            });
        });
        if !open {
            ui.view.select(None);
        }
    }
    // The bottom dock under the canvas, between the left panel and the chat (spec issue 297, PR 4).
    let (dock_chosen, dock_top) = bottom_dock(&ctx, &mut root, ui);
    // Full states are asked for while the Results tab shows, or a Paths view weighs the
    // live run.
    let live_paths = (ui.paths.route_on || ui.paths.weights_on) && matches!(ui.paths.weigh, Weigh::Figure(_));
    ui.view.set_statistics_open(ui.bottom.showing(DockTab::Results) || live_paths);
    // Open object windows are watched too, so one full state serves them all.
    let watched = ui.windows.follow(&ui.view);
    ui.view.watch(&watched);
    find_paths(ui);
    let results_chosen = dock_chosen;
    match results_chosen {
        Some(Chosen::Select(id)) => {
            ui.view.select(Some(id));
            ui.view.commanded(wall);
        }
        Some(Chosen::Open(id)) => {
            ui.view.select(Some(id));
            ui.view.commanded(wall);
            open_window(ui, id);
        }
        None => {}
    }
    // A click on a change goes back, or on, to the model as it was after it, asking first.
    if let Some(number) = history_clicked {
        let jump = ui.history.as_ref().and_then(|history| history.as_ref().ok()).and_then(|history| history.jump_to(number));
        match jump {
            Some(Jump::Undo(steps)) => step_asked(ui, false, steps, true),
            Some(Jump::Redo(steps)) => step_asked(ui, true, steps, true),
            Some(Jump::Here) => ui.key_note = Some("The model is as it was after that change".to_string()),
            None => {}
        }
        ui.view.commanded(wall);
    }
    // Taking a model from an agent asks first, naming it, its goal and what it's doing.
    if let Some(action) = editors_action {
        editors_asked(ui, action);
        ui.view.commanded(wall);
    }
    if let Some((agent, shown)) = ui.confirm_take.clone()
        && let Some(confirmed) = confirm_taking(&ctx, &agent)
    {
        ui.confirm_take = None;
        if confirmed {
            act_on_editors(ui, shown, EditAction::Take);
        }
        ui.view.commanded(wall);
    }
    if let Some((moved, refusal)) = ui.confirm_move.clone()
        && let Some(anyway) = confirm_moving(&ctx, &moved.name, &refusal)
    {
        ui.confirm_move = None;
        ui.view.commanded(wall);
        if anyway {
            make_move(ui, moved, How::anyway(&refusal));
        } else {
            put_back(ui, &moved);
        }
    }
    if let Some(asked) = several_asked {
        let names: Vec<String> = ui.view.selection().iter().map(|&id| ui.view.objects()[id as usize].name.clone()).collect();
        match asked {
            SeveralAsk::Remove => delete_selected(ui),
            SeveralAsk::MakeClass => ui.asking = Some(Asking { for_what: AskFor::MakeClassFromAll { names }, typed: String::new() }),
            SeveralAsk::Attach => build(ui, Building::Line { text: format!("attach {}", names.join(", ")), selected: None, at: (0.0, 0.0) }),
            SeveralAsk::Set(attribute, value) => {
                build(ui, Building::SetAttributeOnAll { names, attribute, value });
            }
        }
        ui.view.commanded(wall);
    }
    let class_window_asked = class_window(&ctx, ui, canvas_right_for_windows(&ctx));
    // A change in the class window is refused at its field, as in an object window.
    if let Some((class, asked)) = class_window_asked {
        class_window_does(ui, &session, class, asked, wall);
    }
    if let (Some(asked), Some((from, to))) = (connection_asked, shown_connection) {
        let (from, to) = (ui.view.objects()[from as usize].name.clone(), ui.view.objects()[to as usize].name.clone());
        let building = match asked {
            ConnectionAsk::Move(end, place) => Building::MoveConnection { from, to, end, place },
            ConnectionAsk::Describe(description) => Building::DescribeConnection { from, to, description },
            ConnectionAsk::Remove => Building::Disconnect { from, to },
            ConnectionAsk::Side(at_from, side) => Building::ConnectionSide { from, to, at_from, side },
        };
        ui.view.commanded(wall);
        build(ui, building);
    }
    // Delete removes what is selected, unless a field is being typed in, a dialog is open or a
    // layout is shown alone, over which nothing selected is in sight.
    let held = a_dialog_is_open(&ctx, ui) || ui.layouts.alone().is_some();
    // While the hall's pillars and areas are moved, it is the one chosen of them.
    if ui.layouts.hall_is_held() && !question_shown(&ctx) && !ctx.text_edit_focused() && !ui.tables.has_keyboard(&ctx) && !scenario_grid::has_keyboard(&ctx) && ctx.input(|input| input.key_pressed(egui::Key::Delete)) {
        remove_from_the_hall(ui);
        ui.view.commanded(wall);
    } else if !held && !ctx.text_edit_focused() && !ui.tables.has_keyboard(&ctx) && !scenario_grid::has_keyboard(&ctx) && ctx.input(|input| input.key_pressed(egui::Key::Delete)) {
        delete_what_is_selected(ui);
        ui.view.commanded(wall);
    }
    match macros_asked {
        Some(MacroAsk::Run(name)) => {
            ui.keys.open_prompt(PromptKind::Command, format!("@{name} "));
        }
        Some(MacroAsk::Remove(name)) => match ui.workspace.macro_operation("remove_macro", serde_json::json!({ "name": name })) {
            Ok(()) => ui.macros_stamp = None,
            Err(why) => ui.view.show_error(why),
        },
        Some(MacroAsk::Keep(name)) => match ui.workspace.macro_operation("keep_macro", serde_json::json!({ "name": name })) {
            Ok(()) => ui.macros_stamp = None,
            Err(why) => ui.view.show_error(why),
        },
        None => {}
    }
    match models_asked {
        Some(ModelsAsk::New) => ui.new_model = Some(String::new()),
        Some(ModelsAsk::Duplicate(path)) => {
            let stem = path.strip_suffix(".json").unwrap_or(&path);
            ui.duplicating = Some((path.clone(), format!("{stem} copy")));
        }
        Some(ModelsAsk::Adopt) => save_change(ui, "Adopting the file", false, Workspace::adopt, |ui, done| {
            ui.history = None;
            if let Err(why) = done {
                ui.view.show_error(why);
            }
        }),
        None => {}
    }
    if let Some(asked) = library_asked {
        do_in_libraries(ui, asked, wall);
    }
    let canvas = egui::Rect::from_min_max(egui::pos2(left_edge, bottom_of_bars), egui::pos2(canvas_right, dock_top));
    ui.canvas = Some(canvas);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(CANVAS_RIGHT), canvas_right));
    // A maximized dock covers the canvas, and its bar with it.
    if !ui.bottom.maximized() {
        if ui.layouts.alone().is_none() {
            paths_bar(&ctx, ui, canvas);
        }
        if let Some(asked) = layout_windows::strip(&ctx, ui, canvas) {
            layout_windows::does(&ctx, ui, asked);
        }
    }
    if let Some(asked) = layout_windows::dialogs(&ctx, ui) {
        layout_windows::does(&ctx, ui, asked);
    }
    place_dragged_class(&ctx, ui, canvas);
    csv_dialog::csv_dialog(&ctx, ui, &session, wall);
    if let Some(building) = library_dialog(&ctx, ui) {
        ui.view.commanded(wall);
        build(ui, building);
    }
    if let Some(path) = ask_new_model(&ctx, ui) {
        let work = move |workspace: &mut Workspace| workspace.write_new_model(&path);
        save_change(ui, "Making a new model", false, work, |ui, made| match made {
            Ok(path) => {
                ui.workspace.refresh();
                ui.opens_next = Some(path);
            }
            Err(refusal) => ui.view.show_error(format!("The new model wasn't made: {refusal}")),
        });
        ui.view.commanded(wall);
    }
    if let Some((from, to)) = ask_duplicate(&ctx, ui) {
        let copied = from.clone();
        save_change(ui, &format!("Duplicating {from}"), false, move |workspace| workspace.duplicate_model(&copied, &to), move |ui, done| match done {
            Ok(_) => ui.workspace.refresh(),
            Err(refusal) => ui.view.show_error(format!("{from} wasn't duplicated: {refusal}")),
        });
        ui.view.commanded(wall);
    }
    if let Some((for_what, name)) = ask_name(&ctx, ui) {
        ui.view.commanded(wall);
        let library = for_what.folder().and_then(|folder| ui.workspace.library_at(folder));
        build(ui, for_what.building(name, library.as_deref()));
    }
    if let Some(removal) = confirm_removal(&ctx, ui) {
        let building = match removal {
            Removal::Instance { name, .. } => Building::RemoveInstance { name },
            Removal::Instances { names, .. } => Building::RemoveInstances { names },
            Removal::Class { name, .. } => Building::RemoveClass { name },
        };
        ui.view.commanded(wall);
        build(ui, building);
    }
    if let Some((building, refusal)) = ui.confirm_building.clone()
        && let Some(anyway) = confirm_building(&ctx, &building, &refusal)
    {
        ui.confirm_building = None;
        if anyway {
            make_building(ui, building, How::anyway(&refusal));
        } else if let Building::Layout(change) = &building {
            ui.layouts.not_made(change, None);
        } else if let Building::UseLayout { .. } = &building {
            ui.layouts.model_put();
        }
        ui.view.commanded(wall);
    }
    let on_its_own = ui.layouts.alone().is_some();
    if !on_its_own {
        placed_and_unsaved(&ctx, ui, canvas);
        if ui.layouts.moving().is_none() {
            hover_tooltip(&ctx, ui, canvas);
        }
    }
    // The window bar along the canvas's foot, while two or more windows are open (issue 336): a
    // window maximized to the canvas stops at its top, so it never hides the bar that reaches the
    // windows under it.
    ui.window_bar.follow(open_windows(ui));
    let bar_shows = ui.window_bar.shows() && !ui.bottom.maximized();
    let windows_room = if bar_shows { canvas.with_max_y(canvas.max.y - crabsim_ui::window_bar::HEIGHT) } else { canvas };
    object_windows(&ctx, ui, &session, windows_room, wall);
    code_windows(&ctx, ui, windows_room);
    server_windows::windows(&ctx, ui, windows_room);
    table_window::windows(&ctx, ui, &session, windows_room, wall);
    if let Some(asked) = finding_window::window(&ctx, ui, windows_room) {
        layout_windows::does(&ctx, ui, asked);
    }
    if ui.workspace.has_folder() {
        while let Some(next) = ui.servers.next(ui.left.open == Some(Place::Settings)) {
            ui.workspace.ask_servers(next);
        }
    }
    canvas_menu(&ctx, ui);
    if let Some((line, unseen)) = ui.confirm_macro.clone()
        && let Some(run) = confirm_macro(&ctx, &unseen)
    {
        ui.confirm_macro = None;
        if run {
            ui.seen_macros.extend(unseen.into_iter().map(|(name, _, _)| name));
            let asked = run_line(ui, &session, &line, wall);
            // A window command it holds goes next frame, with the others.
            if let Some(Request::GoTo(_) | Request::Speed(_) | Request::Seed(_)) = asked {
                ui.pending_lines.push_front(line);
            }
        }
        ui.view.commanded(wall);
    }
    if let Some((building, removing)) = ui.confirm_line.clone()
        && let Some(run) = confirm_line(&ctx, &removing)
    {
        ui.confirm_line = None;
        if run {
            build(ui, building);
        }
        ui.view.commanded(wall);
    }
    if let Some(ask) = ui.confirm_undo.clone()
        && let Some(go) = confirm_step(&ctx, &ask)
    {
        ui.confirm_undo = None;
        if go {
            step_history(ui, ask.redo, ask.steps, true);
        }
        ui.view.commanded(wall);
    }
    if bar_shows {
        window_bar(&ctx, ui, canvas);
    }
    key_line(&ctx, ui, windows_room);
    keys_help(&ctx, ui);
    palette_window(&ctx, ui);
    ui.over_egui = ctx.is_pointer_over_egui();
    if let Some(issue) = validation_window(&ctx, ui) {
        go_to_issue(&ctx, ui, issue);
        ui.view.commanded(wall);
    }

    let request = request.or(key_request);
    // A run whose libraries have code to build waits for that, the window going on meanwhile.
    let request = match request {
        Some(Request::Play(_)) => {
            ui.run_waits = None;
            request
        }
        Some(request) if !ui.workspace.builds_first().is_empty() && !matches!(request, Request::Control(Control::Reset)) && uses_the_model(&request, ui.view.reloads_now()) => {
            ui.run_waits = Some((request, WaitsFor::Build));
            ui.workspace.build_to_run();
            None
        }
        request => request.or_else(|| Some(ui.run_waits.take_if(|(_, waits)| *waits == WaitsFor::Nothing)?.0)),
    };
    // Nothing runs a model with problems, however it was asked: a key, a command line or a macro.
    let request = match (request, ui.view.fix_first()) {
        (Some(Request::Control(_) | Request::GoTo(_) | Request::RaceTo(_) | Request::LocateStepBack), Some(why)) => {
            ui.key_note = Some(why);
            None
        }
        (request, _) => request,
    };
    // Going back past interventions drops them, so it asks first. Stepping back may first have to
    // ask the session where it goes, and decides once the answer is in.
    let request = match request {
        Some(Request::GoTo(to)) if ui.view.lost_going_back(to) > 0 => {
            ui.pending = Some(GoingBack::To(to));
            None
        }
        Some(Request::GoTo(to)) => match ui.view.going_on(to) {
            GoingOn::Now => Some(Request::GoTo(to)),
            GoingOn::Ask { wall } => {
                ui.long_trip = Some((to, wall));
                None
            }
        },
        Some(Request::Control(Control::StepBack)) => stepping_back(ui, ui.view.step_back()),
        other => other,
    };
    let request = request.or_else(|| {
        let located = ui.view.located_step_back()?;
        stepping_back(ui, located)
    });
    let request = request.or_else(|| confirm_going_back(&ctx, ui));
    let request = request.or_else(|| confirm_long_trip(&ctx, ui));
    // A raced trip ended, so the session animates again, as the view does already.
    let request = request.or_else(|| ui.view.trip_ended().then_some(Request::Animate(true)));

    // A model clicked replaces the run, so a run in progress is replaced only once confirmed.
    if let Some(path) = chosen.or(menu_chosen) {
        if ui.view.run_in_progress() {
            ui.replacing = Some(path);
        } else {
            open_model(ui, &session, &path, wall);
        }
    }
    if let Some(path) = confirm_replacing(&ctx, ui) {
        open_model(ui, &session, &path, wall);
    }
    // Reset with values changed during the run keeps them, saved to the model file, or names those
    // it drops first.
    let request = match request {
        Some(Request::Control(Control::Reset)) if !ui.view.changes().is_empty() => {
            let changes = ui.view.changes();
            // A scenario's run keeps nothing: the values it ran with aren't the model's.
            if ui.keep_changes && ui.workspace.playing().is_none() {
                keep_and_reset(ui, changes, false);
            } else {
                ui.confirm_reset = Some(ResetAsk::Drop(changes));
            }
            None
        }
        other => other,
    };
    // What waited for changes to be saved goes on, one a frame.
    let request = request.or_else(|| confirm_reset(&ctx, ui)).or_else(|| ui.released.pop_front());
    let request = match request {
        Some(Request::Seed(seed)) => {
            ui.workspace.set_seed(seed);
            replace_session(ui, &session, false, wall);
            None
        }
        Some(Request::Play(scenario)) => {
            ui.workspace.play(scenario.as_deref());
            replace_session(ui, &session, false, wall);
            None
        }
        Some(Request::MeasuringPeriod(length)) => {
            ui.workspace.set_measuring_period(length);
            replace_session(ui, &session, false, wall);
            None
        }
        Some(Request::Validate) => {
            validate(ui);
            None
        }
        // What code made of the tables that keep it goes into the model with Reset.
        Some(Request::Control(Control::Reset)) if !ui.workspace.saving() && table_window::may_have_changed(ui) => {
            table_window::reset_and_keep(ui, &session, wall);
            None
        }
        // Reset uses a model that changed during the run, such as by keeping its changes: a new
        // session is at its default state.
        Some(Request::Control(Control::Reset)) if ui.workspace.has_pending() => {
            ui.workspace.apply_pending();
            replace_session(ui, &session, false, wall);
            None
        }
        other => other,
    };

    // A run starts on the model as it is once every change is saved, never on the one before.
    let request = match request {
        Some(request) if ui.workspace.saving() && uses_the_model(&request, ui.view.reloads_now()) => {
            after_saving(ui, move |ui| {
                if ui.save_refused {
                    let why = "Nothing was started, since a change asked for before it wasn't made";
                    ui.build_error = Some(match ui.build_error.take() {
                        Some(refused) => format!("{refused}. {why}"),
                        None => why.to_string(),
                    });
                } else {
                    ui.released.push_back(request);
                }
            });
            None
        }
        other => other,
    };
    if let Some(request) = request {
        let locating = matches!(request, Request::LocateStepBack);
        if !matches!(request, Request::Control(Control::Reset)) && uses_the_model(&request, ui.view.reloads_now()) {
            ui.code_writes.another_run();
        }
        let session = session.0.lock().expect("the session lock is never poisoned");
        let sent = match request {
            // A step forward from before Init does Init, and nothing else.
            Request::Control(Control::Init) => session.step_forward(),
            Request::Control(Control::Start) => session.start(),
            Request::Control(Control::Halt) => session.halt(),
            Request::Control(Control::Reset) => session.reset(),
            Request::Control(Control::StepForward) => session.step_forward(),
            Request::Control(Control::StepBack) => session.step_back(),
            Request::Speed(speed) => session.set_speed(ui.view.set_speed(speed)),
            Request::TimeMode(mode) => {
                ui.view.set_time_mode(mode);
                session.set_time_mode(mode)
            }
            Request::GoTo(to) => session.go_to(to),
            Request::RaceTo(to) => {
                ui.view.race_to();
                session.set_animation(false).and_then(|()| session.go_to(to))
            }
            Request::Animate(on) => {
                ui.view.set_animate(on);
                session.set_animation(on)
            }
            // Shown time has to stand still for the answer to hold.
            Request::LocateStepBack => session.halt().and_then(|()| session.locate_step_back()),
            Request::EndTime(end) => {
                ui.view.set_end_time(end);
                session.set_end_time(end)
            }
            Request::Seed(_) | Request::Play(_) | Request::MeasuringPeriod(_) | Request::Validate => unreachable!("handled above"),
        };
        ui.view.commanded(wall);
        match sent {
            Ok(()) if locating => ui.view.locating_step_back(),
            Ok(()) => {}
            Err(error) => ui.view.observe(&crabsim::SessionOutput::Error(error), wall),
        }
    }

    // crabsim's wordmark over the hint until a model is open, where the canvas has room for both.
    if ui.workspace.opened().is_none() && !on_its_own && canvas.height() > 2.0 * logo::CANVAS_HEIGHT + 120.0 {
        let (wordmark, aspect) = logo_texture(&ctx, Theme::Dark, Logo::Canvas);
        let size = egui::vec2(logo::CANVAS_HEIGHT * aspect, logo::CANVAS_HEIGHT);
        let place = egui::Rect::from_center_size(canvas.center() - egui::vec2(0.0, logo::CANVAS_HEIGHT * 0.5 + 28.0), size);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("no model"))).image(wordmark.id(), place, uv, egui::Color32::WHITE);
    }
    // A file that isn't JSON has nothing to draw: its problem stands where the model would.
    let not_json = ui.workspace.flaws().filter(|flaws| flaws.not_json).and_then(|flaws| flaws.issues.first());
    if on_its_own {
        // The layout is all there is to see.
    } else if let Some(issue) = not_json
        && canvas.height() > 60.0
    {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("no model")));
        let words = format!("{} can't be drawn: {}", ui.workspace.opened().unwrap_or("The model"), issue.message);
        let words = painter.layout(words, egui::FontId::proportional(18.0), egui::Color32::from_gray(190), (canvas.width() - 60.0).clamp(80.0, 640.0));
        painter.galley(canvas.center() - words.size() / 2.0, words, egui::Color32::from_gray(190));
    } else if !ui.view.has_model() && canvas.height() > 60.0 {
        let hint = match (ui.workspace.has_folder(), ui.workspace.opened().is_some()) {
            (false, _) => "No models folder is open",
            (true, false) => "Choose a model from the Models panel or the model menu",
            (true, true) => "Drag a class from the Libraries panel onto the canvas to place one",
        };
        ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("no model"))).text(
            canvas.center(),
            egui::Align2::CENTER_CENTER,
            hint,
            egui::FontId::proportional(18.0),
            egui::Color32::from_gray(150),
        );
    }
    if let Some(camera) = ui.camera {
        hall_section::names(&ctx, &ui.layouts, &camera, canvas);
    }
    if let Some((camera, size)) = ui.camera.filter(|_| !on_its_own).and_then(|camera| Some((camera, label_size(&camera)?))) {
        labels(&ctx, &ui.view, &camera, canvas, size as f32, ui.labels);
        paths_labels(&ctx, ui, &camera, canvas, size as f32);
        // A maximized dock covers the canvas, and its marks and badges with it.
        let mut marks = Vec::new();
        if !ui.bottom.maximized()
            && let Some(on) = problem_marks(&ctx, ui, &camera, canvas, &mut marks)
        {
            match on {
                MarkedOn::Object(id) => ui.view.select(Some(id)),
                MarkedOn::Connection(from, to) => ui.view.select_connection(Some((from, to))),
            }
            ui.class_selected = None;
            ui.view.commanded(wall);
        }
        if ui.verdicts.on()
            && !ui.bottom.maximized()
            && let Some((line, scenario)) = verdict_badges(&ctx, ui, &camera, canvas, &mut marks)
        {
            open_status(ui);
            match scenario {
                Some(scenario) => ui.status_tab.open_at_line(&line, Some(&scenario)),
                None => ui.status_tab.open_at_rule(&line),
            }
        }
        if !marks.is_empty() {
            let windows: Vec<egui::LayerId> = open_windows(ui).iter().map(|open| bar_layer(ui, open.window)).collect();
            keep_above(&ctx, &windows, &marks);
        }
    }
    // A building change refused this frame, or from the canvas before it, says why last of all.
    if let Some(error) = ui.build_error.take() {
        ui.view.show_error(error);
    }
    ui.field_had_keyboard = ctx.memory(|memory| memory.focused().is_some());
    // The canvas shows what changed in a layout with the next frame, which nothing else may ask for.
    if ui.layouts_drawn != ui.layouts.revision() {
        ui.layouts_drawn = ui.layouts.revision();
        ctx.request_repaint();
    }
    Ok(())
}

/// What a run asked for waits for, when libraries its model uses have code to build first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitsFor {
    /// The build, away from the drawing thread.
    Build,
    /// The user, to allow the Rust that builds it.
    Rust,
    /// Nothing any more: it goes on in the next frame.
    Nothing,
}

/// What the top bar asks the session for.
enum Request {
    Control(Control),
    Speed(f64),
    TimeMode(TimeMode),
    /// Go to a time: back to an earlier one, or on to a later one.
    GoTo(SimTime),
    /// Go on to a later time as fast as possible, with animation off until there.
    RaceTo(SimTime),
    /// Animation on or off.
    Animate(bool),
    /// Ask the session where stepping back goes, before deciding whether to ask the user.
    LocateStepBack,
    /// Set or clear the end time.
    EndTime(Option<SimTime>),
    /// Run with this seed from now on, which means a new session.
    Seed(u64),
    /// Play this scenario from now on, or the model as it is, which means a new session.
    Play(Option<String>),
    /// Measure in periods this long from now on, which means a new session too.
    MeasuringPeriod(SimTime),
    /// Check the open model for problems and warnings.
    Validate,
}

/// Whether what is asked of the session runs the model, or replaces the session with one on it,
/// so that it waits for changes being saved. With a run in progress, which keeps its model, only
/// what ends it does.
fn uses_the_model(request: &Request, reloads_now: bool) -> bool {
    match request {
        Request::Control(Control::Reset) => true,
        Request::Control(Control::Init | Control::Start | Control::StepForward) | Request::GoTo(_) | Request::RaceTo(_) => reloads_now,
        _ => false,
    }
}

/// Opens the model at `path` in the folder: a new view and session for it. One with problems
/// opens nothing, and the workspace keeps its problems for the models panel.
fn open_model(ui: &mut Ui, session: &Session, path: &str, wall: Duration) {
    if table_window::may_have_changed(ui) {
        table_window::reset_and_keep(ui, session, wall);
    }
    // What is being saved is finished first, without holding up the window, and one refused is
    // answered before its model goes.
    if ui.workspace.saving() {
        ui.opens_next = Some(path.to_string());
        return;
    }
    if ui.workspace.open_model(path) {
        replace_session(ui, session, true, wall);
        if ui.validation.is_some() {
            validate(ui);
        }
    } else {
        say_unread(ui);
    }
}

/// Says why a model file couldn't be read, the model drawn staying as it was.
fn say_unread(ui: &mut Ui) {
    if let Some(unread) = ui.workspace.take_unread() {
        ui.build_error = Some(format!("{} can't be read: {}", unread.path, unread.why));
    }
}

/// A new session on the workspace's model and seed, and a view of it keeping the window's speed,
/// time mode and end time. A new model is fitted into the canvas, and the same one keeps the view
/// where it was.
fn replace_session(ui: &mut Ui, session: &Session, new_model: bool, wall: Duration) {
    // What the run wrote last goes with its view otherwise.
    write_codes_files(ui);
    ui.model_generation += 1;
    // A new session keeps no log lines while racing until told again.
    ui.log_while_racing = false;
    ui.performance_asked = false;
    if new_model {
        ui.run_waits = None;
        ui.breakpoints.clear();
        ui.row_breaks.clear();
        ui.paths = ui.paths.for_another_model();
        ui.status_tab.another_model();
        ui.runs.close_another_models(ui.workspace.opened());
        ui.windows.another_model();
        ui.history_open.clear();
        ui.tree.opened.clear();
        ui.log_saved = None;
    }
    ui.history = None;
    if new_model {
        ui.status = None;
        ui.expected.another_model();
        ui.tables.another_model();
        ui.code_writes.another_model();
        ui.csv = csv_dialog::CsvAsk::default();
    } else if ui.status.is_some() {
        ui.workspace.ask_status();
    }
    let mut view = ViewState::with_settings_of(ui.workspace.description(), &ui.view);
    view.set_cannot_play(ui.workspace.cannot_play());
    view.set_builds_first(ui.workspace.builds_first());
    view.set_shapes(ui.workspace.shapes());
    if let Some(flaws) = ui.workspace.flaws() {
        view.set_flaws(flaws);
    }
    view.set_exit_lists(ui.workspace.exit_lists());
    view.set_end_fits(ui.workspace.end_fits());
    // The same model, reloaded or with another seed, keeps the object selected, found by its name.
    if !new_model {
        // Everything selected stays selected, found by name, unless an undo or redo says what it
        // touched, which is selected instead.
        let names: Vec<String> = match ui.select_names.take() {
            Some(touched) => touched,
            None => ui.view.selection().iter().map(|&id| ui.view.objects()[id as usize].name.clone()).collect(),
        };
        for name in names {
            if let Some(id) = view.objects().iter().find(|object| object.name == name).map(|object| object.id) {
                view.toggle(id);
            }
        }
    }
    // A connection selected stays selected, found by the names of its ends.
    if !new_model && let Some((from, to)) = ui.view.selected_connection() {
        let names = (ui.view.objects()[from as usize].name.clone(), ui.view.objects()[to as usize].name.clone());
        let id = |name: &str| view.objects().iter().find(|object| object.name == name).map(|object| object.id);
        if let (Some(from), Some(to)) = (id(&names.0), id(&names.1)) {
            view.select_connection(Some((from, to)));
        }
    }
    // An instance just placed or renamed is selected, found by its name.
    if let Some(name) = ui.select_name.take() {
        view.select(view.objects().iter().find(|object| object.name == name).map(|object| object.id));
    }
    let fresh = ui.workspace.session(WallClock::new());
    let settled = fresh
        .set_speed(view.speed())
        .and_then(|()| fresh.set_time_mode(view.time_mode()))
        .and_then(|()| fresh.set_end_time(view.end_time()))
        .and_then(|()| fresh.set_animation(view.animate()))
        .and_then(|()| fresh.set_breakpoints(ui.breakpoints.clone()));
    *session.0.lock().expect("the session lock is never poisoned") = fresh;
    ui.view = view;
    if let Some(name) = ui.open_name.take() {
        open_object(ui, &name);
    }
    if new_model {
        ui.unsaved_moves.clear();
        ui.unsaved_adds.clear();
    }
    draw_unsaved_moves(ui);
    ui.pending = None;
    if new_model {
        ui.several.another_model();
        ui.windows_read = 0;
    } else {
        ui.several.outdate();
        ui.windows.outdate();
    }
    ui.seed_text = ui.workspace.seed().to_string();
    ui.period_text = format_time(ui.workspace.measuring_period());
    if new_model {
        ui.layouts.another_model();
        ui.alone_shown = None;
        ui.model_camera = None;
        ui.placing_from = None;
        ui.camera_moved = false;
        ui.camera = None;
        ui.class_selected = None;
        ui.class_window = None;
    } else {
        ui.class_selected = ui.class_selected.take().filter(|class| ui.workspace.built_in_of(class).is_some());
        // A class gone, as by undoing what added it, takes its window with it.
        // One whose chain of classes is broken is still there, to be mended.
        let model = ui.workspace.model();
        let gone = ui.class_window.as_ref().is_some_and(|window| ui.workspace.built_in_of(&window.class).is_none() && model.class(&window.class).is_none());
        ui.class_window.take_if(|_| gone);
        if let Some(window) = ui.class_window.as_mut() {
            window.to_read = true;
            window.refused = None;
        }
    }
    ui.tree.newest_read = None;
    ui.rebuild_scene = true;
    ui.view.commanded(wall);
    if let Err(error) = settled {
        ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
    }
}

/// Saves the changes made during the run to the model file, and resets once they are.
fn keep_and_reset(ui: &mut Ui, changes: Vec<Change>, take_over: bool) {
    let kept = changes.clone();
    // The window notices the saved file before it resets, so Reset uses it rather than the model
    // the run began with.
    save_change(ui, "Keeping the changes", take_over, move |workspace| workspace.keep_changes(&kept, take_over), move |ui, done| match done {
        Ok(()) => ui.released.push_back(Request::Control(Control::Reset)),
        Err(refusal @ Refusal::NotEditor(_)) if !take_over => ui.confirm_reset = Some(ResetAsk::Keep(changes, refusal)),
        Err(refusal) => ui.build_error = Some(format!("The changes weren't kept, so nothing was reset: {refusal}")),
    });
}

/// Asks before a Reset that drops changes, naming each, or that keeps them while an agent holds
/// the file. Returns the Reset once confirmed.
fn confirm_reset(ctx: &egui::Context, ui: &mut Ui) -> Option<Request> {
    let asking = ui.confirm_reset.clone()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm reset")).show(ctx, |modal| {
        modal.set_max_width(460.0);
        let (heading, changes, go) = match &asking {
            ResetAsk::Drop(changes) => (format!("Reset drops {} change{}", changes.len(), plural(changes.len())), changes, "Reset"),
            ResetAsk::Keep(changes, _) => ("The changes can't be kept".to_string(), changes, "Keep anyway"),
        };
        modal.heading(heading);
        if let ResetAsk::Keep(_, refusal) = &asking {
            modal.label(refusal.to_string());
            modal.label("Keeping them anyway saves them while the agent keeps its right:");
        }
        for change in changes {
            modal.label(format!("• {}", change.describe()));
        }
        if matches!(asking, ResetAsk::Drop(_)) {
            modal.label(egui::RichText::new(if ui.workspace.playing().is_some() { "A run of a scenario never changes the model file." } else { "Tick Keep changes in the run settings to save them to the model file instead." }).weak());
        }
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[go, "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    let go = answer?;
    ui.confirm_reset = None;
    match (go, asking) {
        (false, _) => None,
        (true, ResetAsk::Drop(_)) => Some(Request::Control(Control::Reset)),
        (true, ResetAsk::Keep(changes, _)) => {
            keep_and_reset(ui, changes, true);
            None
        }
    }
}

fn confirm_replacing(ctx: &egui::Context, ui: &mut Ui) -> Option<String> {
    let path = ui.replacing.clone()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm replacing")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Open {path}?"));
        modal.label("The run in progress ends, with everything it has done.");
        if table_window::may_have_changed(ui) && ui.workspace.playing().is_none() {
            modal.label("Tables that keep what code changes are saved to the model first.");
        }
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &["Open", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    let answer = answer?;
    ui.replacing = None;
    answer.then_some(path)
}

/// The folder's model files, each marked with how many problems it has, whether the one open was
/// changed outside crabsim. Returns the model clicked, if any.
fn models_panel(ui: &mut egui::Ui, workspace: &mut Workspace, building: bool, asked: &mut Option<ModelsAsk>) -> Option<String> {
    let mut chosen = None;
    ui.horizontal(|row| {
        row.heading("Models");
        if row.small_button("Refresh").on_hover_text("List the folder's model files again").clicked() {
            workspace.refresh();
        }
        let new = row
            .add_enabled(building, egui::Button::new("New model").small())
            .on_hover_text("Make an empty model file in this folder and open it, to build on")
            .on_disabled_hover_text(RESET_FIRST);
        if new.clicked() {
            *asked = Some(ModelsAsk::New);
        }
    });
    if workspace.models().is_empty() {
        ui.label("No model files in this folder yet.");
    }
    for entry in workspace.models() {
        let open = workspace.opened() == Some(entry.path.as_str());
        let label = if entry.problems > 0 { format!("⚠ {}  ({})", entry.path, entry.problems) } else { entry.path.clone() };
        let clicked = ui.selectable_label(open, label).on_hover_text(if entry.problems > 0 {
            format!("{} problem{}: it can be opened and changed, and runs once they are fixed. Right-click to duplicate it", entry.problems, plural(entry.problems))
        } else {
            "Click to open it, right-click to duplicate it".to_string()
        });
        if clicked.clicked() && !open {
            chosen = Some(entry.path.clone());
        }
        clicked.context_menu(|menu| {
            let duplicate = menu
                .add_enabled(building, egui::Button::new("Duplicate…"))
                .on_hover_text("Copy this model file under a new name, to try a variant")
                .on_disabled_hover_text(RESET_FIRST);
            if duplicate.clicked() {
                *asked = Some(ModelsAsk::Duplicate(entry.path.clone()));
                menu.close();
            }
        });
    }
    if workspace.changed_outside() {
        ui.add_space(8.0);
        ui.separator();
        ui.label(egui::RichText::new("Changed outside crabsim").strong().color(c32(pal().note)));
        ui.label(egui::RichText::new("It was written past crabsim, or crabsim never saved it, so neither you nor agents can change it through crabsim until it's adopted. It runs all the same.").weak());
        if ui.button("Adopt").on_hover_text("Accept the file as it is").clicked() {
            *asked = Some(ModelsAsk::Adopt);
        }
    }
    chosen
}

/// What the Models panel asks for besides opening a model.
enum ModelsAsk {
    New,
    /// Duplicating this model file.
    Duplicate(String),
    /// Accepting the open model file as it is, changed outside crabsim.
    Adopt,
}

/// What the Libraries panel asks for.
enum LibraryAsk {
    /// The class's window, with its values in the inspector.
    Open(String),
    OpenFile(CodeKey),
    Fold(libraries::Node),
    /// Dragging a class or folder, onto a folder or the canvas.
    Drag(Dragged),
    /// The class or folder dragged let go over a folder, at the path it gets there.
    Drop(Dragged, String),
    Derive(String),
    Duplicate(String),
    Rename(String),
    Remove(String),
    CopyIntoModel(String),
    /// A new folder in this one, or at the model's top.
    NewFolder(Option<String>),
    RenameFolder(String),
    RemoveFolder(String),
    /// A library, from the version in use to the newest installed.
    Upgrade(String, u32, u32),
    /// Every library installed, to add one, upgrade, export, import or delete.
    Installed,
    /// This class or library, opened for editing in this model's draft of the library.
    EditLibrary(String),
    Export(String, u32),
    /// The model's draft of a library, as its next version.
    Publish(String),
    /// A module of the model's own code, as a library.
    PublishModule(String),
    /// The model's draft of a library, thrown away.
    DiscardDraft(String),
}

/// What the class window asks for, about its own class.
enum ClassWindowAsk {
    /// About what is expected of its objects, in its Statistics section.
    Expected(expected_section::Ask),
    /// A value changed, and whether taking over from an agent.
    Change(AttributeChange, bool),
    /// Another class's window, from a link.
    Open(String),
    Derive,
    /// Another parent, for a class whose own can't be worked out.
    SetParent(String),
    CopyIntoModel,
    /// Changing the library's class itself, in this model's draft of the library.
    EditInLibrary,
    /// About the table or list its objects are.
    Table(table_window::Ask),
}

/// What the selected connection's inspector asks for.
enum ConnectionAsk {
    /// Its place at one end, from 1.
    Move(End, u64),
    /// Its description, which an empty one removes.
    Describe(String),
    Remove,
    /// Move it to this side of the cross conveyor at one end: its object's when true.
    Side(bool, Side),
}

/// A cross conveyor's side as people read it.
fn side_label(side: Side) -> &'static str {
    match side {
        Side::Front => "Front",
        Side::Back => "Back",
        Side::Left => "Left",
        Side::Right => "Right",
    }
}

/// What the inspector asks for with several objects selected.
enum SeveralAsk {
    Remove,
    MakeClass,
    /// Attach them to each other in flow order.
    Attach,
    /// An attribute's value, set on all of them.
    Set(String, serde_json::Value),
}

/// Several selected objects: their names, Remove, Make a class from them, and the values they
/// share, any of which can be set on all of them at once.
fn several_view(
    ui: &mut egui::Ui,
    names: &[String],
    several: &mut Several,
    editable: bool,
) -> Option<SeveralAsk> {
    let mut asked = None;
    ui.heading(format!("{} objects", names.len()));
    ui.add(egui::Label::new(egui::RichText::new(names.join(", ")).weak()).wrap());
    ui.label(egui::RichText::new("Ctrl+click adds or takes one away. Dragging one moves them all.").weak());
    if editable {
        ui.horizontal(|row| {
            if row.button("Make a class from them…").on_hover_text("A class derived from the class they share, with the values they all set alike, which they then follow").clicked() {
                asked = Some(SeveralAsk::MakeClass);
            }
            if row.button("Remove…").on_hover_text("Remove them all and their connections. Delete does the same").clicked() {
                asked = Some(SeveralAsk::Remove);
            }
        });
        if ui
            .button("Attach them")
            .on_hover_text("Line them up in flow order, each moving and turning so its end meets the one before it. At least one of each two must be a conveyor")
            .clicked()
        {
            asked = Some(SeveralAsk::Attach);
        }
    }
    ui.add_space(8.0);
    ui.separator();
    ui.label(egui::RichText::new("Values they share").strong());
    let waited = several.waited();
    if waited.is_some_and(|waited| waited >= SEVERAL_BEHIND) {
        ui.label(egui::RichText::new("Reading their values…").weak());
        return asked;
    }
    if let Some(waited) = waited {
        ui.ctx().request_repaint_after(SEVERAL_BEHIND.saturating_sub(waited));
    }
    let crabsim_ui::several::Drawn { built_in, values, current, forms, folds, unapplied } = several.drawn();
    let Some(values) = values else { return asked };
    if !current {
        // Those of the objects selected before keep their place for the frames that reading takes,
        // looking as they did and taking nothing, so that nothing blinks.
        ui.visuals_mut().disabled_alpha = 1.0;
        ui.disable();
    }
    if values.is_empty() {
        ui.label(egui::RichText::new("They're of different kinds, so they share no values.").weak());
        return asked;
    }
    if !editable {
        ui.label("Values change before Init or after Reset.");
        return asked;
    }
    ui.label(egui::RichText::new("Empty where they differ. A value applied is set on every one of them.").weak());
    let mut groups = crabsim_ui::groups::grouped(values, built_in);
    groups.retain(|(_, views)| !views.is_empty());
    step_through_groups(ui, &groups, folds);
    for (group, views) in groups {
        let open = folds.is_open(group);
        let header = group_header(ui, group, built_in, &views, open, 0, "several ");
        if folds.take_focus(group) {
            header.request_focus();
            header.scroll_to_me(Some(egui::Align::Center));
        }
        if header.clicked() {
            folds.toggle(group);
        }
        if !open {
            continue;
        }
        ui.indent(("several", group), |ui| {
            for view in views {
                let Some(form) = forms.get_mut(&view.attribute) else { continue };
                if view.attribute == "state_notes" {
                    continue;
                }
                if view.attribute == "failures" {
                    ui.add_space(4.0);
                    name_and_type(ui, &view.attribute, &form.label);
                    ui.label(egui::RichText::new("Change each one's failure profiles in its own window, or all at once with add failure on the : line.").weak());
                    continue;
                }
                // Each one's rows come with its classes', so they change in its own window, or
                // for all of them in their class's.
                if view.attribute == "on_change" {
                    ui.add_space(4.0);
                    name_and_type(ui, &view.attribute, &form.label);
                    ui.label(egui::RichText::new("Change each one's rows in its own window, or all of theirs in their class's window.").weak());
                    continue;
                }
                ui.add_space(4.0);
                ui.horizontal(|row| name_and_type(row, &view.attribute, &form.label));
                // What goes by an object's own neighbours or steps is changed at each one.
                if form.parts.is_empty() || form.plan.is_some() {
                    ui.label(egui::RichText::new("Change it in each one's own window, or for all of them in their class's window.").weak());
                    continue;
                }
                let commit = form_fields(ui, form, (0.6, None, 30.0), &format!("several {}", view.attribute));
                if form.matches(view.value.as_ref()) {
                    if folds.shows_apply(&view.attribute) {
                        nothing_to_apply(ui, "Apply to all");
                    }
                    if let Some(typed) = unapplied.replaced(&view.attribute) {
                        replaced_note(ui, typed);
                    }
                } else {
                    folds.show_apply(&view.attribute);
                    unapplied.typed_again(&view.attribute);
                    match form.value() {
                        Ok(serde_json::Value::Null) if view.attribute == "failures" => {
                            ui.label(egui::RichText::new("Never failing can't be set on several at once yet: restore each one's failures instead.").weak());
                        }
                        Ok(value) => {
                            if ui.small_button("Apply to all").clicked() || commit {
                                asked = Some(SeveralAsk::Set(view.attribute.clone(), value));
                            }
                        }
                        Err(problem) => {
                            ui.colored_label(c32(pal().problem), problem);
                        }
                    }
                }
            }
        });
    }
    asked
}

/// What the selected instance's inspector asks for besides its values.
enum InstanceAsk {
    Remove,
    MakeClass,
}

/// Why a building control is greyed out during a run.
const RESET_FIRST: &str = "Reset first to change the model";

/// Shows the class's window, with its values in the inspector, and nothing else selected.
fn show_class(ui: &mut Ui, class: String) {
    ui.class_selected = Some(class.clone());
    ui.class_window = Some(ClassWindow::new(class, None));
    ui.view.select(None);
}

/// How tall a row of the Libraries panel's tree is, and how far each level is set in.
const TREE_ROW: f32 = 24.0;
const TREE_INDENT: f32 = 14.0;

/// The Libraries panel's tree (ADR 0040; spec issue 339, F3): this model's own classes and code in
/// their folders, crabsim's built-in classes, and each library the model uses. A click opens what
/// a row stands for, dragging a class onto a folder moves it and onto the canvas places one, and a
/// right-click has the rest.
fn libraries_tree(panel: &mut egui::Ui, ui: &mut Ui, building: bool) -> Option<LibraryAsk> {
    let opened = ui.workspace.opened().is_some();
    if !opened {
        panel.weak("Open a model to see its classes and code.");
    }
    if !ui.workspace.has_folder() {
        return None;
    }
    if ui.tree.newest_read.is_none_or(|at| at.elapsed() >= NEWEST_READ_AGAIN) {
        ui.tree.newest = ui.workspace.newest_libraries();
        ui.tree.newest_read = Some(std::time::Instant::now());
    }
    let code = match code_listing(ui) {
        Ok(listed) => listed.clone(),
        Err(why) => {
            panel.colored_label(c32(pal().problem), format!("The code can't be listed: {why}"));
            Vec::new()
        }
    };
    let drafts = ui.workspace.drafts();
    let contents = libraries::Contents { model: opened.then(|| ui.workspace.model()), code: &code, newest: &ui.tree.newest, drafts: &drafts, opened: &ui.tree.opened };
    let rows = libraries::rows(&contents, &ui.tree.folds);
    let files_open = ui.code.windows.keys();
    let selected = ui.class_selected.as_deref();

    let mut asked = None;
    panel.spacing_mut().item_spacing.y = 0.0;
    let (area, _) = panel.allocate_exact_size(egui::vec2(panel.available_width(), TREE_ROW * rows.len() as f32), egui::Sense::hover());
    let place_of = |at: usize| egui::Rect::from_min_size(egui::pos2(area.left(), area.top() + TREE_ROW * at as f32), egui::vec2(area.width(), TREE_ROW));

    // Where what is dragged would land: the folder under the pointer, or the one the class under
    // it is in.
    let pointer = panel.input(|input| input.pointer.latest_pos()).filter(|at| panel.clip_rect().contains(*at) && area.contains(*at));
    let landing = ui.dragging.as_ref().filter(|dragged| dragged.own).zip(pointer).and_then(|(dragged, at)| {
        let row = rows.get(((at.y - area.top()) / TREE_ROW) as usize)?;
        let folder = libraries::takes(row, ui.workspace.library_at(&dragged.path).as_deref())?;
        Some((folder, libraries::dropped_on(&dragged.path, folder)?))
    });
    if ui.dragging.is_some() {
        // A long tree scrolls while the pointer waits at its edge.
        let clip = panel.clip_rect();
        if let Some(at) = panel.input(|input| input.pointer.latest_pos()).filter(|at| clip.x_range().contains(at.x)) {
            let by = if at.y < clip.top() + TREE_ROW { 6.0 } else if at.y > clip.bottom() - TREE_ROW { -6.0 } else { 0.0 };
            if by != 0.0 {
                panel.scroll_with_delta(egui::vec2(0.0, by));
                panel.ctx().request_repaint();
            }
        }
        if let (Some(dragged), Some((_, to)), true) = (&ui.dragging, &landing, panel.input(|input| input.pointer.any_released())) {
            asked = Some(LibraryAsk::Drop(dragged.clone(), to.clone()));
        }
    }

    for (at, row) in rows.iter().enumerate() {
        let rect = place_of(at);
        if !panel.is_rect_visible(rect) {
            continue;
        }
        let takes = landing.as_ref().is_some_and(|(folder, _)| match &row.kind {
            RowKind::Model => folder.is_none(),
            RowKind::Folder { .. } | RowKind::Library { .. } => *folder == Some(row.path.as_str()),
            _ => false,
        });
        let shown = match &row.kind {
            RowKind::Class { .. } => selected == Some(row.path.as_str()),
            RowKind::File(key) => files_open.contains(key),
            _ => false,
        };
        // Its library can be opened for editing, which its menu offers.
        let offered = ui.workspace.library_at(&row.path).is_some_and(|library| libraries::editing(ui.workspace.model(), &library, &drafts, &ui.tree.opened) == Editing::Offered);
        if let Some(of_row) = tree_row(panel, rect, row, (shown, takes), offered, building) {
            asked = Some(of_row);
        }
    }
    panel.add_space(6.0);
    if panel.button("Add library\u{2026}").on_hover_text("Every library installed, to use one in this model, or to import, export or delete one").clicked() {
        asked = Some(LibraryAsk::Installed);
    }
    panel.add_space(4.0);
    asked
}

/// One row of the tree: what folds it, its icon, its name and what it adds at its right. It is
/// `shown` when its class or file is, `takes` what is dragged over it, and its library may be
/// `offered` for editing.
fn tree_row(panel: &mut egui::Ui, rect: egui::Rect, row: &libraries::Row, (shown, takes): (bool, bool), offered: bool, building: bool) -> Option<LibraryAsk> {
    let mut asked = None;
    let id = panel.id().with(("library row", &row.path, &row.name, row.depth, std::mem::discriminant(&row.kind), row.fold.as_ref().map(|(node, _)| node), file_of(row)));
    let response = panel.interact(rect, id, egui::Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, shown, &row.name));

    let palette = pal();
    let ground = if takes || shown {
        Some(c32(palette.selection))
    } else if response.hovered() || response.context_menu_opened() || response.has_focus() {
        Some(c32(palette.hover))
    } else {
        None
    };
    let painter = panel.painter().with_clip_rect(rect.intersect(panel.clip_rect()));
    if let Some(ground) = ground {
        painter.rect_filled(rect, 4.0, ground);
    }
    if takes || response.has_focus() {
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.5, c32(palette.accent)), egui::StrokeKind::Inside);
    }
    let root = matches!(row.kind, RowKind::Model | RowKind::BuiltIn | RowKind::Library { .. } | RowKind::SharedCode);
    let on = takes || shown;
    let text = c32(if on { palette.selection_text } else { palette.text });
    let muted = c32(if on { palette.selection_text } else { palette.muted });
    let middle = rect.center().y;
    let left = rect.left() + 2.0 + TREE_INDENT * row.depth as f32;
    if let Some((_, open)) = &row.fold {
        let centre = egui::pos2(left + 6.0, middle);
        let points = if *open { [(-4.0, -2.0), (4.0, -2.0), (0.0, 3.0)] } else { [(-2.0, -4.0), (3.0, 0.0), (-2.0, 4.0)] };
        painter.add(egui::Shape::convex_polygon(points.map(|(x, y)| centre + egui::vec2(x, y)).to_vec(), muted, egui::Stroke::NONE));
    }
    paint_kind(&painter, egui::pos2(left + 21.0, middle), row, muted, c32(palette.accent));

    // What stands at the right first, since the name gets the room it leaves.
    let mut right = rect.right() - 6.0;
    // A button ending at `end`, its icon drawn on it by the caller.
    let button = |panel: &egui::Ui, end: f32, words: &str, hint: &str| {
        let place = egui::Rect::from_min_max(egui::pos2(end - 24.0, rect.top() + 2.0), egui::pos2(end, rect.bottom() - 2.0));
        let button = panel.interact(place, id.with(words), if building { egui::Sense::click() } else { egui::Sense::hover() });
        let button = button.on_hover_text(if building { hint } else { RESET_FIRST });
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, building, words));
        if building && (button.hovered() || button.has_focus()) {
            painter.rect_filled(place, 4.0, c32(palette.raised));
        }
        if button.has_focus() {
            painter.rect_stroke(place, 4.0, egui::Stroke::new(1.5, c32(palette.accent)), egui::StrokeKind::Inside);
        }
        (button.clicked(), place, if building { text } else { muted.gamma_multiply(0.6) })
    };
    if row.kind == RowKind::Model {
        let (clicked, place, colour) = button(panel, right, "New folder", "New folder");
        paint_folder(&painter, place.center() - egui::vec2(3.0, 0.0), colour);
        let plus = place.center() + egui::vec2(8.0, -3.0);
        for reach in [egui::vec2(3.0, 0.0), egui::vec2(0.0, 3.0)] {
            painter.line_segment([plus - reach, plus + reach], egui::Stroke::new(1.5, colour));
        }
        if clicked {
            asked = Some(LibraryAsk::NewFolder(None));
        }
        right = place.left() - 4.0;
    }
    if matches!(row.kind, RowKind::Library { editing: Editing::Draft, .. }) {
        let (clicked, place, colour) = button(panel, right, "Throw the draft away", DISCARD_DRAFT);
        paint_bin(&painter, place.center(), colour);
        if clicked {
            asked = Some(LibraryAsk::DiscardDraft(row.path.clone()));
        }
        right = place.left() - 2.0;
    }
    let publishes = match &row.kind {
        RowKind::Library { editing: Editing::Draft, .. } => Some(("Publish the draft", PUBLISH_DRAFT, LibraryAsk::Publish(row.path.clone()))),
        RowKind::Module { publishes: true, .. } => Some(("Publish as a library", PUBLISH_MODULE, LibraryAsk::PublishModule(row.name.clone()))),
        _ => None,
    };
    if let Some((words, hint, ask)) = publishes {
        let (clicked, place, colour) = button(panel, right, words, hint);
        paint_publish(&painter, place.center(), colour);
        if clicked {
            asked = Some(ask);
        }
        right = place.left() - 4.0;
    }
    // While it is edited here the menu still has the upgrade, which leaves the draft behind.
    if let RowKind::Library { version, newer: Some(newer), editing: Editing::No | Editing::Offered, .. } = &row.kind {
        let words = painter.layout_no_wrap(format!("Upgrade to v{newer}"), egui::FontId::proportional(theme::TEXT_SIZE - 2.0), c32(palette.accent));
        let place = egui::Rect::from_min_max(egui::pos2(right - words.size().x - 12.0, rect.top() + 3.0), egui::pos2(right, rect.bottom() - 3.0));
        let badge = panel.interact(place, id.with("newer"), egui::Sense::click());
        let badge = badge.on_hover_text(if building { format!("Version {newer} is installed, and this model uses version {version}. It asks first.") } else { format!("Version {newer} is installed. {RESET_FIRST}.") });
        badge.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, building, format!("Upgrade {} to v{newer}", row.name)));
        painter.rect(place, 8.0, c32(if badge.hovered() && building { palette.hover } else { palette.raised }), egui::Stroke::new(1.0, c32(palette.accent)), egui::StrokeKind::Inside);
        painter.galley(egui::pos2(place.left() + 6.0, middle - words.size().y / 2.0), words, c32(palette.accent));
        if badge.clicked() && building {
            asked = Some(LibraryAsk::Upgrade(row.path.clone(), *version, *newer));
        }
        right = place.left() - 6.0;
    }

    let font = match row.kind {
        RowKind::File(_) => egui::FontId::monospace(theme::TEXT_SIZE - 1.0),
        _ => egui::FontId::proportional(theme::TEXT_SIZE),
    };
    let start = left + 33.0;
    let colour = match &row.kind {
        RowKind::Module { problem: Some(_), .. } if !on => c32(palette.problem),
        RowKind::MoreFiles => muted,
        _ => text,
    };
    let mut job = egui::text::LayoutJob::simple_singleline(row.name.clone(), font.clone(), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - start).max(20.0));
    let name = painter.layout_job(job);
    let mut after = start + name.size().x + 6.0;
    let name_at = egui::pos2(start, middle - name.size().y / 2.0);
    painter.galley(name_at, name.clone(), colour);
    if root {
        // Heavier, as the theme has one weight: drawn again a hair to the right.
        painter.galley(name_at + egui::vec2(0.5, 0.0), name, colour);
    }
    let beside = match &row.kind {
        RowKind::Library { version, editing: Editing::Draft, .. } => Some(format!("v{version}, draft")),
        RowKind::Library { version, editing: Editing::Opened, .. } => Some(format!("v{version}, editing")),
        RowKind::Library { version, .. } => Some(format!("v{version}")),
        RowKind::Folder { empty: true, .. } => Some("empty".to_string()),
        _ => None,
    };
    let marked = matches!(row.kind, RowKind::Library { editing: Editing::Draft | Editing::Opened, .. });
    let muted = if marked && !on { c32(palette.note) } else { muted };
    if let Some(beside) = beside
        && after < right
    {
        let size = painter.with_clip_rect(rect.with_max_x(right).intersect(panel.clip_rect())).text(egui::pos2(after, middle), egui::Align2::LEFT_CENTER, beside, font, muted);
        after = size.right() + 6.0;
    }
    if matches!(row.kind, RowKind::Class { set_here: true, .. }) && after < right {
        painter.circle_filled(egui::pos2(after + 2.0, middle), 3.0, c32(if on { palette.selection_text } else { palette.accent }));
    }

    let places = matches!(row.kind, RowKind::Class { mu: false, .. });
    let own = matches!(row.kind, RowKind::Class { whose, .. } | RowKind::Folder { whose, .. } if whose.changes());
    if building && (places || own) {
        if response.hovered() && !matches!(row.kind, RowKind::Folder { .. }) {
            panel.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            asked = Some(LibraryAsk::Drag(Dragged { path: row.path.clone(), folder: matches!(row.kind, RowKind::Folder { .. }), own, places }));
        }
    }
    if response.clicked() {
        asked = match (&row.kind, &row.fold) {
            (RowKind::Class { .. }, _) => Some(LibraryAsk::Open(row.path.clone())),
            (RowKind::File(key), _) => Some(LibraryAsk::OpenFile(key.clone())),
            (_, Some((node, _))) => Some(LibraryAsk::Fold(node.clone())),
            _ => None,
        };
    }
    if let Some(ask) = row_menu(&response, row, offered, building) {
        asked = Some(ask);
    }
    let lines = row_hint(row, building);
    // What stands at the right has a hint of its own, which the row's would cover.
    let at_name = response.hover_pos().is_none_or(|at| at.x < right);
    if !lines.is_empty() && at_name {
        response.on_hover_ui(|hover| {
            for line in lines {
                hover.label(line);
            }
        });
    }
    asked
}

/// The source file a row stands for, which tells apart rows of one name.
fn file_of(row: &libraries::Row) -> Option<&CodeKey> {
    match &row.kind {
        RowKind::File(key) => Some(key),
        _ => None,
    }
}

/// A row's hover text: a class's path, then what it is and what can be done with it.
fn row_hint(row: &libraries::Row, building: bool) -> Vec<String> {
    let mut lines = Vec::new();
    match &row.kind {
        RowKind::Class { mu, whose, set_here } => {
            if row.path != row.name {
                lines.push(row.path.clone());
            }
            if *set_here {
                lines.push("This model sets values of its own for it.".to_string());
            }
            let does = match (mu, whose) {
                (_, _) if !building => "Click to see its values. Reset first to place one or change it.",
                (true, Whose::Library) => "Click to see its values. A Source makes its MUs once its MU class is set to it.",
                (true, _) => "Click to see and change its values. A Source makes its MUs once its MU class is set to it.",
                (false, Whose::Library) => "Drag it onto the canvas to place one, or click to see its values.",
                (false, Whose::Draft) => "Drag it onto the canvas to place one or onto a folder of its library to move it, or click to see and change its values in this model's draft.",
                (false, Whose::Model) => "Drag it onto the canvas to place one or onto a folder to move it, or click to see and change its values.",
                (false, Whose::BuiltIn) => "Drag it onto the canvas to place one, or click to see and change this model's values for it.",
            };
            lines.push(does.to_string());
        }
        RowKind::Library { about, editing, version, .. } => {
            lines.extend(about.lines().map(str::to_string));
            match editing {
                Editing::Draft => lines.push(format!("This model uses its own draft of it, begun from v{version}, until you publish it or throw it away. Other models don't see it.")),
                Editing::Opened => lines.push("Open for editing: your first change makes this model's own draft of it.".to_string()),
                Editing::Offered | Editing::No => {}
            }
        }
        RowKind::Module { problem: Some(problem), .. } => lines.push(problem.clone()),
        RowKind::Module { publishes: true, .. } => lines.push("This model's own code. Published as a library, other models can use it too.".to_string()),
        RowKind::Module { .. } => {}
        RowKind::File(_) => lines.push("Open it read-only in a code window.".to_string()),
        RowKind::Folder { .. } if row.path != row.name => lines.push(row.path.clone()),
        RowKind::Model => lines.push("This model's own classes, MU classes and code.".to_string()),
        RowKind::BuiltIn => lines.push("The built-in classes every model has. A dot marks those this model sets values for.".to_string()),
        RowKind::SharedCode => lines.push("Code modules in code/ that every model in the folder may call.".to_string()),
        RowKind::Folder { .. } | RowKind::MoreFiles => {}
    }
    lines
}

/// What publishing a library's draft does, for its hover.
const PUBLISH_DRAFT: &str = "Make this model's draft the library's next version, which other models can then use. It asks first";

/// What publishing a module of the model's own does, for its hover.
const PUBLISH_MODULE: &str = "Publish this code as a library, which other models can then use. It asks for the library's name first";

/// What throwing a library's draft away does, for its hover.
const DISCARD_DRAFT: &str = "Throw this model's draft of the library away, and use the version it was begun from again. It asks first";

/// What "Edit in library" does, for its hover.
const EDIT_IN_LIBRARY: &str = "Change the library itself, in this model's own draft of it, which your first change makes. Other models keep the version they use until you publish the draft and upgrade them";

/// A row's right-click menu. What changes the model waits for no run in progress.
fn row_menu(response: &egui::Response, row: &libraries::Row, offered: bool, building: bool) -> Option<LibraryAsk> {
    let path = || row.path.clone();
    let items: Vec<(String, &str, LibraryAsk)> = match &row.kind {
        RowKind::Model => vec![("New folder\u{2026}".into(), "A folder for this model's own classes", LibraryAsk::NewFolder(None))],
        RowKind::Folder { whose, empty } if whose.changes() => {
            let mut items: Vec<(String, &str, LibraryAsk)> = vec![
                ("New folder\u{2026}".into(), "A folder inside this one", LibraryAsk::NewFolder(Some(path()))),
                ("Rename\u{2026}".into(), "Give it another name, or a path to move it, with everything in it", LibraryAsk::RenameFolder(path())),
            ];
            if *empty {
                items.push(("Remove".into(), "Remove this empty folder", LibraryAsk::RemoveFolder(path())));
            }
            items
        }
        RowKind::Class { whose, .. } => {
            let mut items: Vec<(String, &str, LibraryAsk)> = vec![("Derive\u{2026}".into(), "A new class of this model's own derived from this one, giving what it gives", LibraryAsk::Derive(path()))];
            match whose {
                Whose::Model => items.extend([
                    ("Duplicate\u{2026}".to_string(), "A copy of this class, with its parent and values, not linked to it", LibraryAsk::Duplicate(path())),
                    ("Rename\u{2026}".to_string(), "Give it another name, or a path to move it, which its classes and instances follow", LibraryAsk::Rename(path())),
                    ("Remove\u{2026}".to_string(), "Remove this class, naming first what depends on it", LibraryAsk::Remove(path())),
                ]),
                Whose::Library | Whose::Draft => {
                    if offered {
                        items.push(("Edit in library".into(), EDIT_IN_LIBRARY, LibraryAsk::EditLibrary(path())));
                    }
                    items.push(("Copy into this model".into(), "A copy of this model's own, with the library's classes it derives from, no longer linked to the library", LibraryAsk::CopyIntoModel(path())));
                    if *whose == Whose::Draft {
                        items.extend([
                            ("Rename\u{2026}".to_string(), "Give it another name in the library, or a path in it to move it, which its classes and instances follow", LibraryAsk::Rename(path())),
                            ("Remove\u{2026}".to_string(), "Remove it from this model's draft of the library, naming first what depends on it", LibraryAsk::Remove(path())),
                        ]);
                    }
                }
                Whose::BuiltIn => {}
            }
            items
        }
        RowKind::Library { version, newer, editing, .. } => {
            let mut items: Vec<(String, &str, LibraryAsk)> = Vec::new();
            if let Some(newer) = newer {
                items.push((format!("Upgrade to v{newer}\u{2026}"), "Use the newest version installed. It asks first", LibraryAsk::Upgrade(path(), *version, *newer)));
            }
            if offered {
                items.push(("Edit in library".into(), EDIT_IN_LIBRARY, LibraryAsk::EditLibrary(path())));
            }
            if matches!(editing, Editing::Draft | Editing::Opened) {
                items.push(("New folder\u{2026}".into(), "A folder at the library's top, in this model's draft of it", LibraryAsk::NewFolder(Some(path()))));
            }
            if *editing == Editing::Draft {
                items.push(("Publish the draft\u{2026}".into(), PUBLISH_DRAFT, LibraryAsk::Publish(path())));
                items.push(("Throw the draft away\u{2026}".into(), DISCARD_DRAFT, LibraryAsk::DiscardDraft(path())));
            }
            items.push((format!("Export v{version}\u{2026}"), "Write this version, and what it builds on, as one file for another crabsim", LibraryAsk::Export(row.name.clone(), *version)));
            items
        }
        RowKind::Module { publishes: true, .. } => vec![("Publish as a library\u{2026}".into(), PUBLISH_MODULE, LibraryAsk::PublishModule(row.name.clone()))],
        _ => return None,
    };
    let mut asked = None;
    response.context_menu(|menu| {
        for (words, hint, ask) in items {
            let enabled = building || matches!(ask, LibraryAsk::Export(..));
            if menu.add_enabled(enabled, egui::Button::new(words)).on_hover_text(hint).on_disabled_hover_text(RESET_FIRST).clicked() {
                asked = Some(ask);
                menu.close();
            }
        }
    });
    asked
}

/// A row's icon, about 14 points across, around `centre`: books for a library, a folder, an
/// object's outline for a class, a filled box for an MU class, angle brackets for a code module
/// and a page for a file.
fn paint_kind(painter: &egui::Painter, centre: egui::Pos2, row: &libraries::Row, colour: egui::Color32, accent: egui::Color32) {
    let stroke = egui::Stroke::new(1.4, colour);
    let at = |x: f32, y: f32| centre + egui::vec2(x, y);
    match &row.kind {
        RowKind::Model | RowKind::File(_) => {
            painter.rect_stroke(egui::Rect::from_center_size(centre, egui::vec2(10.0, 13.0)), 1.5, stroke, egui::StrokeKind::Middle);
            for y in [-2.5, 1.0] {
                painter.line_segment([at(-2.5, y), at(2.5, y)], stroke);
            }
        }
        RowKind::BuiltIn | RowKind::Library { .. } => {
            for (left, height) in [(-6.5, 11.0), (-2.0, 13.0), (2.5, 9.0)] {
                painter.rect_stroke(egui::Rect::from_min_max(at(left, 6.5 - height), at(left + 3.0, 6.5)), 0.5, stroke, egui::StrokeKind::Middle);
            }
        }
        RowKind::Folder { .. } => paint_folder(painter, centre, colour),
        RowKind::Class { mu: false, .. } => {
            painter.rect_stroke(egui::Rect::from_center_size(centre, egui::vec2(13.0, 10.0)), 2.0, stroke, egui::StrokeKind::Middle);
            painter.circle_filled(centre, 1.8, colour);
        }
        RowKind::Class { mu: true, .. } => {
            painter.rect_filled(egui::Rect::from_center_size(centre, egui::vec2(8.0, 8.0)), 1.5, accent);
        }
        RowKind::Module { .. } | RowKind::SharedCode => {
            for side in [-1.0, 1.0] {
                painter.line(vec![at(side * 3.0, -4.5), at(side * 7.0, 0.0), at(side * 3.0, 4.5)], stroke);
            }
        }
        RowKind::MoreFiles => {}
    }
}

fn paint_folder(painter: &egui::Painter, centre: egui::Pos2, colour: egui::Color32) {
    let at = |x: f32, y: f32| centre + egui::vec2(x, y);
    painter.add(egui::Shape::closed_line(
        vec![at(-6.5, -5.0), at(-1.5, -5.0), at(0.0, -3.0), at(6.5, -3.0), at(6.5, 5.0), at(-6.5, 5.0)],
        egui::Stroke::new(1.4, colour),
    ));
}

/// A bin, about 12 points high, for what is thrown away.
fn paint_bin(painter: &egui::Painter, centre: egui::Pos2, colour: egui::Color32) {
    let stroke = egui::Stroke::new(1.4, colour);
    let at = |x: f32, y: f32| centre + egui::vec2(x, y);
    painter.line_segment([at(-5.5, -4.0), at(5.5, -4.0)], stroke);
    painter.line(vec![at(-2.0, -4.0), at(-2.0, -6.0), at(2.0, -6.0), at(2.0, -4.0)], stroke);
    painter.line(vec![at(-4.0, -4.0), at(-3.2, 6.0), at(3.2, 6.0), at(4.0, -4.0)], stroke);
    for x in [-1.2, 1.2] {
        painter.line_segment([at(x, -1.5), at(x, 3.5)], stroke);
    }
}

/// An arrow up out of a tray, about 12 points high, for what is published.
fn paint_publish(painter: &egui::Painter, centre: egui::Pos2, colour: egui::Color32) {
    let stroke = egui::Stroke::new(1.4, colour);
    let at = |x: f32, y: f32| centre + egui::vec2(x, y);
    painter.line_segment([at(0.0, 2.5), at(0.0, -6.0)], stroke);
    painter.line(vec![at(-3.0, -3.0), at(0.0, -6.0), at(3.0, -3.0)], stroke);
    painter.line(vec![at(-5.5, 2.0), at(-5.5, 6.0), at(5.5, 6.0), at(5.5, 2.0)], stroke);
}

/// Does what the Libraries panel or the class window asked for.
fn do_in_libraries(ui: &mut Ui, asked: LibraryAsk, wall: Duration) {
    match asked {
        LibraryAsk::Fold(node) => return ui.tree.folds.toggle(&node),
        LibraryAsk::Drag(dragged) => return ui.dragging = Some(dragged),
        LibraryAsk::OpenFile(key) => return open_code(ui, key, None),
        LibraryAsk::Open(class) => show_class(ui, class),
        LibraryAsk::Drop(dragged, to) if dragged.folder => build(ui, Building::MoveFolder { folder: dragged.path, to }),
        LibraryAsk::Drop(dragged, to) => build(ui, Building::RenameClass { name: dragged.path, to }),
        LibraryAsk::Derive(parent) => {
            // Beside a parent of the model's own, else at the model's top.
            let folder = if ui.workspace.library_words(&parent).is_none() { folder_of(&parent).map(str::to_string) } else { None };
            ui.asking = Some(Asking { for_what: AskFor::DeriveClass { parent, folder }, typed: String::new() });
        }
        LibraryAsk::Duplicate(name) => {
            let typed = format!("{} copy", own_name(&name));
            ui.asking = Some(Asking { for_what: AskFor::DuplicateClass { name }, typed });
        }
        LibraryAsk::Rename(name) => {
            let typed = own_name(&name).to_string();
            ui.asking = Some(Asking { for_what: AskFor::RenameClass { name }, typed });
        }
        LibraryAsk::Remove(name) => remove_class_asking(ui, name),
        LibraryAsk::CopyIntoModel(class) => build(ui, Building::CopyIntoModel { class }),
        LibraryAsk::NewFolder(inside) => ui.asking = Some(Asking { for_what: AskFor::NewFolder { inside }, typed: String::new() }),
        LibraryAsk::RenameFolder(folder) => {
            let typed = own_name(&folder).to_string();
            ui.asking = Some(Asking { for_what: AskFor::RenameFolder { folder }, typed });
        }
        LibraryAsk::RemoveFolder(folder) => build(ui, Building::RemoveFolder { folder }),
        LibraryAsk::Upgrade(library, from, to) => ask_to_use(ui, library, Some(from), to),
        LibraryAsk::Installed => ui.library_dialog = Some(LibraryDialog::installed(&ui.workspace, None)),
        LibraryAsk::EditLibrary(path) => {
            let Some(library) = ui.workspace.library_at(&path) else { return };
            ui.tree.opened.insert(library);
            // Its window stays as it is when that is where it was asked.
            if folder_of(&path).is_some() && ui.class_window.as_ref().is_none_or(|window| window.class != path) {
                show_class(ui, path);
            }
        }
        LibraryAsk::Export(library, version) => {
            let file = ui.workspace.export_file(&library, version);
            ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused: None, from_list: false });
        }
        LibraryAsk::Publish(library) => {
            let version = ui.workspace.next_version(&library);
            let overtaken = ui.workspace.overtaken(&library);
            ui.library_dialog = Some(LibraryDialog::Publish { library, version, overtaken });
        }
        LibraryAsk::PublishModule(module) => ui.library_dialog = Some(LibraryDialog::PublishModule(ui.workspace.module_publishing(&module))),
        LibraryAsk::DiscardDraft(library) => {
            let to = ui.workspace.model().library_version(&library);
            ui.library_dialog = Some(LibraryDialog::DiscardDraft { library, to });
        }
    }
    ui.view.commanded(wall);
}

/// A dialog about libraries (ADR 0040, spec issue 339, F4).
enum LibraryDialog {
    /// Every library installed, with what the open model can do with each version, and what the
    /// last import, export or deletion did.
    Installed { list: Result<Vec<Installed>, String>, note: Option<String> },
    /// Whether to upgrade, since it can rewrite what the model names.
    Upgrade { library: String, from: u32, to: u32 },
    /// Versions of a library meet once the model uses `library` at `to`: keep each, or use one.
    Meetings { library: String, from: Option<u32>, to: u32, meetings: Vec<Meeting> },
    Delete { library: String, version: u32 },
    /// `clashes` once the file is known to bring a version installed already with other files.
    Import { file: String, offered: Vec<String>, clashes: Vec<Clash>, refused: Option<String> },
    /// `from_list` when it was opened from the installed libraries, which it returns to.
    Export { library: String, version: u32, file: String, refused: Option<String>, from_list: bool },
    /// `overtaken` as `Workspace::overtaken` gives it, read once.
    Publish { library: String, version: u32, overtaken: Option<(u32, u32)> },
    PublishModule(ModulePublishing),
    /// Whether to throw the model's draft away, which goes back to version `to`.
    DiscardDraft { library: String, to: Option<u32> },
}

impl LibraryDialog {
    fn installed(workspace: &Workspace, note: Option<String>) -> LibraryDialog {
        LibraryDialog::Installed { list: workspace.installed_libraries(), note }
    }
}

/// Makes the model use `library` at `to`, asking first what to do where versions of a library
/// then meet, and before an upgrade.
fn ask_to_use(ui: &mut Ui, library: String, from: Option<u32>, to: u32) {
    let meetings = ui.workspace.meetings(&library, to, &BTreeMap::new());
    ui.library_dialog = match from {
        _ if !meetings.is_empty() => Some(LibraryDialog::Meetings { library, from, to, meetings }),
        Some(from) => Some(LibraryDialog::Upgrade { library, from, to }),
        None => {
            ui.library_dialog = None;
            return build(ui, Building::UseLibrary { library, from, to, versions: BTreeMap::new() });
        }
    };
}

/// Draws the open library dialog, if any, and does what it is told except changing the model.
/// Returns the change confirmed in it.
fn library_dialog(ctx: &egui::Context, ui: &mut Ui) -> Option<Building> {
    // One asked about first, such as an agent holding the model, is answered first.
    if ui.confirm_building.is_some() {
        return None;
    }
    match ui.library_dialog.take()? {
        LibraryDialog::Installed { list, note } => {
            installed_dialog(ctx, ui, list, note);
            None
        }
        LibraryDialog::Upgrade { library, from, to } => {
            let draft = ui.workspace.drafts().contains(&library);
            let answer = library_question(ctx, &format!("Upgrade {library} from v{from} to v{to}?"), "Upgrade", |modal| {
                modal.label("The model then uses the newer version's values and code, and follows the classes it renamed or moved. Results may change. Undo takes it back.");
                if draft {
                    modal.colored_label(c32(pal().note), format!("This model's own draft of {library} is no longer used then: what you changed in it isn't in v{to} unless you publish it first."));
                }
            });
            match answer {
                None => ui.library_dialog = Some(LibraryDialog::Upgrade { library, from, to }),
                Some(true) => return Some(Building::UseLibrary { library, from: Some(from), to, versions: BTreeMap::new() }),
                Some(false) => {}
            }
            None
        }
        LibraryDialog::Meetings { library, from, to, meetings } => meetings_dialog(ctx, ui, (library, from, to), meetings),
        LibraryDialog::Delete { library, version } => {
            let answer = library_question(ctx, &format!("Delete {library} v{version}?"), "Delete", |modal| {
                modal.label("It goes from the libraries installed in crabsim. This models folder keeps a copy while a model or a stored run in it uses it, and other folders keep the copies they have. Undo doesn't bring it back: export it first if you may want it again.");
            });
            ui.library_dialog = Some(match answer {
                None => LibraryDialog::Delete { library, version },
                Some(true) => {
                    let done = ui.workspace.delete_library(&library, version).unwrap_or_else(|why| format!("{library} v{version} isn't deleted: {why}"));
                    ui.tree.newest_read = None;
                    LibraryDialog::installed(&ui.workspace, Some(done))
                }
                Some(false) => LibraryDialog::installed(&ui.workspace, None),
            });
            None
        }
        LibraryDialog::Import { file, offered, clashes, refused } => {
            import_dialog(ctx, ui, file, offered, clashes, refused);
            None
        }
        LibraryDialog::Export { library, version, file, refused, from_list } => {
            export_dialog(ctx, ui, (library, version), file, refused, from_list);
            None
        }
        LibraryDialog::Publish { library, version, overtaken } => {
            let answer = library_question(ctx, &format!("Publish {library} as v{version}?"), "Publish", |modal| {
                modal.label(format!("This model's draft becomes version {version} of {library}, which never changes again, and this model then uses it. Other models keep the version they use until you upgrade them."));
                if let Some((from, newest)) = overtaken {
                    prose_in(modal, &format!("The draft was begun from v{from}, and the newest installed is v{newest}. Classes v{newest} moved or renamed go where it has them, here and in this model. What else v{newest} changed, such as values, isn't in the draft, so v{version} goes without it."), c32(pal().note));
                }
            });
            match answer {
                None => ui.library_dialog = Some(LibraryDialog::Publish { library, version, overtaken }),
                Some(true) => return Some(Building::PublishDraft { library, version }),
                Some(false) => {}
            }
            None
        }
        LibraryDialog::PublishModule(publishing) => publish_module_dialog(ctx, ui, publishing),
        LibraryDialog::DiscardDraft { library, to } => {
            let answer = library_question(ctx, &format!("Throw away the draft of {library}?"), "Throw away", |modal| {
                let to = to.map_or_else(String::new, |to| format!(" v{to}"));
                modal.label(format!("This model uses {library}{to} again, and everything changed in its draft goes: classes, values and code. Undo brings the draft back."));
            });
            match answer {
                None => ui.library_dialog = Some(LibraryDialog::DiscardDraft { library, to }),
                Some(true) => return Some(Building::DiscardDraft { library }),
                Some(false) => {}
            }
            None
        }
    }
}

/// A question about a library, answered with `yes` or Cancel; `None` while it is open.
fn library_question(ctx: &egui::Context, heading: &str, yes: &str, body: impl FnOnce(&mut egui::Ui)) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new(("library question", heading))).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(heading);
        body(modal);
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[yes, "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// A question's choices, one of which is marked, each with what it does under it.
fn choose<T: Copy + PartialEq>(ui: &mut egui::Ui, choices: &[Choice<T>], chosen: &mut Option<T>) {
    for choice in choices {
        if ui.radio(*chosen == Some(choice.value), &choice.label).clicked() {
            *chosen = Some(choice.value);
        }
        let faint = ui.visuals().weak_text_color();
        ui.horizontal(|row| {
            row.add_space(22.0);
            row.vertical(|under| prose_in(under, &choice.means, faint));
        });
    }
}

/// Each meeting of versions with its choices.
fn choose_meetings(ui: &mut egui::Ui, meetings: &mut [Meeting]) {
    for meeting in meetings {
        ui.push_id(meeting.library.clone(), |ui| {
            ui.add_space(4.0);
            prose(ui, &meeting.words());
            choose(ui, &meeting.choices(), &mut meeting.chosen);
        });
    }
}

/// Each clash of an import with its choices.
fn choose_clashes(ui: &mut egui::Ui, clashes: &mut [Clash]) {
    for clash in clashes {
        ui.push_id((clash.library.clone(), clash.version), |ui| {
            ui.add_space(4.0);
            prose(ui, &clash.words());
            choose(ui, &clash.choices(), &mut clash.chosen);
        });
    }
}

/// The choices a waiting request about a library comes with, on its card, which the user may
/// change. Returns what accepting it then goes with, or none while one isn't chosen.
fn request_choices(card: &mut egui::Ui, request: &RequestLine, state: &mut StatusTab) -> Option<AcceptedWith> {
    let (Some(proposed), Some(mut choices)) = (request.choices.as_ref(), state.choices_of(request)) else {
        return Some(AcceptedWith::default());
    };
    let before = choices.clone();
    card.push_id(("choices", &request.id), |card| match &mut choices {
        RequestChoices::Meetings(meetings) => choose_meetings(card, meetings),
        RequestChoices::Clashes(clashes) => choose_clashes(card, clashes),
    });
    card.add_space(4.0);
    let with = choices.accepted_over(proposed);
    if choices != before {
        state.choices.insert(request.id.clone(), choices);
    }
    with
}

/// Asks what to do where versions of a library meet, before the model uses `library` at `to`. An
/// answer can make others meet, so it asks until none does.
fn meetings_dialog(ctx: &egui::Context, ui: &mut Ui, (library, from, to): (String, Option<u32>, u32), mut meetings: Vec<Meeting>) -> Option<Building> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("versions meet")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading(match from {
            Some(from) => format!("Upgrade {library} from v{from} to v{to}: versions meet"),
            None => format!("Add {library} v{to}: versions meet"),
        });
        egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.6).show(modal, |modal| choose_meetings(modal, &mut meetings));
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let chosen = meetings_answered(&meetings);
            let yes = row.add_enabled(chosen.is_some(), egui::Button::new(if from.is_some() { "Upgrade" } else { "Add" })).on_disabled_hover_text("Choose above first");
            if yes.clicked() {
                answer = Some(chosen);
            }
            if row.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    match answer {
        None => ui.library_dialog = Some(LibraryDialog::Meetings { library, from, to, meetings }),
        Some(None) => {}
        Some(Some(versions)) => {
            let more: Vec<Meeting> = ui.workspace.meetings(&library, to, &versions).into_iter().filter(|meeting| meeting.chosen.is_none()).collect();
            if more.is_empty() {
                return Some(Building::UseLibrary { library, from, to, versions });
            }
            meetings.extend(more);
            ui.library_dialog = Some(LibraryDialog::Meetings { library, from, to, meetings });
        }
    }
    None
}

/// Every library installed in crabsim or copied into the models folder, with its versions: the
/// open model uses one from here, and one is exported, deleted or imported.
fn installed_dialog(ctx: &egui::Context, ui: &mut Ui, list: Result<Vec<Installed>, String>, note: Option<String>) {
    enum Ask {
        Close,
        Import,
        Use(String, Option<u32>, u32),
        Export(String, u32),
        Delete(String, u32),
    }
    let (opened, building) = (ui.workspace.opened().is_some(), ui.view.reloads_now());
    let mut asked = None;
    let modal = egui::Modal::new(egui::Id::new("installed libraries")).show(ctx, |modal| {
        modal.set_width(520.0);
        modal.heading("Libraries installed");
        if let Some(note) = &note {
            prose_in(modal, note, c32(pal().note));
        }
        match &list {
            Err(why) => {
                prose_in(modal, why, c32(pal().problem));
            }
            Ok(list) if list.is_empty() => {
                modal.weak("None yet. Import one from a .crablib file, or publish the code of a model: the arrow beside its module in the Libraries panel, or an agent can propose it.");
            }
            Ok(list) => {
                egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.6).show(modal, |modal| {
                    for library in list {
                        modal.add_space(6.0);
                        modal.strong(&library.library);
                        if !library.description.is_empty() {
                            let faint = modal.visuals().weak_text_color();
                            prose_in(modal, &library.description, faint);
                        }
                        for &version in &library.versions {
                            modal.push_id((&library.library, version), |modal| {
                                modal.horizontal(|row| {
                                    row.add_space(12.0);
                                    row.label(format!("v{version}"));
                                    let mut offered = |words: String, from: Option<u32>| {
                                        if row.add_enabled(building, egui::Button::new(words)).on_disabled_hover_text(RESET_FIRST).clicked() {
                                            asked = Some(Ask::Use(library.library.clone(), from, version));
                                        }
                                    };
                                    match library.offer(version) {
                                        _ if !opened => {}
                                        Offer::Add => offered("Add to this model".to_string(), None),
                                        Offer::Upgrade(from) => offered(format!("Upgrade from v{from}"), Some(from)),
                                        Offer::InUse => {
                                            row.weak("used by this model");
                                        }
                                        Offer::Older(used) => {
                                            row.weak("older").on_hover_text(format!("This model uses v{used}, and a model only moves to later versions. Undo takes an upgrade back"));
                                        }
                                    }
                                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
                                        if right.button("Delete\u{2026}").on_hover_text("Delete this version from crabsim. It asks first").clicked() {
                                            asked = Some(Ask::Delete(library.library.clone(), version));
                                        }
                                        if right.button("Export\u{2026}").on_hover_text("Write it, and what it builds on, as one file for another crabsim").clicked() {
                                            asked = Some(Ask::Export(library.library.clone(), version));
                                        }
                                    });
                                });
                            });
                        }
                    }
                });
            }
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            if row.button("Import\u{2026}").on_hover_text("Install the libraries of a .crablib file or a folder").clicked() {
                asked = Some(Ask::Import);
            }
            if row.button("Close").clicked() {
                asked = Some(Ask::Close);
            }
        });
    });
    if modal.should_close() && asked.is_none() {
        asked = Some(Ask::Close);
    }
    match asked {
        None => ui.library_dialog = Some(LibraryDialog::Installed { list, note }),
        Some(Ask::Close) => {}
        Some(Ask::Import) => {
            let offered = ui.workspace.crablib_files();
            let file = offered.first().cloned().unwrap_or_default();
            ui.library_dialog = Some(LibraryDialog::Import { file, offered, clashes: Vec::new(), refused: None });
        }
        Some(Ask::Use(library, from, to)) => ask_to_use(ui, library, from, to),
        Some(Ask::Export(library, version)) => {
            let file = ui.workspace.export_file(&library, version);
            ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused: None, from_list: true });
        }
        Some(Ask::Delete(library, version)) => ui.library_dialog = Some(LibraryDialog::Delete { library, version }),
    }
}

/// Asks which file to import, and what to do with each version installed already with other files:
/// nothing is imported until every one is answered.
fn import_dialog(ctx: &egui::Context, ui: &mut Ui, mut file: String, offered: Vec<String>, mut clashes: Vec<Clash>, refused: Option<String>) {
    let mut answer = None;
    let before = file.clone();
    let modal = egui::Modal::new(egui::Id::new("import library")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading("Import libraries");
        modal.label("A .crablib file, or a folder one was unpacked to: its path, or its name when it is in the models folder.");
        for name in &offered {
            if modal.selectable_label(file == *name, name).clicked() {
                file.clone_from(name);
            }
        }
        let field = modal.add(egui::TextEdit::singleline(&mut file).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if let Some(why) = &refused {
            prose_in(modal, why, c32(pal().problem));
        }
        if file == before {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.5).show(modal, |modal| choose_clashes(modal, &mut clashes));
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let ready = !file.trim().is_empty() && clashes_answered(&clashes).is_some();
            if row.add_enabled(ready, egui::Button::new("Import")).on_disabled_hover_text("Give the file and choose above first").clicked() || (entered && ready) {
                answer = Some(true);
            }
            if row.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    if file != before {
        // Its clashes were another file's.
        clashes.clear();
    }
    ui.library_dialog = Some(match answer {
        None => LibraryDialog::Import { refused: refused.filter(|_| file == before), file, offered, clashes },
        Some(false) => LibraryDialog::installed(&ui.workspace, None),
        Some(true) => match ui.workspace.import_library(&file, &clashes_answered(&clashes).unwrap_or_default()) {
            Ok(ImportOutcome::Imported(done)) => {
                ui.tree.newest_read = None;
                LibraryDialog::installed(&ui.workspace, Some(done))
            }
            Ok(ImportOutcome::Clashes(clashes)) => LibraryDialog::Import { file, offered, clashes, refused: None },
            Err(why) => LibraryDialog::Import { file, offered, clashes, refused: Some(why) },
        },
    });
}

/// Asks what the library is called that a module of the model's own code is published as, saying
/// what that makes.
fn publish_module_dialog(ctx: &egui::Context, ui: &mut Ui, mut publishing: ModulePublishing) -> Option<Building> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("publish module")).show(ctx, |modal| {
        modal.set_max_width(440.0);
        modal.heading(format!("Publish {} as a library", publishing.module));
        modal.label("Its code as it is now becomes a version that never changes again, which any model can use. This model keeps its own module and goes on running with that.");
        modal.add_space(4.0);
        let name = modal.label("The library's name");
        let field = modal.add(egui::TextEdit::singleline(&mut publishing.name).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY)).labelled_by(name.id);
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if !entered && modal.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        let version = publishing.version();
        modal.scope(|words| {
            // Room for the longest, so the buttons stay where they are while a name is typed.
            words.set_min_height(2.0 * words.text_style_height(&egui::TextStyle::Body) + 4.0);
            match (&version, publishing.becomes()) {
                (Err(why), _) => prose_in(words, why, c32(pal().problem)),
                (_, becomes) => prose_in(words, &becomes.unwrap_or_default(), c32(pal().text)),
            }
        });
        let faint = modal.visuals().weak_text_color();
        prose_in(modal, &format!("To use the library in this model too, call it something other than {}: a model can't have a module and a library of one name.", publishing.module), faint);
        prose_in(modal, "Undo doesn't take a version back. Add library\u{2026} lists it, where it can be deleted.", faint);
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let named = version.as_ref().ok().map(|version| (publishing.library().to_string(), *version));
            let words = named.as_ref().map_or_else(|| "Publish".to_string(), |(_, version)| format!("Publish v{version}"));
            if (row.add_enabled(named.is_some(), egui::Button::new(words)).on_disabled_hover_text("Give the library a name first").clicked() || entered) && named.is_some() {
                answer = Some(named);
            }
            if row.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    let Some(named) = answer else {
        ui.library_dialog = Some(LibraryDialog::PublishModule(publishing));
        return None;
    };
    named.map(|(library, version)| Building::PublishModule { module: publishing.module, library, version })
}

/// Asks where to write a version, saying when a file is there already.
fn export_dialog(ctx: &egui::Context, ui: &mut Ui, (library, version): (String, u32), mut file: String, refused: Option<String>, from_list: bool) {
    let mut answer = None;
    let there = ui.workspace.library_file(&file).is_some_and(|file| file.is_file());
    let modal = egui::Modal::new(egui::Id::new("export library")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading(format!("Export {library} v{version}"));
        modal.label("It is written as one file, with every library it builds on, for another crabsim to import.");
        let field = modal.add(egui::TextEdit::singleline(&mut file).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if there {
            prose_in(modal, "There is a file of this name already: exporting replaces it.", c32(pal().note));
        }
        if let Some(why) = &refused {
            prose_in(modal, why, c32(pal().problem));
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let ready = !file.trim().is_empty();
            if row.add_enabled(ready, egui::Button::new(if there { "Replace" } else { "Export" })).clicked() || (entered && ready) {
                answer = Some(true);
            }
            if row.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    let done = match answer {
        None => return ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused, from_list }),
        Some(false) => None,
        Some(true) => match ui.workspace.export_library(&library, version, &file) {
            Ok(done) => Some(done),
            Err(why) => return ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused: Some(why), from_list }),
        },
    };
    if from_list {
        ui.library_dialog = Some(LibraryDialog::installed(&ui.workspace, done));
    } else if done.is_some() {
        ui.key_note = done;
    }
}

/// What a class's values reach.
fn class_reach(ui: &mut egui::Ui, entry: Option<&ClassEntry>) {
    let reach = if entry.is_some_and(|entry| entry.mu && entry.built_in) {
        "This model's values for every MU class built on it, and for the MUs of every Source not set to another, unless they set their own. Restore takes one back to crabsim's default."
    } else if entry.is_some_and(|entry| entry.mu) {
        "Its values reach the MUs of every Source set to it, and every MU class derived from it, unless they set their own."
    } else if entry.is_some_and(|entry| entry.built_in) {
        "This model's values for every class and instance built on it, unless they set their own. Restore takes one back to crabsim's default. Drag it onto the canvas to place one."
    } else {
        "Its values reach every instance of it that doesn't set its own. Drag it onto the canvas to place one."
    };
    ui.label(egui::RichText::new(reach).weak());
}

/// Where the right edge of the canvas is for placing a window, as last drawn.
/// Where the canvas ends at the right, as last drawn, kept in egui's memory under this name.
const CANVAS_RIGHT: &str = "canvas right";

fn canvas_right_for_windows(ctx: &egui::Context) -> f32 {
    ctx.data(|data| data.get_temp::<f32>(egui::Id::new(CANVAS_RIGHT))).unwrap_or_else(|| ctx.viewport_rect().right())
}

/// The class window, if open: where the class is, the classes it derives from and that derive from
/// it, as links, and its values, each with where it comes from, changeable with no run in progress
/// as an object window's are. A library's class is read-only: it offers deriving one of the
/// model's own or copying it in. Returns the class and what was asked for.
fn class_window(ctx: &egui::Context, ui: &mut Ui, canvas_right: f32) -> Option<(String, ClassWindowAsk)> {
    let building = ui.view.reloads_now();
    let entry = ui.class_window.as_ref().and_then(|window| ui.workspace.classes().into_iter().find(|entry| entry.name == window.class));
    let built_in = ui.class_window.as_ref().and_then(|window| ui.workspace.built_in_of(&window.class)).unwrap_or("Station");
    let with_bar = canvas_with_bar(ui);
    let model_key = expected_key(ui);
    let played = (!building).then(|| ui.workspace.playing().map(|playing| playing.name.clone())).flatten();
    let mut wanted = Vec::new();
    let window = ui.class_window.as_mut()?;
    let of = About::Class(window.class.clone());
    let status = ui.status.as_ref().and_then(|(status, read)| Some((status.as_ref().ok()?, *read)));
    let mut shown_expected = ui.expected.shown(&of, &model_key, &ui.workspace, status, played.as_deref(), &ui.status_tab.starting, &mut wanted);
    let problems = ui.workspace.flaws().map(|flaws| flaws.of_class(&window.class)).unwrap_or_default();
    // Its chain of classes is broken, so what it can be derived from instead is offered.
    let broken = ui.workspace.built_in_of(&window.class).is_none();
    let classes = if broken { ui.workspace.classes() } else { Vec::new() };
    let library = ui.workspace.library_words(&window.class);
    let editing = match ui.workspace.library_at(&window.class) {
        Some(name) => libraries::editing(ui.workspace.model(), &name, &ui.workspace.drafts(), &ui.tree.opened),
        None => Editing::No,
    };
    let (parent, derived) = libraries::family(ui.workspace.model(), &window.class);
    // Once its fields are there to take it.
    if window.values.is_some() && let Some(field) = window.focus.take() {
        want_focus(ctx, &format!("class {field}"));
    }
    let mut open = true;
    let mut asked = None;
    let title = format!("Class {}", own_name(&window.class));
    let id = egui::Id::new("class window");
    let frame = egui::Window::new(egui::RichText::new(&title).strong()).id(id).default_width(WINDOW_WIDTH).default_pos(egui::pos2(canvas_right - WINDOW_WIDTH - 16.0, 80.0));
    above_the_bar(ctx, frame, id, with_bar)
        .open(&mut open)
        .show(ctx, |inside| {
            egui::ScrollArea::vertical().show(inside, |inside| {
                if own_name(&window.class) != window.class {
                    inside.horizontal_wrapped(|row| {
                        row.label("Path");
                        row.label(egui::RichText::new(&window.class).strong());
                    });
                }
                let links = |inside: &mut egui::Ui, words: &str, classes: &[String]| {
                    let mut opened = None;
                    inside.horizontal_wrapped(|row| {
                        row.label(words);
                        for class in classes {
                            if row.link(own_name(class)).on_hover_text(class).clicked() {
                                opened = Some(ClassWindowAsk::Open(class.clone()));
                            }
                        }
                    });
                    opened
                };
                if let Some(parent) = &parent {
                    asked = links(inside, "Derived from", std::slice::from_ref(parent));
                }
                if !derived.is_empty() {
                    asked = links(inside, "Classes derived from it", &derived).or(asked.take());
                }
                problem_lines(inside, &problems.iter().copied().filter(|problem| problem.attribute().is_none()).collect::<Vec<_>>());
                if broken {
                    inside.horizontal(|row| {
                        row.label("Derive it from");
                        if let Some(parent) = class_choice(row, "class parent", &classes, building, |_| true) {
                            asked = Some(ClassWindowAsk::SetParent(parent));
                        }
                    });
                } else {
                    class_reach(inside, entry.as_ref());
                }
                if library.is_some() {
                    inside.add_space(4.0);
                    inside.horizontal_wrapped(|row| {
                        let mut button = |words: &str, hint: &str| row.add_enabled(building, egui::Button::new(words)).on_hover_text(hint).on_disabled_hover_text(RESET_FIRST).clicked();
                        if editing == Editing::Offered && button("Edit in library", EDIT_IN_LIBRARY) {
                            asked = Some(ClassWindowAsk::EditInLibrary);
                        }
                        if button("Derive\u{2026}", "A class of this model's own derived from it, which can set other values and follows the library's upgrades") {
                            asked = Some(ClassWindowAsk::Derive);
                        }
                        if button("Copy into this model", "A copy of this model's own, which can change and no longer follows the library") {
                            asked = Some(ClassWindowAsk::CopyIntoModel);
                        }
                    });
                    inside.add_space(4.0);
                }
                let read_only = library.as_ref().and_then(|library| match editing {
                    Editing::Opened | Editing::Draft => None,
                    Editing::Offered => Some(format!("Read-only until you edit it in the library {library} with the button above.")),
                    Editing::No => Some(format!("Read-only here: it comes from the library {library}, which this model doesn't name itself, so it can't edit it.")),
                });
                match (editing, &library) {
                    (Editing::Draft, Some(library)) => {
                        prose_in(inside, &format!("In this model's draft of {library}. Other models keep the version they use."), c32(pal().note));
                    }
                    (Editing::Opened, Some(library)) => {
                        prose_in(inside, &format!("Editing {library}: your first change makes this model's own draft of it. Other models keep the version they use."), c32(pal().note));
                    }
                    _ => {}
                }
                let is_table = crabsim_model::is_table(built_in) && !broken;
                if is_table {
                    problem_lines(inside, &problems.iter().copied().filter(|problem| problem.attribute().is_some_and(|attribute| crabsim_ui::groups::IN_THE_GRID.contains(&attribute.as_str()))).collect::<Vec<_>>());
                    let source = table_window::Source::new(&ui.workspace, &ui.view, ui.model_generation);
                    let room = table_window::room(ctx.content_rect());
                    if let Some(ask) = table_window::section(inside, &mut ui.tables, &source, &window.class, read_only.as_deref(), room).into_iter().next() {
                        asked = Some(ClassWindowAsk::Table(ask));
                    }
                }
                // The same as an object's Statistics, of its objects' last check together.
                let open = !is_table && window.statistics.unwrap_or(!shown_expected.lines.is_empty() || shown_expected.setting.is_some());
                let widens = window.widening.widens(open);
                let toggled = !is_table && section_header(inside, Section::Statistics, open, |section| {
                    if widens {
                        section.set_min_width(STATISTICS_WIDTH);
                    }
                    let checked = shown_expected.checked.clone();
                    let kind = if ui.workspace.model().is_mu_class(&window.class) { None } else { help::kind_of(built_in) };
                    if let Some(ask) = expected_section::section(section, &mut shown_expected, kind, crabsim_ui::at_object::Values::ClassCheck(checked.as_deref()), false) {
                        asked = Some(ClassWindowAsk::Expected(ask));
                    }
                    if let Some(checked) = checked.filter(|checked| checked.objects > 1) {
                        section.label(egui::RichText::new(format!("A figure without an expectation is the mean of the {} objects.", checked.objects)).weak().small());
                    }
                });
                if toggled {
                    window.statistics = Some(!open);
                }
                let locked = read_only.as_deref().or((!building).then_some(CHANGE_WHEN));
                if let Some(values) = &window.values
                    && let Some((change, take_over)) = attributes_section(inside, values, &mut window.forms, (built_in, &mut window.folds), locked, &problems, (window.refused.as_mut(), &mut window.unapplied), "class ", None, None, false)
                {
                    asked = Some(ClassWindowAsk::Change(change, take_over));
                }
            });
        });
    let asked = asked.map(|asked| (window.class.clone(), asked));
    if !open {
        ui.class_window = None;
    }
    read_checks(ui, wanted);
    asked
}

/// What the windows of objects and classes keep about what is expected of them (ADR 0045).
#[derive(Default)]
struct Expected {
    /// The scenario shown, for each model.
    chosen: crabsim_ui::at_object::Chosen,
    checks: crabsim_ui::at_object::Checks,
    /// The expectations of each open window, and what they were worked out from.
    lines: HashMap<About, (LinesOf, Arc<Vec<crabsim_ui::at_object::Line>>)>,
    /// What is being set, by the window it is set in.
    settings: HashMap<About, crabsim_ui::at_object::Setting>,
    /// The window whose new fields take the keyboard.
    wish: Option<About>,
    typed: crabsim_ui::status::LineChecks,
}

/// What a window's expectations are worked out from: when the status was read, the scenario, the
/// model's version, and whether its last check's figures were there.
#[derive(PartialEq)]
struct LinesOf {
    read: Duration,
    scenario: String,
    model: Option<String>,
    checked: bool,
}

impl Expected {
    /// Another model is open: nothing kept but the scenarios chosen is about it.
    fn another_model(&mut self) {
        *self = Expected { chosen: std::mem::take(&mut self.chosen), ..Expected::default() };
    }

    /// What the window of `of` shows, with the runs whose figures are still to be read noted in
    /// `wanted`.
    #[allow(clippy::too_many_arguments)]
    fn shown<'a>(
        &'a mut self,
        of: &'a About,
        model_key: &str,
        workspace: &'a Workspace,
        status: Option<(&Status, Duration)>,
        played: Option<&str>,
        starting: &HashSet<String>,
        wanted: &mut Vec<(String, About)>,
    ) -> expected_section::Shown<'a> {
        let model = workspace.latest();
        let scenarios: Vec<String> = model.scenarios.iter().map(|scenario| scenario.name.clone()).collect();
        let names: Vec<&str> = scenarios.iter().map(String::as_str).collect();
        let in_which = self.chosen.shown(model_key, &names, played);
        let name = in_which.name().map(str::to_string);
        let block = name.as_ref().and_then(|name| status?.0.scenarios.iter().find(|block| &block.name == name)).cloned();
        let (mut checked, mut unread) = (None, None);
        if let Some(run) = block.as_ref().and_then(|block| block.run.as_ref()) {
            if self.checks.wants(run, of) {
                wanted.push((run.clone(), of.clone()));
            }
            match self.checks.get(run, of) {
                Some(Ok(read)) => checked = Some(read.clone()),
                Some(Err(why)) => unread = Some(why.clone()),
                None => {}
            }
        }
        let lines = match (status, name) {
            (Some((status, read)), Some(scenario)) => {
                let worked_out_of = LinesOf { read, scenario, model: workspace.file_hash().map(str::to_string), checked: checked.is_some() };
                match self.lines.get(of) {
                    Some((of, lines)) if *of == worked_out_of => lines.clone(),
                    _ => {
                        let lines = Arc::new(crabsim_ui::at_object::lines(of, &worked_out_of.scenario, status, model, checked.as_deref()));
                        self.lines.insert(of.clone(), (worked_out_of, lines.clone()));
                        lines
                    }
                }
            }
            _ => Arc::default(),
        };
        let starting = block.as_ref().is_some_and(|block| starting.contains(&block.name));
        let wanted_here = self.wish.take_if(|wish| wish == of).is_some();
        expected_section::Shown {
            of,
            in_which,
            scenarios,
            block,
            lines,
            checked,
            unread,
            model,
            hash: workspace.file_hash(),
            setting: self.settings.get_mut(of),
            wanted: wanted_here,
            checks: &mut self.typed,
            starting,
        }
    }
}

/// What the open model is called where the scenario its windows show is kept: its whole path.
fn expected_key(ui: &Ui) -> String {
    ui.workspace.watched_file().map(|file| file.display().to_string()).unwrap_or_default()
}

/// Reads the figures of last checks away from the drawing thread, each run and object once.
fn read_checks(ui: &mut Ui, wanted: Vec<(String, About)>) {
    use crabsim_ui::at_object::Checked;
    for (run, of) in wanted {
        ui.workspace.read_results_behind(move |catalogue| {
            let read = catalogue.call("run_results", Checked::question(&run, &of)).map(|answer| Checked::read(&answer)).map_err(|error| error.message);
            Box::new(Then(Box::new(move |ui: &mut Ui| ui.expected.checks.came(run, of, read))))
        });
    }
}

/// Does what the Statistics section of an object's or a class's window asked for.
fn expected_does(ui: &mut Ui, of: About, asked: expected_section::Ask) {
    use crabsim_ui::at_object::{Saving, Setting};
    use expected_section::Ask;
    let scenario = |ui: &Ui| {
        let names: Vec<&str> = ui.workspace.latest().scenarios.iter().map(|scenario| scenario.name.as_str()).collect();
        let played = (!ui.view.reloads_now()).then(|| ui.workspace.playing().map(|playing| playing.name.as_str())).flatten();
        ui.expected.chosen.shown(&expected_key(ui), &names, played).name().map(str::to_string)
    };
    let refused = |refusal: Refusal| (crabsim_ui::status::capitalised(&refusal.to_string()), matches!(refusal, Refusal::NotEditor(_)));
    match asked {
        Ask::Choose(name) => {
            let key = expected_key(ui);
            ui.expected.chosen.choose(&key, &name);
            if let Some(file) = &ui.remembered_file
                && let Err(error) = ui.expected.chosen.write(file)
            {
                ui.build_error = Some(format!("The scenario couldn't be kept for next time: {error}"));
            }
        }
        Ask::Run(name) => run_scenarios(ui, &[name]),
        Ask::NewScenario => {
            ui.bottom.show(DockTab::MustDo);
            keep_bottom(ui);
            ui.status_tab.want_scenario();
        }
        Ask::OpenClass(class) => show_class(ui, class),
        Ask::Set(figure) => {
            if let Some(scenario) = scenario(ui) {
                let setting = Setting::new(&of, figure, &scenario, ui.workspace.latest());
                ui.expected.settings.insert(of.clone(), setting);
                ui.expected.wish = Some(of);
            }
        }
        Ask::Change(id) => {
            let status = ui.status.as_ref().and_then(|(status, _)| status.as_ref().ok());
            if let Some(setting) = scenario(ui).zip(status).and_then(|(scenario, status)| Setting::of(&id, &scenario, status)) {
                ui.expected.settings.insert(of.clone(), setting);
                ui.expected.wish = Some(of);
            }
        }
        Ask::Cancel => drop(ui.expected.settings.remove(&of)),
        Ask::Save { take_over } | Ask::Remove { take_over } => {
            let Some(setting) = ui.expected.settings.get_mut(&of) else { return };
            (setting.refused, setting.saving) = (None, Saving::Asked);
            let (id, edit, remove) = (setting.id.clone(), setting.edit.clone(), setting.removing);
            let work = move |workspace: &mut Workspace| match &id {
                Some(id) if remove => workspace.remove_line(id, take_over),
                Some(id) => workspace.change_line(id, &edit, take_over),
                None => workspace.add_line(&edit, take_over),
            };
            save_change(ui, "The change of what is expected", take_over, work, move |ui, done| match done {
                Ok(()) => {
                    ui.history = None;
                    // The fields stay until the row they set has it.
                    if let Some(setting) = ui.expected.settings.get_mut(&of) {
                        setting.saving = Saving::Saved(0);
                    }
                    read_status_again(ui);
                }
                Err(refusal) => match ui.expected.settings.get_mut(&of) {
                    Some(setting) => (setting.refused, setting.saving) = (Some(refused(refusal)), Saving::Not),
                    None => ui.build_error = Some(format!("What is expected wasn't changed: {refusal}")),
                },
            });
        }
    }
}

/// Does what the class window asked for.
fn class_window_does(ui: &mut Ui, session: &Session, class: String, asked: ClassWindowAsk, wall: Duration) {
    let (change, take_over) = match asked {
        ClassWindowAsk::Open(class) => {
            show_class(ui, class);
            return ui.view.commanded(wall);
        }
        ClassWindowAsk::SetParent(parent) => {
            build(ui, Building::SetParent { name: class, parent });
            return ui.view.commanded(wall);
        }
        ClassWindowAsk::Expected(asked) => {
            expected_does(ui, About::Class(class), asked);
            return ui.view.commanded(wall);
        }
        ClassWindowAsk::Derive => return do_in_libraries(ui, LibraryAsk::Derive(class), wall),
        ClassWindowAsk::EditInLibrary => return do_in_libraries(ui, LibraryAsk::EditLibrary(class), wall),
        ClassWindowAsk::CopyIntoModel => return do_in_libraries(ui, LibraryAsk::CopyIntoModel(class), wall),
        ClassWindowAsk::Table(asked) => return table_window::does(ui, session, asked, wall),
        ClassWindowAsk::Change(change, take_over) => (change, take_over),
    };
    let of = class.clone();
    let building = match change.clone() {
        AttributeChange::Set(attribute, value) => Building::SetClassAttribute { class, attribute, value },
        AttributeChange::Restore(attribute) => Building::RestoreClassAttribute { class, attribute },
        AttributeChange::OpenTable(attribute) => {
            ui.tables.open(&format!("{class}.{attribute}"));
            return ui.view.commanded(wall);
        }
        AttributeChange::OpenOrders(list) => {
            open_object(ui, &list);
            return ui.view.commanded(wall);
        }
        // Only offered on an object, which it is placed beside.
        AttributeChange::AddOrders => return,
    };
    ui.view.commanded(wall);
    let (what, made) = (building.what(), building.clone());
    save_change(ui, &what, false, move |workspace| made.apply(workspace, take_over), move |ui, done| {
        let window = ui.class_window.as_mut().filter(|window| window.class == of);
        match (done, window) {
            (Ok(_), window) => {
                if let Some(window) = window {
                    window.refused = None;
                    window.unapplied.applied(change.attribute());
                }
                ui.history = None;
            }
            (Err(refusal), Some(window)) => window.refused = Some(Refused::new(&change, refusal)),
            (Err(refusal), None) => ui.build_error = Some(format!("{} didn't happen: {refusal}", building.what())),
        }
    });
}

/// The selected instance's name, which can be changed with no run in progress. Returns a new name
/// once typed and confirmed with Enter or by leaving the field.
fn name_field(ui: &mut egui::Ui, name: &str, text: &mut String, editable: bool, salt: &str) -> Option<String> {
    if !editable {
        return None;
    }
    let mut renamed = None;
    ui.add_space(4.0);
    ui.horizontal(|row| {
        row.label("Name").on_hover_text("The instance's name in the model file. Its connections keep it.");
        let field = row.add(egui::TextEdit::singleline(text).desired_width(170.0));
        focus_if_wanted(row, &field, &format!("{salt}name"));
        if field.lost_focus() {
            let typed = text.trim().to_string();
            if !typed.is_empty() && typed != name {
                renamed = Some(typed);
            } else {
                *text = name.to_string();
            }
        }
    });
    renamed
}

/// Problems, each on a line of its own in the problem colour.
fn problem_lines(ui: &mut egui::Ui, problems: &[&Issue]) {
    for problem in problems {
        prose_in(ui, &problem.message, c32(pal().problem));
    }
}

/// The selected connection: its ends, its place among its object's exits and among its
/// successor's entrances, each movable up or down, its description and Remove. Everything but
/// looking waits for no run in progress.
fn connection_view(ui: &mut egui::Ui, view: &ConnectionView, description: &mut String, editable: bool) -> Option<ConnectionAsk> {
    let mut asked = None;
    ui.heading("Connection");
    ui.label(egui::RichText::new(format!("{} to {}", view.from, view.to)).strong().size(16.0));
    ui.label(egui::RichText::new("MUs pass along it at once, taking no time.").weak());
    ui.add_space(6.0);
    let mut place = |ui: &mut egui::Ui, text: String, hint: &str, end: End, at: u64, of: u64| {
        ui.horizontal(|row| {
            row.label(text).on_hover_text(hint);
            let up = row.add_enabled(editable && at > 1, egui::Button::new("Up").small()).on_hover_text("One place earlier").on_disabled_hover_text(if editable { "Already first" } else { RESET_FIRST });
            if up.clicked() {
                asked = Some(ConnectionAsk::Move(end, at - 1));
            }
            let down = row.add_enabled(editable && at < of, egui::Button::new("Down").small()).on_hover_text("One place later").on_disabled_hover_text(if editable { "Already last" } else { RESET_FIRST });
            if down.clicked() {
                asked = Some(ConnectionAsk::Move(end, at + 1));
            }
        });
    };
    place(ui, view.exit_text(), "Its exit: the order its object offers MUs to its successors, round-robin", End::Exit, view.exit, view.exits);
    place(
        ui,
        view.entrance_text(),
        "Its entrance: its place among the connections into its successor. Nothing reads it yet, so it doesn't change results until an entrance rule does",
        End::Entrance,
        view.entrance,
        view.entrances,
    );
    // At a cross conveyor, the side it leaves or comes in by, movable to a free one.
    for (at_from, choice, name) in [(true, &view.from_side, &view.from), (false, &view.to_side, &view.to)] {
        let Some(choice) = choice else { continue };
        ui.horizontal(|row| {
            row.label(format!("{} {name}'s", if at_from { "Leaves by" } else { "Comes in by" }))
                .on_hover_text("The side of the cross conveyor it meets, at the side's middle. A side has one connection");
            row.add_enabled_ui(editable, |row| {
                egui::ComboBox::from_id_salt(("side", at_from)).selected_text(side_label(choice.side)).show_ui(row, |menu| {
                    for side in Side::ALL {
                        let free = side == choice.side || choice.free.contains(&side);
                        let item = menu.add_enabled(free, egui::Button::selectable(side == choice.side, side_label(side))).on_disabled_hover_text("Another connection meets this side");
                        if item.clicked() && side != choice.side {
                            asked = Some(ConnectionAsk::Side(at_from, side));
                        }
                    }
                });
            })
            .response
            .on_disabled_hover_text(RESET_FIRST);
            row.label("side");
        });
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Description").strong());
    let field = ui.add_enabled(editable, egui::TextEdit::singleline(description).hint_text("such as via the lift").desired_width(240.0)).on_disabled_hover_text(RESET_FIRST);
    focus_if_wanted(ui, &field, "description");
    if field.lost_focus() && description.trim() != view.description.as_deref().unwrap_or_default() {
        asked = Some(ConnectionAsk::Describe(description.trim().to_string()));
    }
    ui.add_space(8.0);
    let remove = ui.add_enabled(editable, egui::Button::new("Remove")).on_hover_text("Remove this connection. Delete does the same").on_disabled_hover_text(RESET_FIRST);
    if remove.clicked() {
        asked = Some(ConnectionAsk::Remove);
    }
    asked
}

/// The selected instance's building actions, with no run in progress.
fn instance_actions(ui: &mut egui::Ui, editable: bool) -> Option<InstanceAsk> {
    if !editable {
        return None;
    }
    let mut asked = None;
    ui.horizontal(|row| {
        if row.button("Make a class from this…").on_hover_text("A class derived from its class, with the values set on it, which it then follows").clicked() {
            asked = Some(InstanceAsk::MakeClass);
        }
        if row.button("Remove…").on_hover_text("Remove it and its connections. Delete does the same").clicked() {
            asked = Some(InstanceAsk::Remove);
        }
    });
    asked
}

/// Removes a class of the model's own, first naming what depends on it if anything does.
fn remove_class_asking(ui: &mut Ui, name: String) {
    let dependents = ui.workspace.class_dependents(&name);
    if dependents.is_empty() {
        build(ui, Building::RemoveClass { name });
    } else {
        ui.confirm_removal = Some(Removal::Class { name, classes: dependents.classes, instances: dependents.instances });
    }
}

/// Removes what is selected, as Delete does: a connection at once, or an instance, first naming
/// the connections going with it.
fn delete_selected(ui: &mut Ui) {
    match ui.view.deletion() {
        Some(Deletion::Connection { from, to }) => build(ui, Building::Disconnect { from, to }),
        Some(deletion @ Deletion::Instance { .. }) if deletion.asks_first() => {
            if let Deletion::Instance { name, connections } = deletion {
                ui.confirm_removal = Some(Removal::Instance { name, connections });
            }
        }
        Some(Deletion::Instance { name, .. }) => build(ui, Building::RemoveInstance { name }),
        Some(Deletion::Instances { names, connections }) if !connections.is_empty() => {
            ui.confirm_removal = Some(Removal::Instances { names, connections });
        }
        Some(Deletion::Instances { names, .. }) => build(ui, Building::RemoveInstances { names }),
        None => {}
    }
}

/// Asks for a name while its dialog is open. Returns what it is for and the name once confirmed.
fn ask_name(ctx: &egui::Context, ui: &mut Ui) -> Option<(AskFor, String)> {
    let asking = ui.asking.as_mut()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("ask a name")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(asking.for_what.heading());
        modal.label(asking.for_what.explanation());
        let field = modal.add(egui::TextEdit::singleline(&mut asking.typed).desired_width(300.0));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if !entered && modal.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        let typed = asking.typed.trim().to_string();
        modal.add_space(8.0);
        modal.horizontal(|row| {
            if (row.add_enabled(!typed.is_empty(), egui::Button::new("OK")).clicked() || entered) && !typed.is_empty() {
                answer = Some(Some((asking.for_what.clone(), typed.clone())));
            }
            if row.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    let answer = answer?;
    ui.asking = None;
    answer
}

/// Asks before a removal that takes more than it names, naming everything that goes. Returns the
/// removal once confirmed.
fn confirm_removal(ctx: &egui::Context, ui: &mut Ui) -> Option<Removal> {
    let removal = ui.confirm_removal.clone()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm removal")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        match &removal {
            Removal::Instance { name, connections } => {
                modal.heading(format!("Remove {name}?"));
                modal.label(if connections.len() == 1 { "Its connection goes with it:".to_string() } else { format!("Its {} connections go with it:", connections.len()) });
                for (from, to) in connections {
                    modal.label(format!("•  {from} to {to}"));
                }
            }
            Removal::Instances { names, connections } => {
                modal.heading(format!("Remove these {} objects?", names.len()));
                modal.label(names.join(", "));
                modal.label(if connections.len() == 1 { "Their connection goes with them:".to_string() } else { format!("Their {} connections go with them:", connections.len()) });
                for (from, to) in connections {
                    modal.label(format!("•  {from} to {to}"));
                }
            }
            Removal::Class { name, classes, instances } => {
                modal.heading(format!("Remove the class {name}?"));
                if !classes.is_empty() {
                    modal.label(format!("The class{} deriving from it go{} with it:", if classes.len() == 1 { "" } else { "es" }, if classes.len() == 1 { "es" } else { "" }));
                    for class in classes {
                        modal.label(format!("•  {class}"));
                    }
                }
                if !instances.is_empty() {
                    modal.label(format!("So do these instance{}, with their connections:", plural(instances.len())));
                    for instance in instances {
                        modal.label(format!("•  {instance}"));
                    }
                }
            }
        }
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &["Remove", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    let answer = answer?;
    ui.confirm_removal = None;
    answer.then_some(removal)
}

/// Makes a building change, saved while the window goes on drawing. While an agent holds the file,
/// or when it changed outside crabsim, it asks whether to make it anyway, and any other refusal
/// says why in the banner.
fn build(ui: &mut Ui, building: Building) {
    make_building(ui, building, How::default());
}

fn make_building(ui: &mut Ui, building: Building, how: How) {
    ui.unsaved_counted += 1;
    let number = ui.unsaved_counted;
    if let Building::AddInstance { class, at } = &building {
        ui.unsaved_adds.push((number, class.clone(), Point { x: at.x, y: at.y }));
    }
    let made = building.clone();
    let work = move |workspace: &mut Workspace| {
        if how.adopt {
            let adopted = if let Building::Layout(change) = &made { workspace.adopt_layout(&change.layout) } else { workspace.adopt() };
            adopted.map_err(Refusal::Invalid)?;
        }
        made.apply(workspace, how.take_over)
    };
    save_change(ui, &building.what(), how.first, work, move |ui, done| {
        ui.unsaved_adds.retain(|(unsaved, ..)| *unsaved != number);
        built(ui, building, done);
    });
}

/// What follows a building change saved or refused.
fn built(ui: &mut Ui, building: Building, done: Result<Option<String>, Refusal>) {
    let asks = matches!(done, Err(Refusal::NotEditor(_) | Refusal::ChangedOutside(_)));
    match &building {
        Building::Layout(change) if !asks => {
            if let Some(why) = layout_windows::settled(ui, change, done.err().map(|refusal| refusal.to_string())) {
                ui.build_error = Some(format!("{} didn't happen: {why}", building.what()));
            }
            return;
        }
        Building::UseLayout { .. } if !asks => ui.layouts.model_put(),
        _ => {}
    }
    match done {
        // The window has the saved file, and draws the model again this frame.
        Ok(select) => {
            ui.history = None;
            if let Building::AddOrders { .. } = &building {
                ui.open_name = select.clone();
            }
            ui.select_name = select;
            if let Building::SetAttributeOnAll { attribute, .. } = &building {
                ui.several.unapplied.applied(attribute);
            }
            let missed = ui.workspace.take_not_renamed();
            if !missed.is_empty() {
                ui.key_note = Some(format!("Renamed, but not in what can't be read: {}", missed.join("; ")));
            }
            // A class renamed, moved or added stays, or becomes, the one shown.
            let shown = match &building {
                Building::RenameClass { to, .. } | Building::DuplicateClass { to, .. } => Some(to.clone()),
                Building::DeriveClass { name, .. } => Some(name.clone()),
                // Its path in the library, which is its path in the model once copied.
                Building::CopyIntoModel { class } => class.split_once(crabsim_model::PATH_SEPARATOR).map(|(_, path)| path.to_string()),
                Building::MoveFolder { folder, to } => {
                    let moved = |class: &str| class.strip_prefix(folder.as_str()).filter(|rest| rest.starts_with(crabsim_model::PATH_SEPARATOR)).map(|rest| format!("{to}{rest}"));
                    if let Some(window) = ui.class_window.as_mut()
                        && let Some(class) = moved(&window.class)
                    {
                        window.class = class;
                    }
                    ui.class_selected.as_deref().and_then(moved)
                }
                _ => None,
            };
            if let Building::RenameClass { name, to } = &building
                && let Some(window) = ui.class_window.as_mut().filter(|window| window.class == *name)
            {
                window.class = to.clone();
            }
            if let Some(class) = shown {
                ui.class_selected = Some(class);
                ui.view.select(None);
            }
        }
        Err(refusal @ (Refusal::NotEditor(_) | Refusal::ChangedOutside(_))) => ui.confirm_building = Some((building, refusal)),
        // Shown at the end of the frame, after whatever else this frame clears the banner for.
        Err(refusal) => ui.build_error = Some(format!("{} didn't happen: {refusal}", building.what())),
    }
}

/// Asks whether to make a refused building change anyway. `Some(true)` to make it, `Some(false)`
/// to leave it.
fn confirm_building(ctx: &egui::Context, building: &Building, refused: &Refusal) -> Option<bool> {
    let outside = matches!(refused, Refusal::ChangedOutside(_));
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm building")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("{} anyway?", building.what()));
        modal.label(refused.to_string());
        modal.label(if outside {
            "Adopting it accepts the file as it is now, then makes the change."
        } else {
            "Changing it anyway makes this one change, and the agent keeps its right."
        });
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[if outside { "Adopt and change" } else { "Change anyway" }, "Leave it"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// While a class or folder is dragged from the Libraries panel, shows its name at the pointer, and
/// places an instance of a class where it is let go over the canvas. A folder it is dropped on is
/// the panel's (`libraries_tree`). Let go anywhere else, nothing happens.
fn place_dragged_class(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) {
    let Some(dragged) = ui.dragging.clone() else { return };
    let pointer = ctx.input(|input| input.pointer.latest_pos());
    let on_its_own = ui.layouts.alone().is_some();
    let dragged = Dragged { places: dragged.places && !on_its_own, ..dragged };
    let over_canvas = pointer.is_some_and(|at| canvas.contains(at));
    if let Some(at) = pointer {
        ctx.set_cursor_icon(if over_canvas && !dragged.places { egui::CursorIcon::NoDrop } else { egui::CursorIcon::Grabbing });
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("placing")));
        let name = own_name(&dragged.path);
        let words = if over_canvas && dragged.places { format!("+ {name}") } else { name.to_string() };
        let words = painter.layout_no_wrap(words, egui::FontId::proportional(theme::TEXT_SIZE), c32(pal().text));
        let ground = egui::Rect::from_min_size(at + egui::vec2(12.0, -8.0), words.size() + egui::vec2(12.0, 6.0));
        painter.rect(ground, 4.0, c32(pal().raised), egui::Stroke::new(1.0, c32(pal().outline)), egui::StrokeKind::Inside);
        painter.galley(ground.min + egui::vec2(6.0, 3.0), words, c32(pal().text));
    }
    if !ctx.input(|input| input.pointer.any_released()) {
        return;
    }
    ui.dragging = None;
    let (Some(at), Some(camera)) = (pointer, ui.camera) else { return };
    if !over_canvas || !dragged.places {
        return;
    }
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let floor = camera.to_world(Point { x: (at.x - canvas.min.x) as f64, y: (at.y - canvas.min.y) as f64 }, size);
    // The view stays where it is, so the next drop lands where it's aimed.
    ui.camera_moved = true;
    build(ui, Building::AddInstance { class: dragged.path, at: crabsim::Position { x: floor.x, y: floor.y, z: 0.0 } });
}

/// Asks for a new model file's name while the dialog is open. Returns the name once confirmed.
fn ask_new_model(ctx: &egui::Context, ui: &mut Ui) -> Option<String> {
    let typed = ui.new_model.as_mut()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("new model")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading("New model");
        modal.label("A file name in this models folder, such as press line or plant/press line.");
        let field = modal.add(egui::TextEdit::singleline(typed).hint_text("press line").desired_width(300.0));
        // Enter takes the focus away, so the field is given it only when nothing has it yet.
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if !entered && modal.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            if (row.add_enabled(!typed.trim().is_empty(), egui::Button::new("Make it")).clicked() || entered) && !typed.trim().is_empty() {
                answer = Some(Some(typed.trim().to_string()));
            }
            if row.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    let answer = answer?;
    ui.new_model = None;
    answer
}

/// Asks for the copy's name while duplicating a model file. Returns the file and the copy's name
/// once confirmed.
fn ask_duplicate(ctx: &egui::Context, ui: &mut Ui) -> Option<(String, String)> {
    let (from, typed) = ui.duplicating.as_mut()?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("duplicate model")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Duplicate {from}"));
        modal.label("The copy's file name in this models folder.");
        let field = modal.add(egui::TextEdit::singleline(typed).desired_width(300.0));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if !entered && modal.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            if (row.add_enabled(!typed.trim().is_empty(), egui::Button::new("Duplicate")).clicked() || entered) && !typed.trim().is_empty() {
                answer = Some(Some((from.clone(), typed.trim().to_string())));
            }
            if row.button("Cancel").clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    let answer = answer?;
    ui.duplicating = None;
    answer
}

/// What to send for a step back the view has decided on: the step itself, a question to the
/// session first, or nothing yet while the user is asked to confirm.
fn stepping_back(ui: &mut Ui, decided: StepBack) -> Option<Request> {
    match decided {
        StepBack::Now => Some(Request::Control(Control::StepBack)),
        StepBack::Locate => Some(Request::LocateStepBack),
        StepBack::Confirm(to) => {
            ui.pending = Some(GoingBack::Step(to));
            None
        }
    }
}

/// What the top bar asked of the window, besides a request to the session.
#[derive(Default)]
struct TopAsk {
    /// A model chosen from the model menu.
    open: Option<String>,
    /// The search field clicked: the palette opens.
    palette: bool,
    /// The chat folded or unfolded.
    chat: bool,
}

/// One notice in the strip under the top bar: a full-width row on its colour.
fn notice(ui: &mut egui::Ui, fill: theme::Rgb, contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(c32(fill)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |row| {
        row.set_min_width(row.available_width());
        contents(row);
    });
}

/// The texts typed into the top bar's fields, kept between frames.
struct BarTexts<'a> {
    jump: &'a mut String,
    seed: &'a mut String,
    period: &'a mut String,
    end: &'a mut String,
}


/// The popup of the shown time, holding Go to, which `gt` opens too.
const TIME_POPUP: &str = "time popup";

/// The icons the top bar draws itself, so no font has to have them.
#[derive(Clone, Copy)]
enum Icon {
    StepBack,
    StepForward,
    Start,
    Halt,
    More,
}

/// A square button with an icon drawn in the text's colour, greyed when it can't be used.
fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool) -> egui::Response {
    let size = egui::vec2(34.0, 30.0);
    let response = ui.add_enabled(enabled, egui::Button::new("").min_size(size));
    let colour = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    paint_icon(ui.painter(), response.rect.center(), icon, colour);
    response
}

/// Draws `icon` 14 points across around `centre`.
fn paint_icon(painter: &egui::Painter, centre: egui::Pos2, icon: Icon, colour: egui::Color32) {
    let (x, y) = (centre.x, centre.y);
    let triangle = |points: Vec<egui::Pos2>| egui::Shape::convex_polygon(points, colour, egui::Stroke::NONE);
    match icon {
        Icon::StepBack => {
            painter.rect_filled(egui::Rect::from_min_max(egui::pos2(x - 7.0, y - 6.0), egui::pos2(x - 5.0, y + 6.0)), 0.0, colour);
            painter.add(triangle(vec![egui::pos2(x + 6.0, y - 6.0), egui::pos2(x + 6.0, y + 6.0), egui::pos2(x - 4.0, y)]));
        }
        Icon::StepForward => {
            painter.rect_filled(egui::Rect::from_min_max(egui::pos2(x + 5.0, y - 6.0), egui::pos2(x + 7.0, y + 6.0)), 0.0, colour);
            painter.add(triangle(vec![egui::pos2(x - 6.0, y - 6.0), egui::pos2(x + 4.0, y), egui::pos2(x - 6.0, y + 6.0)]));
        }
        Icon::Start => {
            painter.add(triangle(vec![egui::pos2(x - 4.0, y - 6.0), egui::pos2(x + 6.0, y), egui::pos2(x - 4.0, y + 6.0)]));
        }
        Icon::Halt => {
            for left in [x - 5.0, x + 1.0] {
                painter.rect_filled(egui::Rect::from_min_max(egui::pos2(left, y - 6.0), egui::pos2(left + 4.0, y + 6.0)), 0.0, colour);
            }
        }
        Icon::More => {
            for offset in [-6.0, 0.0, 6.0] {
                painter.circle_filled(egui::pos2(x + offset, y), 1.8, colour);
            }
        }
    }
}

/// A button with an icon before its words, such as Start.
fn icon_text_button(ui: &mut egui::Ui, icon: Icon, text: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(format!("     {text}")).min_size(egui::vec2(0.0, 30.0)));
    let colour = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    paint_icon(ui.painter(), egui::pos2(response.rect.left() + 16.0, response.rect.center().y), icon, colour);
    response
}

/// The top bar, one row (ADR 0037, spec issue 297, PR 2): crabsim's mark, the open model as a
/// menu, the search field, and the run controls: Init, step back, Start or Halt, step forward,
/// Reset, the shown time (Go to behind it), the speed, Animate, the run settings and the chat's
/// fold. Returns what it asked of the session; what it asked of the window goes in `asked`.
#[allow(clippy::too_many_arguments)]
fn top_bar(
    ui: &mut egui::Ui,
    view: &ViewState,
    workspace: &Workspace,
    texts: BarTexts,
    keep_changes: &mut bool,
    chat_shown: bool,
    asked: &mut TopAsk,
) -> Option<Request> {
    let mut request = None;
    let BarTexts { jump: jump_text, seed: seed_text, period: period_text, end: end_text } = texts;
    ui.add_space(4.0);
    ui.horizontal(|row| {
        row.set_min_height(34.0);
        let (wordmark, aspect) = logo_texture(row.ctx(), theme_in_use(), Logo::Bar);
        row.add(egui::Image::new(&wordmark).fit_to_exact_size(egui::vec2(logo::BAR_HEIGHT * aspect, logo::BAR_HEIGHT)).alt_text("crabsim"));
        row.add_space(4.0);
        // The open model as a menu: the folder's models, and checking it.
        let name = workspace.opened().unwrap_or("No model open");
        let menu = row.add(egui::Button::new(egui::RichText::new(format!("{name}  \u{25be}")).strong()).truncate().min_size(egui::vec2(0.0, 30.0)));
        let menu = row.allocate_rect(menu.rect, egui::Sense::hover()).union(menu).on_hover_text("The open model. Click for the folder's models and to check this one.");
        egui::Popup::menu(&menu).show(|list| {
            list.set_min_width(240.0);
            for entry in workspace.models() {
                let open = workspace.opened() == Some(entry.path.as_str());
                let label = if entry.problems > 0 { format!("\u{26a0} {}  ({})", entry.path, entry.problems) } else { entry.path.clone() };
                if list.selectable_label(open, label).clicked() && !open {
                    asked.open = Some(entry.path.clone());
                }
            }
            if workspace.models().is_empty() {
                list.weak("No model files in this folder yet");
            }
            list.separator();
            let validate = list
                .add_enabled(workspace.opened().is_some(), egui::Button::new("Validate"))
                .on_hover_text("Check the model for problems, which stop it running, and for warnings.");
            if validate.clicked() {
                request = Some(Request::Validate);
            }
        });
        // How many problems the file has as it is now, a click opening Validate on them.
        let problems = workspace.problem_count();
        if problems > 0 {
            let words = format!("\u{26a0} {problems} problem{}", plural(problems));
            let hint = if view.problems() == 0 {
                "The model file has problems now. The run goes on with the model it started with. Click to see them."
            } else {
                "What stops the model running. Click to see them, and where each is."
            };
            let button = egui::Button::new(egui::RichText::new(words).strong().color(c32(pal().problem))).min_size(egui::vec2(0.0, 30.0));
            if row.add(button).on_hover_text(hint).clicked() {
                request = Some(Request::Validate);
            }
        }
        // Everything else from the right, so the search field takes what is left between.
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            let chat = if chat_shown { "Chat \u{25b8}" } else { "Chat \u{25c2}" };
            if row.add(egui::Button::new(chat).min_size(egui::vec2(0.0, 30.0))).on_hover_text("Fold or unfold the chat with the agent (C).").clicked() {
                asked.chat = true;
            }
            row.add_space(6.0);
            let more = icon_button(row, Icon::More, true).on_hover_text("Run settings: seed, end time, measuring period, Keep changes and Skip gaps.");
            run_settings(&more, view, workspace, seed_text, period_text, end_text, keep_changes, &mut request);
            // Animate on or off.
            let animate = view.animate();
            let (words, fill) = if animate { ("Animate on", Some(pal().cards.plan)) } else { ("Animate off", None) };
            let mut button = egui::Button::new(words).min_size(egui::vec2(0.0, 30.0));
            if let Some(fill) = fill {
                button = button.fill(c32(fill));
            }
            if row.add(button).on_hover_text("Draw MUs moving at the speed. Off, a run goes as fast as it can (a).").clicked() {
                request = Some(Request::Animate(!animate));
            }
            // The speed, with its slider behind it.
            let speed = row
                .add_enabled(view.animate(), egui::Button::new(format!("{:.0}\u{d7}", view.speed())).min_size(egui::vec2(52.0, 30.0)))
                .on_hover_text("How much simulated time passes in a second (+ and -).")
                .on_disabled_hover_text("Animation is off, so a run goes as fast as it can.");
            egui::Popup::from_toggle_button_response(&speed).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|popup| {
                let mut speed = view.speed();
                let slider = egui::Slider::new(&mut speed, MIN_SPEED..=MAX_SPEED).logarithmic(true).suffix("\u{d7}").max_decimals(1).text("speed");
                if popup.add(slider).changed() {
                    request = Some(Request::Speed(speed));
                }
            });
            if let Some(achieved) = view.achieved_speed() {
                row.colored_label(c32(pal().note), format!("reaching {achieved:.0}\u{d7}")).on_hover_text("Playback can't keep up with the speed asked for.");
            }
            // The shown time, with Go to behind it.
            let time = row
                .add(egui::Button::new(egui::RichText::new(view.shown_time()).monospace()).frame(false).min_size(egui::vec2(0.0, 30.0)))
                .on_hover_text(format!("{}. Click to go to another time (gt).", status_words(view)));
            let popup = egui::Popup::from_toggle_button_response(&time).id(egui::Id::new(TIME_POPUP)).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            popup.show(|popup| {
                popup.label(status_words(view));
                popup.horizontal(|line| {
                    line.label("Go to");
                    let field = line.add(egui::TextEdit::singleline(jump_text).desired_width(110.0).hint_text(view.shown_time()));
                    focus_if_wanted(line, &field, "goto");
                    let target = view.jump_target(jump_text);
                    let go = line.add_enabled(target.is_ok(), egui::Button::new("Go")).on_disabled_hover_text(match target {
                        Err(JumpProblem::HasProblems) => view.fix_first().unwrap_or_default(),
                        Err(JumpProblem::NotInitialised) => "Init first to go back, or type a later time".to_string(),
                        Err(JumpProblem::NotATime) => "Type a time such as 300s, 2h, 1:30, 02:00:00 or 1d 06:00:00".to_string(),
                        Ok(_) => String::new(),
                    });
                    let entered = field.lost_focus() && line.input(|input| input.key_pressed(egui::Key::Enter));
                    if let (true, Ok(to)) = (go.clicked() || entered, target) {
                        request = Some(Request::GoTo(to));
                        jump_text.clear();
                    }
                });
                popup.weak("An earlier time goes back to it, asking first if that drops interventions.");
            });
            row.add_space(6.0);
            // The run controls, from the right: Reset, step forward, Start or Halt, step back, Init.
            let mut control = |control: Control, response: egui::Response| {
                let why_not = view.fix_first().unwrap_or_else(|| control_hint(control).to_string());
                let hint = match view.builds_first() {
                    [] => control_hint(control).to_string(),
                    builds => format!("{}. Builds the code of {} first", control_hint(control), builds.join(" and ")),
                };
                if response.on_hover_text(hint).on_disabled_hover_text(why_not).clicked() {
                    request = Some(Request::Control(control));
                }
            };
            let reset = row.add_enabled(view.allows(Control::Reset), egui::Button::new("Reset").min_size(egui::vec2(0.0, 30.0)));
            control(Control::Reset, reset);
            let forward = icon_button(row, Icon::StepForward, view.allows(Control::StepForward));
            control(Control::StepForward, forward);
            if view.allows(Control::Halt) {
                let halt = icon_text_button(row, Icon::Halt, "Halt", true);
                control(Control::Halt, halt);
            } else {
                let start = icon_text_button(row, Icon::Start, "Start", view.allows(Control::Start));
                control(Control::Start, start);
            }
            let back = icon_button(row, Icon::StepBack, view.allows(Control::StepBack));
            control(Control::StepBack, back);
            let init = row.add_enabled(view.allows(Control::Init), egui::Button::new("Init").min_size(egui::vec2(0.0, 30.0)));
            control(Control::Init, init);
            // What the run plays: the model as it is, or one of its scenarios (ADR 0043).
            if let Some(play) = play_menu(row, view, workspace) {
                request = Some(play);
            }
            // The search field, in what is left, from the left.
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                let width = (row.available_width() - 12.0).clamp(0.0, 340.0);
                if width >= 120.0 {
                    // Drawn as a field, its words at the left and the key that opens it at the right.
                    let (rect, search) = row.allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::click());
                    let visuals = row.style().interact(&search);
                    let painter = row.painter();
                    painter.rect(rect, visuals.corner_radius, row.visuals().extreme_bg_color, visuals.bg_stroke, egui::StrokeKind::Inside);
                    let weak = row.visuals().weak_text_color();
                    let font = egui::FontId::proportional(theme::TEXT_SIZE);
                    painter.text(rect.left_center() + egui::vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, "Search or type a command", font.clone(), weak);
                    painter.text(rect.right_center() - egui::vec2(10.0, 0.0), egui::Align2::RIGHT_CENTER, "Ctrl K", egui::FontId::monospace(theme::TEXT_SIZE - 2.0), weak);
                    let search = search.on_hover_text("Find an object, class, command or result, or type : for a command line.");
                    if search.clicked() {
                        asked.palette = true;
                    }
                }
            });
        });
    });
    ui.add_space(4.0);
    if !view.marks().is_empty() {
        timeline(ui, view);
    }
    request
}

/// The longest a scenario's name gets in the top bar, in pixels.
const PLAY_WIDTH: f32 = 190.0;

/// The menu beside Init: which scenario the run plays. Nothing for a model without scenarios.
fn play_menu(row: &mut egui::Ui, view: &ViewState, workspace: &Workspace) -> Option<Request> {
    const AS_IT_IS: &str = "The model as it is";
    let scenarios = &workspace.model().scenarios;
    if scenarios.is_empty() {
        return None;
    }
    let playing = workspace.playing().map(|playing| playing.name.as_str());
    let words = egui::RichText::new(format!("{}  \u{25be}", playing.unwrap_or(AS_IT_IS)));
    let words = if workspace.cannot_play().is_some() { words.color(c32(pal().problem)) } else { words };
    let mut chosen = None;
    let button = row
        .scope(|row| {
            row.set_max_width(PLAY_WIDTH);
            row.add_enabled(view.allows_seed(), egui::Button::new(words).truncate().min_size(egui::vec2(0.0, 30.0)))
        })
        .inner
        .on_hover_text(workspace.cannot_play().unwrap_or_else(|| "What the run plays: a scenario's changed values and warm-up, or the model as it is.".to_string()))
        .on_disabled_hover_text("Another scenario can be chosen before Init or after Reset.");
    egui::Popup::menu(&button).show(|list| {
        list.set_min_width(220.0);
        if list.selectable_label(playing.is_none(), AS_IT_IS).clicked() {
            chosen = Some(None);
        }
        list.separator();
        for scenario in scenarios {
            if list.selectable_label(playing == Some(scenario.name.as_str()), &scenario.name).clicked() {
                chosen = Some(Some(scenario.name.clone()));
            }
        }
    });
    row.label(egui::RichText::new("Play").weak());
    chosen.filter(|chosen| chosen.as_deref() != playing).map(Request::Play)
}

/// What the run is doing, in words.
fn status_words(view: &ViewState) -> &'static str {
    match view.status() {
        SessionStatus::Advancing if !view.animate() => "Running as fast as it can",
        SessionStatus::Advancing => "Running",
        SessionStatus::Halted => "Halted",
        SessionStatus::ReachedEnd => "Reached the end time",
        SessionStatus::Failed => "Run error",
    }
}

/// The run settings behind the top bar's ⋯: seed, end time, measuring period, Keep changes and
/// Skip gaps, each greyed with why when it can't change.
#[allow(clippy::too_many_arguments)]
fn run_settings(
    button: &egui::Response,
    view: &ViewState,
    workspace: &Workspace,
    seed_text: &mut String,
    period_text: &mut String,
    end_text: &mut String,
    keep_changes: &mut bool,
    request: &mut Option<Request>,
) {
    egui::Popup::from_toggle_button_response(button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|menu| {
        menu.set_min_width(320.0);
        egui::Grid::new("run settings").num_columns(2).spacing([12.0, 8.0]).show(menu, |grid| {
            grid.label("Seed").on_hover_text(SEED_HINT);
            let seed_field = grid
                .add_enabled(view.allows_seed(), egui::TextEdit::singleline(seed_text).desired_width(140.0))
                .on_hover_text(SEED_HINT)
                .on_disabled_hover_text("The seed changes only before Init or after Reset.");
            if seed_field.lost_focus() {
                match seed_text.trim().parse::<u64>().ok() {
                    Some(seed) if seed != workspace.seed() => *request = Some(Request::Seed(seed)),
                    _ => *seed_text = workspace.seed().to_string(),
                }
            }
            grid.end_row();

            const END_HINT: &str = "A time at which the run halts by itself, such as 8h, 8:00:00 or 30d.";
            grid.label("End at").on_hover_text(END_HINT);
            grid.horizontal(|line| {
                let hint = view.end_time().map_or_else(|| "no end".to_string(), format_time);
                let field = line.add(egui::TextEdit::singleline(end_text).desired_width(100.0).hint_text(hint)).on_hover_text(END_HINT);
                let end = view.end_time_target(end_text);
                let set = line.add_enabled(end.is_ok(), egui::Button::new("Set")).on_disabled_hover_text(match end {
                    Err(EndTimeProblem::NotATime) => "Type a time such as 8h, 8:00:00, 30d or 300s",
                    Err(EndTimeProblem::NotLater) => "Only a time later than the one shown",
                    Ok(_) => "",
                });
                let entered = field.lost_focus() && line.input(|input| input.key_pressed(egui::Key::Enter));
                if let (true, Ok(end)) = (set.clicked() || entered, end) {
                    *request = Some(Request::EndTime(Some(end)));
                    end_text.clear();
                }
                if view.end_time().is_some() && line.button("Clear").on_hover_text("Run with no end time.").clicked() {
                    *request = Some(Request::EndTime(None));
                }
            });
            grid.end_row();

            grid.label("Measuring period").on_hover_text(PERIOD_HINT);
            let period_field = grid
                .add_enabled(view.allows_seed(), egui::TextEdit::singleline(period_text).desired_width(140.0))
                .on_hover_text(PERIOD_HINT)
                .on_disabled_hover_text("The measuring period changes only before Init or after Reset.");
            if period_field.lost_focus() {
                match parse_time(period_text).filter(|&length| length > SimTime::ZERO) {
                    Some(length) if length != workspace.measuring_period() => *request = Some(Request::MeasuringPeriod(length)),
                    _ => *period_text = format_time(workspace.measuring_period()),
                }
            }
            grid.end_row();
        });
        menu.separator();
        // A scenario's values would end up in the model, so its run keeps nothing.
        let playing = workspace.playing().is_some();
        let mut nothing_kept = false;
        menu.add_enabled(!playing, egui::Checkbox::new(if playing { &mut nothing_kept } else { keep_changes }, "Keep changes on Reset"))
            .on_hover_text("Reset saves the values changed during the run, such as process times, to the model file.")
            .on_disabled_hover_text("Off while a scenario plays, so that nothing of its run ends up in the model.");
        let mut skipping = view.time_mode() == TimeMode::SKIPPING;
        if menu.checkbox(&mut skipping, "Skip gaps between events").on_hover_text("No gap between instants takes longer than a quarter of a second.").changed() {
            *request = Some(Request::TimeMode(if skipping { TimeMode::SKIPPING } else { TimeMode::Continuous }));
        }
    });
}

/// Each intervention as a mark on a line from t=0 to shown time. Hovering over a mark says what
/// it was and when.
fn timeline(ui: &mut egui::Ui, view: &ViewState) {
    let shown = view.picture().shown();
    let end = view.marks().iter().map(|mark| mark.at).max().unwrap_or(shown).max(shown).as_millis().max(1);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 14.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let line = egui::Stroke::new(1.0, c32(pal().outline));
    painter.line_segment([rect.left_center(), rect.right_center()], line);
    for (index, mark) in view.marks().iter().enumerate() {
        let x = rect.left() + rect.width() * (mark.at.as_millis() as f64 / end as f64) as f32;
        let tick = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(4.0, rect.height()));
        painter.rect_filled(tick, 1.0, c32(pal().note));
        let hover = ui.interact(tick.expand2(egui::vec2(3.0, 0.0)), ui.id().with(("mark", index)), egui::Sense::hover());
        hover.on_hover_text(format!("{}  {}", format_time_exact(mark.at), view.describe(mark)));
    }
}

/// The last error the session reported. A run error says how to get going again.
fn error_banner(ui: &mut egui::Ui, error: &str, run_failed: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(c32(pal().notice_text), error);
        if run_failed {
            ui.colored_label(
                c32(pal().notice_text),
                "Reset, step back or go back to an earlier time to continue.",
            );
        }
    });
}

/// Asks before going back past interventions, naming those it would drop. Returns the request
/// once confirmed.
fn confirm_going_back(ctx: &egui::Context, ui: &mut Ui) -> Option<Request> {
    let pending = ui.pending?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm going back")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        let (heading, button, to) = match pending {
            GoingBack::To(to) => (format!("Go back to {}?", format_time_exact(to)), "Go back", to),
            GoingBack::Step(to) => (format!("Step back to {}?", format_time_exact(to)), "Step back", to),
        };
        let lost: Vec<&Mark> = ui.view.marks().iter().filter(|mark| mark.at > to).collect();
        modal.heading(heading);
        modal.label(format!("It drops {} later intervention{}:", lost.len(), plural(lost.len())));
        for mark in lost {
            modal.label(format!("•  {}  {}", format_time_exact(mark.at), ui.view.describe(mark)));
        }
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[button, "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    let answer = answer?;
    ui.pending = None;
    // Stepping back goes to the instant before the one on screen, which is `to`, so going back
    // there is the same step, to exactly the time the user was shown.
    answer.then_some(match pending {
        GoingBack::To(to) | GoingBack::Step(to) => Request::GoTo(to),
    })
}

/// Asks before going on animated to a time that would take long, offering to race there instead.
/// Returns the request once answered.
fn confirm_long_trip(ctx: &egui::Context, ui: &mut Ui) -> Option<Request> {
    let (to, wall) = ui.long_trip?;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm long trip")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Go to {}?", format_time_exact(to)));
        modal.label(format!(
            "Animated at {}× it takes {}. Racing there takes as long as the machine needs, then animation goes on again.",
            (ui.view.speed() * 10.0).round() / 10.0,
            wall_time_roughly(wall)
        ));
        modal.add_space(8.0);
        match answers(modal, &["Race there", "Animate anyway", "Cancel"]) {
            Some(0) => answer = Some(Some(Request::RaceTo(to))),
            Some(1) => answer = Some(Some(Request::GoTo(to))),
            Some(_) => answer = Some(None),
            None => {}
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    let answer = answer?;
    ui.long_trip = None;
    answer
}

const PERIOD_HINT: &str = "The measuring period: a stretch of simulated time whose figures count as one sample, such as 1h or 1:00:00. Results give intervals from the spread between periods once 5 are complete. Make it long against the time between failures.";

const SEED_HINT: &str = "The number every random value in a run follows from, such as when a Station fails. The same seed gives the same result.";

/// What each run control does, worded from the glossary.
fn control_hint(control: Control) -> &'static str {
    match control {
        Control::Init => "Set time to 0 and give every object its starting state, ready to run. Start does this by itself if it hasn't happened",
        Control::Start => "Begin or carry on advancing time, doing Init first if it hasn't happened (Space)",
        Control::Halt => "Stop time advancing, with everything staying exactly as it is. Start carries on from here (Space)",
        Control::Reset => "Return every object to its default state, ready for a new run. The objects stay in the model (R)",
        Control::StepBack => "Go back to the previous instant, the last time something happened (y, or 10y for ten)",
        Control::StepForward => "Go on to the next instant, the next time something happens (x, or 10x for ten)",
    }
}

/// How wide a problem gets beside the pointer before it wraps.
const HOVER_WIDTH: f32 = 360.0;

/// Outlines each object placed and not saved yet where it was put, with its class: on a large
/// model the object itself takes a moment.
fn placed_and_unsaved(ctx: &egui::Context, ui: &Ui, canvas: egui::Rect) {
    let Some(camera) = ui.camera.filter(|_| !ui.unsaved_adds.is_empty() && !ui.bottom.maximized()) else { return };
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let on_screen = |x: f64, y: f64| {
        let at = camera.to_screen(Point { x, y }, size);
        canvas.min + egui::vec2(at.x as f32, at.y as f32)
    };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("placed and unsaved"))).with_clip_rect(canvas);
    for (_, class, at) in &ui.unsaved_adds {
        let drawn = ui.workspace.size_drawn(class);
        let (half_x, half_y) = (drawn.length / 2.0, drawn.width / 2.0);
        let outline = egui::Rect::from_two_pos(on_screen(at.x - half_x, at.y - half_y), on_screen(at.x + half_x, at.y + half_y));
        painter.rect(outline, 2.0, c32(pal().raised).gamma_multiply(0.6), egui::Stroke::new(1.5, c32(pal().outline)), egui::StrokeKind::Inside);
        painter.text(outline.center_bottom() + egui::vec2(0.0, 2.0), egui::Align2::CENTER_TOP, own_name(class), egui::FontId::proportional(theme::TEXT_SIZE), c32(pal().text));
    }
}

/// The name and state of the object under the pointer on the canvas, beside the pointer, with its
/// first problem.
fn hover_tooltip(ctx: &egui::Context, ui: &Ui, canvas: egui::Rect) {
    let (Some(pointer), Some(camera)) = (ctx.pointer_hover_pos(), ui.camera) else { return };
    // An object's menu, once open, isn't covered by its name.
    if !canvas.contains(pointer) || ctx.is_pointer_over_egui() || ui.moving.as_ref().is_some_and(|moving| moving.dragged) || ui.canvas_menu.is_some() {
        return;
    }
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let floor = camera.to_world(Point { x: (pointer.x - canvas.min.x) as f64, y: (pointer.y - canvas.min.y) as f64 }, size);
    let Some(id) = ui.view.object_at(floor) else { return };
    // Its class from the model file, and what that is made from, since the engine calls an
    // Assembly or Disassembly station a Station.
    let class = ui.workspace.model().instances.get(id as usize).map(|instance| instance.class.as_str());
    let what = class.map(|class| help::what_it_is(class, ui.workspace.built_in_of(class)));
    egui::Area::new(egui::Id::new("hovered object"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(14.0, 14.0))
        .interactable(false)
        .show(ctx, |area| {
            egui::Frame::popup(area.style()).show(area, |frame| {
                frame.horizontal(|row| {
                    swatch(row, ui.view.shade(id));
                    row.label(ui.view.hover_text(id));
                });
                if let Some(what) = &what {
                    frame.label(egui::RichText::new(what).weak());
                }
                if let Some(mark) = ui.view.problem_mark_of(id) {
                    frame.set_max_width(HOVER_WIDTH);
                    prose_in(frame, &mark.hover(), c32(pal().problem));
                }
                let out_of_place = ui.out_of_place.why(ui.workspace.model(), id);
                if !out_of_place.is_empty() {
                    frame.set_max_width(HOVER_WIDTH);
                    out_of_place.iter().for_each(|why| drop(prose_in(frame, why, c32(pal().note))));
                }
                if let Some(class) = class.filter(|class| own_name(class) != *class) {
                    frame.label(egui::RichText::new(class).weak().small());
                }
            });
        });
}

/// A small square of a state's colour.
fn swatch(ui: &mut egui::Ui, shade: Shade) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, shade_colour32(shade));
}

/// How soon a second click on the same object is a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// How wide an object window opens.
const WINDOW_WIDTH: f32 = 340.0;

/// How wide the Statistics section makes the window it opens in: enough for the figures with what
/// is expected of them in columns. The user can make it narrower again.
const STATISTICS_WIDTH: f32 = 590.0;


/// What an object window asks for, about its own instance.
enum WindowAsk {
    /// About what is expected of it, in its Statistics section.
    Expected(expected_section::Ask),
    Intervention(Intervention),
    /// A line of commands to run, such as an attach.
    Line(String),
    Change(AttributeChange, bool),
    Rename(String),
    Remove,
    MakeClass,
    /// Another class, for an instance whose own can't be worked out.
    SetClass(String),
    /// Halt, or no longer halt, when user code is called at this object.
    Breakpoint(bool),
    /// Halt, or no longer halt, when its observer's row on this attribute is called.
    RowBreakpoint(String, bool),
    /// The class's window, from the link under the object's name.
    OpenClass(String),
    /// The class's window with a new attribute of one's own to fill in.
    AddOwn(String),
    /// About the table or list it is.
    Table(table_window::Ask),
}

/// Opens the window of the object with this id, or brings forward the one open.
fn open_window(ui: &mut Ui, id: u32) {
    let object = &ui.view.objects()[id as usize];
    let stream = object.stream;
    // A table's grid takes what is pasted at once.
    if object.kind == crabsim::ObjectKind::Table {
        ui.tables.give_keyboard(&object.name.clone());
    }
    ui.windows.open(stream);
}

/// Opens the window of the object called `name`, where the model drawn has it.
fn open_object(ui: &mut Ui, name: &str) {
    if let Some(id) = ui.view.objects().iter().position(|object| object.name == name) {
        open_window(ui, id as u32);
    }
}

/// Opens the object's window with the section holding `field` open, and sends the keyboard to
/// the field, which names an attribute, `name`, or an intervention.
fn open_window_at(ctx: &egui::Context, ui: &mut Ui, id: u32, field: &str) {
    let stream = ui.view.objects()[id as usize].stream;
    ui.windows.open(stream);
    if let Some(window) = ui.windows.get_mut(stream) {
        window.show(Section::of_field(field, !ui.view.reloads_now()));
    }
    want_focus(ctx, &Section::focus_key(stream, field));
}

/// Sends an intervention on the object to the session and notes it in the view, or shows why the
/// session refused.
fn send_intervention(ui: &mut Ui, session: &Session, id: u32, intervention: Intervention, wall: Duration) {
    let session = session.0.lock().expect("the session lock is never poisoned");
    let sent = match &intervention {
        Intervention::Pause => session.pause(id),
        Intervention::Resume => session.resume(id),
        Intervention::Stop => session.stop_object(id),
        Intervention::EndStop => session.end_stop(id),
        Intervention::SetProcessTime(time) => session.set_process_time(id, *time),
        Intervention::SetOwn(own) => session.set_object_value(id, own.id, own.to.clone()),
    };
    match sent {
        Ok(()) => ui.view.intervened(id, intervention, wall),
        Err(error) => ui.view.observe(&crabsim::SessionOutput::Error(error), wall),
    }
}

/// Pause and Stop, as buttons. `window` is the stream of the window they are in, so
/// the keyboard can be sent to them there. Returns the intervention asked for.
fn intervention_buttons(ui: &mut egui::Ui, offered: crabsim_ui::view::Offered, window: Option<u64>) -> Option<Intervention> {
    let mut asked = None;
    let key = |field: &str| window.map(|stream| Section::focus_key(stream, field));
    ui.horizontal_wrapped(|row| {
        let (pause, pause_label) = if offered.paused { (Intervention::Resume, "Resume") } else { (Intervention::Pause, "Pause") };
        let pause_hint = if offered.paused { "End the Pause: the work carries on where it stopped" } else { "Stop this Station until you resume it. The work on its MU waits" };
        let pause_button = row.button(pause_label).on_hover_text(pause_hint);
        if let Some(key) = key("pause") {
            focus_if_wanted(row, &pause_button, &key);
        }
        if pause_button.clicked() {
            asked = Some(pause);
        }
        let (force, force_label) = if offered.stopped { (Intervention::EndStop, "End stop") } else { (Intervention::Stop, "Stop") };
        let force_hint = if offered.stopped {
            "End the stop: the Station carries on, unless something else still interrupts it"
        } else {
            "Stop this Station as a failure until you end it. It counts as a failure in the statistics"
        };
        let force_button = row.button(force_label).on_hover_text(force_hint);
        if let Some(key) = key("stop") {
            focus_if_wanted(row, &force_button, &key);
        }
        if force_button.clicked() {
            asked = Some(force);
        }
    });
    asked
}


/// One collapsible section of an object window. Returns whether its header was clicked, which
/// the window remembers as the user's choice.
fn section_header(ui: &mut egui::Ui, section: Section, open: bool, add: impl FnOnce(&mut egui::Ui)) -> bool {
    let shown = egui::CollapsingHeader::new(egui::RichText::new(section.title()).strong())
        .id_salt(section.title())
        .open(Some(open))
        .show(ui, add);
    shown.header_response.clicked()
}

/// Draws every open object window, each with its own instance's values, and carries out what
/// they asked for, each on its own instance. A window that was asked to come forward does.
fn object_windows(ctx: &egui::Context, ui: &mut Ui, session: &Session, canvas: egui::Rect, wall: Duration) {
    if ui.windows.is_empty() {
        return;
    }
    let editable = ui.view.reloads_now();
    let running = !editable;
    let raise = ui.windows.take_raise();
    let with_bar = canvas_with_bar(ui);
    let mut asked: Vec<(u32, u64, WindowAsk)> = Vec::new();
    let mut closed = Vec::new();
    let streams = ui.windows.streams();
    let played = running.then(|| ui.workspace.playing().map(|playing| playing.name.clone())).flatten();
    let model_key = expected_key(ui);
    let mut wanted = Vec::new();
    // Where each open window's top left is, as egui remembers it: a window closed and opened
    // again keeps its place, unless another window now covers it.
    let first_place = egui::pos2(canvas.right() - WINDOW_WIDTH - 16.0, canvas.top() + 8.0);
    let window_id = |stream: u64| egui::Id::new(("object window", stream));
    let mut corners: Vec<(u64, egui::Pos2)> =
        streams.iter().filter_map(|&stream| ctx.memory(|memory| memory.area_rect(window_id(stream))).map(|rect| (stream, rect.min))).collect();
    for stream in streams {
        let Some(id) = ui.view.id_of_stream(stream) else { continue };
        let Ui { view, workspace, windows, breakpoints, row_breaks, expected, status, status_tab, tables, model_generation, .. } = &mut *ui;
        let Some(inspector) = windows.get_mut(stream) else { continue };
        let breakpoint = workspace.model().has_code().then(|| breakpoints.iter().any(|breakpoint| breakpoint.object == Some(id) && breakpoint.attribute.is_none()));
        let mut breaks = workspace.model().has_code().then(|| RowBreaks { on: row_breaks.iter().filter(|(object, _)| *object == id).map(|(_, attribute)| attribute.clone()).collect(), toggled: None });
        let object = &view.objects()[id as usize];
        // The instance's class and the built-in class it's made from, from the model file: the
        // engine's kind would call an Assembly or Disassembly station or an Indexing table a Station.
        let class = workspace.model().instances.get(id as usize).map(|instance| instance.class.clone());
        let built_in = class.as_deref().and_then(|class| workspace.built_in_of(class)).unwrap_or(help::built_in(object.kind));
        let placeholder = view.placeholder(id);
        let problems = workspace.flaws().map(|flaws| flaws.of_instance(id)).unwrap_or_default();
        let classes = if placeholder.is_some() { workspace.classes() } else { Vec::new() };
        inspector.read(workspace, &object.name, built_in);
        let in_play = workspace.changed_in_play(id as usize);
        let inspection = view.inspection_of(id);
        // The decisions of the MU clicked in its list, while it holds the MU.
        let decisions = inspection
            .as_ref()
            .and_then(|inspection| inspector.mu_shown_in(&inspection.contents))
            .map(|mu| (mu, crabsim_ui::decisions::shown(view.picture().decisions_of(mu), workspace.decision_names())));
        let name = object.name.clone();
        let of = About::Object(name.clone());
        let status = status.as_ref().and_then(|(status, read)| Some((status.as_ref().ok()?, *read)));
        let mut shown_expected = expected.shown(&of, &model_key, workspace, status, played.as_deref(), &status_tab.starting, &mut wanted);
        // Its own attributes as the run has them (ADR 0044): none before Init.
        let now = view.full_state().filter(|state| running && state.initialised).map(|state| own_values::now(workspace.attribute_table(), state, id)).unwrap_or_default();
        let orders = view.full_state().filter(|state| running && state.initialised).and_then(|state| {
            let run = crabsim_ui::run_tables::Run { model: workspace.model(), texts: workspace.attribute_table(), state };
            crabsim_ui::orders::Progress::of_source(&run, id)
        });
        let configured = |name: &str| workspace.model().resolve(id as usize)?.own(name).map(|own| own.value.clone());
        let own = OwnLive { table: workspace.attribute_table(), now: &now, configured: &configured };
        let live = |what: &What| {
            let figure = match what {
                What::Figure(figure) => *figure,
                What::Own(name) => return now.iter().find(|own| own.name == *name).map(|own| own.now.clone()),
                _ => return None,
            };
            let state = view.full_state().filter(|state| state.initialised)?.objects.iter().find(|object| object.id == id)?;
            match figure {
                crabsim::figures::Figure::State => Some(inspection.as_ref()?.state.to_lowercase()),
                _ => figure.value(state).map(|value| figures::value_text(figure, value)),
            }
        };
        let mut close = false;
        // Its own title row, since egui's title bar takes no buttons of ours: dragged by it as by
        // any empty part of the window. Maximized it is another window, filling the canvas's area,
        // so the place and size it had wait for Restore.
        let mut window = egui::Window::new(egui::RichText::new(&name).strong()).title_bar(false).default_width(if crabsim_model::is_table(built_in) { table_window::WIDTH } else { WINDOW_WIDTH });
        window = if inspector.maximized {
            window.id(egui::Id::new(("object window maximized", stream))).fixed_rect(canvas)
        } else {
            above_the_bar(ctx, window.id(window_id(stream)), window_id(stream), with_bar)
        };
        if !inspector.placed && !inspector.maximized {
            inspector.placed = true;
            let offset = |corner: egui::Pos2| (corner.x - first_place.x, corner.y - first_place.y);
            let others: Vec<(f32, f32)> = corners.iter().filter(|(other, _)| *other != stream).map(|&(_, corner)| offset(corner)).collect();
            let remembered = corners.iter().find(|(other, _)| *other == stream).map(|&(_, corner)| offset(corner));
            let covered = remembered.is_some_and(|mine| others.iter().any(|&other| crabsim_ui::inspector::near(other, mine)));
            if remembered.is_none() || covered {
                let (dx, dy) = crabsim_ui::inspector::free_place(&others);
                let wider = if crabsim_model::is_table(built_in) { table_window::WIDTH - WINDOW_WIDTH } else { 0.0 };
                let place = first_place + egui::vec2(dx - wider, dy);
                window = if covered { window.current_pos(place) } else { window.default_pos(place) };
                corners.retain(|(other, _)| *other != stream);
                corners.push((stream, place));
            }
        }
        // The title row stays put while the rest scrolls under it, so close and Maximize are
        // always in reach.
        let shown = window.resizable(!inspector.maximized).vscroll(false).show(ctx, |window| {
            close = object_window_title(window, &name, placeholder.is_none().then_some(built_in), inspector);
            let what = WhatItIs { class: class.as_deref(), built_in, placeholder, problems: &problems, classes: &classes, in_play: &in_play, orders: orders.as_ref() };
            egui::ScrollArea::vertical().id_salt(("object window body", stream)).auto_shrink([false, true]).show(window, |body| {
                if crabsim_model::is_table(built_in) && placeholder.is_none() {
                    let source = table_window::Source::new(workspace, view, *model_generation);
                    asked.extend(table_object_contents(body, stream, inspector, what, tables, &source, (&name, editable, running), table_window::room(canvas)).into_iter().map(|ask| (id, stream, ask)));
                    return;
                }
                for ask in object_window_contents(body, stream, inspector, inspection.as_ref(), what, decisions.as_ref(), editable, running, breakpoint, breaks.as_mut(), (&mut shown_expected, &live), own) {
                    asked.push((id, stream, ask));
                }
            });
        });
        if raise == Some(stream)
            && let Some(shown) = &shown
        {
            ctx.move_to_top(shown.response.layer_id);
        }
        if close {
            closed.push(stream);
        }
    }
    for stream in closed {
        ui.windows.close(stream);
    }
    read_checks(ui, wanted);
    for (id, stream, ask) in asked {
        let name = ui.view.objects()[id as usize].name.clone();
        ui.view.commanded(wall);
        match ask {
            WindowAsk::Intervention(intervention) => send_intervention(ui, session, id, intervention, wall),
            WindowAsk::Breakpoint(on) => {
                ui.breakpoints.retain(|breakpoint| breakpoint.object != Some(id) || breakpoint.attribute.is_some());
                if on {
                    ui.breakpoints.push(crabsim::Breakpoint { object: Some(id), ..Default::default() });
                }
                let sent = session.0.lock().expect("the session lock is never poisoned").set_breakpoints(ui.breakpoints.clone());
                if let Err(error) = sent {
                    ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
                }
            }
            WindowAsk::RowBreakpoint(attribute, on) => {
                // The row's attribute as the engine observes it on this instance.
                let class = ui.workspace.model().instances.get(id as usize).map(|instance| instance.class.clone()).unwrap_or_default();
                let Some(observed) = ui.workspace.model().observed(&class, &attribute) else { continue };
                ui.breakpoints.retain(|breakpoint| breakpoint.object != Some(id) || breakpoint.attribute != Some(observed));
                ui.row_breaks.retain(|(object, row)| *object != id || *row != attribute);
                if on {
                    ui.breakpoints.push(crabsim::Breakpoint { object: Some(id), hook: Some(crabsim::HookPoint::Changed), attribute: Some(observed), ..Default::default() });
                    ui.row_breaks.push((id, attribute));
                }
                let sent = session.0.lock().expect("the session lock is never poisoned").set_breakpoints(ui.breakpoints.clone());
                if let Err(error) = sent {
                    ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
                }
            }
            WindowAsk::Change(AttributeChange::OpenTable(attribute), _) => ui.tables.open(&format!("{name}.{attribute}")),
            WindowAsk::Change(AttributeChange::OpenOrders(list), _) => open_object(ui, &list),
            WindowAsk::Change(AttributeChange::AddOrders, _) => build(ui, Building::AddOrders { source: name }),
            WindowAsk::Table(asked) => table_window::does(ui, session, asked, wall),
            WindowAsk::Change(change, take_over) => {
                let (what, made) = (format!("Changing {} of {name}", change.attribute()), change.clone());
                let work = move |workspace: &mut Workspace| match &made {
                    AttributeChange::Set(attribute, value) => workspace.set_attribute(&name, attribute, value.clone(), take_over),
                    AttributeChange::Restore(attribute) => workspace.restore(&name, attribute, take_over),
                    AttributeChange::OpenTable(_) | AttributeChange::OpenOrders(_) | AttributeChange::AddOrders => Ok(()),
                };
                let named = what.clone();
                save_change(ui, &what, false, work, move |ui, done| match (done, ui.windows.get_mut(stream)) {
                    // The window has the saved file, and rebuilds the model this frame.
                    (Ok(()), Some(window)) => window.applied(&change),
                    (Ok(()), None) => {}
                    (Err(refusal), Some(window)) => window.refuse(&change, refusal),
                    (Err(refusal), None) => ui.build_error = Some(format!("{named} didn't happen: {refusal}")),
                });
            }
            WindowAsk::Expected(asked) => expected_does(ui, About::Object(name), asked),
            WindowAsk::SetClass(class) => build(ui, Building::SetClass { name, class }),
            WindowAsk::Rename(to) => build(ui, Building::RenameInstance { name, to }),
            WindowAsk::Line(text) => build(ui, Building::Line { text, selected: None, at: (0.0, 0.0) }),
            WindowAsk::Remove => {
                ui.view.select(Some(id));
                delete_selected(ui);
            }
            WindowAsk::MakeClass => ui.asking = Some(Asking { for_what: AskFor::MakeClass { instance: name }, typed: String::new() }),
            WindowAsk::OpenClass(class) => {
                show_class(ui, class);
            }
            WindowAsk::AddOwn(class) => {
                show_class(ui, class);
                if let Some(window) = ui.class_window.as_mut() {
                    (window.focus, window.adds_own) = (Some("own_attributes".to_string()), true);
                }
            }
        }
    }
}

/// The window of an object that is a Table or List (ADR 0044): the class it is of, its cells, and
/// its other attributes. It holds no MUs, so it has no states, interventions or statistics.
#[allow(clippy::too_many_arguments)]
fn table_object_contents(
    window: &mut egui::Ui,
    stream: u64,
    inspector: &mut Inspector,
    what: WhatItIs,
    tables: &mut table_window::TableViews,
    source: &table_window::Source,
    (name, editable, running): (&str, bool, bool),
    room: f32,
) -> Vec<WindowAsk> {
    let mut asked = Vec::new();
    asked.extend(class_line(window, what));
    for line in what.in_play {
        window.add(egui::Label::new(egui::RichText::new(line).color(c32(pal().note))).wrap()).on_hover_text("The scenario the run plays sets it. The attributes below are the model's own.");
    }
    let in_grid = |problem: &&Issue| problem.attribute().is_none_or(|attribute| crabsim_ui::groups::IN_THE_GRID.contains(&attribute.as_str()));
    problem_lines(window, &what.problems.iter().copied().filter(in_grid).collect::<Vec<_>>());
    asked.extend(table_window::section(window, tables, source, name, None, room).into_iter().map(WindowAsk::Table));
    window.add_space(4.0);
    let open = inspector.is_open(Section::Attributes, running);
    let toggled = {
        let Inspector { attributes, forms, refused, unapplied, folds, .. } = &mut *inspector;
        let problems: Vec<&Issue> = what.problems.iter().copied().filter(|problem| !in_grid(problem)).collect();
        section_header(window, Section::Attributes, open, |section| {
            if let Some(attributes) = attributes
                && let Some(change) = attributes_section(section, attributes, forms, (what.built_in, folds), (!editable).then_some(CHANGE_WHEN), &problems, (refused.as_mut(), unapplied), &format!("{stream}:"), None, None, false)
            {
                asked.push(WindowAsk::Change(change.0, change.1));
            }
        })
    };
    if toggled {
        inspector.set_open(Section::Attributes, !open);
    }
    inspector.sync_name(name);
    asked.extend(actions_section(window, stream, inspector, name, editable, running));
    asked
}

/// The class an object is of, a link to the class's window, and what that is made from.
fn class_line(window: &mut egui::Ui, what: WhatItIs) -> Option<WindowAsk> {
    let mut asked = None;
    window.horizontal_wrapped(|row| {
        row.spacing_mut().item_spacing.x = 0.0;
        let class = what.class.unwrap_or(what.built_in);
        // A built-in class in words, as the glossary names it: "Assembly station".
        let shown = if class == what.built_in { help::in_words(class) } else { own_name(class) };
        let link = row.link(shown).on_hover_ui(|hover| {
            if shown != class && class != what.built_in {
                hover.label(class);
            }
            hover.label("Open this class's window, with the values its instances share");
        });
        if link.clicked() {
            asked = Some(WindowAsk::OpenClass(class.to_string()));
        }
        let rest = help::what_it_is(class, Some(what.built_in));
        let rest = rest.strip_prefix(own_name(class)).unwrap_or("");
        if !rest.is_empty() {
            row.label(egui::RichText::new(rest).weak());
        }
    });
    asked
}

/// An object window's title row: its name, and from the right close, Maximize or Restore, and ?,
/// which shows what the object is under it (spec issue 297, PR 7). Says whether close was clicked.
fn object_window_title(window: &mut egui::Ui, name: &str, built_in: Option<&str>, inspector: &mut crabsim_ui::inspector::Inspector) -> bool {
    let mut close = false;
    window.horizontal(|row| {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            close = row.small_button("\u{d7}").on_hover_text("Close this window, as W does").clicked();
            let (words, hint) = if inspector.maximized { ("Restore", "Back to its place and size") } else { ("Maximize", "Fill the canvas's area") };
            if row.small_button(words).on_hover_text(hint).clicked() {
                inspector.maximized = !inspector.maximized;
            }
            if built_in.is_some() && row.selectable_label(inspector.explained, "?").on_hover_text("What this is").clicked() {
                inspector.explained = !inspector.explained;
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(name).strong().size(theme::TEXT_SIZE + 2.0)).truncate().selectable(false));
            });
        });
    });
    if let Some(built_in) = built_in.filter(|_| inspector.explained) {
        window.label(egui::RichText::new(help::about(built_in)).weak());
        window.add_space(4.0);
        window.label(egui::RichText::new("Its figures, by the name they have everywhere").strong());
        egui::ScrollArea::vertical().id_salt("its figures").max_height(FIGURES_HEIGHT).show(window, |list| {
            egui::Grid::new("its figures").num_columns(2).spacing([12.0, 2.0]).show(list, |grid| {
                for figure in figures::of_object(built_in) {
                    figure_name(grid, figure.name(), false).on_hover_text(figures::meaning(figure));
                    grid.label(egui::RichText::new(figures::says(figure)).weak());
                    grid.end_row();
                }
            });
        });
    }
    window.separator();
    close
}

/// How tall the list of an object's figures under its window's ? gets before it scrolls.
const FIGURES_HEIGHT: f32 = 180.0;

/// What an object is, as its window says it: its class from the model file and the built-in class
/// that is made from.
#[derive(Clone, Copy)]
struct WhatItIs<'a> {
    /// `None` while the instance isn't in the model file the window has read.
    class: Option<&'a str>,
    built_in: &'a str,
    /// Why its class can't be worked out, for one drawn as a placeholder.
    placeholder: Option<&'a NoKind>,
    /// The problems it has.
    problems: &'a [&'a Issue],
    /// The classes it could be made one of instead, for a placeholder.
    classes: &'a [ClassEntry],
    /// What the scenario the run plays changes about it.
    in_play: &'a [String],
    /// How far a Source is with its orders in the run.
    orders: Option<&'a crabsim_ui::orders::Progress>,
}

/// An object's own attributes during a run (ADR 0044), for reading and setting them.
#[derive(Clone, Copy)]
struct OwnLive<'a> {
    table: &'a crabsim_model::AttributeTable,
    now: &'a [OwnNow],
    /// What the model gives one of them on this object.
    configured: &'a dyn Fn(&str) -> Option<crabsim_model::OwnValue>,
}

/// An object's own attributes in its Interventions section: what each is now, and a field of its
/// type that sets it, as picked or with Set. `forms` have what each one's field offers, and
/// `typed` what stands in it.
fn own_now(ui: &mut egui::Ui, own: OwnLive, forms: &HashMap<String, Form>, typed: &mut HashMap<String, String>, stream: u64) -> Option<Intervention> {
    let mut asked = None;
    for held in own.now {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|row| {
            row.label(&held.name);
            type_tag(row, &held.kind.to_string());
            row.label(egui::RichText::new(&held.now).strong());
        });
        let mut field = forms.get(&held.name).and_then(|form| form.parts.first()).cloned().unwrap_or_else(|| Part::new("", held.kind.clone(), None));
        field.text = typed.get(&held.name).cloned().unwrap_or_default();
        // A menu, even for a yes or no: a tick would say what it is now.
        if matches!(held.kind, crabsim_model::Type::Bool | crabsim_model::Type::Enum(_)) {
            field.empty = Some("choose".to_string());
        }
        let mut done = false;
        ui.horizontal(|row| {
            row.label("Change to");
            let left = part_field(row, &mut field, 120.0, ("own now", stream, &held.name), Some(&Section::focus_key(stream, &held.name)));
            let set = || own_values::set(own.table, &held.name, &field, (own.configured)(&held.name).as_ref());
            if field.drawn() != Drawn::Text {
                // Picked, but for "choose" itself.
                done = left;
            } else {
                let ready = set();
                let button = row
                    .add_enabled(ready.is_ok(), egui::Button::new("Set"))
                    .on_hover_text("From now on, in this run. Code may change it again")
                    .on_disabled_hover_text(ready.err().map_or_else(String::new, |why| crabsim_ui::status::capitalised(&why)));
                done = button.clicked() || (left && row.input(|input| input.key_pressed(egui::Key::Enter)));
            }
            if done && let Ok(set) = set() {
                asked = Some(Intervention::SetOwn(set));
            }
        });
        typed.insert(held.name.clone(), if done { String::new() } else { field.text });
    }
    asked
}

/// What an object window shows, in its sections, in order. Returns what it was asked for.
#[allow(clippy::too_many_arguments)]
fn object_window_contents(
    window: &mut egui::Ui,
    stream: u64,
    inspector: &mut Inspector,
    inspection: Option<&Inspection>,
    what: WhatItIs,
    decisions: Option<&(u32, Vec<crabsim_ui::decisions::Shown>)>,
    editable: bool,
    running: bool,
    breakpoint: Option<bool>,
    mut breaks: Option<&mut RowBreaks>,
    (expected, live): (&mut expected_section::Shown, &dyn Fn(&What) -> Option<String>),
    own: OwnLive,
) -> Vec<WindowAsk> {
    let mut asked = Vec::new();
    let Some(inspection) = inspection else {
        window.label("This object isn't in the model any more.");
        return asked;
    };
    if let Some(why) = what.placeholder {
        return placeholder_contents(window, stream, inspector, inspection, (why, what), editable, running);
    }
    asked.extend(class_line(window, what));
    window.horizontal(|row| {
        row.label("State");
        row.label(egui::RichText::new(inspection.state).strong());
    });
    // What the scenario played changes about it: its attributes below are the model's.
    for line in what.in_play {
        window.add(egui::Label::new(egui::RichText::new(line).color(c32(pal().note))).wrap()).on_hover_text("The scenario the run plays sets it. The attributes below are the model's own.");
    }
    // What is wrong with it besides its attributes, whose problems stand under each.
    problem_lines(window, &what.problems.iter().copied().filter(|problem| problem.attribute().is_none()).collect::<Vec<_>>());
    // How a conveyor's ends sit against its neighbours: information, never a warning, with
    // Attach where they don't meet.
    for fit in &inspection.ends {
        window.horizontal_wrapped(|row| {
            row.add(egui::Label::new(egui::RichText::new(fit.describe()).small()).wrap())
                .on_hover_text("Where its neighbour is against where it would meet this end. The run treats every connection as touching, so this changes no result");
            if !fit.meets() {
                let attach = row
                    .add_enabled(editable, egui::Button::new("Attach").small())
                    .on_hover_text(format!("Move and turn {} so this end meets {}, and set its height", inspection.name, fit.neighbour))
                    .on_disabled_hover_text(RESET_FIRST);
                if attach.clicked() {
                    asked.push(WindowAsk::Line(format!("attach {} to {}", inspection.name, fit.neighbour)));
                }
            }
        });
    }
    inspector.sync_name(&inspection.name);
    let notes = match &inspector.attributes {
        Some(Ok(attributes)) => attributes.iter().find(|view| view.attribute == "state_notes").and_then(|view| view.value.clone()),
        _ => None,
    };

    let open = inspector.is_open(Section::States, running);
    if section_header(window, Section::States, open, |section| {
        for state in help::states(what.built_in, notes.as_ref()) {
            section.horizontal(|row| {
                swatch(row, Shade::of(state.state));
                row.label(egui::RichText::new(state.state.label()).strong());
            });
            if let Some(note) = &state.note {
                section.label(egui::RichText::new(format!("In this model: {note}")).italics());
            }
            section.label(state.meaning);
            section.add_space(4.0);
        }
        section.label(
            egui::RichText::new("Before Init, an object has no state yet. A model can add its own note to a state, under State notes in the attributes.")
                .weak()
                .small(),
        );
    }) {
        inspector.set_open(Section::States, !open);
    }

    let open = inspector.is_open(Section::Now, running);
    let (mut clicked_mu, mut opens_orders) = (None, false);
    if section_header(window, Section::Now, open, |section| {
        egui::Grid::new("now").num_columns(2).spacing([12.0, 4.0]).show(section, |grid| {
            grid.label("Holds");
            let (count, listed, more) = held(&inspection.contents);
            if listed.is_empty() {
                grid.label("nothing");
            } else {
                grid.horizontal_wrapped(|row| {
                    if let Some(count) = count {
                        row.label(count);
                    }
                    for &mu in listed {
                        let chosen = decisions.is_some_and(|(shown, _)| *shown == mu);
                        let link = row
                            .selectable_label(chosen, format!("MU {mu}"))
                            .on_hover_text("What decided where this MU went and its process times: rules, process-time lines and code");
                        if link.clicked() {
                            clicked_mu = Some(mu);
                        }
                    }
                    if let Some(more) = more {
                        row.label(more);
                    }
                });
            }
            grid.end_row();
            // What the MUs it holds carry (ADR 0036), each carrier on a line of its own.
            if !inspection.loads.is_empty() {
                grid.label("Carrying").on_hover_text("The MUs loaded onto each MU it holds, in the order of their places");
                grid.vertical(|lines| {
                    for (carrier, carried) in &inspection.loads {
                        let listed: Vec<String> = carried.iter().map(|mu| format!("MU {mu}")).collect();
                        lines.label(format!("MU {carrier}: {}", listed.join(", ")));
                    }
                });
                grid.end_row();
            }
            if let Some(orders) = what.orders {
                grid.label("Order").on_hover_text("The order it is at in the list it works off, and how many of its MUs it has made");
                grid.vertical(|lines| {
                    lines.label(&orders.at);
                    if let Some(waits) = &orders.waits {
                        lines.label(egui::RichText::new(waits).color(c32(pal().note)));
                    }
                    if lines.link(format!("Open {}", orders.list)).on_hover_text("Its order list, with this order marked").clicked() {
                        opens_orders = true;
                    }
                });
                grid.end_row();
            }
            if let Some(remaining) = inspection.remaining {
                grid.label("Work left");
                grid.label(format_time_exact(remaining));
                grid.end_row();
            }
            if let Some(details) = &inspection.details {
                grid.label("Waiting for it");
                grid.label(if details.waiting.is_empty() { "nothing".to_string() } else { details.waiting.join(", ") });
                grid.end_row();
            }
        });
        if let Some(blocked) = &inspection.blocked {
            section.label(egui::RichText::new("Why it's blocked").strong());
            section.label(blocked);
        }
        if !inspection.interrupted_by.is_empty() {
            section.label(egui::RichText::new("Why it's interrupted").strong());
            for interruption in &inspection.interrupted_by {
                section.label(interruption);
            }
        }
        if let Some((mu, shown)) = decisions {
            mu_decisions(section, *mu, shown);
        }
    }) {
        inspector.set_open(Section::Now, !open);
    }
    if let Some(mu) = clicked_mu {
        inspector.toggle_mu(mu);
    }
    if let Some(orders) = what.orders.filter(|_| opens_orders) {
        asked.push(WindowAsk::Change(AttributeChange::OpenOrders(orders.list.clone()), false));
    }

    // Every object can be paused and stopped, and a Station's process time changed too.
    {
        let is_station = inspection.kind == crabsim::ObjectKind::Station;
        let open = inspector.is_open(Section::Interventions, running);
        let toggled = {
            let Inspector { process_time_text, own_texts, forms, .. } = &mut *inspector;
            section_header(window, Section::Interventions, open, |section| {
                // A breakpoint on its code, for a model with code, before a run too.
                if let Some(mut on) = breakpoint {
                    let hint = "Halt the run whenever its code is called, with the call done and the full state there. Next hook then goes on to the next call of any code";
                    if section.checkbox(&mut on, "Halt when its code is called").on_hover_text(hint).changed() {
                        asked.push(WindowAsk::Breakpoint(on));
                    }
                }
                let Some(offered) = inspection.interventions else {
                    section.label("Interventions are offered during a run, from Init on.");
                    return;
                };
                if let Some(intervention) = intervention_buttons(section, offered, Some(stream)) {
                    asked.push(WindowAsk::Intervention(intervention));
                }
                if let Some(intervention) = own_now(section, own, forms, own_texts, stream) {
                    asked.push(WindowAsk::Intervention(intervention));
                }
                if !is_station {
                    return;
                }
                section.add_space(4.0);
                // The process time in force shows once, here, with the configured one only if it differs.
                if let Some(text) = inspection.details.as_ref().and_then(Details::process_time_text) {
                    section.horizontal(|row| {
                        row.label("process_time");
                        row.label(egui::RichText::new(text).strong());
                    });
                }
                section.horizontal(|row| {
                    row.label("Change to");
                    let field = row.add(egui::TextEdit::singleline(process_time_text).desired_width(80.0).hint_text("such as 25s"));
                    focus_if_wanted(row, &field, &Section::focus_key(stream, "process_time"));
                    let typed = parse_time(process_time_text).filter(|&time| time > SimTime::ZERO);
                    let set = row
                        .add_enabled(typed.is_some(), egui::Button::new("Set"))
                        .on_hover_text("From the next MU on. The MU in work keeps its time.")
                        .on_disabled_hover_text("Type a time longer than zero, such as 25s, 2min or 1:30");
                    let entered = field.lost_focus() && row.input(|input| input.key_pressed(egui::Key::Enter));
                    if let (true, Some(time)) = (set.clicked() || entered, typed) {
                        asked.push(WindowAsk::Intervention(Intervention::SetProcessTime(time)));
                        process_time_text.clear();
                    }
                });
            })
        };
        if toggled {
            inspector.set_open(Section::Interventions, !open);
        }
    }

    // Open by itself during a run, and where something is expected of the object.
    let open = inspector.is_open(Section::Statistics, running || !expected.lines.is_empty() || expected.setting.is_some());
    let widens = inspector.statistics.widens(open);
    if section_header(window, Section::Statistics, open, |section| {
        use crabsim_ui::at_object::Values;
        if widens {
            section.set_min_width(STATISTICS_WIDTH);
        }
        let checked = expected.checked.clone();
        let values = match &inspection.details {
            Some(_) => Values::Live(inspection.statistics_rows().into_iter().map(|row| (row.figure.map_or(What::Pauses, What::Figure), row.value)).collect(), live),
            None => Values::Check(checked.as_deref()),
        };
        if let Some(ask) = expected_section::section(section, expected, Some(inspection.kind), values, inspection.details.is_some()) {
            asked.push(WindowAsk::Expected(ask));
        }
        let Some(details) = &inspection.details else { return };
        let profiles = inspection.failure_profile_rows();
        if !profiles.is_empty() {
            egui::Grid::new("failure profiles").num_columns(2).spacing([12.0, 2.0]).show(section, |grid| {
                for (name, value) in profiles {
                    grid.label(name).on_hover_text("A failure profile: its failures, and the share of the time it was failing, overlaps with others included");
                    grid.label(value);
                    grid.end_row();
                }
            });
        }
        if let Some(fill) = &details.fill {
            fill_histogram(section, fill);
        }
        section.label(egui::RichText::new(format!("Since {}, as of {}", format_time(details.statistics_since), format_time_exact(details.as_of))).weak().small());
    }) {
        inspector.set_open(Section::Statistics, !open);
    }

    let open = inspector.is_open(Section::Attributes, running);
    let salt = format!("{stream}:");
    let toggled = {
        let Inspector { attributes, forms, refused, unapplied, folds, .. } = &mut *inspector;
        section_header(window, Section::Attributes, open, |section| {
            let mut add = false;
            let adds_own = what.class.map(|class| AddsOwn { class, asked: &mut add });
            if let Some(attributes) = attributes
                && let Some(change) = attributes_section(section, attributes, forms, (what.built_in, folds), (!editable).then_some(CHANGE_WHEN), what.problems, (refused.as_mut(), unapplied), &salt, breaks.as_deref_mut(), adds_own, true)
            {
                asked.push(WindowAsk::Change(change.0, change.1));
            }
            if let Some(class) = what.class.filter(|_| add) {
                asked.push(WindowAsk::AddOwn(class.to_string()));
            }
        })
    };
    if toggled {
        inspector.set_open(Section::Attributes, !open);
    }
    if let Some((attribute, on)) = breaks.and_then(|breaks| breaks.toggled.take()) {
        asked.push(WindowAsk::RowBreakpoint(attribute, on));
    }

    asked.extend(actions_section(window, stream, inspector, &inspection.name, editable, running));
    asked
}

/// The Actions section of an object window: its name, Remove and Make a class.
fn actions_section(window: &mut egui::Ui, stream: u64, inspector: &mut Inspector, name: &str, editable: bool, running: bool) -> Vec<WindowAsk> {
    let mut asked = Vec::new();
    let open = inspector.is_open(Section::Actions, running);
    let toggled = {
        let typed = &mut inspector.name_text.1;
        section_header(window, Section::Actions, open, |section| {
            if !editable {
                section.label("Rename, Remove and Make a class are available before Init or after Reset.");
                return;
            }
            if let Some(renamed) = name_field(section, name, typed, editable, &format!("{stream}:")) {
                asked.push(WindowAsk::Rename(renamed));
            }
            match instance_actions(section, editable) {
                Some(InstanceAsk::Remove) => asked.push(WindowAsk::Remove),
                Some(InstanceAsk::MakeClass) => asked.push(WindowAsk::MakeClass),
                None => {}
            }
        })
    };
    if toggled {
        inspector.set_open(Section::Actions, !open);
    }
    asked
}

/// What the window of an object whose class can't be worked out shows: why, its problems, the
/// classes it could be made one of instead, and its actions. It has no state, statistics or
/// attributes to show until then.
fn placeholder_contents(window: &mut egui::Ui, stream: u64, inspector: &mut Inspector, inspection: &Inspection, (why, what): (&NoKind, WhatItIs), editable: bool, running: bool) -> Vec<WindowAsk> {
    let mut asked = Vec::new();
    window.colored_label(c32(pal().problem), why_placeholder(why));
    // The problem that says the same isn't said twice.
    let others: Vec<&Issue> = what.problems.iter().copied().filter(|problem| !problem.pointer.ends_with("/class")).collect();
    problem_lines(window, &others);
    window.add_space(6.0);
    window.horizontal(|row| {
        row.label("Make it a");
        if let Some(class) = class_choice(row, ("placeholder class", stream), what.classes, editable, |entry| !entry.mu) {
            asked.push(WindowAsk::SetClass(class));
        }
    });
    window.label(egui::RichText::new("Its values stay as they are in the file, and show here once it has a class that exists.").weak());
    window.add_space(6.0);
    inspector.sync_name(&inspection.name);
    asked.extend(actions_section(window, stream, inspector, &inspection.name, editable, running));
    asked
}

/// A list of the model's classes that `offers` takes, giving the one chosen.
fn class_choice(row: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, classes: &[ClassEntry], editable: bool, offers: impl Fn(&ClassEntry) -> bool) -> Option<String> {
    let field = PickField { value: "", shown: "", hint: "Choose a class", hover: "Type to narrow the list", width: 200.0, height: 0.0, focus: None };
    row.add_enabled_ui(editable, |row| {
        pick_field(row, salt, &field, || {
            let entry = |entry: &ClassEntry| {
                let shown = if entry.built_in { help::in_words(&entry.name) } else { own_name(&entry.name) };
                Offered::shown(entry.name.clone(), shown, if shown == entry.name { "" } else { &entry.name })
            };
            Arc::new(classes.iter().filter(|entry| offers(entry)).map(entry).collect())
        })
    })
    .inner
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}


use crabsim_ui::view::HOLDS_LISTED;

/// What an object window lists of the MUs an object holds: how many when more than one, the MUs
/// listed, at most `HOLDS_LISTED` so the list stays short for a Buffer holding thousands, each a
/// link to its decisions, and how many more there are.
fn held(contents: &[u32]) -> (Option<String>, &[u32], Option<String>) {
    let listed = &contents[..contents.len().min(HOLDS_LISTED)];
    let count = (contents.len() > 1).then(|| format!("{} MUs:", contents.len()));
    let more = (contents.len() > listed.len()).then(|| format!("and {} more", contents.len() - listed.len()));
    (count, listed, more)
}

/// Draws the decisions of the MU an object window shows (ADR 0030's decision record), the latest
/// first, or why there are none.
fn mu_decisions(section: &mut egui::Ui, mu: u32, shown: &[crabsim_ui::decisions::Shown]) {
    section.add_space(4.0);
    section.label(egui::RichText::new(format!("What decided for MU {mu}")).strong())
        .on_hover_text("Each decision by rules, a Station's process-time lines or code, the latest first: the line that held, what it read and its answer");
    if shown.is_empty() {
        section.label(egui::RichText::new(crabsim_ui::decisions::none(mu)).weak().small());
    }
    for decision in shown {
        section.label(egui::RichText::new(&decision.heading).small().strong());
        if let Some(line) = &decision.line {
            // Monospace without `code`'s background, which hides underscores of a wrapped row.
            section.add(egui::Label::new(egui::RichText::new(line).monospace().small()).wrap());
        }
        for read in &decision.read {
            section.add(egui::Label::new(egui::RichText::new(format!("read {read}")).small()).wrap());
        }
        section.add(egui::Label::new(egui::RichText::new(format!("answer: {}", decision.answer)).small()).wrap());
        section.add_space(2.0);
    }
}

/// A Buffer's fill histogram as bars, the time at each number of MUs, each named on hover.
fn fill_histogram(ui: &mut egui::Ui, fill: &crabsim::FillStatistics) {
    let bars = crabsim_ui::view::fill_bars(fill);
    if bars.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.label("Time at each number of MUs").on_hover_text("How long it held each number of MUs, of the time measured. Hover a bar for its share");
    // The panel's own width: a long line such as the MUs held can make the inspector's content
    // wider than the panel, which would spread the bars out of sight.
    let width = (WINDOW_WIDTH - 24.0).min(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 56.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let most = bars.iter().map(|bar| bar.share).fold(0.0, f64::max).max(f64::EPSILON);
    let step = rect.width() / bars.len() as f32;
    let colour = shade_colour32(Shade::Holding);
    for (at, bar) in bars.iter().enumerate() {
        let height = (bar.share / most) as f32 * (rect.height() - 2.0);
        let left = rect.left() + at as f32 * step;
        let shape = egui::Rect::from_min_max(egui::pos2(left + step * 0.1, rect.bottom() - height), egui::pos2(left + step * 0.9, rect.bottom()));
        painter.rect_filled(shape, 0.0, colour);
    }
    painter.line_segment([rect.left_bottom(), rect.right_bottom()], ui.visuals().widgets.noninteractive.fg_stroke);
    if let Some(pointer) = response.hover_pos() {
        let at = (((pointer.x - rect.left()) / step) as usize).min(bars.len() - 1);
        response.on_hover_text(format!("{} MUs: {:.1} % of the time", bars[at].mus, bars[at].share * 100.0));
    }
    ui.allocate_ui(egui::vec2(width, 14.0), |row| {
        row.horizontal(|row| {
            row.label(egui::RichText::new(&bars[0].mus).weak().small());
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| row.label(egui::RichText::new(&bars[bars.len() - 1].mus).weak().small()));
        });
    });
}

/// Does one of the user's controls, if who holds the open model is still as shown. Either way the
/// tab shows the state as it is now, and why nothing was done, if it wasn't.
fn act_on_editors(ui: &mut Ui, shown: Editors, action: EditAction) {
    save_change(ui, "Changing who holds the model", false, move |workspace| workspace.act(&shown, action), |ui, done| {
        match done {
            Ok(now) => {
                ui.editors = Some(Ok(now));
                ui.editors_note = None;
            }
            Err(ActRefusal::Changed { now, what }) => {
                ui.editors = Some(Ok(now));
                ui.editors_note = Some(format!("{what} Nothing was done: look again and decide."));
            }
            Err(ActRefusal::Refused(why)) => ui.editors_note = Some(why),
        }
        ui.editors_stamp = ui.workspace.editing_file().and_then(|file| stamp_of(&file));
    });
}

/// Asks whether to move an object while an agent holds the model file, or the file changed
/// outside crabsim, saying why it was refused. `Some(true)` to move it anyway, adopting the file
/// first if it changed outside, `Some(false)` to put it back.
fn confirm_moving(ctx: &egui::Context, name: &str, refused: &Refusal) -> Option<bool> {
    let outside = matches!(refused, Refusal::ChangedOutside(_));
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm moving")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Move {name} anyway?"));
        modal.label(refused.to_string());
        modal.label(if outside {
            "Adopting it accepts the file as it is now, then saves the move."
        } else {
            "Moving it anyway makes this one change, and the agent keeps its right."
        });
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[if outside { "Adopt and move" } else { "Move anyway" }, "Put it back"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// Whether a dialog over the whole window was drawn in the frame before, whichever it is, so the
/// keys are its own: Enter answers it rather than the canvas (issue 395).
fn question_shown(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.top_modal_layer().is_some())
}

/// Whether a dialog has the keys: one drawn in the frame before, whichever it is
/// (`question_shown`), or one asked for since, which is drawn later in this frame. A new dialog
/// kept in `Ui` belongs here, or keys reach the canvas in the frame it is asked for.
fn a_dialog_is_open(ctx: &egui::Context, ui: &Ui) -> bool {
    question_shown(ctx)
        || ui.asking.is_some()
        || ui.library_dialog.is_some()
        || ui.csv.is_open()
        || ui.confirm_macro.is_some()
        || ui.confirm_removal.is_some()
        || ui.confirm_building.is_some()
        || ui.confirm_line.is_some()
        || ui.confirm_undo.is_some()
        || ui.confirm_reset.is_some()
        || ui.confirm_take.is_some()
        || ui.confirm_move.is_some()
        || ui.new_model.is_some()
        || ui.duplicating.is_some()
        || ui.layouts.adding.is_some()
        || ui.layouts.naming.is_some()
        || ui.layouts.deleting.is_some()
}

/// A dialog's answers as a row of buttons, the one marked drawn selected: the first to start
/// with, so Enter confirms. The arrow keys move the mark and Enter presses it, as does a click.
/// Escape closes the dialog as cancelled, as egui's modals do. Returns the answer pressed, by
/// place.
///
/// A question is often raised by an Enter in the same frame, such as in the Go to field, and that
/// press isn't its answer, nor is the key held down after it (issue 395).
fn answers(modal: &mut egui::Ui, labels: &[&str]) -> Option<usize> {
    #[derive(Clone, Copy)]
    struct Shown {
        marked: usize,
        /// When the question came up, and the last pass that drew it.
        since: f64,
        pass: u64,
    }
    let id = modal.id().with("marked answer");
    let (now, pass) = (modal.input(|input| input.time), modal.ctx().cumulative_pass_nr());
    let shown = modal.data(|data| data.get_temp::<Shown>(id)).filter(|shown| shown.pass + 1 >= pass).unwrap_or(Shown { marked: 0, since: now, pass });
    let mut marked = shown.marked.min(labels.len() - 1);
    let (back, on, enter) = modal.input(|input| {
        let entered = |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. });
        (
            input.key_pressed(egui::Key::ArrowLeft) || input.key_pressed(egui::Key::ArrowUp),
            input.key_pressed(egui::Key::ArrowRight) || input.key_pressed(egui::Key::ArrowDown),
            shown.since < now && input.events.iter().any(entered),
        )
    });
    if back {
        marked = marked.saturating_sub(1);
    }
    if on {
        marked = (marked + 1).min(labels.len() - 1);
    }
    let mut chosen = None;
    modal.horizontal(|row| {
        for (place, label) in labels.iter().enumerate() {
            if row.add(egui::Button::new(*label).selected(place == marked)).clicked() {
                chosen = Some(place);
            }
        }
    });
    if enter && chosen.is_none() {
        chosen = Some(marked);
    }
    if chosen.is_some() {
        modal.data_mut(|data| data.remove::<Shown>(id));
    } else {
        modal.data_mut(|data| data.insert_temp(id, Shown { marked, pass, ..shown }));
    }
    chosen
}

/// Asks before taking the right to change the model from the agent that holds it. `Some(true)`
/// once confirmed, `Some(false)` once cancelled.
fn confirm_taking(ctx: &egui::Context, claim: &Claim) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm taking")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading(format!("Take this model from {}?", claim.agent));
        modal.label(format!("{} ({}) is working on it, with the goal \"{}\": {}.", claim.agent, claim.client, claim.goal, claim.doing));
        modal.label("Its claim is paused while you hold the model, and comes back to it when you release it. If you change the model, it reads it again before its next change.");
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &["Take it", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// A figure's name in the first column of an object window's statistics, set in where it is part of
/// the one above it.
fn figure_name(ui: &mut egui::Ui, name: &str, part: bool) -> egui::Response {
    ui.horizontal(|row| {
        if part {
            row.add_space(10.0);
        }
        row.label(name)
    })
    .inner
}

/// A column's header for a figure: its name over a few lines, in the colour of the state it is a
/// share of, and on hover what it means.
fn figure_header(ui: &mut egui::Ui, figure: Figure) -> egui::Response {
    let text = egui::RichText::new(figures::header(figure));
    let text = match shade_of_figure(figure) {
        Some(shade) => text.color(shade_colour32(shade)),
        None => text,
    };
    ui.label(text).on_hover_text(figures::meaning(figure))
}

/// The colour of the state a figure is a share of, as the canvas draws it.
fn shade_of_figure(figure: Figure) -> Option<Shade> {
    match figure {
        Figure::WorkingShare | Figure::WorkingFullShare => Some(Shade::Busy),
        Figure::BlockedShare => Some(Shade::Blocked),
        Figure::IdleShare => Some(Shade::Idle),
        Figure::ReceivingShare => Some(Shade::Receiving),
        Figure::LoadingShare => Some(Shade::Loading),
        Figure::UnloadingShare => Some(Shade::Unloading),
        _ => None,
    }
}

/// The header of a column that adds two figures: the time an object was failed or paused.
fn interrupted_header(ui: &mut egui::Ui) -> egui::Response {
    ui.label(egui::RichText::new("Interrupted").color(shade_colour32(Shade::Failed))).on_hover_text(INTERRUPTED)
}

/// What Interrupted adds up in the Results tab.
const INTERRUPTED: &str = "Failed, stopped or paused: failed_share and paused_share together.";

/// A share from 0 to 1 as the Results tab writes it.
fn percent(share: f64) -> String {
    figures::share(share)
}

/// A share as its mean over measuring periods, plus or minus half its 95% interval.
fn percent_interval(interval: Interval) -> String {
    format!("{:.1} ± {:.1} %", interval.mean * 100.0, interval.half_width * 100.0)
}

/// How sure a likely bottleneck is, under its evidence.
const MAKE_SURE: &str = "A bottleneck's upstream is mostly blocked and its downstream mostly idle. Make sure by running it faster and comparing.";

/// The objects next in line to be the likely bottleneck, each with the share it is ranked by, so
/// that a lead of a point isn't read as certain. `pick` draws a name.
fn next_in_line(ui: &mut egui::Ui, next: &[(String, f64)], mut pick: impl FnMut(&mut egui::Ui, &str)) {
    if next.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|row| {
        row.label("Next in line:").on_hover_text("The objects with the most full_or_interrupted_share after it. The closer they are, the less sure it is which one holds the model back.");
        for (at, (name, share)) in next.iter().enumerate() {
            pick(row, name);
            row.label(format!("{}{}", percent(*share), if at + 1 < next.len() { "," } else { "" }));
        }
    });
}

/// The run so far: each Drain's throughput and lead time, the likely bottleneck with its
/// neighbours as evidence, and every Station's shares of time, sorted by a column clicked.
/// Returns an object whose name was clicked, to select it.
/// A name clicked in the Results tab or the log: once to select its object, twice for its window.
#[derive(Clone, Copy)]
enum Chosen {
    Select(u32),
    Open(u32),
}


/// The files the last run's code wrote, over the Log's lines, with why one couldn't be: code goes on
/// without knowing, since the run is computed ahead of shown time (spec issue 447).
fn codes_files(window: &mut egui::Ui, ui: &mut Ui) {
    let Some(folder) = ui.workspace.models_folder().filter(|_| !ui.code_writes.files().is_empty()).map(|folder| crabsim_ui::code_window::plain_path(&folder.display().to_string())) else { return };
    let files = ui.code_writes.files();
    let failed = files.iter().filter(|written| written.why_not.is_some()).count();
    let mut open = false;
    window.horizontal_wrapped(|row| {
        row.label(egui::RichText::new("Written by the model's code:").weak());
        for written in files.iter().take(FILES_NAMED) {
            match &written.why_not {
                None => row.label(&*written.file).on_hover_text(format!("Last written at {}", format_time(written.time))),
                Some(why) => row.colored_label(c32(pal().problem), format!("{} (not written)", written.file)).on_hover_text(why),
            };
        }
        if files.len() > FILES_NAMED {
            row.label(egui::RichText::new(format!("and {} more", files.len() - FILES_NAMED)).weak());
        }
        open = row.small_button("Open folder").on_hover_text(format!("Opens the models folder: {folder}")).clicked();
    });
    // Why, readable without the pointer.
    for written in files.iter().filter(|written| written.why_not.is_some()).take(FAILURES_NAMED) {
        let why = written.why_not.as_deref().unwrap_or_default();
        window.add(egui::Label::new(egui::RichText::new(format!("{} at {}: {why}", written.file, format_time(written.time))).color(c32(pal().problem))).wrap());
    }
    if failed > FAILURES_NAMED {
        window.colored_label(c32(pal().problem), format!("and {} more that couldn't be written", failed - FAILURES_NAMED));
    }
    window.separator();
    if open {
        open_folder(ui, &folder);
    }
}

/// How many of a run's files the Log names, and how many of those that failed with the reason.
const FILES_NAMED: usize = 12;
const FAILURES_NAMED: usize = 3;

/// The dock's Log tab (spec issue 156, PR 4, docked by spec issue 297, PR 4): the lines the
/// model's code logs up to shown time, following it, and the next few computed ahead of it greyed
/// (`ViewState::log_listed`), each with its time, object and function, and the Performance window's button. A click on a line's object selects
/// it, a double-click opens its window.
fn log_contents(window: &mut egui::Ui, ui: &mut Ui) -> Option<Chosen> {
    codes_files(window, ui);
    let mut chosen = None;
    let view = &ui.view;
    let workspace = &ui.workspace;
    let ui_saved = ui.log_saved.clone();
    let mut saved = None;
    let mut performance = false;
    {
        {
            let log = view.code_log();
            let total = log.lines().len();
            let shown = log.shown_count();
            if total == 0 {
                window.horizontal(|row| {
                    row.label(egui::RichText::new("The lines your model's code logs show here as the run computes them.").weak());
                    performance = row.small_button("Performance").on_hover_text("What each call of the model's code cost, in a window of its own.").clicked();
                });
                if performance {
                    ui.performance_open = true;
                }
                return None;
            }
            let mut about = format!("{shown} lines up to {}", format_time(log.shown()));
            if total > shown {
                about.push_str(&format!(", {} computed ahead", total - shown));
            }
            if log.dropped() > 0 {
                about.push_str(&format!(", {} older ones dropped", log.dropped()));
            }
            window.horizontal(|row| {
                row.label(egui::RichText::new(about).weak());
                performance = row.small_button("Performance").on_hover_text("What each call of the model's code cost, in a window of its own.").clicked();
                let save = row.small_button("Save to file").on_hover_text("Writes the lines up to shown time to logs/<model>.log in the models folder, one a line as `crabsim --code-log` writes them");
                if save.clicked() {
                    let name = |object: Option<u32>| object.and_then(|id| view.objects().get(id as usize)).map_or_else(|| "-".to_string(), |object| object.name.clone());
                    saved = Some(match workspace.save_log(log.lines().take(shown), name) {
                        Ok(path) => format!("Saved {shown} lines to {path}"),
                        Err(problem) => problem,
                    });
                }
            });
            if let Some(said) = &ui_saved {
                window.label(egui::RichText::new(said).weak().small());
            }
            let listed = view.log_listed();
            let height = window.text_style_height(&egui::TextStyle::Monospace) + 2.0;
            egui::ScrollArea::both().stick_to_bottom(true).auto_shrink([false, false]).show_rows(window, height, listed.len(), |window, range| {
                for (at, line) in log.lines().enumerate().skip(listed.start + range.start).take(range.len()) {
                    let ahead = at >= shown;
                    let text = |text: String| {
                        let text = egui::RichText::new(text).monospace();
                        if ahead { text.weak() } else { text }
                    };
                    window.horizontal(|row| {
                        row.label(text(format_time(line.time)));
                        match line.object.and_then(|id| view.objects().get(id as usize).map(|object| (id, object.name.as_str()))) {
                            Some((id, name)) => {
                                let link = row.link(text(name.to_string())).on_hover_text("Click to select it on the canvas, double-click for its window");
                                if link.double_clicked() {
                                    chosen = Some(Chosen::Open(id));
                                } else if link.clicked() {
                                    chosen = Some(Chosen::Select(id));
                                }
                            }
                            None => {
                                row.label(text("model".to_string()));
                            }
                        }
                        row.label(text(line.function.clone()));
                        row.label(text(line.message.clone()));
                    });
                }
            });
        }
    }
    if performance {
        ui.performance_open = true;
    }
    if saved.is_some() {
        ui.log_saved = saved;
    }
    chosen
}

/// What a gridlock is, worded for the user.
use crabsim_ui::status::GRIDLOCK_HOVER;

/// MUs by id, as "MU 4 and MU 7".
fn mus_words(mus: &[u32]) -> String {
    let named: Vec<String> = mus.iter().map(|mu| format!("MU {mu}")).collect();
    match named.as_slice() {
        [] => "nothing".to_string(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What Results opens with while a scenario plays: which, how far its run is, and each figure its
/// expectations name in the run beside its last check (ADR 0043). Returns the object clicked.
fn scenario_results(ui: &mut egui::Ui, beside: &crabsim_ui::playing::Beside) -> Option<Chosen> {
    use crabsim_ui::playing::Live;
    let mut chosen = None;
    ui.horizontal_wrapped(|row| {
        row.label(egui::RichText::new(&beside.heading).strong().size(theme::TEXT_SIZE + 2.0));
        if !beside.so_far.is_empty() {
            row.colored_label(c32(pal().note), &beside.so_far);
        }
    });
    if !beside.figures.is_empty() {
        ui.add_space(4.0);
        egui::Grid::new("beside the last check").num_columns(3).spacing([24.0, 4.0]).show(ui, |grid| {
            grid.label("");
            grid.label(egui::RichText::new("This run so far").weak());
            grid.label(egui::RichText::new(&beside.last_check).weak());
            grid.end_row();
            for line in &beside.figures {
                grid.horizontal(|name| {
                    name.spacing_mut().item_spacing.x = 5.0;
                    match line.object {
                        Some(id) => {
                            let link = name.link(&line.subject).on_hover_text("Click to select it on the canvas, double-click for its window");
                            if link.double_clicked() {
                                chosen = Some(Chosen::Open(id));
                            } else if link.clicked() {
                                chosen = Some(Chosen::Select(id));
                            }
                        }
                        None => {
                            name.label(&line.subject);
                        }
                    }
                    name.label(egui::RichText::new(&line.figure).weak());
                });
                match &line.live {
                    Live::Read(value) => grid.label(value),
                    Live::NotYet => grid.label("\u{2013}"),
                    Live::OnlyInACheck => grid.label(egui::RichText::new("only in a check").weak()).on_hover_text("A run on the canvas doesn't measure this figure."),
                };
                grid.horizontal(|cell| {
                    cell.spacing_mut().item_spacing.x = 0.0;
                    match (&line.last.found, &line.last.verdict) {
                        (None, None) => {
                            cell.label("\u{2013}");
                        }
                        (found, verdict) => {
                            if let Some(found) = found {
                                cell.label(format!("{found}{}", if verdict.is_some() { ", " } else { "" }));
                            }
                            if let Some((verdict, tone)) = verdict {
                                cell.label(egui::RichText::new(verdict).strong().color(must_do::tone_colour(*tone)));
                            }
                        }
                    }
                });
                grid.end_row();
            }
        });
    }
    for (note, tone) in &beside.notes {
        ui.label(egui::RichText::new(note).color(must_do::tone_colour(*tone)));
    }
    ui.add_space(4.0);
    ui.separator();
    chosen
}

fn results_view(ui: &mut egui::Ui, results: Option<(&str, &crabsim_ui::view::Results)>, sort: &mut SortBy) -> Option<Chosen> {
    let Some((at, results)) = results else {
        ui.label(egui::RichText::new("Start the model, or go to a time such as 8:00:00, and its results show here.").weak());
        return None;
    };
    let mut chosen = None;
    let pick = |ui: &mut egui::Ui, id: u32, name: &str, chosen: &mut Option<Chosen>| {
        let link = ui.link(name).on_hover_text("Click to select it on the canvas, double-click for its window");
        focus_if_wanted(ui, &link, "statistics");
        if link.double_clicked() {
            *chosen = Some(Chosen::Open(id));
        } else if link.clicked() {
            *chosen = Some(Chosen::Select(id));
        }
    };
    ui.label(egui::RichText::new(format!("At {at}, measured since {}", format_time(results.since))).weak());
    let intervals = results.periods.is_some_and(|periods| periods.complete >= MIN_PERIODS);
    if let Some(periods) = results.periods {
        let length = format_time(periods.length);
        if intervals {
            ui.label(egui::RichText::new(format!("± is a 95% interval from {} measuring periods of {length}", periods.complete)).weak())
                .on_hover_text("Each period's figures are one sample, and the interval comes from how much they vary between periods. Narrower takes a longer run.");
        } else {
            ui.colored_label(
                c32(pal().note),
                format!("Run longer: {} of {MIN_PERIODS} measuring periods of {length}, before anything says how sure it is.", periods.complete),
            );
        }
    }
    if let Some(longest) = results.short_against {
        ui.colored_label(
            c32(pal().note),
            format!(
                "Periods are short against the model's failures, {} between failures or repairs at the longest, so the intervals may be too narrow. Make the period at least {} after Reset.",
                format_time(longest),
                format_time(longest.times(PERIOD_FAILURE_FACTOR))
            ),
        );
    }
    ui.add_space(6.0);

    ui.label(egui::RichText::new("Drains").strong());
    egui::Grid::new("drains").num_columns(3).spacing([10.0, 2.0]).striped(true).show(ui, |grid| {
        grid.label("");
        figure_header(grid, Figure::ThroughputPerHour);
        figure_header(grid, Figure::MeanLeadTime);
        grid.end_row();
        for drain in &results.drains {
            pick(grid, drain.id, &drain.name, &mut chosen);
            grid.label(match (drain.throughput_interval, drain.throughput_per_hour) {
                (Some(interval), _) => format!("{:.1} ± {:.1} an hour", interval.mean, interval.half_width),
                (None, Some(per_hour)) => format!("{per_hour:.1} an hour"),
                (None, None) => "–".to_string(),
            });
            grid.label(drain.mean_lead_time.map_or_else(|| "–".to_string(), format_time_exact));
            grid.end_row();
        }
    });
    ui.add_space(8.0);

    // A finding comes first: everything below may read as fine while a cycle is stuck for good.
    for gridlock in &results.gridlocks {
        ui.horizontal_wrapped(|row| {
            row.colored_label(c32(pal().note), "Gridlock:").on_hover_text(GRIDLOCK_HOVER);
            for (id, name) in &gridlock.objects {
                pick(row, *id, name, &mut chosen);
                row.label(">");
            }
            if let Some((id, name)) = gridlock.objects.first() {
                pick(row, *id, name, &mut chosen);
            }
            row.colored_label(c32(pal().note), format!("each wait for the next for good, holding {}.", mus_words(&gridlock.mus)));
        });
    }
    if !results.gridlocks.is_empty() {
        ui.add_space(8.0);
    }

    ui.label(egui::RichText::new("Likely bottleneck").strong()).on_hover_text(crabsim_catalogue::bottleneck::RULE);
    match &results.bottleneck {
        None => {
            ui.label(egui::RichText::new("The model has no Station, Conveyor or cross conveyor.").weak());
        }
        Some(likely) => {
            let mut pick_by_name = |row: &mut egui::Ui, name: &str| {
                let id = results
                    .stations
                    .iter()
                    .find(|station| station.name == name)
                    .map(|station| station.id)
                    .or_else(|| results.conveyors.iter().find(|conveyor| conveyor.name == name).map(|conveyor| conveyor.id))
                    .or_else(|| results.crosses.iter().find(|cross| cross.name == name).map(|cross| cross.id));
                match id {
                    Some(id) => pick(row, id, name, &mut chosen),
                    None => {
                        row.label(name);
                    }
                }
            };
            ui.horizontal(|row| {
                pick_by_name(row, &likely.instance);
                row.label(format!("full_or_interrupted_share {}", percent(likely.full_or_interrupted_share)));
            });
            next_in_line(ui, likely.ranking.get(1..).unwrap_or_default(), &mut pick_by_name);
            if let Some(runner_up) = &results.too_close {
                ui.colored_label(
                    c32(pal().note),
                    format!("Too close to call: {} and {runner_up} can't be told apart yet, since the intervals of their full_or_interrupted_share overlap.", likely.instance),
                );
            }
            for (name, blocked) in &likely.upstream {
                ui.label(format!("Upstream {name}: {} {}", Figure::BlockedShare.name(), percent(*blocked)));
            }
            for (name, idle) in &likely.downstream {
                ui.label(format!("Downstream {name}: {} {}", Figure::IdleShare.name(), percent(*idle)));
            }
            ui.label(egui::RichText::new(MAKE_SURE).weak());
        }
    }
    ui.add_space(8.0);

    ui.label(egui::RichText::new("Stations").strong());
    let mut stations: Vec<&crabsim_ui::view::StationResult> = results.stations.iter().collect();
    let key = |station: &crabsim_ui::view::StationResult| match *sort {
        SortBy::Model => 0.0,
        SortBy::Busy => station.busy,
        SortBy::Full => station.busy_full,
        SortBy::Blocked => station.blocked,
        SortBy::Idle => station.idle,
        SortBy::Failed => station.failed + station.paused,
    };
    stations.sort_by(|a, b| key(b).total_cmp(&key(a)));
    // A Station with capacity can be busy without being full, which the bottleneck rule counts.
    let full = results.with_capacity;
    // Only a Station a conveyor hands MUs to is ever receiving.
    let receiving = results.with_receiving;
    // Only a Station with a load or unload time ever loads or unloads (ADR 0034).
    let handling = results.with_handling;
    // Only Stations that worked on MUs with somewhere to go count them on and off plan.
    let plans = results.with_plans;
    // The inspector's width is fixed, and the table with intervals or a Full column is wider, so
    // it scrolls sideways rather than cutting off its last columns.
    egui::ScrollArea::horizontal().id_salt("stations").show(ui, |ui| {
        egui::Grid::new("stations").num_columns(5 + usize::from(full) + usize::from(receiving) + 2 * usize::from(handling) + 2 * usize::from(plans)).spacing([4.0, 2.0]).striped(true).show(ui, |grid| {
            if grid.selectable_label(*sort == SortBy::Model, "Station").on_hover_text("In model order").clicked() {
                *sort = SortBy::Model;
            }
            let columns = [
                (SortBy::Busy, Some(Figure::WorkingShare)),
                (SortBy::Full, Some(Figure::WorkingFullShare)),
                (SortBy::Blocked, Some(Figure::BlockedShare)),
                (SortBy::Idle, Some(Figure::IdleShare)),
                (SortBy::Failed, None),
            ];
            for (by, figure) in columns.into_iter().filter(|&(by, _)| full || by != SortBy::Full) {
                let label = figure.map_or_else(|| "Interrupted".to_string(), figures::header);
                let hint = figure.map_or_else(|| INTERRUPTED.to_string(), figures::meaning);
                let shade = figure.and_then(shade_of_figure).unwrap_or(Shade::Failed);
                let text = egui::RichText::new(label).color(shade_colour32(shade));
                if grid.selectable_label(*sort == by, text).on_hover_text(format!("{hint} Click to sort")).clicked() {
                    *sort = by;
                }
            }
            if receiving {
                figure_header(grid, Figure::ReceivingShare);
            }
            if handling {
                figure_header(grid, Figure::LoadingShare);
                figure_header(grid, Figure::UnloadingShare);
            }
            if plans {
                figure_header(grid, Figure::MusOnPlan);
                figure_header(grid, Figure::MusOffPlan);
            }
            grid.end_row();
            for station in stations {
                pick(grid, station.id, &station.name, &mut chosen);
                match station.intervals {
                    Some(intervals) => {
                        let shown = [Some(intervals.busy), full.then_some(intervals.busy_full), Some(intervals.blocked), Some(intervals.idle), Some(intervals.interrupted)];
                        for interval in shown.into_iter().flatten() {
                            grid.label(percent_interval(interval));
                        }
                    }
                    None => {
                        grid.label(percent(station.busy));
                        if full {
                            grid.label(percent(station.busy_full));
                        }
                        grid.label(percent(station.blocked));
                        grid.label(percent(station.idle));
                        grid.label(percent(station.failed + station.paused));
                    }
                }
                if receiving {
                    grid.label(percent(station.receiving));
                }
                if handling {
                    grid.label(percent(station.loading));
                    grid.label(percent(station.unloading));
                }
                if plans {
                    grid.label(station.on_plan.to_string());
                    grid.label(station.off_plan.to_string());
                }
                grid.end_row();
            }
        });
    });
    if !results.buffers.is_empty() {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Buffers").strong()).on_hover_text("How full each Buffer was, weighted by time");
        egui::Grid::new("buffers").num_columns(5).spacing([8.0, 2.0]).striped(true).show(ui, |grid| {
            grid.label("Buffer");
            for figure in [Figure::MeanMus, Figure::MedianMus, Figure::MaxMus, Figure::FullShare] {
                figure_header(grid, figure);
            }
            grid.end_row();
            for buffer in &results.buffers {
                pick(grid, buffer.id, &buffer.name, &mut chosen);
                grid.label(buffer.mean.map_or_else(|| "–".to_string(), |mean| format!("{mean:.1}")));
                grid.label(&buffer.median);
                grid.label(buffer.most.to_string());
                grid.label(buffer.full.map_or_else(|| "–".to_string(), percent));
                grid.end_row();
            }
        });
    }
    if !results.conveyors.is_empty() {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Conveyors").strong()).on_hover_text("What each Conveyor did, how full it was and how long MUs took to cross it");
        egui::ScrollArea::horizontal().id_salt("conveyors").show(ui, |ui| {
            egui::Grid::new("conveyors").num_columns(9).spacing([6.0, 2.0]).striped(true).show(ui, |grid| {
                grid.label("Conveyor");
                for figure in [Figure::WorkingShare, Figure::WorkingFullShare, Figure::BlockedShare] {
                    figure_header(grid, figure);
                }
                interrupted_header(grid);
                for figure in [Figure::MeanMus, Figure::MeanLengthTakenShare, Figure::MeanCrossingTime, Figure::MaxCrossingTime] {
                    figure_header(grid, figure);
                }
                grid.end_row();
                for conveyor in &results.conveyors {
                    pick(grid, conveyor.id, &conveyor.name, &mut chosen);
                    match conveyor.intervals {
                        Some(intervals) => {
                            for interval in [intervals.busy, intervals.busy_full, intervals.blocked, intervals.interrupted] {
                                grid.label(percent_interval(interval));
                            }
                        }
                        None => {
                            for share in [conveyor.busy, conveyor.busy_full, conveyor.blocked, conveyor.interrupted] {
                                grid.label(percent(share));
                            }
                        }
                    }
                    grid.label(conveyor.mean_mus.map_or_else(|| "–".to_string(), |mean| format!("{mean:.1}")));
                    grid.label(conveyor.length_taken.map_or_else(|| "–".to_string(), percent));
                    grid.label(conveyor.mean_crossing.map_or_else(|| "–".to_string(), format_time_exact));
                    grid.label(format_time_exact(conveyor.longest_crossing));
                    grid.end_row();
                }
            });
        });
    }
    if !results.crosses.is_empty() {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Cross conveyors").strong()).on_hover_text("What each cross conveyor did, and how many MUs left by each side");
        // A side no MU has left by has no column.
        let sides: Vec<Side> = Side::ALL.into_iter().filter(|side| results.crosses.iter().any(|cross| cross.mus_out[side.index()] > 0)).collect();
        egui::ScrollArea::horizontal().id_salt("crosses").show(ui, |ui| {
            egui::Grid::new("crosses").num_columns(6 + sides.len()).spacing([6.0, 2.0]).striped(true).show(ui, |grid| {
                grid.label("Cross conveyor");
                for figure in [Figure::WorkingShare, Figure::SwitchingShare, Figure::BlockedShare, Figure::IdleShare] {
                    figure_header(grid, figure);
                }
                interrupted_header(grid);
                for side in &sides {
                    figure_header(grid, match side {
                        Side::Front => Figure::MusOutFront,
                        Side::Back => Figure::MusOutBack,
                        Side::Left => Figure::MusOutLeft,
                        Side::Right => Figure::MusOutRight,
                    });
                }
                grid.end_row();
                for cross in &results.crosses {
                    pick(grid, cross.id, &cross.name, &mut chosen);
                    match cross.intervals {
                        Some(intervals) => grid.label(percent_interval(intervals.busy)),
                        None => grid.label(percent(cross.busy)),
                    };
                    grid.label(percent(cross.switching));
                    match cross.intervals {
                        Some(intervals) => {
                            for interval in [intervals.blocked, intervals.idle, intervals.interrupted] {
                                grid.label(percent_interval(interval));
                            }
                        }
                        None => {
                            for share in [cross.blocked, cross.idle, cross.interrupted] {
                                grid.label(percent(share));
                            }
                        }
                    }
                    for &side in &sides {
                        grid.label(cross.mus_out[side.index()].to_string());
                    }
                    grid.end_row();
                }
            });
        });
    }
    chosen
}

/// Who holds the open model, with an agent's goal and what it's doing, the other files someone
/// holds, and the blocked agents, with the user's controls. Returns the control used, if any.
fn agents_tab(ui: &mut egui::Ui, opened: Option<&str>, editors: Option<&Result<Editors, String>>, note: Option<&str>) -> Option<EditAction> {
    ui.heading("Agents");
    let mut asked = None;
    let editors = match editors {
        Some(Ok(editors)) => editors,
        Some(Err(error)) => {
            ui.label(egui::RichText::new(error).weak());
            return None;
        }
        None => {
            ui.label(egui::RichText::new("No models folder is open.").weak());
            return None;
        }
    };
    let nobody = editors.files.iter().all(|file| file.claim.is_none()) && editors.blocked.is_empty();
    if nobody {
        ui.label(egui::RichText::new("Agents working on this folder's models show here, with their goal and what they're doing. An agent changes a model only while it holds a claim on it.").weak());
        ui.add_space(4.0);
    }
    if let Some(note) = note {
        ui.colored_label(c32(pal().note), note);
        ui.add_space(4.0);
    }
    let claim_lines = |ui: &mut egui::Ui, path: &str, claim: &Claim| {
        let paused = if claim.paused { ", paused while you hold it" } else { "" };
        ui.label(format!("{} ({}), since {}{paused}", claim.agent, claim.client, claim.since));
        ui.label(format!("Goal: {}", claim.goal));
        ui.label(format!("Doing: {}", claim.doing));
        if let Some(granted) = claim.granted_words() {
            ui.label(granted).on_hover_text("You granted it: it changes this model's draft of the library, never a published version, and only while it holds this claim. Revoke the claim to end it");
        }
        ui.label(egui::RichText::new(format!("Last active {}", claim.last_active)).weak().small());
        // What it has done so far, newest first, closed until asked for.
        if claim.trail.len() > 1 {
            egui::CollapsingHeader::new(format!("Activities ({})", claim.trail.len())).id_salt(("trail", path)).show(ui, |trail| {
                for (doing, since) in &claim.trail {
                    trail.label(format!("{since}  {doing}"));
                }
            });
        }
    };
    match opened {
        None => {
            ui.label(egui::RichText::new("Open a model to see who may change it.").weak());
        }
        Some(path) => {
            let file = editors.file(path);
            ui.label(egui::RichText::new(path).strong());
            if let Some(since) = &file.user_since {
                ui.label(format!("You hold it, since {since}."));
                let release = ui.button("Release").on_hover_text("Let go of it, giving a paused claim back to its agent");
                focus_if_wanted(ui, &release, "tab");
                if release.clicked() {
                    asked = Some(EditAction::Release);
                }
            }
            match &file.claim {
                None if file.user_since.is_none() => {
                    ui.label("Nobody holds it.");
                    let take = ui.button("Take").on_hover_text("Hold this model until you release it or close the window");
                    focus_if_wanted(ui, &take, "tab");
                    if take.clicked() {
                        asked = Some(EditAction::Take);
                    }
                }
                None => {}
                Some(claim) => {
                    ui.add_space(4.0);
                    claim_lines(ui, path, claim);
                    ui.horizontal(|row| {
                        if !claim.paused && row.button("Take").on_hover_text("Take it now. The agent's claim is paused until you release it").clicked() {
                            asked = Some(EditAction::Take);
                        }
                        let revoke = row.button("Revoke").on_hover_text("End the agent's claim");
                        focus_if_wanted(row, &revoke, "tab");
                        if revoke.clicked() {
                            asked = Some(EditAction::Revoke(path.to_string()));
                        }
                        if row.button("Block").on_hover_text("Block this agent session from changing models in the folder").clicked() {
                            asked = Some(EditAction::Block(claim.agent.clone()));
                        }
                    });
                }
            }
        }
    }
    let others = editors.others(opened.unwrap_or_default());
    if !others.is_empty() {
        ui.add_space(8.0);
        ui.separator();
        ui.label(egui::RichText::new("Other files").strong());
        for file in others {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(&file.path).strong());
            if file.user_since.is_some() {
                ui.label("You hold it.");
            }
            if let Some(claim) = &file.claim {
                claim_lines(ui, &file.path, claim);
                ui.horizontal(|row| {
                    if row.button("Revoke").on_hover_text("End the agent's claim").clicked() {
                        asked = Some(EditAction::Revoke(file.path.clone()));
                    }
                    if row.button("Block").on_hover_text("Block this agent session from changing models in the folder").clicked() {
                        asked = Some(EditAction::Block(claim.agent.clone()));
                    }
                });
            }
        }
    }
    if !editors.blocked.is_empty() {
        ui.add_space(8.0);
        ui.separator();
        ui.label(egui::RichText::new("Blocked").strong());
        for (agent, client) in &editors.blocked {
            ui.horizontal(|row| {
                row.label(format!("{agent} ({client})"));
                if row.small_button("Unblock").on_hover_text("Let this agent session claim models again").clicked() {
                    asked = Some(EditAction::Unblock(agent.clone()));
                }
            });
        }
    }
    asked
}

/// The open model's change history, under the agents: every change newest first, with who made it
/// and when, the undone ones greyed, an agent's changes folded under the activity its claim named
/// unless `open` holds it. Gives the number of the change clicked, to go back or on to the model as
/// it was after it.
fn history_section(ui: &mut egui::Ui, history: Option<&Result<History, String>>, open: &mut Vec<i64>, building: bool) -> Option<i64> {
    let mut clicked = None;
    ui.add_space(8.0);
    ui.separator();
    ui.label(egui::RichText::new("History").strong()).on_hover_text("Every change to this model, by you and by agents, newest first. u undoes the latest and Ctrl+R redoes it");
    let history = match history {
        Some(Ok(history)) => history,
        Some(Err(error)) => {
            ui.label(egui::RichText::new(error).weak());
            return None;
        }
        None => {
            ui.label(egui::RichText::new("Open a model to see its changes.").weak());
            return None;
        }
    };
    if history.entries.is_empty() {
        ui.label(egui::RichText::new("No changes yet. Every change made from now on is listed here, and u takes the latest back.").weak());
        return None;
    }
    let change = |ui: &mut egui::Ui, entry: &Entry, clicked: &mut Option<i64>| {
        let what = if entry.undone { egui::RichText::new(format!("{}  (undone)", entry.what)).weak() } else { egui::RichText::new(&entry.what) };
        let hint = if !building {
            RESET_FIRST
        } else if entry.undone {
            "Click to redo up to this change"
        } else {
            "Click to go back to the model as it was after this change"
        };
        let row = ui.add_enabled(building, egui::Label::new(what).selectable(false).sense(egui::Sense::click())).on_hover_text(hint).on_disabled_hover_text(RESET_FIRST);
        if row.clicked() {
            *clicked = Some(entry.number);
        }
        ui.label(egui::RichText::new(format!("{}, {}", entry.author, crabsim_ui::status::when(&entry.at))).weak().small());
    };
    for row in history.rows() {
        let activity = match row {
            HistoryRow::Change(entry) => {
                change(ui, entry, &mut clicked);
                continue;
            }
            HistoryRow::Activity(activity) => activity,
        };
        let id = activity.id();
        let unfolded = open.contains(&id);
        let title = egui::RichText::new(format!("{} {}", if unfolded { "\u{25be}" } else { "\u{25b8}" }, activity.title()));
        let title = if activity.undone() { title.weak() } else { title.strong() };
        let hint = "What the agent said it was doing when it made these changes. Click to show or hide them";
        if ui.add(egui::Label::new(title).selectable(false).sense(egui::Sense::click())).on_hover_text(hint).clicked() {
            match unfolded {
                true => open.retain(|other| *other != id),
                false => open.push(id),
            }
        }
        ui.label(egui::RichText::new(activity.line()).weak().small());
        if unfolded {
            ui.indent(("activity", id), |inside| {
                for entry in &activity.entries {
                    change(inside, entry, &mut clicked);
                }
            });
        }
    }
    if history.more {
        ui.label(egui::RichText::new("Older changes aren't shown.").weak().small());
    }
    clicked
}

/// Undoes or redoes `steps` steps of the open model's changes, asking first when it would take
/// back someone else's change or one from outside crabsim, when an agent holds the model, and
/// always when `always` says so, as for a click on the history. During a run nothing changes.
fn step_asked(ui: &mut Ui, redo: bool, steps: usize, always: bool) {
    // The last change is the one to take back, also while it is being saved.
    if ui.workspace.saving() {
        after_saving(ui, move |ui| step_asked(ui, redo, steps, always));
        return;
    }
    if !ui.view.allows_building() {
        ui.key_note = Some(format!("{RESET_FIRST}. In a run, go back in time instead"));
        return;
    }
    let history = match ui.workspace.history() {
        Ok(history) => history,
        Err(why) => {
            ui.view.show_error(why);
            return;
        }
    };
    let entries: Vec<Entry> = if redo { history.redo_steps(steps) } else { history.undo_steps(steps) }.into_iter().cloned().collect();
    if entries.is_empty() {
        ui.key_note = Some(if redo { "Nothing to redo" } else { "Nothing to undo" }.to_string());
        return;
    }
    let held = ui.workspace.opened().and_then(|path| ui.editors.as_ref()?.as_ref().ok()?.agent_holding(path)).map(|claim| format!("{} ({})", claim.agent, claim.client));
    if always || held.is_some() || (!redo && entries.iter().any(Entry::asks)) {
        ui.confirm_undo = Some(StepAsk { redo, steps, entries, held });
    } else {
        step_history(ui, redo, steps, false);
    }
}

/// A building refusal in words.
fn refused_text(refusal: &Refusal) -> String {
    match refusal {
        Refusal::NotEditor(why) | Refusal::ChangedOutside(why) | Refusal::Invalid(why) | Refusal::Nothing(why) => why.clone(),
        Refusal::NoModel => "No model is open.".to_string(),
    }
}

/// crabsim's text with what its backticks mark drawn as code, wrapping.
fn prose(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let colour = ui.visuals().text_color();
    prose_in(ui, text, colour)
}

/// As `prose`, in `colour`, such as faint for what is secondary or red for a refusal.
fn prose_in(ui: &mut egui::Ui, text: &str, colour: egui::Color32) -> egui::Response {
    let job = marked(ui, text, colour);
    ui.add(egui::Label::new(job).wrap())
}

/// crabsim's text in `colour`, what its backticks mark drawn as code.
fn marked(ui: &egui::Ui, text: &str, colour: egui::Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    marked_after(ui, &mut job, text, 0.0, colour);
    job
}

/// The same after what `job` holds already, `space` points from it.
fn marked_after(ui: &egui::Ui, job: &mut egui::text::LayoutJob, text: &str, mut space: f32, colour: egui::Color32) {
    let style = ui.style();
    for span in crabsim_ui::markdown::spans(text) {
        let format = egui::TextFormat {
            font_id: if span.code { egui::TextStyle::Monospace.resolve(style) } else { egui::TextStyle::Body.resolve(style) },
            color: colour,
            background: if span.code { ui.visuals().code_bg_color } else { egui::Color32::TRANSPARENT },
            ..Default::default()
        };
        job.append(&span.text, std::mem::take(&mut space), format);
    }
}

/// A line drawn as code, each object it names a link that selects it on the canvas: the name
/// clicked, if one was.
fn line_code(ui: &mut egui::Ui, text: &str, names: &[String]) -> Option<String> {
    let mut clicked = None;
    ui.horizontal_wrapped(|row| {
        row.spacing_mut().item_spacing.x = 0.0;
        for (part, name) in line_parts(text, names) {
            match name {
                Some(name) => {
                    if row.link(egui::RichText::new(part).code()).on_hover_text(format!("Select {name} on the canvas")).clicked() {
                        clicked = Some(name);
                    }
                }
                None => {
                    row.label(egui::RichText::new(part).code());
                }
            }
        }
    });
    clicked
}

/// Undoes or redoes, saying what it did on the line at the foot of the canvas. What it touched is
/// selected once the window has picked up the file.
fn step_history(ui: &mut Ui, redo: bool, steps: usize, take_over: bool) {
    let work = move |workspace: &mut Workspace| if redo { workspace.redo(steps, take_over) } else { workspace.undo(steps, take_over) };
    save_change(ui, if redo { "Redo" } else { "Undo" }, false, work, move |ui, stepped| stepped_history(ui, redo, steps, take_over, stepped));
}

fn stepped_history(ui: &mut Ui, redo: bool, steps: usize, take_over: bool, stepped: Result<Stepped, Refusal>) {
    let done = if redo { "Redone" } else { "Undone" };
    ui.history = None;
    match stepped {
        Ok(stepped) => {
            ui.key_note = Some(crabsim_ui::history::summary(done, &stepped.entries));
            if !stepped.touched.is_empty() {
                ui.select_names = Some(stepped.touched);
                ui.class_selected = None;
            }
        }
        // An agent took the model since the window last looked: who holds it is read again, and
        // the step asked about as a take-over.
        Err(Refusal::NotEditor(why)) if !take_over => {
            ui.editors = Some(ui.workspace.editors());
            let held = ui.workspace.opened().and_then(|path| ui.editors.as_ref()?.as_ref().ok()?.agent_holding(path)).is_some();
            if held { step_asked(ui, redo, steps, false) } else { ui.build_error = Some(format!("{done} nothing: {why}")) }
        }
        Err(Refusal::Nothing(_)) => ui.key_note = Some(if redo { "Nothing to redo" } else { "Nothing to undo" }.to_string()),
        Err(Refusal::ChangedOutside(_)) => ui.build_error = Some("This model file was changed outside crabsim: adopt it first, then undo takes that change back".to_string()),
        Err(refusal) => ui.build_error = Some(format!("{done} nothing: {refusal}")),
    }
}

/// Asks before an undo or redo, naming every change it takes back or brings back. `Some(true)` to
/// go ahead.
fn confirm_step(ctx: &egui::Context, ask: &StepAsk) -> Option<bool> {
    let mut answer = None;
    let (verb, does) = if ask.redo { ("Redo", "It brings back:") } else { ("Undo", "It takes back:") };
    let modal = egui::Modal::new(egui::Id::new("confirm undo")).show(ctx, |modal| {
        modal.set_max_width(460.0);
        modal.heading(match ask.entries.len() {
            0 | 1 => format!("{verb} this change?"),
            several => format!("{verb} these {several} changes?"),
        });
        if !ask.entries.is_empty() {
            modal.label(does);
            for entry in ask.entries.iter().take(12) {
                modal.label(format!("  {}", entry.line()));
            }
            if ask.entries.len() > 12 {
                modal.label(format!("  and {} more", ask.entries.len() - 12));
            }
        }
        if let Some(held) = &ask.held {
            modal.add_space(4.0);
            modal.label(format!("{held} holds this model. This is one change past its claim, which it keeps: it reads the model again before its next change."));
        }
        modal.add_space(8.0);
        if let Some(chosen) = answers(modal, &[verb, "Leave it"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// The fields of one attribute, each fitting its type (ADR 0044). `limits` are the conveyor's
/// width, min_radius and max_incline, which its path is checked against. Returns whether to apply
/// what they hold now, as when a field is left or something is picked.
fn form_fields(ui: &mut egui::Ui, form: &mut Form, limits: (f64, Option<f64>, f64), key: &str) -> bool {
    if form.profiles.is_some() {
        return profile_fields(ui, form, key);
    }
    if let Some(rows) = form.path.as_mut() {
        return path_fields(ui, rows, limits, key);
    }
    if let Some(choice) = form.distribution.as_mut() {
        return distribution_fields(ui, choice, &GivenBy::of(&form.label.ways), key);
    }
    if let Some(hook) = form.hook.as_mut() {
        return hook_fields(ui, hook, key);
    }
    if let Some(exits) = form.exits.as_mut() {
        return exit_fields(ui, exits, &form.choices, key);
    }
    if let Some(rows) = form.entries.as_mut() {
        return entry_fields(ui, rows, key);
    }
    let mut commit = false;
    if form.attribute == "process_time" {
        commit |= time_given_field(ui, form, key);
    }
    match form.parts.as_mut_slice() {
        [] => {}
        [only] if only.label.is_empty() => {
            let width = if only.drawn() == Drawn::Text { 120.0 } else { 180.0 };
            ui.horizontal(|row| commit |= part_field(row, only, width, (key, "field"), Some(key)));
        }
        sides if form.attribute == "turns" => {
            ui.horizontal_wrapped(|row| {
                for side in sides {
                    let mut turns = side.text == "true";
                    if row.checkbox(&mut turns, &side.label).on_hover_text(format!("MUs leaving by its {} turn there", side.label)).changed() {
                        side.text = turns.to_string();
                        commit = true;
                    }
                }
            });
        }
        parts => {
            let typed = form.attribute != "state_notes";
            commit |= named_fields(ui, parts, key, typed, Some(key));
        }
    }
    // A Source's own MU values end with its own work plan, empty for its MU class's.
    if let Some(rows) = form.plan.as_mut() {
        if form.attribute == "mu_values" {
            ui.horizontal(|row| {
                row.label("work_plan");
                row.label(egui::RichText::new("no steps: its MU class's").weak().small());
            });
        } else if rows.rows().is_empty() {
            ui.label(egui::RichText::new("No steps: its MUs go nowhere in particular.").weak());
        }
        commit |= plan_fields(ui, rows, &form.choices, key);
    }
    commit
}

/// Fields under each other, each with its name in the model file and, when `typed`, its type.
/// Those without a name aren't used now and don't show. `focus` is what the window's wish to give
/// a field the keyboard calls the first.
fn named_fields(ui: &mut egui::Ui, parts: &mut [Part], key: &str, typed: bool, focus: Option<&str>) -> bool {
    let mut commit = false;
    // What names, units and types leave, so that a narrow window shows them all.
    let longest = parts.iter().map(|part| part.label.chars().count()).max().unwrap_or(0) as f32 * 7.5;
    let room = ui.available_width() - longest - if typed { 100.0 } else { 40.0 };
    egui::Grid::new(("fields", key)).num_columns(3).spacing([8.0, 2.0]).show(ui, |grid| {
        for (place, part) in parts.iter_mut().enumerate().filter(|(_, part)| !part.label.is_empty()) {
            grid.label(&part.label);
            grid.horizontal(|row| {
                let width = if part.drawn() == Drawn::Text { room.clamp(60.0, 100.0) } else { room.clamp(80.0, 130.0) };
                commit |= part_field(row, part, width, (key, "field", place), focus.filter(|_| place == 0));
            });
            if typed {
                type_tag(grid, &type_name(&part.kind));
            }
            grid.end_row();
        }
    });
    commit
}

/// A field's type as its tag says it. An MU attribute's `type` is one of the types.
fn type_name(kind: &crabsim_model::Type) -> String {
    let name = kind.to_string();
    if name == "type" { "Type".to_string() } else { name }
}

/// A list of entries, such as an Assembly station's parts: each entry's fields, Up, Down and
/// Remove, then Add. Returns whether to apply them now.
fn entry_fields(ui: &mut egui::Ui, entries: &mut EntryRows, key: &str) -> bool {
    let mut commit = false;
    let mut action = None;
    let count = entries.rows.len();
    let of = entries.of;
    if count == 0 {
        ui.label(egui::RichText::new(of.none()).weak());
    }
    // The keyboard goes to the first, or to a new one still without a name.
    let first = if of == Of::OwnAttributes { entries.rows.iter().position(|row| row[0].is_empty()).unwrap_or(0) } else { 0 };
    for place in 0..count {
        ui.horizontal(|row| {
            row.label(egui::RichText::new(format!("{} {}", of.entry(), place + 1)).weak());
            // A place is its time alone, on the same line.
            if of == Of::Places {
                commit |= part_field(row, &mut entries.rows[place][0], 80.0, (key, "place", place), (place == 0).then_some(key));
            }
            action = action.take().or(row_buttons(row, place, count, of.entry()));
        });
        if of != Of::Places {
            let mut left = false;
            ui.indent((key, "entry", place), |fields| {
                left = named_fields(fields, &mut entries.rows[place], &format!("{key} {place}"), true, (place == first).then_some(key));
            });
            if left {
                entries.follow(place);
                commit = true;
            }
            if let Some(words) = entries.table(place) {
                ui.indent((key, "table", place), |table| {
                    if table.link(words).on_hover_text("Open it in a window, where its columns and rows are changed").clicked() {
                        entries.opens = Some(entries.rows[place][0].text.trim().to_string());
                    }
                });
            }
        }
    }
    match action {
        Some(RowAction::Down(place)) => entries.swap_with_next(place),
        Some(RowAction::Remove(place)) => entries.remove(place),
        _ => {}
    }
    commit |= action.is_some();
    let add = ui.small_button(format!("Add {}", of.entry()));
    if count == 0 {
        focus_if_wanted(ui, &add, key);
    }
    if add.clicked() {
        entries.add();
        // One added waits for its values, also when the click left a field.
        commit = false;
    }
    commit
}

/// The room `row_buttons` takes.
const ROW_BUTTONS: f32 = 120.0;

/// Up, Down and Remove for the row at `index` of `count`, close together so a row fits the docked
/// inspector's width.
fn row_buttons(ui: &mut egui::Ui, index: usize, count: usize, what: &str) -> Option<RowAction> {
    let mut action = None;
    ui.horizontal(|buttons| {
        buttons.spacing_mut().item_spacing.x = 2.0;
        if buttons.add_enabled(index > 0, egui::Button::new("Up").small()).on_hover_text(format!("Move this {what} one earlier")).clicked() {
            action = Some(RowAction::Down(index - 1));
        }
        if buttons.add_enabled(index + 1 < count, egui::Button::new("Down").small()).on_hover_text(format!("Move this {what} one later")).clicked() {
            action = Some(RowAction::Down(index));
        }
        if buttons.add(egui::Button::new("\u{d7}").small()).on_hover_text(format!("Remove this {what}")).clicked() {
            action = Some(RowAction::Remove(index));
        }
    });
    action
}

/// The most steps a work plan shows without scrolling on its own, how high it then is, and how
/// wide a step's time is.
const STEPS_SHOWN: usize = 30;
const PLAN_HEIGHT: f32 = 420.0;
const STEP_TIME: f32 = 52.0;

/// A work plan as a row per step: its place, picked from the model's `places`, its process time,
/// empty for the Station's own, Up, Down and Remove, then Add step. A plan may have thousands of
/// steps: only those in view are drawn. Returns whether to apply it now, as when a place is
/// picked, a time left or a row moved.
fn plan_fields(ui: &mut egui::Ui, plan: &mut crabsim_ui::attributes::PlanRows, places: &Entries, key: &str) -> bool {
    let mut commit = false;
    let mut action = None;
    let count = plan.rows().len();
    // As wide as the last number, so the places stand in a column.
    let digits = 7.0 * count.to_string().len() as f32;
    let mut draw = |ui: &mut egui::Ui, index: usize| {
        let mut row = plan.rows()[index].clone();
        // The name first, which a narrow window cuts off in the field.
        let named = if row.at.is_empty() { String::new() } else { format!("{}. ", row.at) };
        let hover = format!("{named}Where the MU goes: an object, or a class standing for any of its objects. Type to narrow the list");
        ui.horizontal(|line| {
            line.add_sized([digits, 18.0], egui::Label::new(egui::RichText::new(format!("{}", index + 1)).weak()));
            let field = PickField {
                value: &row.at,
                shown: &row.at,
                hint: "place",
                hover: &hover,
                width: (line.available_width() - STEP_TIME - 2.0 * line.spacing().item_spacing.x - ROW_BUTTONS).clamp(60.0, 180.0),
                height: 0.0,
                focus: (index == 0).then_some(key),
            };
            let picked = pick_field(line, (key, "place", index), &field, || places.clone());
            commit |= picked.is_some();
            if let Some(place) = picked {
                row.at = place;
            }
            let time = line
                .add(egui::TextEdit::singleline(&mut row.time).hint_text("own").desired_width(STEP_TIME).min_size(egui::vec2(STEP_TIME, 0.0)))
                .on_hover_text("How long a Station this step names works on the MU, such as 0:40. Empty is the Station's own process_time");
            commit |= left(&time);
            action = action.take().or(row_buttons(line, index, count, "step"));
        });
        plan.set(index, row);
    };
    if count <= STEPS_SHOWN {
        (0..count).for_each(|index| draw(ui, index));
    } else {
        // Each step is a line as high as `horizontal` makes it, or scrolling jumps.
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt((key, "steps")).max_height(PLAN_HEIGHT).auto_shrink([false, true]).show_rows(ui, height, count, |rows, range| {
            range.for_each(|index| draw(rows, index));
        });
    }
    match action {
        Some(RowAction::Down(index)) => plan.swap_with_next(index),
        Some(RowAction::Remove(index)) => plan.remove(index),
        _ => {}
    }
    commit |= action.is_some();
    let add = ui.small_button("Add step").on_hover_text("Another step after the last: pick its place");
    if count == 0 {
        focus_if_wanted(ui, &add, key);
    }
    if add.clicked() {
        plan.add("");
        commit = false;
    }
    commit
}

/// When/then lines as rows (ADR 0030, ADR 0044): an MU class and the object it goes to or the
/// time it takes, each picked or typed, any other line as text, or the whole as text. Returns
/// whether to apply them now.
fn rule_fields(ui: &mut egui::Ui, rules: &mut RuleRows, classes: &Entries, objects: &Entries, key: &str) -> bool {
    let mut commit = false;
    let mut action = None;
    if let Some(text) = rules.text.as_mut() {
        ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
        if ui.small_button("Edit as rows").on_hover_text("Back to an MU class and what it gets in each row").clicked() {
            rules.as_rows();
        }
        return false;
    }
    let (count, gives) = (rules.rows.len(), rules.gives);
    for (place, rule) in rules.rows.iter_mut().enumerate() {
        ui.horizontal_wrapped(|row| {
            match rule {
                RuleRow::Class { class, then } => {
                    let shown = shown_as(classes, class);
                    let field = PickField { value: class, shown, hint: "MU class", hover: "MUs of this class and of those derived from it. Type to narrow the list", width: 110.0, height: 0.0, focus: None };
                    if let Some(picked) = pick_field(row, (key, "class", place), &field, || classes.clone()) {
                        *class = picked;
                        commit = true;
                    }
                    match gives {
                        Gives::Object => {
                            row.label("to");
                            let shown = if then.as_str() == DEFAULT { AS_BELOW } else { then.as_str() };
                            let field = PickField { value: then, shown, hint: "object", hover: "An object this one passes MUs to, or what is chosen below. Type to narrow the list", width: 130.0, height: 0.0, focus: None };
                            let picked = pick_field(row, (key, "then", place), &field, || {
                                Arc::new(objects.iter().cloned().chain([Offered::shown(DEFAULT, AS_BELOW, "what is chosen below")]).collect())
                            });
                            if let Some(picked) = picked {
                                *then = picked;
                                commit = true;
                            }
                        }
                        Gives::Time => {
                            row.label("takes");
                            let field = row.add(egui::TextEdit::singleline(then).hint_text("such as 45s").desired_width(70.0));
                            commit |= left(&field.on_hover_text("How long it is worked on, or `default` for the Station's own time"));
                        }
                    }
                }
                RuleRow::Text(line) => {
                    // The whole line in a narrow window, its buttons under it, so more of it shows.
                    let beside = row.available_width() - ROW_BUTTONS - row.spacing().item_spacing.x;
                    let width = if beside < 240.0 { row.available_width() - 2.0 } else { beside };
                    let field = row.add(egui::TextEdit::singleline(line).font(egui::TextStyle::Monospace).desired_width(width));
                    commit |= left(&field);
                    if !field.has_focus() {
                        field.on_hover_text(line.as_str());
                    }
                }
            }
            // A row that ran past the window's edge would widen it with every frame.
            if row.available_size_before_wrap().x < ROW_BUTTONS {
                row.end_row();
            }
            action = action.take().or(row_buttons(row, place, count, "rule"));
        });
    }
    match action {
        Some(RowAction::Down(place)) => rules.swap_with_next(place),
        Some(RowAction::Remove(place)) => rules.remove(place),
        _ => {}
    }
    commit |= action.is_some();
    ui.horizontal_wrapped(|row| {
        let hint = match gives {
            Gives::Object => "Another MU class and the object it goes to",
            Gives::Time => "Another MU class and how long it takes",
        };
        if row.small_button("Add an MU class").on_hover_text(hint).clicked() {
            rules.add_class();
            commit = false;
        }
        if row.small_button("Add a line").on_hover_text("Any other when/then line, such as `when mu.colour = red and time > 14:00 then ...`").clicked() {
            rules.add_text();
            commit = false;
        }
        if count > 0 && row.small_button("Edit as text").on_hover_text("Every rule as a line of text, read from the top").clicked() {
            rules.as_text();
            commit = false;
        }
    });
    commit && !rules.unfinished()
}

/// What a rule's list calls going where the strategy below it says.
const AS_BELOW: &str = "as below";

/// A cross conveyor's exits: for each side, the names it lists, each with Remove, and a list to
/// add one of the model's `places`. An MU whose next destination a side lists turns
/// there. Returns whether to apply them now, as when a name is added or removed.
fn exit_fields(ui: &mut egui::Ui, exits: &mut crabsim_ui::attributes::ExitLists, places: &Entries, salt: &str) -> bool {
    let mut commit = false;
    let about = ui.label(egui::RichText::new("MUs going to a destination a side lists leave by it, turning at the centre; others go straight across.").weak().small());
    // Opened at this field, it is scrolled to.
    focus_if_wanted(ui, &about, salt);
    for place in 0..exits.sides.len() {
        let side = exits.sides[place].0;
        let header = format!("{}: {}", side_label(side), exits.listed(side));
        egui::CollapsingHeader::new(header).id_salt((salt, "exit", place)).show(ui, |inside| {
            let mut removed = None;
            for (index, name) in exits.sides[place].1.iter().enumerate() {
                inside.horizontal(|row| {
                    row.label(name);
                    if row.small_button("Remove").on_hover_text("This side no longer takes MUs going here").clicked() {
                        removed = Some(index);
                    }
                });
            }
            if let Some(index) = removed {
                exits.remove(place, index);
                commit = true;
            }
            let hover = "A destination this side takes: an object, or a class standing for any of its objects. Type to narrow the list";
            let field = PickField { value: "", shown: "", hint: "add a destination", hover, width: 160.0, height: 0.0, focus: None };
            if let Some(destination) = pick_field(inside, (salt, "add exit", place), &field, || places.clone()) {
                commit |= exits.add(place, destination);
            }
        });
    }
    commit
}

/// The failure profiles' fields: each one's name, how its repair time is spread and its values,
/// with Remove, and Add a profile after them. Returns whether to apply them now, as when a field
/// is left or a profile removed.
fn profile_fields(ui: &mut egui::Ui, form: &mut Form, salt: &str) -> bool {
    /// How wide a menu of how a time is spread is.
    const SPREAD: f32 = 116.0;
    let mut commit = false;
    let mut remove = None;
    let profiles = form.profiles.as_mut().expect("a failures form has profiles");
    if profiles.is_empty() {
        ui.label(egui::RichText::new("None: it never fails.").weak());
    }
    for (place, profile) in profiles.iter_mut().enumerate() {
        ui.push_id((salt, place), |ui| {
            ui.horizontal(|row| {
                let field = row.add(egui::TextEdit::singleline(&mut profile.name).hint_text("name").desired_width(140.0)).on_hover_text("The failure profile's name, its own among this object's");
                if place == 0 {
                    focus_if_wanted(row, &field, salt);
                }
                commit |= left(&field);
                if row.small_button("Remove").on_hover_text("Take this failure profile out. The others keep their random numbers").clicked() {
                    remove = Some(place);
                }
            });
            let key = format!("{salt} {place}");
            let kind = profile.form.repair.unwrap_or(RepairKind::Constant);
            let between = profile.form.between.unwrap_or(BetweenKind::Exponential);
            let (mut repair, mut spread) = (kind, between);
            let [availability, first, second, third, fourth] = profile.form.parts.as_mut_slice() else { return };
            let field = |grid: &mut egui::Ui, part: &mut Part, place: usize, indented: bool| {
                if part.label.is_empty() {
                    return false;
                }
                grid.label(if indented { format!("    {}", part.label) } else { part.label.clone() });
                let left = grid.horizontal(|row| part_field(row, part, 100.0, (&key, "part", place), None)).inner;
                type_tag(grid, &type_name(&part.kind));
                grid.end_row();
                left
            };
            let grid = |name: &str| egui::Grid::new((name.to_string(), &key)).num_columns(3).spacing([8.0, 2.0]);
            grid("profile").show(ui, |grid| {
                let time_basis = &mut profile.time_basis;
                grid.label(&time_basis.label).on_hover_text("What counts down to its next failure. Only a Station or Source has time busy");
                commit |= part_field(grid, time_basis, SPREAD, (&key, "basis"), None);
                type_tag(grid, &type_name(&time_basis.kind));
                grid.end_row();
                commit |= field(grid, availability, 0, false);
                grid.label("repair_time").on_hover_text("How long a repair takes, and how that is spread");
                egui::ComboBox::from_id_salt(("repair", &key)).width(SPREAD).selected_text(kind.name()).show_ui(grid, |menu| {
                    for choice in RepairKind::ALL {
                        menu.selectable_value(&mut repair, choice, choice.name());
                    }
                });
                grid.end_row();
                commit |= field(grid, first, 1, true);
                commit |= field(grid, second, 2, true);
            });
            // On a line of its own, whose long name would push every field aside.
            ui.horizontal(|row| {
                row.label("time_between_failures")
                    .on_hover_text("How the time to the next failure is spread: exponential, constant or Erlang with the availability's mean, or given whole");
                egui::ComboBox::from_id_salt(("between", &key)).width(SPREAD).truncate().selected_text(between.label()).show_ui(row, |menu| {
                    for choice in BetweenKind::ALL {
                        menu.selectable_value(&mut spread, choice, choice.label());
                    }
                });
            });
            if !third.label.is_empty() {
                grid("between").show(ui, |grid| {
                    commit |= field(grid, third, 3, true);
                    commit |= field(grid, fourth, 4, true);
                });
            }
            // Another spread waits for its values.
            if repair != kind {
                profile.form.set_repair(repair);
            }
            if spread != between {
                profile.form.set_between(spread);
            }
        });
        ui.add_space(4.0);
    }
    if let Some(place) = remove {
        form.remove_profile(place);
        commit = true;
    }
    if ui.small_button("Add a profile").on_hover_text("Another independent cause of failures, with its own availability, repair time and random numbers").clicked() {
        form.add_profile();
        // One added waits for its values and Apply, also when the click left a field.
        commit = false;
    }
    commit
}

/// An object window's breakpoints on its observer's rows: the attributes whose rows halt the run
/// when called, and the one toggled this frame, with whether it is on now.
struct RowBreaks {
    on: Vec<String>,
    toggled: Option<(String, bool)>,
}

/// The class of the object whose window it is, on which its attributes of one's own are declared
/// (ADR 0044), and whether adding one there was asked for.
struct AddsOwn<'a> {
    class: &'a str,
    asked: &'a mut bool,
}

/// When values change, said while a run keeps them from changing.
const CHANGE_WHEN: &str = "Attributes change before Init or after Reset.";

/// Beside a Source's `orders`: the list it works off, to open, and, with `adds`, a new one.
fn orders_buttons(ui: &mut egui::Ui, view: &AttributeView, adds: bool) -> Option<AttributeChange> {
    let mut asked = None;
    ui.horizontal_wrapped(|row| {
        if let Some(list) = view.value.as_ref().and_then(serde_json::Value::as_str)
            && row.link(format!("Open {list}")).on_hover_text("Its window, with the orders in it").clicked()
        {
            asked = Some(AttributeChange::OpenOrders(list.to_string()));
        }
        if adds && row.small_button("+ New order list").on_hover_text("Places an order list beside this Source, which then works it off. Its first order is what the Source makes now").clicked() {
            asked = Some(AttributeChange::AddOrders);
        }
    });
    asked
}

/// Ctrl+Down folds the group open and opens the next, Ctrl+Up the one before, while the keyboard
/// is in this window.
fn step_through_groups(ui: &egui::Ui, groups: &[(Group, Vec<&AttributeView>)], folds: &mut Folds) {
    let here = ui.layer_id();
    let keyboard_here = ui.ctx().memory(|memory| memory.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|focused| focused.layer_id == here);
    if !keyboard_here {
        return;
    }
    let (down, up) = ui.input_mut(|input| (input.consume_key(egui::Modifiers::COMMAND, egui::Key::ArrowDown), input.consume_key(egui::Modifiers::COMMAND, egui::Key::ArrowUp)));
    if down || up {
        let present: Vec<Group> = groups.iter().map(|(group, _)| *group).collect();
        folds.step(&present, up);
    }
}

/// Every attribute of the selected instance, its value and where it comes from, in groups by what
/// they are about (`crabsim_ui::groups`), each folded until opened, its header saying what is set
/// in it. Before Init or after Reset each can be changed, saved to the model file, and each set on
/// the instance can be restored on its own. While they are `locked`, as during a run, one line
/// says why. `grouping` is the built-in class, which names the groups, and which
/// are open. Returns the change asked for, and whether it takes over from an agent.
#[allow(clippy::too_many_arguments)]
fn attributes_section(
    ui: &mut egui::Ui,
    attributes: &Result<Vec<AttributeView>, String>,
    forms: &mut HashMap<String, Form>,
    grouping: (&str, &mut Folds),
    locked: Option<&str>,
    problems: &[&Issue],
    gone_wrong: (Option<&mut Refused>, &mut Unapplied),
    salt: &str,
    mut breaks: Option<&mut RowBreaks>,
    mut adds_own: Option<AddsOwn>,
    adds_orders: bool,
) -> Option<(AttributeChange, bool)> {
    let editable = locked.is_none();
    let of_attribute = |attribute: &str| problems.iter().copied().filter(|problem| problem.attribute().as_deref() == Some(attribute)).collect::<Vec<_>>();
    let attributes = match attributes {
        Ok(attributes) => attributes,
        Err(error) => {
            ui.label(egui::RichText::new(error).weak());
            return None;
        }
    };
    let (built_in, folds) = grouping;
    let (mut refused, unapplied) = gone_wrong;
    let groups = crabsim_ui::groups::grouped(attributes, built_in);
    step_through_groups(ui, &groups, folds);
    // Going to a field, by Enter or `e`, opens its group.
    let wanted: Option<String> = ui.data(|data| data.get_temp::<(String, f64)>(egui::Id::new("focus wanted"))).map(|(key, _)| key);
    if let Some(wanted) = wanted
        && let Some(field) = wanted.strip_prefix(salt)
        && let Some(view) = attributes.iter().find(|view| view.attribute == field)
    {
        let group = crabsim_ui::groups::group_of(&view.attribute, built_in);
        if !folds.is_open(group) {
            folds.open(group);
        }
    }
    // Locked, as during a run, they show read-only, with a note on why.
    if let Some(why) = locked {
        ui.label(egui::RichText::new(why).weak());
    }
    let mut asked = None;
    // What the file gives it that its class doesn't have, which no group shows.
    let mut strays: Vec<String> = problems.iter().filter_map(|problem| problem.attribute()).filter(|name| !attributes.iter().any(|view| view.attribute == *name)).collect();
    strays.dedup();
    for stray in strays {
        problem_lines(ui, &of_attribute(&stray));
        if editable && ui.small_button(format!("Take {stray} off")).on_hover_text("Removes it from the model file").clicked() {
            asked = Some((AttributeChange::Restore(stray), false));
        }
    }
    // A conveyor's width and limits, which its path's rows are checked against.
    let number_of = |name: &str| attributes.iter().find(|view| view.attribute == name).and_then(|view| view.value.as_ref()).and_then(serde_json::Value::as_f64);
    let limits = (number_of("width").unwrap_or(0.6), number_of("min_radius"), number_of("max_incline").unwrap_or(30.0));
    for (group, views) in &groups {
        let open = folds.is_open(*group);
        let wrong = views.iter().map(|view| of_attribute(&view.attribute).len()).sum();
        let header = group_header(ui, *group, built_in, views, open, wrong, salt);
        if folds.take_focus(*group) {
            header.request_focus();
            header.scroll_to_me(Some(egui::Align::Center));
        }
        if header.clicked() {
            folds.toggle(*group);
        }
        if !open {
            continue;
        }
        ui.indent((salt, *group), |ui| {
            if *group == Group::Own && views.is_empty() {
                ui.label(egui::RichText::new("None yet.").weak());
            }
            if !editable {
                for view in views {
                    // An observer's rows, each with where it comes from and, in an object
                    // window, a breakpoint.
                    if let Some(table) = forms.get(&view.attribute).and_then(|form| form.observer.as_ref())
                        && !table.rows.is_empty()
                    {
                        ui.label(egui::RichText::new(&view.attribute).strong());
                        observer_rows_shown(ui, table, breaks.as_deref_mut());
                        continue;
                    }
                    problem_lines(ui, &of_attribute(&view.attribute));
                    if let Some(form) = forms.get(&view.attribute)
                        && let Some(list) = form.table()
                    {
                        ui.horizontal_wrapped(|row| {
                            name_and_type(row, &view.attribute, &form.label);
                            if table_window::attribute_link(row, view.value.as_ref(), list) {
                                asked = Some((AttributeChange::OpenTable(view.attribute.clone()), false));
                            }
                        });
                        continue;
                    }
                    let Some(value) = &view.value else { continue };
                    if view.attribute == "orders" {
                        ui.horizontal_wrapped(|row| {
                            row.label(egui::RichText::new(&view.attribute).strong());
                            if let Some(change) = orders_buttons(row, view, false) {
                                asked = Some((change, false));
                            }
                        });
                        continue;
                    }
                    ui.horizontal_wrapped(|row| {
                        match forms.get(&view.attribute) {
                            Some(form) => name_and_type(row, &view.attribute, &form.label),
                            None => drop(row.label(egui::RichText::new(&view.attribute).strong())),
                        }
                        row.label(crabsim_ui::groups::value_words(&view.attribute, value));
                    });
                }
                return;
            }
            for view in views {
                ui.add_space(4.0);
                let wrong = of_attribute(&view.attribute);
                let from = match &view.from {
                    // What it is set to can't be read, so the value shown is the one it would have.
                    ValueFrom::Class(_) | ValueFrom::BuiltIn | ValueFrom::NotSet if !wrong.is_empty() => "set here, but can't be read".to_string(),
                    ValueFrom::Instance => "set here".to_string(),
                    _ if let Some(decided) = forms.get(&view.attribute).and_then(|form| form.decided) => decided.to_string(),
                    ValueFrom::Class(class) => format!("from class {}", own_name(class)),
                    ValueFrom::BuiltIn => "built in".to_string(),
                    ValueFrom::NotSet => "not set".to_string(),
                };
                ui.horizontal(|row| {
                    match forms.get(&view.attribute) {
                        Some(form) => name_and_type(row, &view.attribute, &form.label),
                        None => drop(row.label(egui::RichText::new(&view.attribute).strong())),
                    }
                    let from = row.label(egui::RichText::new(&from).weak().small());
                    if let ValueFrom::Class(class) = &view.from
                        && own_name(class) != class
                    {
                        from.on_hover_text(class);
                    }
                    if view.from == ValueFrom::Instance || !wrong.is_empty() {
                        let hover = if view.attribute == "on_change" { "Take every row of its own away, so only its classes' rows apply" } else { "Take this attribute alone back to its class's value" };
                        let restore = row.small_button("Restore").on_hover_text(hover);
                        if restore.clicked() {
                            asked = Some((AttributeChange::Restore(view.attribute.clone()), false));
                        }
                    }
                });
                let Some(form) = forms.get_mut(&view.attribute) else { continue };
                if let Some(list) = form.table() {
                    if table_window::attribute_link(ui, view.value.as_ref(), list) {
                        asked = Some((AttributeChange::OpenTable(view.attribute.clone()), false));
                    }
                    problem_lines(ui, &wrong);
                    continue;
                }
                if let Some(says) = form.says {
                    ui.label(egui::RichText::new(says).weak().small());
                }
                if form.shut {
                    problem_lines(ui, &wrong);
                    continue;
                }
                let key = format!("{salt}{}", view.attribute);
                let mut commit = false;
                if let Some(table) = form.observer.as_mut() {
                    if let Some(change) = observer_fields(ui, table, breaks.as_deref_mut(), &key) {
                        asked = Some((change, false));
                    }
                } else {
                    commit = ui.scope(|fields| form_fields(fields, form, limits, &key)).inner;
                }
                if let Some(table) = form.entries.as_mut().and_then(|entries| entries.opens.take()) {
                    asked = Some((AttributeChange::OpenTable(table), false));
                }
                if view.attribute == "orders"
                    && let Some(change) = orders_buttons(ui, view, adds_orders)
                {
                    asked = Some((change, false));
                }
                form.look(view.value.as_ref());
                let applying = ui.cursor().top();
                if form.matches(view.value.as_ref()) {
                    if folds.shows_apply(&view.attribute) {
                        nothing_to_apply(ui, "Apply");
                    }
                } else {
                    folds.show_apply(&view.attribute);
                    unapplied.typed_again(&view.attribute);
                    match form.is_none() {
                        // Failures at 100 %: none, so whatever was set here comes off.
                        Ok(true) if view.from == ValueFrom::Instance || view.attribute != "failures" => {
                            let hover = match (&view.from, view.attribute.as_str()) {
                                (ValueFrom::Instance, "failures") => "Takes its own failures off, so it never fails",
                                (ValueFrom::Instance, _) => "Takes its own values off, so it has its class's",
                                _ => "Takes its values off, so it has its parent's",
                            };
                            let apply = ui.small_button("Apply").on_hover_text(hover);
                            if commit || apply.clicked() {
                                asked = Some((AttributeChange::Restore(view.attribute.clone()), false));
                            }
                        }
                        Ok(true) => {
                            ui.colored_label(
                                c32(pal().problem),
                                "Its class gives it failures, and a model file can't take them off one instance. Change the class, or give this one its own class.",
                            );
                        }
                        // A path breaking its conveyor's limits says so on its rows, and isn't saved.
                        Ok(false) if form.path.as_ref().is_some_and(|rows| rows.problems(limits.0, limits.1, limits.2).iter().any(|found| !found.is_empty())) => {
                            ui.label(egui::RichText::new("Change the segments marked first.").weak());
                        }
                        Ok(false) => {
                            let apply = ui.small_button("Apply").on_hover_text("Saves it to the model file, cutting its inheritance");
                            if (commit || apply.clicked())
                                && let Ok(value) = form.value()
                            {
                                asked = Some((AttributeChange::Set(view.attribute.clone(), value), false));
                            }
                        }
                        Err(missing) if form.unfinished() => {
                            ui.label(egui::RichText::new(crabsim_ui::status::capitalised(&missing)).weak());
                        }
                        Err(problem) => {
                            ui.colored_label(c32(pal().problem), problem);
                        }
                    }
                }
                if let Some(typed) = unapplied.replaced(&view.attribute) {
                    replaced_note(ui, typed);
                }
                problem_lines(ui, &wrong);
                // A row of an observer is refused as `on_change.<attribute>`.
                let refused_here = |attribute: &str| attribute == view.attribute || attribute.strip_prefix("on_change.").is_some() && view.attribute == "on_change";
                if let Some(refused) = refused.as_deref_mut().filter(|refused| refused_here(&refused.attribute)) {
                    ui.colored_label(c32(pal().problem), refused.why.to_string());
                    match (&refused.why, &refused.again) {
                        (Refusal::NotEditor(_), Some(change)) => {
                            if ui.small_button("Change anyway").on_hover_text("Make this one change while the agent keeps its right").clicked() {
                                asked = Some((change.clone(), true));
                            }
                        }
                        (Refusal::ChangedOutside(_), _) => {
                            ui.label(egui::RichText::new("Adopt the file in the Models panel first.").weak());
                        }
                        _ => {}
                    }
                    if !std::mem::replace(&mut refused.shown, true) {
                        let shown = egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), applying..=ui.min_rect().bottom());
                        ui.scroll_to_rect(shown, None);
                    }
                }
            }
            if *group == Group::Own
                && let Some(adds) = adds_own.as_mut()
            {
                ui.add_space(4.0);
                let every = format!("+ Add one to every {}", own_name(adds.class));
                let hover = format!("Opens the window of the class {}. A class declares an attribute of your own, with its type, and every object of the class then has it, each with a value of its own", adds.class);
                *adds.asked |= ui.link(every).on_hover_text(hover).clicked();
            }
        });
    }
    asked
}

/// An attribute's Apply with nothing to apply, greyed out where it was so nothing near it moves
/// (`Folds::shows_apply`).
fn nothing_to_apply(ui: &mut egui::Ui, words: &str) {
    ui.add_enabled(false, egui::Button::new(words).small()).on_disabled_hover_text("Nothing to apply: the model file has it");
}

/// Says that a change in the model file replaced what was `typed` for an attribute and not applied.
fn replaced_note(ui: &mut egui::Ui, typed: &str) {
    let words = if typed.is_empty() { "The model file changed, which replaced what you typed here.".to_string() } else { format!("The model file changed, which replaced what you typed here: {typed}") };
    ui.colored_label(c32(pal().note), words);
}

/// Whether `field` was left since the frame before. egui's own `lost_focus` says so for two
/// frames, so what the click that left it began, such as a profile added, would be applied too.
fn left(field: &egui::Response) -> bool {
    let id = field.id.with("left");
    let left = field.lost_focus();
    let already = field.ctx.data_mut(|data| std::mem::replace(data.get_temp_mut_or_default::<bool>(id), left));
    left && !already
}

/// A group's header in an attributes section: its title, and while folded what is set in it,
/// marked when the instance sets a value of its own there and with how many problems its values have. A click opens or folds it.
fn group_header(ui: &mut egui::Ui, group: Group, built_in: &str, views: &[&AttributeView], open: bool, problems: usize, salt: &str) -> egui::Response {
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let strong = ui.visuals().strong_text_color();
    let weak = ui.visuals().weak_text_color();
    let arrow = if open { "\u{25be} " } else { "\u{25b8} " };
    job.append(arrow, 0.0, egui::TextFormat::simple(body.clone(), weak));
    job.append(group.title(built_in), 0.0, egui::TextFormat::simple(body.clone(), strong));
    // Marked before the summary, which may be cut, when a value in it is set on the object itself.
    let set_here = crabsim_ui::groups::set_here(views);
    if set_here {
        job.append("\u{2022}", 6.0, egui::TextFormat::simple(body.clone(), c32(pal().accent)));
    }
    if problems > 0 {
        job.append(&format!("\u{26a0} {problems}"), 8.0, egui::TextFormat::simple(body.clone(), c32(pal().problem)));
    }
    if !open {
        let small = egui::TextStyle::Small.resolve(ui.style());
        job.append(&crabsim_ui::groups::summary(views), 8.0, egui::TextFormat::simple(small, weak));
    }
    let header = ui.push_id((salt, group), |ui| ui.add(egui::Button::new(job).frame(false).truncate()));
    let hover = if set_here { format!("{}. The dot: a value here is set on this object itself", group.about()) } else { group.about().to_string() };
    header.inner.on_hover_text(hover)
}

/// What a row of the path editor asks for besides its typed values.
enum RowAction {
    Kind(usize, crabsim_ui::attributes::SegmentKind),
    /// Swap the row with the one after it.
    Down(usize),
    Remove(usize),
}

/// A conveyor's path as a row of fields per segment: its kind, its values and its rise, with Up,
/// Down and Remove, what is wrong with it beneath, Add segment, a field for the whole path in its
/// short form, and the path's figures. `limits` are the conveyor's width, min_radius and
/// max_incline. Returns whether to apply it now, as when a field is left or a row changed.
fn path_fields(ui: &mut egui::Ui, rows: &mut crabsim_ui::attributes::PathRows, limits: (f64, Option<f64>, f64), salt: &str) -> bool {
    use crabsim_ui::attributes::SegmentKind;
    let mut commit = false;
    let mut action = None;
    let problems = rows.problems(limits.0, limits.1, limits.2);
    let count = rows.rows.len();
    let problem_colour = c32(pal().problem);
    // In a grid, so each column lines up whatever kind each row is.
    egui::Grid::new((salt, "segments")).num_columns(8).spacing([4.0, 2.0]).show(ui, |grid| {
        for (index, row) in rows.rows.iter_mut().enumerate() {
            grid.push_id((salt, "segment", index), |line| {
                line.label(egui::RichText::new(format!("{}", index + 1)).weak());
            });
            egui::ComboBox::from_id_salt((salt, "kind", index))
                .selected_text(row.kind.label())
                .width(84.0)
                .show_ui(grid, |menu| {
                    for kind in SegmentKind::ALL {
                        if menu.selectable_label(row.kind == kind, kind.label()).on_hover_text(kind.hint()).clicked() {
                            action = Some(RowAction::Kind(index, kind));
                        }
                    }
                })
                .response
                .on_hover_text(row.kind.hint());
            let [first, second] = row.kind.fields();
            let field = |grid: &mut egui::Ui, text: &mut String, hint: &str, width: f32| grid.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width)).on_hover_text(hint).lost_focus();
            commit |= field(grid, &mut row.first, first, 46.0);
            if second.is_empty() {
                // A straight has one value.
                grid.label("");
            } else {
                commit |= field(grid, &mut row.second, second, 52.0);
            }
            commit |= grid
                .add(egui::TextEdit::singleline(&mut row.rise).hint_text("rise").desired_width(44.0))
                .on_hover_text("How far it climbs over its length, in metres, negative falling. Empty is flat")
                .lost_focus();
            if grid.add_enabled(index > 0, egui::Button::new("Up").small()).on_hover_text("Move this segment one earlier along the path").clicked() {
                action = Some(RowAction::Down(index - 1));
            }
            if grid.add_enabled(index + 1 < count, egui::Button::new("Down").small()).on_hover_text("Move this segment one later along the path").clicked() {
                action = Some(RowAction::Down(index));
            }
            if grid.add_enabled(count > 1, egui::Button::new("Remove").small()).on_hover_text("Take this segment out of the path").clicked() {
                action = Some(RowAction::Remove(index));
            }
            grid.end_row();
        }
    });
    // What is wrong with each segment, under them all, each naming its segment.
    for (index, found) in problems.iter().enumerate() {
        for problem in found {
            let line = if problem.starts_with("segment ") { problem.clone() } else { format!("segment {}: {problem}", index + 1) };
            ui.add(egui::Label::new(egui::RichText::new(line).color(problem_colour).small()).wrap());
        }
    }
    match action {
        Some(RowAction::Kind(index, kind)) => rows.set_kind(index, kind),
        Some(RowAction::Down(index)) => rows.swap_with_next(index),
        Some(RowAction::Remove(index)) => rows.remove(index),
        None => {}
    }
    commit |= action.is_some();
    if ui.small_button("Add segment").on_hover_text("A straight of 1 m after the last segment, to change as wanted").clicked() {
        rows.add();
        commit = true;
    }
    if commit {
        rows.refresh_text();
    }
    ui.horizontal(|line| {
        line.label("Whole path").on_hover_text("The path in one line, segments separated by commas, such as 4, arc 2 90, helix 1.2 2 rise 3. Negative angles and turns go right");
        let field = line.add(egui::TextEdit::singleline(&mut rows.text).hint_text("such as 4, arc 2 90").desired_width(220.0));
        if field.lost_focus() {
            let before = rows.rows.clone();
            rows.read_text();
            commit |= rows.text_problem.is_none() && rows.rows != before;
        }
    });
    if let Some(problem) = &rows.text_problem {
        ui.add(egui::Label::new(egui::RichText::new(problem).color(problem_colour).small()).wrap());
    }
    if let Some(figures) = rows.figures() {
        ui.add(egui::Label::new(egui::RichText::new(figures.describe()).weak().small()).wrap());
    }
    commit
}

/// The keys typed this frame, taken out of egui's input so no widget acts on them too: every
/// character, and the keys that type none that the keyboard uses. Delete stays, for its own
/// handling.
fn read_keys(ctx: &egui::Context) -> Vec<Key> {
    let mut keys = Vec::new();
    ctx.input_mut(|input| {
        // What is pasted comes as text with Ctrl held, and is no keys.
        let pastes = input.modifiers.command && !input.modifiers.alt;
        input.events.retain(|event| {
            let key = match event {
                egui::Event::Text(_) if pastes => return false,
                egui::Event::Text(text) => {
                    keys.extend(text.chars().map(Key::Char));
                    return false;
                }
                egui::Event::Key { key, pressed: true, modifiers, .. } => match key {
                    egui::Key::Enter => Some(Key::Enter),
                    egui::Key::Escape => Some(Key::Escape),
                    egui::Key::Backspace => Some(Key::Backspace),
                    egui::Key::Tab if modifiers.shift => Some(Key::ShiftTab),
                    egui::Key::Tab => Some(Key::Tab),
                    egui::Key::ArrowUp => Some(Key::Up),
                    egui::Key::ArrowDown => Some(Key::Down),
                    egui::Key::ArrowLeft => Some(Key::Left),
                    egui::Key::ArrowRight => Some(Key::Right),
                    egui::Key::Plus | egui::Key::Equals if modifiers.command => Some(Key::ZoomIn),
                    egui::Key::Minus if modifiers.command => Some(Key::ZoomOut),
                    egui::Key::R if modifiers.command => Some(Key::Redo),
                    _ => None,
                },
                _ => None,
            };
            match key {
                Some(key) => {
                    keys.push(key);
                    false
                }
                None => true,
            }
        });
    });
    keys
}

/// Marks the field or button called `key` to take the keyboard when it is next drawn, within a
/// second, such as `name`, `process_time` or `goto`.
fn want_focus(ctx: &egui::Context, key: &str) {
    let now = ctx.input(|input| input.time);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("focus wanted"), (key.to_string(), now)));
}

/// Gives `field` the keyboard, scrolled into sight, if it is the one marked by `want_focus`. A
/// window's first frame is an invisible sizing pass, where focus doesn't hold, so the mark waits
/// for the frame it is drawn in.
fn focus_if_wanted(ui: &egui::Ui, field: &egui::Response, key: &str) {
    if ui.is_sizing_pass() {
        return;
    }
    let id = egui::Id::new("focus wanted");
    let wanted: Option<(String, f64)> = ui.data(|data| data.get_temp(id));
    if let Some((wanted, at)) = wanted
        && wanted == key
        && ui.input(|input| input.time) - at < 1.0
    {
        field.request_focus();
        field.scroll_to_me(Some(egui::Align::Center));
        ui.data_mut(|data| data.remove::<(String, f64)>(id));
    }
}

/// Takes the pillars or the area chosen out of the hall.
fn remove_from_the_hall(ui: &mut Ui) {
    if let Some(change) = ui.layouts.remove_chosen() {
        build(ui, Building::Layout(change));
    }
}

/// Removes what is selected, as Delete and `d` do: a class of the model's own, a connection, or
/// the objects selected, asking first where more goes with it.
fn delete_what_is_selected(ui: &mut Ui) {
    match (&ui.class_selected, ui.view.selected(), ui.view.selected_connection()) {
        // A built-in class stays: its values are restored one by one.
        (Some(class), None, None) if crabsim_model::BUILT_IN_CLASSES.contains(&class.as_str()) => {}
        // A library's class goes only from this model's draft of the library, once it has one.
        (Some(class), None, None) if ui.workspace.library_at(class).is_some_and(|library| !ui.workspace.drafts().contains(&library) && !ui.tree.opened.contains(&library)) => {}
        (Some(class), None, None) if ui.view.allows_building() => {
            let class = class.clone();
            remove_class_asking(ui, class);
        }
        _ => delete_selected(ui),
    }
}

/// Selects the object, or adds it to the selection while selecting visually, and moves the view
/// to it when it is out of sight.
fn select_and_follow(ui: &mut Ui, id: u32) {
    ui.cursor = Some(id);
    if ui.keys.visual() {
        if !ui.view.selection().contains(&id) {
            ui.view.toggle(id);
        }
    } else {
        ui.view.select(Some(id));
    }
    ui.class_selected = None;
    if let (Some(camera), Some(canvas)) = (ui.camera.as_mut(), ui.canvas) {
        let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
        let centre = ui.view.objects()[id as usize].centre;
        let at = camera.to_screen(centre, size);
        if at.x < 0.0 || at.y < 0.0 || at.x > size.x || at.y > size.y {
            camera.centre = centre;
            ui.camera_moved = true;
        }
    }
}

/// What the `e` prompt can reach on the object at `id`, by name: before Init or after Reset its
/// name and every attribute, during a run what an intervention changes.
fn edit_targets(ui: &Ui, id: u32) -> Vec<String> {
    let object = &ui.view.objects()[id as usize];
    if ui.view.reloads_now() {
        // In the order an object window shows them: the attributes, then the name in Actions,
        // so Enter goes to the first field drawn.
        let attributes = ui.workspace.attributes(&object.name).unwrap_or_default();
        return attributes.into_iter().map(|view| view.attribute).chain(["name".to_string()]).collect();
    }
    if object.kind == crabsim::ObjectKind::Station {
        return ["process_time", "pause", "stop"].map(str::to_string).to_vec();
    }
    // Every other object can be paused and stopped too.
    if ui.view.inspection_of(id).is_some_and(|inspection| inspection.interventions.is_some()) {
        return ["pause", "stop"].map(str::to_string).to_vec();
    }
    Vec::new()
}

/// What the `e` prompt can reach: the selected object's values, or the selected class's.
fn selected_targets(ui: &Ui) -> Option<Vec<String>> {
    if let Some(id) = ui.view.selected() {
        return Some(edit_targets(ui, id));
    }
    let class = ui.class_selected.as_ref()?;
    let names = |values: &[AttributeView]| values.iter().map(|view| view.attribute.clone()).collect();
    // Its window has read them, unless it is closed or opened just now.
    match ui.class_window.as_ref().filter(|window| window.class == *class).and_then(|window| window.values.as_ref()) {
        Some(Ok(values)) => Some(names(values)),
        _ => ui.workspace.class_attributes(class).ok().as_deref().map(names),
    }
}

/// Reads the values that several selected objects share, again whenever others are selected or the
/// model changed, away from the drawing thread: every one's are read for them, which took 120 ms
/// for 1,000 Stations.
fn read_several(ui: &mut Ui) {
    let Some(question) = ui.several.follow(ui.view.selection(), |id| ui.view.objects()[id as usize].name.clone()) else { return };
    let number = question.number;
    read_behind(ui, move |workspace| question.read(workspace), move |ui, read| ui.several.came(number, read));
}

/// Reads the class window's values and fields, again whenever the model changed, away from the
/// drawing thread: an MU class's work plan can have tens of thousands of steps. What the window
/// showed stays until then, and what was typed and not applied for longer.
fn read_class_window(ui: &mut Ui) {
    let Some(window) = ui.class_window.as_mut().filter(|window| window.to_read) else { return };
    window.to_read = false;
    ui.reads_counted += 1;
    let (number, class) = (ui.reads_counted, window.class.clone());
    window.read = number;
    let work = move |workspace: &Workspace| {
        let values = workspace.class_attributes(&class)?;
        let states = crabsim_model::State::of(workspace.built_in_of(&class).unwrap_or("Station"));
        let names = workspace.names_of_class(&class);
        let mut forms: HashMap<String, Form> = values.iter().map(|view| (view.attribute.clone(), Form::for_attribute(&view.attribute, view.value.as_ref(), states, &names))).collect();
        workspace.observe(&mut forms, serde_json::json!({ "class": class }), &class);
        Ok((values, forms))
    };
    read_behind(ui, work, move |ui, came: Result<_, String>| {
        // Not one read again since, nor of another class.
        let Some(window) = ui.class_window.as_mut().filter(|window| window.read == number) else { return };
        let typed = std::mem::take(&mut window.forms);
        window.values = Some(match came {
            Ok((values, forms)) => {
                if let Some(Ok(before)) = window.values.take() {
                    window.unapplied.hold(before, typed);
                }
                window.forms = forms;
                window.unapplied.give_back(&values, &mut window.forms);
                if std::mem::take(&mut window.adds_own)
                    && let Some(rows) = window.forms.get_mut("own_attributes").and_then(|form| form.entries.as_mut())
                {
                    rows.add();
                }
                Ok(values)
            }
            Err(why) => Err(why),
        });
    });
}

/// Reads the values of the open object windows again after the model changed, all at once and away
/// from the drawing thread. A window just opened reads its own as it is drawn.
fn read_object_windows(ui: &mut Ui) {
    let object = |stream: u64| {
        let object = &ui.view.objects()[ui.view.id_of_stream(stream)? as usize];
        let built_in = ui.workspace.class_of(&object.name).and_then(|class| ui.workspace.built_in_of(class)).unwrap_or(help::built_in(object.kind));
        Some((stream, object.name.clone(), built_in))
    };
    let outdated: Vec<(u64, String, &'static str)> = ui.windows.take_outdated().into_iter().filter_map(object).collect();
    if outdated.is_empty() {
        return;
    }
    ui.reads_counted += 1;
    let number = ui.reads_counted;
    ui.windows_read = number;
    let work = move |workspace: &Workspace| -> Vec<(u64, ReadValues)> { outdated.iter().map(|(stream, name, built_in)| (*stream, ReadValues::of(workspace, name, built_in))).collect() };
    read_behind(ui, work, move |ui, read| {
        // The model may have changed again since, or another may have opened.
        if ui.windows_read != number {
            return;
        }
        for (stream, values) in read {
            if let Some(window) = ui.windows.get_mut(stream) {
                window.take(values);
            }
        }
    });
}

/// Puts the keyboard on a field of what is selected when no instance is: a connection's in its
/// window, or a class's in the class window, opening it.
fn want_field(ctx: &egui::Context, ui: &mut Ui, field: &str) {
    match &ui.class_selected {
        Some(class) if ui.view.selected_connection().is_none() => ui.class_window = Some(ClassWindow::new(class.clone(), Some(field.to_string()))),
        _ => want_focus(ctx, field),
    }
}

/// The object names, by id.
fn object_names(ui: &Ui) -> Vec<String> {
    ui.view.objects().iter().map(|object| object.name.clone()).collect()
}

/// What a prompt's text could become, for the key line and for Tab: matching names, values or
/// model files.
fn prompt_candidates(ui: &Ui, kind: PromptKind, text: &str) -> Vec<String> {
    let names = object_names(ui);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    match kind {
        PromptKind::Search => crabsim_ui::keys::matches(&names, text).into_iter().map(|index| names[index].to_string()).collect(),
        PromptKind::Command => {
            let names: Vec<String> = ui.macros.iter().map(|r#macro| r#macro.name.clone()).collect();
            crabsim_catalogue::commands::complete(text, ui.workspace.model(), &names)
        }
        PromptKind::Open => {
            let paths: Vec<&str> = ui.workspace.models().iter().map(|entry| entry.path.as_str()).collect();
            crabsim_ui::keys::matches(&paths, text).into_iter().map(|index| paths[index].to_string()).collect()
        }
        PromptKind::Edit => {
            let address = crabsim_ui::keys::address(text);
            let targets = match address.object {
                Some(object) => match crabsim_ui::keys::matches(&names, object).as_slice() {
                    [only] => edit_targets(ui, *only as u32),
                    several => return several.iter().map(|&index| format!("{}.", names[index])).collect(),
                },
                None => match selected_targets(ui) {
                    Some(targets) => targets,
                    // Nothing selected: the prompt names an object first.
                    None => return crabsim_ui::keys::matches(&names, text).into_iter().map(|index| format!("{}.", names[index])).collect(),
                },
            };
            let prefix = address.object.map_or(String::new(), |object| format!("{object}."));
            targets
                .iter()
                .filter(|name| address.attribute.is_empty() || crabsim_ui::keys::attribute_matches(address.attribute, name))
                .map(|name| format!("{prefix}{name}"))
                .collect()
        }
    }
}

/// What the `e` prompt answered asks for: select the object it names, if any, and put the
/// keyboard in the value it names.
fn answer_edit(ctx: &egui::Context, ui: &mut Ui, text: &str) {
    let address = crabsim_ui::keys::address(text);
    if let Some(object) = address.object {
        let names = object_names(ui);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        match crabsim_ui::keys::matches(&names, object).first() {
            Some(&index) => select_and_follow(ui, index as u32),
            None => {
                ui.key_note = Some(format!("No object is called anything like {object}"));
                return;
            }
        }
    }
    if address.attribute.is_empty() {
        return;
    }
    let Some(targets) = selected_targets(ui) else {
        ui.key_note = Some("Select an object first, or type its name and a dot, such as Station 3.proc".to_string());
        return;
    };
    match targets.iter().find(|name| crabsim_ui::keys::attribute_matches(address.attribute, name)) {
        Some(name) => match ui.view.selected() {
            Some(id) => {
                let name = name.clone();
                open_window_at(ctx, ui, id, &name);
            }
            None => {
                let name = name.clone();
                want_field(ctx, ui, &name);
            }
        },
        None => ui.key_note = Some(format!("Nothing here matches {}", address.attribute)),
    }
}

/// Carries out one key's command, giving a request for the run when it asks for one.
fn run_key(ctx: &egui::Context, ui: &mut Ui, session: &Session, command: Command, wall: Duration) -> Option<Request> {
    ui.view.commanded(wall);
    // Esc ends placing something in a layout, then brings the model back from behind a layout
    // shown alone, as does any key about the model.
    if command == Command::Unselect && ui.layouts.moving().is_some() {
        ui.layouts.move_on_canvas(None);
        return None;
    }
    if command == Command::Unselect && ui.layouts.finding().is_some() {
        ui.layouts.stop_finding();
        return None;
    }
    // What is moved of a layout is taken back and removed there, not in the model.
    match command {
        Command::Undo(times) | Command::Redo(times) if ui.layouts.alone().is_some() || ui.layouts.hall_is_held() || matches!(ui.layouts.moving(), Some(crabsim_ui::layouts::Moving::Drawing(_))) => {
            if let Some(change) = ui.layouts.step(matches!(command, Command::Undo(_)), times as usize) {
                build(ui, Building::Layout(change));
            }
            return None;
        }
        Command::Delete if ui.layouts.alone().is_some() || ui.layouts.hall_is_held() => {
            remove_from_the_hall(ui);
            return None;
        }
        _ => {}
    }
    let looks = matches!(command, Command::Pan(_) | Command::Zoom { .. } | Command::Fit | Command::ToggleChat | Command::Tab(_) | Command::Help | Command::Prefill(_))
        || matches!(command, Command::Prompted(..) | Command::Complete(..) | Command::PromptClosed(_));
    if ui.layouts.alone().is_some() && !looks {
        ui.layouts.show_alone(None);
        layout_windows::follow(ui);
        if command == Command::Unselect {
            return None;
        }
    }
    // In visual mode moves go from the cursor, the object last landed on, whatever the
    // selection holds (issue 101). Otherwise from the selection.
    let from = if ui.keys.visual() {
        ui.cursor.filter(|&id| (id as usize) < ui.view.objects().len()).or(ui.view.selection().last().copied())
    } else {
        ui.view.selected().or(ui.view.selection().last().copied())
    };
    let count = ui.view.objects().len() as u32;
    let needs_object = |ui: &mut Ui| {
        ui.key_note = Some("Select an object first".to_string());
        None
    };
    match command {
        Command::Move(direction, times) => {
            let Some(mut at) = from else {
                if count > 0 {
                    select_and_follow(ui, 0);
                }
                return None;
            };
            let centres: Vec<Point> = ui.view.objects().iter().map(|object| object.centre).collect();
            for _ in 0..times {
                match crabsim_ui::keys::nearest(&centres, at as usize, direction) {
                    Some(next) => {
                        at = next as u32;
                        select_and_follow(ui, at);
                    }
                    None => {
                        ui.key_note = Some("Nothing further that way".to_string());
                        break;
                    }
                }
            }
        }
        Command::Successor(exit) | Command::Predecessor(exit) => {
            let Some(at) = from else { return needs_object(ui) };
            let name = ui.view.objects()[at as usize].name.clone();
            let downstream = matches!(command, Command::Successor(_));
            let ends: Vec<String> = if downstream {
                ui.workspace.model().successors(&name).into_iter().map(str::to_string).collect()
            } else {
                ui.workspace.model().predecessors(&name).into_iter().map(str::to_string).collect()
            };
            let id = |wanted: &str| ui.view.objects().iter().find(|object| object.name == wanted).map(|object| object.id);
            match ends.get(exit - 1).and_then(|end| id(end)) {
                Some(next) => select_and_follow(ui, next),
                None => {
                    let (what, place) = if downstream { ("exit", "exits") } else { ("entrance", "entrances") };
                    ui.key_note = Some(match ends.len() {
                        0 => format!("{name} has no {place}"),
                        1 => format!("{name} has 1 {what}"),
                        many => format!("{name} has {many} {place}"),
                    });
                }
            }
        }
        Command::First | Command::Last => {
            if count > 0 {
                select_and_follow(ui, if command == Command::First { 0 } else { count - 1 });
            }
        }
        Command::Step { backwards } => {
            if let Some(next) = ui.view.next_object(from, backwards) {
                select_and_follow(ui, next);
            }
        }
        Command::Unselect => {
            ui.view.select(None);
            ui.view.select_connection(None);
            ui.class_selected = None;
            ui.search.0.clear();
        }
        Command::Visual(on) => {
            // The cursor starts on what was last selected.
            if on {
                ui.cursor = ui.view.selected().or(ui.view.selection().last().copied());
            }
        }
        Command::TakeOut => match ui.cursor.filter(|id| ui.view.selection().contains(id)) {
            Some(id) => ui.view.toggle(id),
            None => ui.key_note = Some("The cursor isn't on a selected object".to_string()),
        },
        Command::Delete => delete_what_is_selected(ui),
        Command::Undo(times) => step_asked(ui, false, times as usize, false),
        Command::Redo(times) => step_asked(ui, true, times as usize, false),
        Command::Pan(direction) => {
            if let Some(camera) = ui.camera.as_mut() {
                let step = 80.0;
                let (x, y) = match direction {
                    Direction::Left => (step, 0.0),
                    Direction::Right => (-step, 0.0),
                    Direction::Up => (0.0, step),
                    Direction::Down => (0.0, -step),
                };
                camera.pan(Point { x, y });
                ui.camera_moved = true;
            }
        }
        Command::Zoom { closer } => {
            if let (Some(camera), Some(canvas)) = (ui.camera.as_mut(), ui.canvas) {
                let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
                camera.zoom_at(if closer { 1.25 } else { 0.8 }, Point { x: size.x / 2.0, y: size.y / 2.0 }, size);
                ui.camera_moved = true;
            }
        }
        Command::Fit => ui.camera_moved = false,
        Command::Centre => {
            let Some(at) = from else { return needs_object(ui) };
            if let Some(camera) = ui.camera.as_mut() {
                camera.centre = ui.view.objects()[at as usize].centre;
                ui.camera_moved = true;
            }
        }
        // A model with problems doesn't run, and the note says what to do about it.
        Command::StartOrHalt | Command::StepForward(_) | Command::StepBack(_) if ui.view.fix_first().is_some() => ui.key_note = ui.view.fix_first(),
        Command::StartOrHalt => {
            if ui.view.allows(Control::Halt) {
                return Some(Request::Control(Control::Halt));
            }
            if ui.view.allows(Control::Start) {
                return Some(Request::Control(Control::Start));
            }
        }
        Command::StepForward(times) => ui.steps_pending.0 = ui.steps_pending.0.saturating_add(times).min(10_000),
        Command::StepBack(times) => ui.steps_pending.1 = ui.steps_pending.1.saturating_add(times).min(10_000),
        Command::Reset => {
            if ui.view.allows(Control::Reset) {
                return Some(Request::Control(Control::Reset));
            }
        }
        Command::Faster => return ui.view.has_model().then(|| Request::Speed(ui.view.speed() * 2.0)),
        Command::Slower => return ui.view.has_model().then(|| Request::Speed(ui.view.speed() / 2.0)),
        Command::Animate => return ui.view.has_model().then(|| Request::Animate(!ui.view.animate())),
        Command::Labels => {
            ui.labels = ui.labels.next();
            ui.key_note = Some(format!("{}. i for the next", ui.labels.describe()));
        }
        Command::GoTo => {
            egui::Popup::open_id(ctx, egui::Id::new(TIME_POPUP));
            want_focus(ctx, "goto");
        }
        Command::OpenWindow => match ui.view.selected() {
            Some(id) => open_window(ui, id),
            None => return needs_object(ui),
        },
        Command::CloseWindow => {
            if let Some(id) = ui.view.selected() {
                let stream = ui.view.objects()[id as usize].stream;
                ui.windows.close(stream);
            }
        }
        Command::CloseAllWindows => ui.windows.close_all(),
        Command::NextWindow(count) => {
            let front = front_window(ctx, ui);
            match ui.window_bar.next(front, count) {
                Some(window) => ctx.move_to_top(bar_layer(ui, window)),
                None if count.is_some() => ui.key_note = Some(format!("No window {} open: the window bar holds {}", count.unwrap_or(0), ui.window_bar.windows().len())),
                None => ui.key_note = Some("No window is open".to_string()),
            }
        }
        Command::ToggleChat => {
            if ui.chat.toggle() {
                open_the_chat(ui);
                ui.chat.want_keyboard();
            }
        }
        Command::Tab(place) => {
            match crabsim_ui::keys::t_key(place) {
                Opens::Place(place) => show_place(ui, place),
                Opens::Tab(DockTab::MustDo) => open_status(ui),
                Opens::Tab(tab) => show_tab(ui, tab),
                Opens::Chat => {
                    ui.chat.open();
                    open_the_chat(ui);
                    ui.chat.want_keyboard();
                }
            }
            // For one release, the line at the foot of the canvas says where a key's old place went.
            ui.key_note = crabsim_ui::keys::t_key_moved(place).map(str::to_string);
        }
        // With an instance selected, Enter opens its window at its first field.
        Command::Edit if ui.view.selected().is_some() && ui.view.selected_connection().is_none() => {
            let id = ui.view.selected().expect("an instance is selected");
            match edit_targets(ui, id).first() {
                Some(field) => {
                    let field = field.clone();
                    open_window_at(ctx, ui, id, &field);
                }
                None => open_window(ui, id),
            }
        }
        Command::Edit => {
            let field = if ui.view.selected_connection().is_some() {
                Some("description".to_string())
            } else if let Some(id) = ui.view.selected() {
                edit_targets(ui, id).first().cloned()
            } else {
                selected_targets(ui).and_then(|targets| targets.first().cloned())
            };
            match field {
                Some(field) => want_field(ctx, ui, &field),
                None => return needs_object(ui),
            }
        }
        Command::Prompted(PromptKind::Search, text) => {
            let names = object_names(ui);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            ui.search = (crabsim_ui::keys::matches(&names, &text).into_iter().map(|index| index as u32).collect(), 0);
        }
        Command::Prompted(..) => {}
        Command::Complete(kind, text) => {
            if let Some(first) = prompt_candidates(ui, kind, &text).into_iter().next() {
                ui.keys.set_prompt_text(first);
            }
        }
        Command::Answered(PromptKind::Search, text) => {
            let names = object_names(ui);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            ui.search = (crabsim_ui::keys::matches(&names, &text).into_iter().map(|index| index as u32).collect(), 0);
            match ui.search.0.first().copied() {
                Some(first) => select_and_follow(ui, first),
                None => ui.key_note = Some(format!("No object is called anything like {text}")),
            }
        }
        Command::Answered(PromptKind::Edit, text) => answer_edit(ctx, ui, &text),
        Command::Answered(PromptKind::Command, text) => {
            if let Some((_, lines)) = ui.recording.as_mut().filter(|_| !text.trim_start().starts_with("macro ")) {
                lines.push(text.clone());
            }
            return run_line(ui, session, &text, wall);
        }
        Command::RunMacro(name, times) => {
            let line = vec![format!("@{name}"); times.min(1_000) as usize].join("; ");
            return run_line(ui, session, &line, wall);
        }
        Command::Record(Some(name)) => {
            ui.key_note = Some(format!("Recording @{name}: the command lines you give are kept. q stops."));
            ui.recording = Some((name, Vec::new()));
        }
        Command::Record(None) => match ui.recording.take() {
            Some((name, lines)) if !lines.is_empty() => {
                // Shown to name and check before it's saved.
                ui.keys.open_prompt(PromptKind::Command, format!("macro {name} = {}", lines.join("; ")));
            }
            _ => ui.key_note = Some("Nothing was recorded: only command lines are kept".to_string()),
        },
        Command::Prefill(prefill) => {
            let selected = ui.view.selected().map(|id| ui.view.objects()[id as usize].name.clone());
            let text = match (prefill, selected) {
                (crabsim_ui::keys::Prefill::Add, _) => "add ".to_string(),
                (crabsim_ui::keys::Prefill::Connect, Some(name)) => format!("connect {name} > "),
                (crabsim_ui::keys::Prefill::Rename, Some(name)) => format!("rename {name} to "),
                (crabsim_ui::keys::Prefill::Connect, None) => "connect ".to_string(),
                (crabsim_ui::keys::Prefill::Rename, None) => "rename ".to_string(),
            };
            ui.keys.open_prompt(PromptKind::Command, text);
        }
        Command::MoveObjects(direction, metres) => {
            let (dx, dy) = match direction {
                Direction::Left => (-(metres as f64), 0.0),
                Direction::Right => (metres as f64, 0.0),
                Direction::Up => (0.0, metres as f64),
                Direction::Down => (0.0, -(metres as f64)),
            };
            let names: Vec<String> = ui.view.selection().iter().map(|&id| ui.view.objects()[id as usize].name.clone()).collect();
            if names.is_empty() {
                return needs_object(ui);
            }
            let line = names.iter().map(|name| format!("move {name} by {dx} {dy}")).collect::<Vec<_>>().join("; ");
            if let Some((_, lines)) = ui.recording.as_mut() {
                lines.push(line.clone());
            }
            return run_line(ui, session, &line, wall);
        }
        Command::Answered(PromptKind::Open, text) => match prompt_candidates(ui, PromptKind::Open, &text).into_iter().next() {
            Some(path) => open_model(ui, session, &path, wall),
            None => ui.key_note = Some(format!("No model file is called anything like {text}")),
        },
        Command::PromptClosed(PromptKind::Search) => ui.search.0.clear(),
        Command::PromptClosed(_) => {}
        Command::NextMatch { backwards } => {
            let found = ui.search.0.len();
            if found == 0 {
                ui.key_note = Some("Search first, with /".to_string());
                return None;
            }
            let place = if backwards { (ui.search.1 + found - 1) % found } else { (ui.search.1 + 1) % found };
            ui.search.1 = place;
            let next = ui.search.0[place];
            select_and_follow(ui, next);
        }
        Command::Help => ui.keys_help = !ui.keys_help,
    }
    None
}

/// Carries out a `:` line. A command for the window happens here. Model changes go through
/// `run_commands` as one batch with no run in progress, asking first when they remove something.
/// During a run only process times can change, as interventions.
fn run_line(ui: &mut Ui, session: &Session, line: &str, wall: Duration) -> Option<Request> {
    use crabsim_catalogue::commands::{parse, Context, Parsed, WindowCommand};
    // `:theme dark` or `:theme light`, or `:theme` alone to switch: the window's own, so the
    // catalogue's parser never sees it (spec issue 297, PR 1).
    if let Some(rest) = line.trim().strip_prefix("theme")
        && (rest.is_empty() || rest.starts_with(' '))
    {
        let other = if ui.theme == Theme::Dark { Theme::Light } else { Theme::Dark };
        match if rest.trim().is_empty() { Some(other) } else { Theme::parse(rest) } {
            Some(theme) => set_theme(ui, theme),
            None => ui.view.show_error(format!("There is no theme {}: dark or light", rest.trim())),
        }
        return None;
    }
    // A line may name what the change before it made, so it waits for that to be saved.
    if ui.workspace.saving() {
        ui.pending_lines.push_back(line.to_string());
        return None;
    }
    let selected = ui.view.selected().map(|id| ui.view.objects()[id as usize].name.clone());
    let at = ui.camera.map_or((0.0, 0.0), |camera| (camera.centre.x, camera.centre.y));
    // An agent's macro shows its commands the first time it runs.
    let unseen: Vec<Unseen> = crabsim_catalogue::commands::macros_run(line)
        .into_iter()
        .filter(|name| !ui.seen_macros.contains(name))
        .filter_map(|name| ui.macros.iter().find(|r#macro| r#macro.name == name))
        .filter_map(|r#macro| match &r#macro.author {
            Author::Agent { agent, .. } => Some((r#macro.name.clone(), agent.clone(), r#macro.commands.clone())),
            Author::User => None,
        })
        .collect();
    if !unseen.is_empty() {
        ui.confirm_macro = Some((line.to_string(), unseen));
        return None;
    }
    let macros = ui.macros.iter().map(|r#macro| (r#macro.name.clone(), r#macro.commands.clone())).collect();
    let context = Context { selected: selected.clone(), at: Some(at), macros };
    let planned = match parse(line, ui.workspace.model(), &context) {
        Err(why) => {
            ui.view.show_error(why);
            return None;
        }
        Ok(Parsed::Window(command)) => {
            return match command {
                WindowCommand::GoTo(to) => Some(Request::GoTo(to)),
                WindowCommand::Speed(speed) => Some(Request::Speed(speed)),
                WindowCommand::Seed(seed) if ui.view.allows_seed() => Some(Request::Seed(seed)),
                WindowCommand::Seed(_) => {
                    ui.key_note = Some("The seed changes only before Init or after Reset".to_string());
                    None
                }
                WindowCommand::Open(path) => {
                    let paths: Vec<&str> = ui.workspace.models().iter().map(|entry| entry.path.as_str()).collect();
                    match crabsim_catalogue::commands::find(&paths, &path, "model file") {
                        Ok(path) => open_model(ui, session, &path, wall),
                        Err(why) => ui.view.show_error(why),
                    }
                    None
                }
                WindowCommand::Validate => {
                    validate(ui);
                    None
                }
            };
        }
        Ok(Parsed::Changes(planned)) => planned,
        Ok(Parsed::Sequence(lines)) => {
            // One a frame, so each window command gets its turn, and all of them one step of undo.
            // Their group begins with the first, once what is being saved now is.
            ui.to_group = true;
            ui.pending_lines.extend(lines);
            return None;
        }
        Ok(Parsed::Macro(command)) => {
            use crabsim_catalogue::commands::MacroCommand;
            let done = match command {
                MacroCommand::Save { name, commands } => ui.workspace.macro_operation("save_macro", serde_json::json!({ "name": name, "commands": commands })),
                MacroCommand::Remove { name } => ui.workspace.macro_operation("remove_macro", serde_json::json!({ "name": name })),
                MacroCommand::Keep { name } => ui.workspace.macro_operation("keep_macro", serde_json::json!({ "name": name })),
            };
            match done {
                Ok(()) => ui.macros_stamp = None,
                Err(why) => ui.view.show_error(why),
            }
            return None;
        }
    };
    if !ui.view.allows_building() {
        // During a run a process time or an attribute of one's own changes as an intervention, and
        // nothing else changes.
        let mut changes: Vec<(u32, Intervention)> = Vec::new();
        for change in planned.iter().flat_map(|command| &command.changes) {
            let name = change["target"]["instance"].as_str();
            let object = name.and_then(|name| ui.view.objects().iter().find(|object| object.name == name));
            let time = change["value"].as_str().and_then(parse_time).filter(|&time| time > SimTime::ZERO);
            let table = ui.workspace.attribute_table();
            match (change["change"].as_str(), change["attribute"].as_str(), object, time) {
                (Some("set_attribute"), Some("process_time"), Some(object), Some(time)) if object.kind == crabsim::ObjectKind::Station => changes.push((object.id, Intervention::SetProcessTime(time))),
                (Some("set_attribute"), Some(attribute), Some(object), _) if table.id(attribute).is_some() => {
                    let configured = ui.workspace.model().resolve(object.id as usize).and_then(|resolved| resolved.own(attribute).map(|own| own.value.clone()));
                    match own_values::set_to(table, attribute, &change["value"], configured.as_ref()) {
                        Ok(set) => changes.push((object.id, Intervention::SetOwn(set))),
                        Err(why) => {
                            ui.view.show_error(crabsim_ui::status::capitalised(&why));
                            return None;
                        }
                    }
                }
                _ => {
                    ui.view.show_error(format!("{RESET_FIRST}: during a run a line can only set a Station's process_time or an object's attribute of your own"));
                    return None;
                }
            }
        }
        for (id, intervention) in changes {
            send_intervention(ui, session, id, intervention, wall);
        }
        return None;
    }
    let building = Building::Line { text: line.to_string(), selected, at };
    let removing: Vec<String> = planned.iter().filter(|command| command.removes).map(|command| command.command.clone()).collect();
    if removing.is_empty() {
        build(ui, building);
    } else {
        ui.confirm_line = Some((building, removing));
    }
    None
}

/// An agent's macro not run in the window yet: its name, its agent and its commands.
type Unseen = (String, String, Vec<String>);

/// What the Macros list asks for.
enum MacroAsk {
    /// Open the command line to run it, for its arguments.
    Run(String),
    Remove(String),
    /// Keep an agent's macro as the user's own.
    Keep(String),
}

/// The macros, under the classes: each name with its author, its commands on hover, clicked to run
/// it from the command line, and right-clicked to remove it or keep an agent's.
fn macros_panel(ui: &mut egui::Ui, macros: &[Macro]) -> Option<MacroAsk> {
    let mut asked = None;
    ui.add_space(8.0);
    ui.separator();
    ui.heading("Macros").on_hover_text("Named lists of commands for the : line. Record one with q and a letter, or write one with :macro name = …");
    if macros.is_empty() {
        ui.label(egui::RichText::new("None yet: qa records one, q stops").weak().small());
    }
    for r#macro in macros {
        ui.horizontal(|row| {
            let label = row
                .add(egui::Label::new(egui::RichText::new(format!("@{}", r#macro.name)).monospace()).selectable(false).sense(egui::Sense::click()))
                .on_hover_text(format!("{}\n\nClick to run it from the : line, right-click for more", r#macro.commands.join("\n")));
            let by = match &r#macro.author {
                Author::User => "yours".to_string(),
                Author::Agent { agent, .. } => format!("{agent}, while it works"),
            };
            row.label(egui::RichText::new(by).weak().small());
            if label.clicked() {
                asked = Some(MacroAsk::Run(r#macro.name.clone()));
            }
            label.context_menu(|menu| {
                if menu.button("Remove").clicked() {
                    asked = Some(MacroAsk::Remove(r#macro.name.clone()));
                    menu.close();
                }
                if matches!(r#macro.author, Author::Agent { .. }) && menu.button("Keep as yours").on_hover_text("It stays after the agent's work ends").clicked() {
                    asked = Some(MacroAsk::Keep(r#macro.name.clone()));
                    menu.close();
                }
            });
        });
    }
    asked
}

/// Asks before running agents' macros the user hasn't seen, showing their commands. `Some(true)`
/// to run them.
fn confirm_macro(ctx: &egui::Context, unseen: &[Unseen]) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm macro")).show(ctx, |modal| {
        modal.set_max_width(460.0);
        modal.heading("Run an agent's macro?");
        for (name, agent, commands) in unseen {
            modal.label(egui::RichText::new(format!("@{name}, made by {agent}:")).strong());
            for command in commands {
                modal.label(egui::RichText::new(format!("  {command}")).monospace());
            }
        }
        if let Some(chosen) = answers(modal, &["Run it", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// Asks before a command line that removes something. `Some(true)` to run it.
fn confirm_line(ctx: &egui::Context, removing: &[String]) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("confirm line")).show(ctx, |modal| {
        modal.set_max_width(420.0);
        modal.heading("Run this line?");
        modal.label("It removes, with their connections or what depends on them:");
        for command in removing {
            modal.label(format!("  {command}"));
        }
        if let Some(chosen) = answers(modal, &["Run it", "Cancel"]) {
            answer = Some(chosen == 0);
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// The next step asked for with a count, once the step before allows it. A step that isn't
/// allowed any more, such as at the end time, ends the count.
fn pending_step(ui: &mut Ui) -> Option<Request> {
    for (pending, control) in [(&mut ui.steps_pending.0, Control::StepForward), (&mut ui.steps_pending.1, Control::StepBack)] {
        if *pending == 0 {
            continue;
        }
        if !ui.view.allows(control) {
            *pending = 0;
            continue;
        }
        *pending -= 1;
        return Some(Request::Control(control));
    }
    None
}

/// The windows open on the canvas this frame, each with its title, for the window bar.
fn open_windows(ui: &Ui) -> Vec<BarOpen> {
    let mut open = Vec::new();
    for stream in ui.windows.streams() {
        if let Some(id) = ui.view.id_of_stream(stream) {
            open.push(BarOpen::new(BarWindow::Object(stream), ui.view.objects()[id as usize].name.clone()));
        }
    }
    if let Some(window) = &ui.class_window {
        open.push(BarOpen::new(BarWindow::Class, format!("Class {}", own_name(&window.class))));
    }
    if ui.view.selected().is_none() && ui.view.selected_connection().is_some() {
        open.push(BarOpen::new(BarWindow::Connection, "Selected connection"));
    }
    if ui.view.selection().len() > 1 {
        open.push(BarOpen::new(BarWindow::Selection, "Selected objects"));
    }
    if ui.paths_open && !ui.bottom.maximized() {
        open.push(BarOpen::new(BarWindow::Paths, "Paths"));
    }
    if ui.keys_help {
        open.push(BarOpen::new(BarWindow::Keys, "Keys"));
    }
    if ui.validation.is_some() {
        open.push(BarOpen::new(BarWindow::Validation, format!("Validate {}", ui.workspace.opened().unwrap_or("the model"))));
    }
    for window in ui.code.windows.iter() {
        open.push(BarOpen::new(BarWindow::Code(window.id), window.key.name()));
    }
    for window in ui.servers.windows() {
        open.push(BarOpen::new(BarWindow::McpServer(window.id), window.title()));
    }
    if let Some(finding) = ui.layouts.finding() {
        open.push(BarOpen::new(BarWindow::FindHall, finding_window::title(finding)));
    }
    for (id, table) in ui.tables.windows() {
        open.push(BarOpen::new(BarWindow::Table(id), table));
    }
    open
}

/// The egui layer a window on the bar is drawn in, as its `egui::Window`'s id makes it: a
/// maximized object window is a window of its own.
fn bar_layer(ui: &Ui, window: BarWindow) -> egui::LayerId {
    let id = match window {
        BarWindow::Object(stream) if ui.windows.get(stream).is_some_and(|inspector| inspector.maximized) => egui::Id::new(("object window maximized", stream)),
        BarWindow::Object(stream) => egui::Id::new(("object window", stream)),
        BarWindow::Class => egui::Id::new("class window"),
        BarWindow::Connection => egui::Id::new("connection window"),
        BarWindow::Selection => egui::Id::new("selection window"),
        BarWindow::Paths => egui::Id::new("paths window"),
        BarWindow::Keys => egui::Id::new("Keys"),
        BarWindow::Validation => egui::Id::new("validation"),
        BarWindow::Code(id) => code_window_id(id, ui.code.windows.by_id(id).is_some_and(|window| window.maximized)),
        BarWindow::McpServer(id) => server_windows::window_id(id),
        BarWindow::FindHall => finding_window::window_id(),
        BarWindow::Table(id) => table_window::window_id(id),
    };
    egui::LayerId::new(egui::Order::Middle, id)
}

/// The canvas while the window bar shows along its foot, and none otherwise, as last drawn.
fn canvas_with_bar(ui: &Ui) -> Option<egui::Rect> {
    ui.canvas.filter(|_| ui.window_bar.shows() && !ui.bottom.maximized())
}

/// Keeps a floating window above the window bar while that shows, as a maximized one is, so the
/// bar never covers what is in it (issue 382). `id` is the window's, `canvas` from
/// `canvas_with_bar`. Without the bar a window goes anywhere on the screen, over the dock too.
fn above_the_bar<'w>(ctx: &egui::Context, window: egui::Window<'w>, id: egui::Id, canvas: Option<egui::Rect>) -> egui::Window<'w> {
    let Some(canvas) = canvas else { return window };
    let screen = ctx.content_rect();
    let floor = canvas.max.y - crabsim_ui::window_bar::HEIGHT;
    let window_at = ctx.memory(|memory| memory.area_rect(id)).map(|rect| (rect.min.y, rect.max.y));
    // Let go counts as pressed still, since egui takes the last drag's size on the next frame.
    let pointer = ctx.input(|input| input.pointer.latest_pos().filter(|_| input.pointer.primary_down() || input.pointer.primary_released()));
    let highest = crabsim_ui::window_bar::highest(window_at, floor, canvas.min.y, screen.min.y, pointer.map(|pointer| pointer.y));
    window.constrain_to(egui::Rect::from_min_max(egui::pos2(screen.min.x, highest), egui::pos2(screen.max.x, floor)))
}

/// The open window in front, by the order egui draws its layers in.
fn front_window(ctx: &egui::Context, ui: &Ui) -> Option<BarWindow> {
    let layers: Vec<(BarWindow, egui::LayerId)> = ui.window_bar.windows().iter().map(|open| (open.window, bar_layer(ui, open.window))).collect();
    let back_to_front: Vec<BarWindow> =
        ctx.memory(|memory| memory.layer_ids().filter_map(|layer| layers.iter().find(|(_, other)| *other == layer).map(|(window, _)| *window)).collect());
    ui.window_bar.front(&back_to_front)
}

/// Closes a window on the bar, as its own close would: closing a Selected window unselects.
fn close_bar_window(ui: &mut Ui, window: BarWindow) {
    match window {
        BarWindow::Object(stream) => ui.windows.close(stream),
        BarWindow::Class => ui.class_window = None,
        BarWindow::Connection => ui.view.select_connection(None),
        BarWindow::Selection => ui.view.select(None),
        BarWindow::Paths => ui.paths_open = false,
        BarWindow::Keys => ui.keys_help = false,
        BarWindow::Validation => ui.validation = None,
        BarWindow::Code(id) => {
            if let Some(key) = ui.code.windows.by_id(id).map(|window| window.key.clone()) {
                ui.code.windows.close(&key);
            }
        }
        BarWindow::McpServer(id) => ui.servers.close(id),
        BarWindow::FindHall => ui.layouts.stop_finding(),
        BarWindow::Table(id) => ui.tables.close(id),
    }
}

/// The window bar (issue 336, ADR 0040): along the canvas's foot, a button for each open window in
/// the order opened, the one in front marked. A click brings a window to the front, a
/// middle-click closes it, and a right-click offers Close and Close the others.
fn window_bar(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) {
    let front = front_window(ctx, ui);
    let height = crabsim_ui::window_bar::HEIGHT;
    let room = egui::Rect::from_min_max(egui::pos2(canvas.min.x, canvas.max.y - height), canvas.max);
    let mut raise = None;
    let mut close = Vec::new();
    egui::Area::new(egui::Id::new("window bar")).fixed_pos(room.min).order(egui::Order::Foreground).show(ctx, |area| {
        let (rect, _) = area.allocate_exact_size(room.size(), egui::Sense::hover());
        area.painter().rect_filled(rect, 0.0, c32(pal().panel));
        area.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, c32(pal().line)));
        let mut inside = area.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(6.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        egui::ScrollArea::horizontal().id_salt("window bar buttons").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut inside, |row| {
            row.horizontal(|row| {
                for open in ui.window_bar.windows() {
                    let button = row.selectable_label(front == Some(open.window), open.label()).on_hover_text(crabsim_ui::window_bar::hover(&open.title));
                    if button.clicked() {
                        raise = Some(open.window);
                    }
                    if button.middle_clicked() {
                        close.push(open.window);
                    }
                    button.context_menu(|menu| {
                        if menu.button("Close").clicked() {
                            close.push(open.window);
                        }
                        if menu.add_enabled(ui.window_bar.windows().len() > 1, egui::Button::new("Close the others")).clicked() {
                            close.extend(ui.window_bar.others(open.window));
                        }
                    });
                }
            });
        });
    });
    if let Some(window) = raise {
        ctx.move_to_top(bar_layer(ui, window));
    }
    for window in close {
        close_bar_window(ui, window);
    }
}

/// The code windows and what they share (spec issue 339, F2; ADR 0040): the listing of the user
/// code `get_code` gives, the builds asked for from the window, the editor command from Settings
/// and each window's lines highlighted.
#[derive(Default)]
struct Code {
    windows: CodeWindows,
    /// The modules and their files, read again when the model or the code folders change.
    listing: Option<Result<Vec<Listed>, String>>,
    /// The code folders' stamp when the listing was read, and when it was last looked at.
    listing_stamp: u64,
    stamp_checked: Option<std::time::Instant>,
    /// The model the listing and the own code windows are of.
    model: Option<String>,
    /// Each open file's size and modified time when it was read, and when they were last looked at.
    file_stamps: HashMap<CodeKey, Option<(u64, Option<std::time::SystemTime>)>>,
    files_checked: Option<std::time::Instant>,
    /// The module being built from the window, and where its thread sends the answer.
    building: Option<(String, Arc<Mutex<Option<Result<Built, BuildRefused>>>>)>,
    /// The last build from the window of each of the model's own modules.
    built: HashMap<String, Built>,
    /// The command that opens a file in the user's editor, from Settings, kept in `window.json`.
    editor: Option<String>,
    /// The Settings field's text while it is changed.
    editor_typed: Option<String>,
    /// Each window's lines highlighted: its text's hash, the theme, and a job per line.
    jobs: HashMap<u64, (u64, bool, Vec<egui::text::LayoutJob>)>,
}

/// How often the code folders and the open files are looked at for changes, on frames drawn
/// anyway; the watcher thread wakes an idle window for the open files.
const CODE_LOOK_EVERY: Duration = Duration::from_millis(700);

/// A code window's size when it first opens.
const CODE_WINDOW_SIZE: egui::Vec2 = egui::vec2(660.0, 540.0);

/// The egui id of a code window, maximized another window of its own, as an object window's is.
fn code_window_id(id: u64, maximized: bool) -> egui::Id {
    if maximized { egui::Id::new(("code window maximized", id)) } else { egui::Id::new(("code window", id)) }
}

/// Keeps the code windows, the listing and the builds in step with the open model and the files:
/// another model opening closes the old one's own code windows, the listing is read again when the
/// code folders change, an open file when it changes, and a finished build is taken in.
fn follow_the_code(ui: &mut Ui) {
    let opened = ui.workspace.opened().map(str::to_string);
    if ui.code.model != opened {
        ui.code.windows.retain(|key| !key.own);
        ui.code.built.clear();
        ui.code.listing = None;
        ui.code.model = opened;
    }
    let finished = ui.code.building.as_ref().and_then(|(module, answers)| {
        let answer = answers.lock().expect("the build's answer lock is never poisoned").take();
        answer.map(|answer| (module.clone(), answer))
    });
    if let Some((module, answer)) = finished {
        ui.code.building = None;
        let wants_rust = answer == Err(BuildRefused::RustNotAllowed);
        let note = match answer {
            Ok(built) => {
                let words = built.words();
                let failed = !built.built;
                ui.code.built.insert(module.clone(), built);
                ui.code.listing = None;
                (words, failed)
            }
            Err(refused) => (refused.words(), true),
        };
        for window in ui.code.windows.iter_mut().filter(|window| window.key.module == module && window.key.buildable()) {
            window.note = Some(note.clone());
            window.wants_rust = wants_rust;
        }
    }
    let due = |at: Option<std::time::Instant>| at.is_none_or(|at| at.elapsed() >= CODE_LOOK_EVERY);
    if !ui.code.windows.is_empty() && due(ui.code.files_checked) {
        ui.code.files_checked = Some(std::time::Instant::now());
        for key in ui.code.windows.keys() {
            let stamp = ui.workspace.code_path(&key).and_then(|path| stamp_of(&path));
            let known = ui.code.file_stamps.get(&key).copied();
            if known != Some(stamp) {
                ui.code.file_stamps.insert(key.clone(), stamp);
                if known.is_some() {
                    let read = ui.workspace.code_text(&key);
                    if let Some(window) = ui.code.windows.get_mut(&key) {
                        window.read(read);
                    }
                }
            }
        }
        ui.code.file_stamps.retain(|key, _| ui.code.windows.is_open(key));
    }
    if ui.code.listing.is_some() && due(ui.code.stamp_checked) {
        ui.code.stamp_checked = Some(std::time::Instant::now());
        if ui.workspace.code_stamp() != ui.code.listing_stamp {
            ui.code.listing = None;
        }
    }
}

/// The code listing, read through `get_code` when it isn't yet.
fn code_listing(ui: &mut Ui) -> &Result<Vec<Listed>, String> {
    if ui.code.listing.is_none() {
        ui.code.listing_stamp = ui.workspace.code_stamp();
        ui.code.stamp_checked = Some(std::time::Instant::now());
        ui.code.listing = Some(ui.workspace.code_listing());
    }
    ui.code.listing.as_ref().expect("read above")
}

/// Whether agents may list the installed libraries, off until the user lets them (ADR 0040).
fn listing_setting(panel: &mut egui::Ui, ui: &mut Ui) {
    if !ui.workspace.has_folder() {
        return;
    }
    panel.add_space(10.0);
    panel.label(egui::RichText::new("Libraries").strong());
    let mut on = ui.workspace.agents_may_list();
    let hint = "Off, an agent knows only the libraries its model uses. On, it can list every installed one by name and first line, to propose using it, for every models folder. An agent already running gets it once its session starts again.";
    if panel.checkbox(&mut on, "Agents may list installed libraries").on_hover_text(hint).changed()
        && let Err(why) = ui.workspace.let_agents_list(on)
    {
        ui.build_error = Some(why);
    }
}

/// Opens `key`'s code window, or brings it forward, going to `line` (from 1) if given.
fn open_code(ui: &mut Ui, key: CodeKey, line: Option<usize>) {
    let Ui { code, workspace, .. } = ui;
    let window = code.windows.open(key.clone(), || workspace.code_text(&key));
    if let Some(line) = line {
        window.go_to_line(line);
    }
}

/// The Settings panel's Code section: the command Open in my editor runs, the operating system's
/// own program for a file while it is empty.
fn editor_setting(panel: &mut egui::Ui, ui: &mut Ui) {
    panel.add_space(10.0);
    panel.label(egui::RichText::new("Code").strong());
    panel.label(egui::RichText::new("Open in my editor runs this, with {file} and {line} put in. Empty, your system's program for the file opens it.").weak());
    let mut typed = ui.code.editor_typed.clone().unwrap_or_else(|| ui.code.editor.clone().unwrap_or_default());
    let field = panel.add(egui::TextEdit::singleline(&mut typed).font(egui::TextStyle::Monospace).hint_text("code -g {file}:{line}").desired_width(f32::INFINITY));
    let field = field.on_hover_text("Such as code -g {file}:{line} for VS Code. Kept for every models folder.");
    if field.changed() {
        ui.code.editor_typed = Some(typed.clone());
    }
    if field.lost_focus() && ui.code.editor_typed.is_some() {
        ui.code.editor_typed = None;
        let command = Some(typed.trim().to_string()).filter(|command| !command.is_empty());
        if command != ui.code.editor {
            ui.code.editor = command;
            if let Some(file) = &ui.remembered_file
                && let Err(error) = crabsim_ui::code_window::write_editor(file, ui.code.editor.as_deref())
            {
                ui.build_error = Some(format!("The editor command couldn't be kept for next time: {error}"));
            }
        }
    }
}

/// Opens a code window's file in the user's editor, at the line gone to.
fn open_in_editor(ui: &mut Ui, key: &CodeKey) -> Result<String, String> {
    let path = ui.workspace.code_path(key).ok_or("the file's place isn't known: open its model first")?;
    let line = ui.code.windows.get(key).and_then(|window| window.marked).map_or(1, |line| line + 1);
    let (program, words) = crabsim_ui::code_window::editor_command(ui.code.editor.as_deref(), &path, line)?;
    start_program(&program, &words).map_err(|error| format!("{error}. Set the editor command in Settings"))?;
    Ok(match &ui.code.editor {
        Some(_) => format!("Opened in {program}"),
        None => "Opened with your system's program for it".to_string(),
    })
}

/// Opens `folder` in the system's file manager, saying why it can't on the banner.
fn open_folder(ui: &mut Ui, folder: &str) {
    let (program, words) = crabsim_ui::code_window::system_opener(folder.to_string());
    if let Err(error) = start_program(&program, &words) {
        ui.build_error = Some(format!("{error}. The folder is {}", crabsim_ui::code_window::plain_path(folder)));
    }
}

fn start_program(program: &str, words: &[String]) -> Result<(), String> {
    let mut command = std::process::Command::new(program);
    command.args(words).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // `cmd /C start` without a console window of its own flashing up.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn().map(|_| ()).map_err(|error| format!("{program} couldn't be started: {error}"))
}

/// Starts building `module` of the open model's own code, the answer coming back to
/// `follow_the_code` and waking the window.
fn build_module(ui: &mut Ui, module: &str) -> Result<(), String> {
    if ui.code.building.is_some() {
        return Err("A build is going: wait for it to end".to_string());
    }
    let answers = Arc::new(Mutex::new(None));
    let send = answers.clone();
    let waker = ui.waker.clone();
    ui.workspace.build_code(module, move |answer| {
        *send.lock().expect("the build's answer lock is never poisoned") = Some(answer);
        if let Some(waker) = waker {
            waker();
        }
    })?;
    ui.code.building = Some((module.to_string(), answers));
    Ok(())
}

/// What a code window asked for this frame.
enum CodeAsk {
    Close,
    Build,
    Editor,
    /// Allows installing Rust, for good or for this models folder, then builds.
    AllowRust(bool),
}

/// Draws every open code window: floating, stacking and maximizable as object windows are, each
/// with its title row, its tools (go to line, fold, Build, Open in my editor), its last build's
/// problems and its lines, read-only.
fn code_windows(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) {
    follow_the_code(ui);
    if ui.code.windows.is_empty() {
        return;
    }
    let raise = ui.code.windows.take_raise();
    let with_bar = canvas_with_bar(ui);
    let building = ui.code.building.as_ref().map(|(module, _)| module.clone());
    let mut asked: Vec<(CodeKey, CodeAsk)> = Vec::new();
    let first_place = egui::pos2(canvas.left() + 24.0, canvas.top() + 16.0);
    let Ui { code, .. } = ui;
    let Code { windows, built, jobs, .. } = code;
    for (index, window) in windows.iter_mut().enumerate() {
        let id = window.id;
        let mut frame = egui::Window::new(window.key.name()).title_bar(false).id(code_window_id(id, window.maximized));
        frame = if window.maximized {
            frame.fixed_rect(canvas)
        } else {
            let step = 28.0 * (index % 8) as f32;
            let frame = frame.default_pos(first_place + egui::vec2(step, step)).default_size(CODE_WINDOW_SIZE);
            above_the_bar(ctx, frame, code_window_id(id, false), with_bar)
        };
        window.placed = true;
        let built = built.get(&window.key.module).filter(|_| window.key.buildable());
        let shown = frame.resizable(!window.maximized).vscroll(false).show(ctx, |area| {
            if let Some(ask) = code_window_title(area, window, building.as_deref(), built) {
                asked.push((window.key.clone(), ask));
            }
            let lines = code_line_jobs(area, window, jobs);
            code_lines(area, window, built, &lines);
        });
        if raise.as_ref() == Some(&window.key)
            && let Some(shown) = &shown
        {
            ctx.move_to_top(shown.response.layer_id);
        }
    }
    for (key, ask) in asked {
        let note = match ask {
            CodeAsk::Close => {
                ui.code.windows.close(&key);
                continue;
            }
            // The spinner beside Build says it is going.
            CodeAsk::Build => match build_module(ui, &key.module) {
                Ok(()) => {
                    if let Some(window) = ui.code.windows.get_mut(&key) {
                        window.note = None;
                    }
                    continue;
                }
                Err(why) => Err(why),
            },
            CodeAsk::AllowRust(for_good) => ui.workspace.allow_rust(for_good).and_then(|()| build_module(ui, &key.module)).map(|()| format!("Installing Rust and building {}: the first time takes a few minutes", key.module)),
            CodeAsk::Editor => open_in_editor(ui, &key),
        };
        if let Some(window) = ui.code.windows.get_mut(&key) {
            window.note = Some(match note {
                Ok(words) => (words, false),
                Err(why) => (why, true),
            });
        }
    }
}

/// A code window's title row and tools: its file's name and where it is, Maximize or Restore and
/// close; then go to line, Fold all and Unfold all, Build for the model's own code and Open in my
/// editor; then what the last of them did, and the last build's problems in this file as links to
/// their lines.
fn code_window_title(area: &mut egui::Ui, window: &mut CodeWindow, building: Option<&str>, built: Option<&Built>) -> Option<CodeAsk> {
    let mut ask = None;
    area.horizontal(|row| {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            if row.small_button("\u{d7}").on_hover_text("Close this code window").clicked() {
                ask = Some(CodeAsk::Close);
            }
            let (words, hint) = if window.maximized { ("Restore", "Back to its place and size") } else { ("Maximize", "Fill the canvas's area") };
            if row.small_button(words).on_hover_text(hint).clicked() {
                window.maximized = !window.maximized;
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(window.key.name()).strong().size(theme::TEXT_SIZE + 2.0)).selectable(false));
                row.add(egui::Label::new(egui::RichText::new(window.key.place()).weak()).truncate().selectable(false))
                    .on_hover_text(format!("{}, {} code. Read-only: an agent or your own editor changes it.", window.key.place(), window.key.whose()));
            });
        });
    });
    area.horizontal(|row| {
        row.label("Go to");
        let field = row.add(egui::TextEdit::singleline(&mut window.go_to).id_salt(("code go to", window.id)).hint_text("line").desired_width(56.0));
        let field = field.on_hover_text("Type a line, or line:column, and press Enter.");
        if field.lost_focus() && row.input(|input| input.key_pressed(egui::Key::Enter)) && !window.go_to.trim().is_empty() {
            window.note = match window.go_to_typed() {
                Ok(_) => None,
                Err(why) => Some((why, true)),
            };
        }
        row.separator();
        let any_folds = !window.folds().is_empty();
        if row.add_enabled(any_folds, egui::Button::new("Fold all")).on_hover_text("Fold every block, so the file shows its items one a line.").clicked() {
            window.fold_all();
        }
        if row.add_enabled(any_folds, egui::Button::new("Unfold all")).on_hover_text("Show every line again.").clicked() {
            window.unfold_all();
        }
        row.separator();
        if window.key.buildable() {
            if building == Some(window.key.module.as_str()) {
                spinner(row);
                row.weak("Building…");
            } else if row
                .add_enabled(building.is_none(), egui::Button::new("Build"))
                .on_hover_text("Build this module with crabsim's Rust, its errors shown at their lines.")
                .on_disabled_hover_text("Another module is building: wait for it to end.")
                .clicked()
            {
                ask = Some(CodeAsk::Build);
            }
        }
        if row.button("Open in my editor").on_hover_text("Open the file in your editor at the line gone to. Settings › Code names the editor.").clicked() {
            ask = Some(CodeAsk::Editor);
        }
    });
    if let Some(why) = &window.unread {
        area.colored_label(c32(pal().problem), format!("It can't be read now: {why}"));
    }
    if let Some((words, refused)) = &window.note {
        let colour = if *refused { pal().problem } else { pal().met };
        area.colored_label(c32(colour), words.as_str());
    }
    if window.wants_rust {
        area.horizontal(|row| {
            if row.button("Allow for this folder").on_hover_text("crabsim installs its pinned Rust, used for this models folder's code.").clicked() {
                window.wants_rust = false;
                ask = Some(CodeAsk::AllowRust(false));
            }
            if row.button("Allow for good").on_hover_text("crabsim installs its pinned Rust, used for every models folder's code.").clicked() {
                window.wants_rust = false;
                ask = Some(CodeAsk::AllowRust(true));
            }
        });
    }
    if let Some(built) = built {
        let here: Vec<&crabsim_ui::code_window::Problem> = built.problems_in(&window.key.file).collect();
        let elsewhere = built.problems.iter().filter(|problem| problem.file.as_deref() != Some(window.key.file.as_str())).count();
        let mut go = None;
        egui::ScrollArea::vertical().id_salt(("code problems", window.id)).max_height(110.0).auto_shrink([false, true]).show(area, |list| {
            for problem in &here {
                let colour = if problem.error { pal().problem } else { pal().note };
                let words = format!("{}  {}", problem.line.map_or_else(String::new, |line| format!("line {line}:")), problem.message);
                let link = list.add(egui::Label::new(egui::RichText::new(words).color(c32(colour))).sense(egui::Sense::click()).wrap());
                if link.on_hover_text("Go to its line").clicked() {
                    go = problem.line;
                }
            }
            if elsewhere > 0 {
                list.weak(format!("{elsewhere} more in other files of {}", window.key.module));
            }
        });
        if let Some(line) = go {
            window.go_to_line(line);
        }
    }
    area.separator();
    ask
}

/// A code window's lines highlighted, a job per line, highlighted again only when its text or
/// the theme changes. The highlighter is syntect's, through egui_extras. A
/// token's colour is darkened (or lightened) until it reads against the window's fill, since both
/// highlighters' light themes draw some tokens too pale.
fn code_line_jobs(area: &egui::Ui, window: &CodeWindow, jobs: &mut HashMap<u64, (u64, bool, Vec<egui::text::LayoutJob>)>) -> Vec<egui::text::LayoutJob> {
    use std::hash::{Hash, Hasher};
    // The style's own theme, not the setting: a theme chosen this frame reaches the style only on
    // the next, and lines highlighted in between would keep the old theme's colours.
    let dark = area.style().visuals.dark_mode;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    window.text().hash(&mut hasher);
    let hash = hasher.finish();
    if let Some((known, known_dark, lines)) = jobs.get(&window.id)
        && *known == hash
        && *known_dark == dark
    {
        return lines.clone();
    }
    let style = area.style();
    let font = egui::TextStyle::Monospace.resolve(style);
    let theme = code_theme(style);
    let fill = code_background(&style.visuals);
    let background = [fill.r(), fill.g(), fill.b()];
    let whole = egui_extras::syntax_highlighting::highlight(area.ctx(), style, &theme, window.text(), window.key.language().extension());
    let ranges: Vec<std::ops::Range<usize>> = whole.sections.iter().map(|section| section.byte_range.start.0..section.byte_range.end.0).collect();
    let by_line = crabsim_ui::code_window::sections_by_line(&whole.text, &ranges);
    let line_ranges = crabsim_ui::code_window::line_ranges(&whole.text);
    let lines: Vec<egui::text::LayoutJob> = line_ranges
        .iter()
        .zip(by_line)
        .map(|(range, sections)| {
            let text = &whole.text[range.clone()];
            let mut job = egui::text::LayoutJob { text: text.to_string(), ..Default::default() };
            job.wrap.max_width = f32::INFINITY;
            for (part, index) in sections {
                let mut format = whole.sections[index].format.clone();
                format.font_id = font.clone();
                if format.color.a() == 255 {
                    let [r, g, b] = crabsim_ui::code_window::readable([format.color.r(), format.color.g(), format.color.b()], background, crabsim_ui::code_window::code_contrast(dark));
                    format.color = egui::Color32::from_rgb(r, g, b);
                }
                job.sections.push(egui::text::LayoutSection { leading_space: 0.0, byte_range: egui::text::ByteIndex(part.start)..egui::text::ByteIndex(part.end), format });
            }
            if job.sections.is_empty() && !text.is_empty() {
                job.append(text, 0.0, egui::TextFormat { font_id: font.clone(), color: c32(pal().text), ..Default::default() });
                job.text = text.to_string();
            }
            job
        })
        .collect();
    jobs.insert(window.id, (hash, dark, lines.clone()));
    lines
}

/// The ground code is drawn on: white on the light theme, where the window's grey cost the
/// highlighter's colours their contrast, and the darkest ground on the dark one.
fn code_background(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode { visuals.extreme_bg_color } else { egui::Color32::WHITE }
}

/// The highlighter's colours for the window's theme: syntect's Ocean (dark) and InspiredGitHub
/// (light) themes, which egui_extras sets only through its serde form.
fn code_theme(style: &egui::Style) -> egui_extras::syntax_highlighting::CodeTheme {
    let theme = egui_extras::syntax_highlighting::CodeTheme::from_style(style);
    let Ok(mut value) = serde_json::to_value(&theme) else { return theme };
    value["syntect_theme"] = serde_json::json!(if style.visuals.dark_mode { "Base16OceanDark" } else { "InspiredGitHub" });
    serde_json::from_value(value).unwrap_or(theme)
}

/// A code window's lines under its tools: a gutter with each line's number, a mark at a line
/// with a build problem and a triangle where a block folds, then the line, a folded block's
/// first line ending in how many lines it hides; each problem's message under its line. Lines out
/// of sight are only counted, so a long file costs only what shows.
fn code_lines(area: &mut egui::Ui, window: &mut CodeWindow, built: Option<&Built>, lines: &[egui::text::LayoutJob]) {
    let font = egui::TextStyle::Monospace.resolve(area.style());
    let row_height = (area.ctx().fonts_mut(|fonts| fonts.row_height(&font)) * 1.3).round();
    let digit = area.ctx().fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    let digits = window.line_count().max(1).to_string().len() as f32;
    let gutter = 10.0 + digits * digit + 8.0 + 16.0;
    let problems: Vec<&crabsim_ui::code_window::Problem> = built.map(|built| built.problems_in(&window.key.file).filter(|problem| problem.line.is_some()).collect()).unwrap_or_default();
    let rows = window.rows();
    let mut toggled = None;
    let mut scroll_to = window.scroll_to.take();
    area.painter().rect_filled(area.available_rect_before_wrap(), 0.0, code_background(area.visuals()));
    egui::ScrollArea::both().id_salt(("code lines", window.id)).auto_shrink([false, false]).show(area, |body| {
        body.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        for &number in &rows {
            let at_line: Vec<&&crabsim_ui::code_window::Problem> = problems.iter().filter(|problem| problem.line == Some(number + 1)).collect();
            let top = body.cursor().min;
            let rect = egui::Rect::from_min_size(top, egui::vec2(body.available_width().max(1.0), row_height));
            if scroll_to == Some(number) {
                // Up or down only: across the rect is what shows already, so nothing scrolls sideways.
                body.scroll_to_rect(egui::Rect::from_x_y_ranges(body.clip_rect().x_range(), rect.y_range()), Some(egui::Align::Center));
                scroll_to = None;
            }
            if !body.is_rect_visible(rect.expand2(egui::vec2(0.0, row_height * 4.0))) {
                body.allocate_space(egui::vec2(1.0, row_height * (1 + at_line.len()) as f32));
                continue;
            }
            let ground = body.painter().add(egui::Shape::Noop);
            let row_rect = body
                .allocate_ui_with_layout(egui::vec2(body.available_width(), row_height), egui::Layout::left_to_right(egui::Align::Center), |row| {
                    row.set_height(row_height);
                    let (laid, _) = row.allocate_exact_size(egui::vec2(gutter, row_height), egui::Sense::hover());
                    if let Some(job) = lines.get(number) {
                        row.add(egui::Label::new(job.clone()).selectable(true).wrap_mode(egui::TextWrapMode::Extend));
                    }
                    let fold = window.fold_at(number);
                    if let Some(fold) = fold.filter(|_| window.is_folded(number)) {
                        row.add_space(digit);
                        let chip = egui::RichText::new(format!(" \u{2026} {} line{} ", fold.hidden(), plural(fold.hidden()))).monospace().color(c32(pal().muted)).background_color(c32(pal().raised));
                        if row.add(egui::Label::new(chip).sense(egui::Sense::click())).on_hover_text("Unfold them").clicked() {
                            toggled = Some(number);
                        }
                    }
                    // The gutter stays at the window's left edge while long lines scroll sideways
                    // under it, so a line's number is always beside it.
                    let gutter_rect = egui::Rect::from_min_size(egui::pos2(laid.left().max(row.clip_rect().left()), laid.top()), laid.size());
                    let gutter_response = row.interact(gutter_rect, row.id().with(("code gutter", number)), egui::Sense::click());
                    let painter = row.painter();
                    painter.rect_filled(gutter_rect, 0.0, row.visuals().window_fill);
                    if window.marked == Some(number) {
                        painter.rect_filled(gutter_rect, 0.0, c32(pal().selection).gamma_multiply(0.8));
                    }
                    // A folded block marks the worst problem in the lines it hides too.
                    let last = fold.filter(|_| window.is_folded(number)).map_or(number, |fold| fold.last);
                    let marked: Vec<&&crabsim_ui::code_window::Problem> = problems.iter().filter(|problem| problem.line.is_some_and(|line| line > number && line <= last + 1) || problem.line == Some(number + 1)).collect();
                    let worst = marked.iter().find(|problem| problem.error).or(marked.first());
                    if let Some(problem) = worst {
                        let colour = if problem.error { pal().problem } else { pal().note };
                        painter.rect_filled(egui::Rect::from_min_size(gutter_rect.min + egui::vec2(2.0, 3.0), egui::vec2(4.0, row_height - 6.0)), 1.0, c32(colour));
                    }
                    let number_colour = if window.marked == Some(number) { pal().text } else { pal().muted };
                    painter.text(egui::pos2(gutter_rect.left() + 10.0 + digits * digit, gutter_rect.center().y), egui::Align2::RIGHT_CENTER, (number + 1).to_string(), font.clone(), c32(number_colour));
                    if let Some(fold) = fold {
                        let folded = window.is_folded(number);
                        let arrow = if folded { "\u{25b8}" } else { "\u{25be}" };
                        let colour = if gutter_response.hovered() { pal().text } else { pal().muted };
                        painter.text(egui::pos2(gutter_rect.right() - 10.0, gutter_rect.center().y), egui::Align2::CENTER_CENTER, arrow, font.clone(), c32(colour));
                        let hint = if folded { format!("Unfold the {} line{} hidden here", fold.hidden(), plural(fold.hidden())) } else { format!("Fold lines {} to {}", fold.first + 2, fold.last + 1) };
                        if gutter_response.on_hover_text(hint).clicked() {
                            toggled = Some(number);
                        }
                    }
                })
                .response
                .rect;
            let full = egui::Rect::from_min_max(egui::pos2(body.min_rect().left(), row_rect.top()), egui::pos2(body.clip_rect().right().max(row_rect.right()), row_rect.bottom()));
            if window.marked == Some(number) {
                body.painter().set(ground, egui::Shape::rect_filled(full, 0.0, c32(pal().selection).gamma_multiply(0.8)));
            } else if let Some(problem) = at_line.first() {
                let colour = if at_line.iter().any(|problem| problem.error) || problem.error { pal().problem } else { pal().note };
                body.painter().set(ground, egui::Shape::rect_filled(full, 0.0, c32(colour).gamma_multiply(0.12)));
            }
            for problem in at_line {
                body.allocate_ui_with_layout(egui::vec2(body.available_width(), row_height), egui::Layout::left_to_right(egui::Align::Center), |row| {
                    row.set_height(row_height);
                    row.add_space(gutter);
                    let colour = if problem.error { pal().problem } else { pal().note };
                    let column = problem.column.map_or_else(String::new, |column| format!(" (column {column})"));
                    let kind = if problem.error { "error" } else { "warning" };
                    row.add(egui::Label::new(egui::RichText::new(format!("\u{2514} {kind}{column}: {}", problem.message)).color(c32(colour))).wrap_mode(egui::TextWrapMode::Extend));
                });
            }
        }
    });
    if let Some(number) = toggled {
        window.toggle(number);
    }
}

/// How long a change is being saved before the window says so: a shorter wait needs no words.
const SAYS_SAVING: Duration = Duration::from_millis(400);

/// The line at the foot of the canvas: an open prompt with what it could become, the visual
/// selection, a count being typed, or what the last key did. It sits above the window bar while
/// that shows, as `canvas` is then the room above the bar.
fn key_line(ctx: &egui::Context, ui: &Ui, canvas: egui::Rect) {
    if let Some(left) = ui.workspace.saving_for().and_then(|waited| SAYS_SAVING.checked_sub(waited)) {
        ctx.request_repaint_after(left);
    }
    let recording = ui.recording.as_ref().map_or(String::new(), |(name, lines)| format!("recording @{name} ({} line{})   ", lines.len(), plural(lines.len())));
    let line = if let Some((kind, text)) = ui.keys.prompt() {
        let candidates = prompt_candidates(ui, kind, text);
        let shown: Vec<&str> = candidates.iter().take(6).map(String::as_str).collect();
        let more = if candidates.len() > shown.len() { format!(" and {} more", candidates.len() - shown.len()) } else { String::new() };
        let what = match kind {
            PromptKind::Search if !text.is_empty() => format!("   {} found", candidates.len()),
            _ if shown.is_empty() => String::new(),
            _ => format!("   {}{more}   (Tab completes)", shown.join(", ")),
        };
        format!("{}{text}_{what}", kind.sign())
    } else if ui.keys.visual() {
        "-- VISUAL --   motions add what they land on, x takes one out, d deletes, Esc ends".to_string()
    } else if let Some(count) = ui.keys.count() {
        count.to_string()
    } else if let Some(waited) = ui.workspace.saving_for().filter(|_| !asked_about_a_change(ui)) && waited >= SAYS_SAVING {
        "Saving\u{2026}".to_string()
    } else if let Some(note) = &ui.key_note {
        note.clone()
    } else if !recording.is_empty() {
        String::new()
    } else {
        return;
    };
    let line = format!("{recording}{line}");
    egui::Area::new(egui::Id::new("key line"))
        .fixed_pos(egui::pos2(canvas.min.x + 8.0, canvas.max.y - 30.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |area| {
            egui::Frame::popup(area.style()).show(area, |frame| {
                frame.add(egui::Label::new(egui::RichText::new(line).monospace()).wrap_mode(egui::TextWrapMode::Extend));
            });
        });
}

/// What the palette's choice does, as the key or click it stands for would.
fn palette_asked(ctx: &egui::Context, ui: &mut Ui, session: &Session, enter: PaletteEnter, wall: Duration) -> Option<Request> {
    let prompt = |ui: &mut Ui, kind: PromptKind, text: String| {
        let commands = ui.keys.open_prompt(kind, text);
        commands.into_iter().fold(None, |asked, command| run_key(ctx, ui, session, command, wall).or(asked))
    };
    match enter {
        PaletteEnter::Nothing => None,
        PaletteEnter::Line(line) => prompt(ui, PromptKind::Command, line),
        PaletteEnter::Act(PaletteAction::Line(line)) => prompt(ui, PromptKind::Command, line),
        PaletteEnter::Act(PaletteAction::Prompt(kind)) => prompt(ui, kind, String::new()),
        PaletteEnter::Act(PaletteAction::Do(command)) => run_key(ctx, ui, session, command, wall),
        PaletteEnter::Act(PaletteAction::Select(id)) => {
            ui.view.select(Some(id));
            run_key(ctx, ui, session, Command::Centre, wall)
        }
        PaletteEnter::Act(PaletteAction::Results(id)) => {
            ui.view.select(Some(id));
            show_tab(ui, DockTab::Results);
            run_key(ctx, ui, session, Command::Centre, wall)
        }
        PaletteEnter::Act(PaletteAction::Open(opening)) => {
            match opening {
                Opening::Settings => show_place(ui, Place::Settings),
                Opening::Layout => show_place(ui, Place::Layout),
                Opening::NewMcpServer => {
                    show_place(ui, Place::Settings);
                    server_windows::does(ctx, &mut ui.servers, server_windows::Ask::Open(None));
                }
                Opening::Paths => ui.paths_open = true,
                Opening::Performance => ui.performance_open = true,
            }
            None
        }
        PaletteEnter::Act(PaletteAction::OpenCode(key)) => {
            open_code(ui, key, None);
            None
        }
        PaletteEnter::Act(PaletteAction::OpenClass(class)) => {
            show_class(ui, class);
            ui.view.commanded(wall);
            None
        }
    }
}

/// The palette's width, and how far under the window's top it opens.
const PALETTE_WIDTH: f32 = 560.0;
const PALETTE_TOP: f32 = 64.0;

/// The command palette over the canvas while it is open: a field, and under it what it finds,
/// best first, each with its kind and, for a command, its key. Up and Down choose, Enter or a
/// click does it, Esc or a click elsewhere closes it.
fn palette_window(ctx: &egui::Context, ui: &mut Ui) {
    if !ui.palette.is_open() {
        return;
    }
    // The source files are found too, from the code listing.
    if ui.workspace.has_folder() {
        let _ = code_listing(ui);
    }
    let model = ui.workspace.model();
    let objects: Vec<crabsim_ui::palette::Placed> = ui
        .view
        .objects()
        .iter()
        .map(|object| crabsim_ui::palette::Placed { id: object.id, name: &object.name, class: model.instances.get(object.id as usize).map_or("", |instance| own_name(&instance.class)) })
        .collect();
    let classes = ui.workspace.classes();
    let paths: Vec<&str> = classes.iter().filter(|class| !class.built_in).map(|class| class.name.as_str()).collect();
    let labels = ui.workspace.names_apart(&paths);
    let class_names: Vec<(&str, &str)> = paths.iter().copied().zip(labels.iter().map(String::as_str)).collect();
    let results = ui.view.results();
    let mut entries = crabsim_ui::palette::entries(&objects, &class_names, results.as_ref());
    let files: Vec<CodeKey> = match ui.code.listing.as_ref() {
        Some(Ok(listed)) => listed.iter().flat_map(|module| module.files().into_iter().map(|file| module.key(file))).collect(),
        _ => Vec::new(),
    };
    entries.extend(crabsim_ui::palette::code_entries(&files));
    let listed = crabsim_ui::palette::ranked(&entries, &ui.palette.text);
    // Its keys, taken before the field sees them.
    let (up, down, enter, escape) = ctx.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
        )
    });
    if escape {
        ui.palette.close();
        return;
    }
    if up || down {
        ui.palette.step(down, listed.len());
    }
    let mut clicked = None;
    let left = (ctx.content_rect().center().x - PALETTE_WIDTH / 2.0).max(8.0);
    let shown = egui::Area::new(egui::Id::new("palette")).order(egui::Order::Foreground).fixed_pos(egui::pos2(left, PALETTE_TOP)).show(ctx, |area| {
        egui::Frame::popup(area.style()).show(area, |frame| {
            frame.set_width(PALETTE_WIDTH);
            let field = frame.add(
                egui::TextEdit::singleline(&mut ui.palette.text)
                    .id(egui::Id::new("palette field"))
                    .hint_text("Find an object, class, command or result, or : for a command line")
                    .desired_width(f32::INFINITY)
                    .margin(egui::vec2(8.0, 6.0)),
            );
            field.request_focus();
            if field.changed() {
                ui.palette.typed();
            }
            if ui.palette.text.trim_start().starts_with(':') {
                frame.label(egui::RichText::new("Enter runs it as a command line, which Tab completes").weak());
                return;
            }
            if listed.is_empty() {
                frame.label(egui::RichText::new("Nothing found").weak());
                return;
            }
            frame.add_space(4.0);
            let chosen = ui.palette.chosen(listed.len());
            for (row, &at) in listed.iter().enumerate() {
                let entry = &entries[at];
                let (rect, response) = frame.allocate_exact_size(egui::vec2(frame.available_width(), 28.0), egui::Sense::click());
                let painter = frame.painter();
                if row == chosen || response.hovered() {
                    painter.rect_filled(rect, 4.0, if row == chosen { frame.visuals().selection.bg_fill } else { frame.visuals().widgets.hovered.weak_bg_fill });
                }
                let text = if row == chosen { frame.visuals().strong_text_color() } else { frame.visuals().text_color() };
                let weak = frame.visuals().weak_text_color();
                let body = egui::FontId::proportional(theme::TEXT_SIZE);
                let right = match entry.key {
                    Some(key) => format!("{key}   {}", entry.kind.word()),
                    None => entry.kind.word().to_string(),
                };
                let right_rect = painter.text(rect.right_center() - egui::vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, right, egui::FontId::monospace(theme::TEXT_SIZE - 2.0), weak);
                let room = (right_rect.left() - rect.left() - 24.0).max(0.0);
                let title = painter.layout_no_wrap(entry.title.clone(), body.clone(), text);
                let title_width = title.size().x.min(room);
                painter.with_clip_rect(rect.with_max_x(rect.left() + 8.0 + room)).galley(egui::pos2(rect.left() + 8.0, rect.center().y - title.size().y / 2.0), title, text);
                if !entry.detail.is_empty() && title_width + 12.0 < room {
                    let at = egui::pos2(rect.left() + 8.0 + title_width + 12.0, rect.center().y);
                    painter.with_clip_rect(rect.with_max_x(rect.left() + 8.0 + room)).text(at, egui::Align2::LEFT_CENTER, &entry.detail, body, weak);
                }
                if response.clicked() {
                    clicked = Some(row);
                }
            }
        });
    });
    // A click outside it closes it, but not the click that opened it.
    let fresh = ui.palette.just_opened();
    let outside = !fresh && ctx.input(|input| input.pointer.primary_pressed() && input.pointer.interact_pos().is_some_and(|at| !shown.response.rect.contains(at)));
    if outside {
        ui.palette.close();
        return;
    }
    if let Some(row) = clicked {
        while ui.palette.chosen(listed.len()) != row {
            ui.palette.step(true, listed.len());
        }
    }
    if enter || clicked.is_some() {
        let asked = ui.palette.enter(&entries, &listed);
        if asked != PaletteEnter::Nothing {
            ui.palette_chosen = Some(asked);
            ctx.request_repaint();
        }
    }
}

/// Every key, by area, while `?` has it open.
fn keys_help(ctx: &egui::Context, ui: &mut Ui) {
    if !ui.keys_help {
        return;
    }
    const KEYS: [(&str, &[(&str, &str)]); 7] = [
        (
            "Select",
            &[
                ("h j k l", "the nearest object left, down, up, right"),
                ("> <", "a successor, a predecessor: 3> takes the third exit, and 3>2>1> chains"),
                ("gg G", "the first, the last object"),
                ("Tab", "the next object, Shift+Tab the one before"),
                ("v", "select visually: motions add what they land on, x takes the one under the cursor out"),
                ("d", "delete what is selected, asking first"),
                ("Esc", "unselect, or leave a field and give the keyboard back to the canvas"),
                ("w  W  gW", "open the selection's window, close it, close every object window"),
                ("gw  3gw", "bring the next open window to the front, or the third in the window bar"),
            ],
        ),
        ("View", &[("arrows", "pan"), ("Ctrl + / -", "zoom"), ("0", "fit the model"), ("zz", "centre on the selection")]),
        (
            "Run",
            &[
                ("Space", "start or halt"),
                ("x y", "step forward, back: 10x steps ten"),
                ("R", "reset"),
                ("i", "names, then names with annotations (a cross conveyor's exits, a conveyor's rises), then none"),
                ("+ -", "faster, slower"),
                ("a", "animate on or off"),
                ("gt", "go to a time"),
            ],
        ),
        (
            "Build",
            &[
                (":", "a line of commands, such as add Mill; connect Split > Mill 3. Up and Down for earlier lines"),
                ("qa  q", "record the command lines you give into macro a, then stop and name it"),
                ("@a  5@a", "run macro a, or five times; :@name args runs one with arguments"),
                ("p c r", "add, connect from the selection, rename the selection"),
                ("H J K L", "move the selection 1 m left, down, up, right"),
                ("u  Ctrl+R", "undo the last change to the model, redo it: 3u undoes three. The History panel lists the changes"),
            ],
        ),
        ("Panels", &[("t1 t2 t3 t4", "the rail's Study, Models, Libraries and History"), ("t5 t6 t7 t8", "the dock's What the model must do (at the next step, Esc giving the keys back), Results, Runs and Log"), ("t9", "the chat, with the cursor in it"), ("", "The t keys were numbered again in this release: one pressed says where its old place went."), ("C", "show or hide the chat"), ("In the chat", "Enter sends, Shift+Enter starts a new line, Esc stops the agent while it works and otherwise gives the keys back"), ("Enter", "into the selection's first field, in its window, then Tab on"), ("o", "open a model file")]),
        ("Find", &[("Ctrl K", "the palette: find an object, class, command or result, or : for a command line"), ("/", "search by name, then n and N for the next and previous"), ("e", "go to a value, such as proc or Station 3.proc")]),
        ("Help", &[("?", "this list")]),
    ];
    let mut open = true;
    // As high as its list, which scrolls only where the window bar leaves it less.
    let with_bar = canvas_with_bar(ui);
    let window = egui::Window::new("Keys").collapsible(false).resizable(false).vscroll(with_bar.is_some()).default_height(ctx.content_rect().height());
    let window = above_the_bar(ctx, window, egui::Id::new("Keys"), with_bar);
    window.open(&mut open).show(ctx, |window| {
        window.label(egui::RichText::new("When no field has the keyboard. A number first repeats a move or a step.").weak());
        for (area, keys) in KEYS {
            window.add_space(6.0);
            window.label(egui::RichText::new(area).strong());
            egui::Grid::new(("keys", area)).num_columns(2).spacing([16.0, 2.0]).show(window, |grid| {
                for (key, does) in keys {
                    grid.label(egui::RichText::new(*key).monospace());
                    grid.label(*does);
                    grid.end_row();
                }
            });
        }
    });
    if !open {
        ui.keys_help = false;
    }
}

/// The Paths tab: switches for its three views, and the route view's choices and routes. It
/// changes `paths`, and `find_paths` finds the routes once the panels are drawn.
fn paths_tab(ui: &mut egui::Ui, paths: &mut Paths, objects: &[crabsim_ui::view::ObjectView], live: bool, workspace: &Workspace) {
    ui.label(egui::RichText::new("See the model's routes, weights and strategies on the canvas. Values change in an object's window.").weak());
    ui.add_space(6.0);
    // What routes and weights are weighed by, shared by both views.
    ui.horizontal(|row| {
        row.label("Weigh by");
        // Told apart by what it is, since a figure may have an attribute's name.
        let key = |weigh: &Weigh| match weigh {
            Weigh::Connections => String::new(),
            Weigh::Attribute(name) => format!("attribute {name}"),
            Weigh::Figure(name) => format!("figure {name}"),
        };
        let offered = || {
            let attributes = crabsim_ui::attributes::weighable().map(|name| (Weigh::Attribute(name), "attribute"));
            let figures = crabsim_ui::paths::FIGURES.into_iter().filter(|_| live).map(|name| (Weigh::Figure(name), Figure::named(name).map_or("of the run so far", figures::says)));
            std::iter::once((Weigh::Connections, "each counts one")).chain(attributes).chain(figures).collect::<Vec<_>>()
        };
        let value = key(&paths.weigh);
        let hover = if live { "An attribute of each object, or a figure of the run so far. Type to narrow the list" } else { "An attribute of each object, and after Init a figure of the run too. Type to narrow the list" };
        let field = PickField { value: &value, shown: paths.weigh.label(), hint: "", hover, width: 160.0, height: 0.0, focus: Some("tab") };
        let picked = pick_field(row, "paths weigh", &field, || Arc::new(offered().iter().map(|(weigh, says)| Offered::shown(key(weigh), weigh.label(), *says)).collect()));
        if let Some((weigh, _)) = picked.and_then(|picked| offered().into_iter().find(|(weigh, _)| key(weigh) == picked)) {
            paths.weigh = weigh;
        }
    });
    if matches!(paths.weigh, Weigh::Figure(_)) && !live {
        paths.weigh = Weigh::Connections;
    }
    ui.add_space(6.0);
    ui.checkbox(&mut paths.route_on, egui::RichText::new("Route").strong()).on_hover_text("Highlight a route from one object to another");
    if paths.route_on {
        let name = |id: Option<u32>| id.and_then(|id| objects.get(id as usize)).map_or("", |object| object.name.as_str());
        egui::Grid::new("paths ends").num_columns(2).show(ui, |grid| {
            for (label, end) in [("From", &mut paths.from), ("To", &mut paths.to)] {
                grid.label(label);
                let field = PickField { value: name(*end), shown: name(*end), hint: "object", hover: "Type to narrow the list", width: 180.0, height: 0.0, focus: None };
                if let Some(picked) = pick_field(grid, ("paths end", label), &field, || Arc::new(workspace.instance_entries())) {
                    *end = objects.iter().find(|object| object.name == picked).map(|object| object.id);
                }
                grid.end_row();
            }
            grid.label("MU class");
            let any = "a Source's, or any";
            let shown = paths.mu_class.as_deref().map_or(any, own_name);
            let hover = "Follow the rules for one MU class: steps only the run decides are dashed. Without one, a Source's own MUs, or every route";
            let field = PickField { value: paths.mu_class.as_deref().unwrap_or_default(), shown, hint: "", hover, width: 180.0, height: 0.0, focus: None };
            let picked = pick_field(grid, "paths mu class", &field, || Arc::new(std::iter::once(Offered::shown("", any, "")).chain(workspace.mu_class_entries()).collect()));
            if let Some(class) = picked {
                paths.mu_class = Some(class).filter(|class| !class.is_empty());
            }
            grid.end_row();
        });
        if paths.weigh != Weigh::Connections {
            ui.horizontal(|row| {
                row.selectable_value(&mut paths.largest, false, "Smallest").on_hover_text("The lightest total first");
                row.selectable_value(&mut paths.largest, true, "Largest").on_hover_text("The heaviest total first, as for a critical path");
            });
        }
        if paths.from.is_some() && paths.from == paths.to {
            ui.label(egui::RichText::new("Choose two different objects.").weak());
        }
        match &paths.found {
            Some(Ok(found)) if found.routes.is_empty() => {
                ui.label("No route goes from one to the other.");
            }
            Some(Ok(found)) => {
                let unit = if paths.weigh == Weigh::Connections { "connections".to_string() } else { "total".to_string() };
                ui.label(egui::RichText::new(format!("Routes, best first, with their {unit}. Click one to highlight it.")).weak().small());
                let mut chosen = paths.chosen;
                for (place, route) in found.routes.iter().enumerate() {
                    let names: Vec<&str> = route.ids.iter().filter_map(|&id| objects.get(id as usize)).map(|object| object.name.as_str()).collect();
                    let total = if paths.weigh == Weigh::Connections { format!("{}", route.total) } else { paths.weigh.show(route.total) };
                    if ui.selectable_label(place == chosen, format!("{total}   {}", names.join(" to "))).clicked() {
                        chosen = place;
                    }
                }
                paths.chosen = chosen;
                if let Some(class) = &found.mu_class {
                    ui.label(egui::RichText::new(format!("For {class} MUs, as the rules decide.")).weak().small());
                }
                if let Some(route) = found.routes.get(paths.chosen) {
                    for pair in route.ids.windows(2) {
                        let Some(lines) = found.depends_on_run(pair[0], pair[1]) else { continue };
                        let name = |id: u32| objects.get(id as usize).map_or("?", |object| object.name.as_str());
                        ui.label(egui::RichText::new(format!("Dashed, {} to {}: only when the run lets {} hold", name(pair[0]), name(pair[1]), lines.join("; "))).weak().small());
                    }
                }
                if !found.weightless.is_empty() {
                    let names: Vec<&str> = found.weightless.iter().filter_map(|&id| objects.get(id as usize)).map(|object| object.name.as_str()).collect();
                    ui.label(egui::RichText::new(format!("Weighing 0, without the value: {}", names.join(", "))).weak().small());
                }
                if !found.exact {
                    ui.label(egui::RichText::new("Loops on the way stopped the search early, so a heavier route may exist.").weak().small());
                }
                let more = if found.more { "more than " } else { "" };
                ui.label(egui::RichText::new(format!("{more}{} route{} in all", found.count, plural(found.count as usize))).weak().small());
            }
            Some(Err(error)) => {
                ui.colored_label(c32(pal().problem), error);
            }
            None => {}
        }
    }
    ui.add_space(6.0);
    ui.checkbox(&mut paths.weights_on, egui::RichText::new("Weights").strong()).on_hover_text("Each object's weight, written above it");
    if paths.weights_on && paths.weigh == Weigh::Connections {
        ui.label(egui::RichText::new("Choose what to weigh by to see each object's weight.").weak());
    }
    ui.add_space(6.0);
    ui.checkbox(&mut paths.strategies_on, egui::RichText::new("Strategies").strong()).on_hover_text("How each object picks the successor for its MU");
    if paths.strategies_on {
        ui.label(
            egui::RichText::new(
                "RR takes its successors round robin, in turn. W ranks them: the green arrows go to its best-ranked, and each exit shows its place. Those sharing a place take turns. R decides by its rules first, C by its code first.",
            )
            .weak(),
        );
    }
}

/// Finds the Paths tab's routes when what they depend on changed, and works out the weights and
/// strategies its views draw.
fn find_paths(ui: &mut Ui) {
    let values = match ui.paths.weigh {
        Weigh::Figure(figure) => ui.view.live_figure(figure),
        _ => None,
    };
    if ui.paths.needs_finding(ui.model_generation, values.as_deref()) {
        let answer = ui.paths.query(ui.view.objects(), values.as_deref()).map_or_else(|| Err("The route's ends aren't in the model.".to_string()), |query| ui.workspace.query(query));
        ui.paths.take_answer(answer, ui.view.objects(), ui.model_generation, values.as_deref());
    }
    let key = (ui.model_generation, ui.paths.weigh.clone(), values.clone());
    let wanted = ui.paths.weights_on || ui.paths.strategies_on;
    if wanted && ui.overlay.as_ref().is_none_or(|overlay| overlay.made_for != key) && ui.workspace.opened().is_some() {
        let weights = crabsim_ui::paths::weights(ui.workspace.model(), &ui.paths.weigh, values.as_deref());
        let strategies = crabsim_ui::paths::strategies(ui.workspace.model(), ui.workspace.description());
        ui.overlay = Some(Overlay { made_for: key, weights, strategies });
    }
}

/// The Paths tab's words on the canvas: each object's weight above it, its strategy beside it,
/// and each weighted object's ranking on its exits.
fn paths_labels(ctx: &egui::Context, ui: &Ui, camera: &ViewCamera, canvas: egui::Rect, text_size: f32) {
    let Some(Overlay { weights, strategies, .. }) = &ui.overlay else { return };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("paths labels"))).with_clip_rect(canvas);
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let screen = |point: Point| {
        let at = camera.to_screen(point, size);
        egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32)
    };
    let font = egui::FontId::proportional(text_size);
    let route = egui::Color32::from_rgb(255, 158, 51);
    let green = egui::Color32::from_rgb(140, 230, 140);
    for object in ui.view.objects() {
        let (sin, cos) = object.rotation_degrees.to_radians().sin_cos();
        let half_height = (sin.abs() * object.length + cos.abs() * object.width) / 2.0;
        let half_width = (cos.abs() * object.length + sin.abs() * object.width) / 2.0;
        if ui.paths.weights_on && ui.paths.weigh != Weigh::Connections {
            let top = screen(Point { x: object.centre.x, y: object.centre.y + half_height });
            let text = weights.get(object.id as usize).copied().flatten().map_or("–".to_string(), |weight| ui.paths.weigh.show(weight));
            painter.text(top - egui::vec2(0.0, 2.0), egui::Align2::CENTER_BOTTOM, text, font.clone(), route);
        }
        if ui.paths.strategies_on
            && let Some(strategy) = strategies.get(object.id as usize).cloned().flatten()
        {
            let corner = screen(Point { x: object.centre.x - half_width, y: object.centre.y + half_height });
            // Rules choose first (ADR 0030), their default after them.
            let (mark, colour) = if strategy.code.is_some() {
                ("C", egui::Color32::from_rgb(120, 200, 240))
            } else if !strategy.rules.is_empty() {
                ("R", c32(pal().note))
            } else if strategy.weighted {
                ("W", green)
            } else {
                ("RR", egui::Color32::LIGHT_GRAY)
            };
            painter.text(corner - egui::vec2(2.0, 2.0), egui::Align2::RIGHT_BOTTOM, mark, font.clone(), colour);
            for (to, place) in strategy.places {
                if let Some(connection) = ui.view.connections().iter().find(|connection| connection.from == object.id && connection.to == to) {
                    let near = Point {
                        x: connection.start.x + (connection.end.x - connection.start.x) * 0.3,
                        y: connection.start.y + (connection.end.y - connection.start.y) * 0.3,
                    };
                    painter.text(screen(near), egui::Align2::CENTER_BOTTOM, place.to_string(), font.clone(), green);
                }
            }
        }
    }
}

/// The menu of an object right-clicked on the canvas: where the Paths tab's route goes from or to.
fn canvas_menu(ctx: &egui::Context, ui: &mut Ui) {
    let Some((id, at)) = ui.canvas_menu else { return };
    let mut close = false;
    let mut attach_line = None;
    let area = egui::Area::new(egui::Id::new("canvas menu")).fixed_pos(at).order(egui::Order::Foreground).show(ctx, |area| {
        egui::Frame::popup(area.style()).show(area, |menu| {
            menu.label(egui::RichText::new(&ui.view.objects()[id as usize].name).strong());
            if menu.button("Open in window").on_hover_text("Everything about it in a window of its own").clicked() {
                open_window(ui, id);
                close = true;
            }
            // Attach it to each neighbour it can meet, before Init or after Reset.
            let name = ui.view.objects()[id as usize].name.clone();
            if ui.view.allows_building() {
                for neighbour in ui.workspace.attachable(&name) {
                    let item = menu.button(format!("Attach to {neighbour}")).on_hover_text(format!("Move and turn {name} so its end meets {neighbour}'s, and set its height"));
                    if item.clicked() {
                        attach_line = Some(format!("attach {name} to {neighbour}"));
                        close = true;
                    }
                }
            }
            for (label, from) in [("Paths from here", true), ("Paths to here", false)] {
                if menu.button(label).clicked() {
                    if from {
                        ui.paths.from = Some(id);
                    } else {
                        ui.paths.to = Some(id);
                    }
                    ui.paths.route_on = true;
                    ui.paths_open = true;
                    close = true;
                }
            }
        });
    });
    // A left click anywhere else closes it. A right click elsewhere opens another object's menu,
    // or none, from the canvas.
    if close || (ctx.input(|input| input.pointer.primary_pressed()) && !area.response.contains_pointer()) {
        ui.canvas_menu = None;
    }
    if let Some(text) = attach_line {
        build(ui, Building::Line { text, selected: None, at: (0.0, 0.0) });
    }
}

/// Shows what a problem or warning is about: selects its object or connection, opens its window at
/// the attribute it names, its class's window, or the agreed line, scenario or request in the dock.
fn go_to_issue(ctx: &egui::Context, ui: &mut Ui, issue: Issue) {
    let editable = ui.view.reloads_now();
    let attribute = issue.attribute();
    if issue.connection.is_some() {
        ui.view.select_connection(issue.connection);
        ui.class_selected = None;
    } else if let Some(id) = issue.instance.filter(|&id| (id as usize) < ui.view.objects().len()) {
        ui.view.select(Some(id));
        ui.class_selected = None;
        if let Some(attribute) = attribute.filter(|_| editable) {
            open_window_at(ctx, ui, id, &attribute);
        }
    } else if let Some(class) = issue.class {
        show_class(ui, class);
        if let Some(window) = ui.class_window.as_mut() {
            window.focus = attribute;
        }
    } else if let Some(line) = issue.line {
        open_status(ui);
        ui.status_tab.open_at_line(&line, None);
    } else if let Some(scenario) = issue.scenario {
        open_status(ui);
        ui.status_tab.open_at_scenario(&scenario);
    } else if let Some(request) = issue.request {
        open_status(ui);
        ui.status_tab.open_at(&request);
    }
}

/// What Validate found, until closed: each problem and warning on a line, which selects its
/// instance or class when clicked. Returns the one clicked.
fn validation_window(ctx: &egui::Context, ui: &mut Ui) -> Option<Issue> {
    let found = ui.validation.as_ref()?;
    let mut open = true;
    let mut clicked = None;
    let title = format!("Validate {}", ui.workspace.opened().unwrap_or("the model"));
    // Under the Paths bar, so the count that opened it and the model's name stay in sight.
    let screen = ctx.content_rect();
    let at = ui.canvas.map_or(egui::pos2(16.0, 110.0), |canvas| canvas.min + egui::vec2(10.0, 56.0));
    let foot = canvas_with_bar(ui).map_or(screen.max.y, |canvas| canvas.max.y - crabsim_ui::window_bar::HEIGHT);
    let below = egui::Rect::from_min_max(egui::pos2(screen.min.x, at.y), egui::pos2(screen.max.x, foot));
    egui::Window::new(title).id(egui::Id::new("validation")).default_pos(at).constrain_to(below).open(&mut open).collapsible(false).default_width(420.0).show(ctx, |window| match found {
        Validation::Checking => {
            window.horizontal(|row| {
                spinner(row);
                row.label("Checking the model\u{2026}");
            });
        }
        Validation::Found(Err(error)) => {
            window.colored_label(c32(pal().problem), error);
        }
        Validation::Found(Ok(issues)) if issues.is_empty() => {
            window.label("No problems and no warnings.");
        }
        Validation::Found(Ok(issues)) => {
            let warnings = issues.iter().filter(|issue| issue.warning).count();
            let scenarios = issues.iter().filter(|issue| !issue.warning && issue.of_a_scenario()).count();
            let problems = issues.len() - warnings - scenarios;
            let mut problems = format!("{problems} problem{}, which stop{} the model running", plural(problems), if problems == 1 { "s" } else { "" });
            if scenarios > 0 {
                problems += &format!(", {scenarios} in scenarios, which keep{} those from running", if scenarios == 1 { "s" } else { "" });
            }
            let warnings = match warnings {
                0 => String::new(),
                _ => format!(", and {warnings} warning{}: what can run but is probably a mistake", plural(warnings)),
            };
            window.label(format!("{problems}{warnings}. Click one to see what it's about."));
            window.separator();
            egui::ScrollArea::vertical().max_height(320.0).show(window, |list| {
                for issue in issues {
                    let (kind, colour) =
                        if issue.warning { ("Warning", c32(pal().note)) } else { ("Problem", c32(pal().problem)) };
                    let mut job = egui::text::LayoutJob::default();
                    job.append(kind, 0.0, egui::TextFormat::simple(egui::TextStyle::Body.resolve(list.style()), colour));
                    marked_after(list, &mut job, &issue.words(), 8.0, list.visuals().text_color());
                    let line = list.add(egui::Label::new(job).wrap().sense(egui::Sense::click())).on_hover_text(&issue.pointer);
                    if line.clicked() {
                        clicked = Some(issue.clone());
                    }
                }
            });
        }
    });
    if !open {
        ui.validation = None;
    }
    clicked
}

/// How `attribute` is given (ADR 0044): a menu of its ways, the one in force shown. Returns the
/// one chosen instead. `focus` is what the window's wish to give a field the keyboard calls it.
fn given_by_field(ui: &mut egui::Ui, label: &str, attribute: &str, now: GivenBy, ways: &[GivenBy], salt: &str, focus: Option<&str>) -> Option<GivenBy> {
    let mut chosen = None;
    ui.horizontal(|row| {
        row.label(label);
        let menu = egui::ComboBox::from_id_salt((label, attribute, salt)).selected_text(now.words()).show_ui(row, |menu| {
            for way in ways {
                if menu.selectable_label(*way == now, way.words()).on_hover_text(way.about(attribute)).clicked() && *way != now {
                    chosen = Some(*way);
                }
            }
        });
        let menu = menu.response.on_hover_text(now.about(attribute));
        if let Some(focus) = focus {
            focus_if_wanted(row, &menu, focus);
        }
    });
    chosen
}

/// A Station's process time by MU (ADR 0030, ADR 0044): how it is given, and rows of an MU class
/// and its time or a function and what it takes, the field below being the Station's own time.
/// Returns whether to apply them now.
fn time_given_field(ui: &mut egui::Ui, form: &mut Form, key: &str) -> bool {
    let ways = GivenBy::of(&form.label.ways);
    if ways.len() > 1
        && let Some(way) = given_by_field(ui, "given by", "process_time", form.given_by(), &ways, key, None)
    {
        form.give_by(way);
    }
    let (commit, own) = if let Some(rules) = form.time_rules.as_mut() {
        (rule_fields(ui, rules, &form.mu_classes, &Entries::default(), key), "else its own time")
    } else if let Some(lookup) = form.time_table.as_mut() {
        (lookup_fields(ui, lookup, key), "else, where the table has no such cell, its own time")
    } else if let Some(code) = form.time_code.as_mut() {
        (hook_fields(ui, code, key), "its own time, which the function can read")
    } else {
        return false;
    };
    ui.label(egui::RichText::new(own).weak().small());
    commit
}

/// The cell of a table that gives a value (ADR 0044): the table, then what finds its column and its
/// row, and the same of each table in the cell. Returns whether to apply them now.
fn lookup_fields(ui: &mut egui::Ui, lookup: &mut LookupForm, key: &str) -> bool {
    let mut chosen = false;
    ui.horizontal(|row| {
        row.label("table");
        let hover = "The table the time is read from, one of the model's or one in an attribute of this object. Type to narrow the list";
        let field = PickField { value: &lookup.table, shown: &lookup.table, hint: "choose a table", hover, width: 200.0, height: 0.0, focus: None };
        if let Some(table) = pick_field(row, (key, "table"), &field, || lookup.tables_offered()) {
            lookup.choose(&table);
            chosen = true;
        }
    });
    for level in 0..lookup.cells.len() {
        let mut picked = (None, None);
        ui.horizontal_wrapped(|line| {
            let pair = &lookup.cells[level];
            if level > 0 {
                line.weak("in it");
            }
            if !lookup.is_list(level) {
                line.label("column");
                let hover = "`this` is the column headed by this object, `mu.class` the one of the MU's class. Type to narrow the list";
                let field = PickField { value: &pair.column, shown: own_name(&pair.column), hint: "column", hover, width: 120.0, height: 0.0, focus: None };
                picked.0 = pick_field(line, (key, "column", level), &field, || lookup.columns_offered(level));
            }
            line.label("row");
            let hover = "`mu.class` is the row of the MU's class, or of the nearest class above it that has one. Type to narrow the list";
            let field = PickField { value: &pair.row, shown: own_name(&pair.row), hint: "row", hover, width: 120.0, height: 0.0, focus: None };
            picked.1 = pick_field(line, (key, "row", level), &field, || lookup.rows_offered(level));
        });
        chosen |= picked.0.is_some() || picked.1.is_some();
        if let Some(entry) = picked.1 {
            lookup.cells[level].row = entry;
        }
        if let Some(column) = picked.0 {
            lookup.choose_column(level, &column);
            break;
        }
    }
    chosen && !lookup.unfinished()
}

/// A distribution's choices: how it is given (ADR 0044), a function, lines or a strategy, and what
/// decides where a function doesn't. A strategy is Round robin or Weighted, and for Weighted what
/// it weighs, which totals come first, what it ranks, and the Drains it counts.
fn distribution_fields(ui: &mut egui::Ui, choice: &mut crabsim_ui::attributes::DistributionChoice, ways: &[GivenBy], salt: &str) -> bool {
    let mut commit = false;
    if let Some(way) = given_by_field(ui, "given by", "distribution", choice.given_by(), ways, salt, Some(salt)) {
        choice.give_by(way);
    }
    if let Some(code) = choice.code.as_mut() {
        commit |= hook_fields(ui, code, salt);
        ui.horizontal(|row| {
            row.label("asked");
            let shown = code.asked_on_entry.as_deref().map_or("when it wants to leave".to_string(), |point| format!("on entry, at its {point}"));
            egui::ComboBox::from_id_salt(("asked", salt)).selected_text(shown).show_ui(row, |menu| {
                if menu.selectable_label(code.asked_on_entry.is_none(), "when it wants to leave").clicked() {
                    code.asked_on_entry = None;
                }
                for name in crabsim_ui::attributes::TRIGGER_POINTS {
                    if menu.selectable_label(code.asked_on_entry.as_deref() == Some(name), format!("on entry, at its {name}")).clicked() {
                        code.asked_on_entry = Some(name.to_string());
                    }
                }
            })
            .response
            .on_hover_text("When it is asked: as the MU wants to leave, or as it enters, its answer kept until then. A cross conveyor always asks as it lets the MU in");
        });
        let others: Vec<GivenBy> = ways.iter().copied().filter(|way| *way != GivenBy::Function).collect();
        if let Some(way) = given_by_field(ui, "else given by", "distribution", choice.otherwise(), &others, salt, None) {
            choice.otherwise_by(way);
        }
    }
    if let Some(rules) = choice.rules.as_mut() {
        commit |= rule_fields(ui, rules, &choice.mu_classes, &choice.successors, salt);
        ui.label(egui::RichText::new("else").weak().small());
    }
    ui.checkbox(&mut choice.by_destination, "By destination").on_hover_text(
        "Only the successors that reach the MU's next destination, chosen among as below. An MU none of them reaches is offered to all",
    );
    if choice.by_destination {
        ui.label(egui::RichText::new("then").weak().small());
    }
    ui.horizontal(|row| {
        row.selectable_value(&mut choice.weighted, false, "Round robin").on_hover_text("Each successor in turn");
        row.selectable_value(&mut choice.weighted, true, "Weighted")
            .on_hover_text("The best-ranked successor that can take the MU, those ranking equal taking turns");
    });
    if !choice.weighted {
        return commit;
    }
    egui::Grid::new(("distribution", salt)).num_columns(2).spacing([8.0, 2.0]).show(ui, |grid| {
        grid.label("by");
        let field = PickField { value: &choice.by, shown: &choice.by, hint: "", hover: "The attribute each object weighs by", width: 140.0, height: 0.0, focus: None };
        let picked = pick_field(grid, ("weigh by", salt), &field, || Arc::new(crabsim_ui::attributes::weighable().map(Offered::from).to_vec()));
        if let Some(by) = picked {
            choice.by = by;
        }
        grid.end_row();
        grid.label("first");
        grid.horizontal(|row| {
            row.selectable_value(&mut choice.largest, false, "Smallest");
            row.selectable_value(&mut choice.largest, true, "Largest");
        });
        grid.end_row();
        grid.label("rank by");
        grid.horizontal(|row| {
            row.selectable_value(&mut choice.successor, false, "Route").on_hover_text("Each successor's best route onward to a Drain, itself included");
            row.selectable_value(&mut choice.successor, true, "Successor").on_hover_text("Each successor's own weight only");
        });
        grid.end_row();
    });
    if !choice.successor {
        ui.label(egui::RichText::new("Drains counted, none ticked for every Drain:").weak().small());
        for (drain, ticked) in &mut choice.drains {
            ui.checkbox(ticked, drain.as_str());
        }
    }
    commit
}

/// A call of code's fields (ADR 0029, spec issue 156, PR 4b): its function, chosen from those the
/// models folder's modules declare, or none, a field per parameter it declares with its type, and
/// for a hook on entry or exit the trigger points it is called at. Returns whether to apply it
/// now, as when a field is left or a choice made.
fn hook_fields(ui: &mut egui::Ui, hook: &mut crabsim_ui::attributes::HookForm, salt: &str) -> bool {
    let mut commit = false;
    let none = if hook.optional { "none" } else { "choose a function" };
    let shown = hook.shown();
    let field = PickField {
        value: &hook.function,
        shown: &shown,
        hint: none,
        hover: "The function it calls, `<module>.<function>`, of the modules in the models folder's code/. Only those that fit here are listed. Type to narrow the list",
        width: 220.0,
        height: 0.0,
        focus: Some(salt),
    };
    let chosen = pick_field(ui, ("function", salt), &field, || {
        let none = hook.optional.then(|| Offered::shown("", none, "calls nothing"));
        Arc::new(none.into_iter().chain(hook.functions.iter().map(|function| Offered::new(function.function.clone(), function.says()))).collect())
    });
    if let Some(note) = hook.note() {
        ui.add(egui::Label::new(egui::RichText::new(note).weak().small()).wrap());
    }
    if let Some(function) = chosen {
        hook.choose(&function);
        // A function without parameters is complete as chosen.
        commit |= hook.parameters.is_empty() || !hook.is_set();
    }
    if !hook.is_set() {
        return commit;
    }
    if !hook.parameters.is_empty() {
        egui::Grid::new(("parameters", salt)).num_columns(2).spacing([8.0, 2.0]).show(ui, |grid| {
            for (place, parameter) in hook.parameters.iter_mut().enumerate() {
                let kind = if parameter.ty.is_empty() { "not declared".to_string() } else { parameter.ty.clone() };
                grid.label(&parameter.name).on_hover_text(format!("A parameter of the function, of type {kind}"));
                // Drawn as every other field of its type.
                let mut part = Part::new("", parameter.kind().unwrap_or(crabsim_model::Type::String), None);
                part.text = std::mem::take(&mut parameter.text);
                if matches!(part.kind, crabsim_model::Type::Object(_)) {
                    part.offers = hook.objects.clone();
                }
                grid.horizontal(|row| {
                    commit |= part_field(row, &mut part, 140.0, (salt, "parameter", place), None);
                    type_tag(row, &kind);
                });
                parameter.text = part.text;
                grid.end_row();
            }
        });
    }
    if let Some(at) = hook.at.as_mut() {
        ui.horizontal(|row| {
            row.label("at").on_hover_text("Where the MU is when it's called: on a conveyor, as its front, booking point or rear crosses; between objects without one, all are the one instant");
            for (ticked, name) in at.iter_mut().zip(crabsim_ui::attributes::TRIGGER_POINTS) {
                commit |= row.checkbox(ticked, name).changed();
            }
        });
    }
    commit
}

/// An observer's table (ADR 0038 amended): a row per observed attribute, each with where it comes
/// from, its function and that function's `with` as a hook's fields, offered only the functions
/// taking the `Change<T>` its attribute gives. Its own row is taken out with ×, a class's switched
/// off with Off or replaced by changing it, and a replaced or switched-off row restored. Add a row
/// offers the attributes no row observes yet. In an object window each calling row has its
/// breakpoint (`breaks`). Returns the change to one row asked for.
fn observer_fields(ui: &mut egui::Ui, table: &mut crabsim_ui::observer::ObserverTable, mut breaks: Option<&mut RowBreaks>, salt: &str) -> Option<AttributeChange> {
    use crabsim_model::Applies;
    let mut asked = None;
    if table.rows.is_empty() && table.adding.is_none() {
        ui.label(egui::RichText::new("No rows: no code is called as its attributes change.").weak());
    }
    let all_functions = table.functions.clone();
    for row in table.rows.iter_mut() {
        let key = format!("{salt}.{}", row.attribute);
        let change = table.observable.iter().find(|observable| observable.attribute == row.attribute).map(|observable| observable.change.clone());
        ui.horizontal_wrapped(|line| {
            let hover = match &change {
                Some(change) => format!("Its function is called at every change of `{}`, given the old and new value as a {change}", row.attribute),
                None => format!("A row on `{}`", row.attribute),
            };
            line.label(egui::RichText::new(&row.attribute).monospace().strong()).on_hover_text(hover);
            line.label(egui::RichText::new(row.source()).weak().small());
            if row.calls()
                && let Some(breaks) = breaks.as_deref_mut()
            {
                row_break(line, breaks, &row.attribute);
            }
            match &row.applies {
                Applies::Inherited(class) => {
                    if line.small_button("Off").on_hover_text(format!("Switch class {class}'s row off for this one alone. Rows its classes add later still apply")).clicked() {
                        asked = row.switch_off();
                    }
                }
                Applies::Replaces(class) | Applies::Off(class) => {
                    if line.small_button("Restore").on_hover_text(format!("Take class {class}'s row on `{}` back", row.attribute)).clicked() {
                        asked = row.restore();
                    }
                }
                Applies::Own => {
                    if line.small_button("\u{00d7}").on_hover_text(format!("Take the row on `{}` out", row.attribute)).clicked() {
                        asked = row.restore();
                    }
                }
            }
        });
        if row.calls() {
            ui.indent(("row", &key), |fields| {
                let commit = hook_fields(fields, &mut row.code, &key);
                // A function the file names that takes another change, or none.
                let takes = |function: &crabsim_ui::attributes::CodeFunction| change.is_none() || function.observes == change;
                if all_functions.iter().any(|function| function.function == row.code.function && !takes(function)) {
                    let wants = change.as_deref().unwrap_or("change");
                    fields.colored_label(c32(pal().problem), format!("`{}` doesn't take the {wants} a row on `{}` gives.", row.code.function, row.attribute));
                }
                if row.code.functions.is_empty() {
                    fields.label(egui::RichText::new(no_function_words(change.as_deref())).weak());
                }
                if row.waiting() {
                    match row.apply() {
                        Ok(change) => {
                            let hover = match row.class() {
                                Some(class) if matches!(row.applies, Applies::Inherited(_)) => format!("Saves it as this one's own row, in place of class {class}'s"),
                                _ => "Saves the row to the model file".to_string(),
                            };
                            let apply = fields.small_button("Apply").on_hover_text(hover);
                            if commit || apply.clicked() {
                                asked = Some(change);
                            }
                        }
                        Err(problem) => {
                            fields.colored_label(c32(pal().problem), problem);
                        }
                    }
                }
            });
        }
        if let Some(problem) = &row.problem {
            ui.colored_label(c32(pal().problem), problem);
        }
    }
    let mut cancel = false;
    if let Some(new) = table.adding.as_mut() {
        let key = format!("{salt}.new");
        let change = table.observable.iter().find(|observable| observable.attribute == new.attribute).map(|observable| observable.change.clone());
        ui.horizontal_wrapped(|line| {
            line.label(egui::RichText::new(&new.attribute).monospace().strong());
            line.label(egui::RichText::new("new row").weak().small());
            cancel = line.small_button("Cancel").on_hover_text("Give up this row").clicked();
        });
        ui.indent(("row", &key), |fields| {
            let commit = hook_fields(fields, &mut new.code, &key);
            if new.code.functions.is_empty() {
                fields.label(egui::RichText::new(no_function_words(change.as_deref())).weak());
            }
            if new.code.is_set() {
                match new.apply() {
                    Ok(change) => {
                        let apply = fields.small_button("Apply").on_hover_text("Saves the row to the model file");
                        if commit || apply.clicked() {
                            asked = Some(change);
                        }
                    }
                    Err(problem) => {
                        fields.colored_label(c32(pal().problem), problem);
                    }
                }
            }
        });
    } else {
        if !table.addable().is_empty() {
            let hover = "Another attribute to observe, its function called at every change of it. Type to narrow the list";
            let field = PickField { value: "", shown: "", hint: "Add a row", hover, width: 180.0, height: 0.0, focus: None };
            let chosen = pick_field(ui, ("observe", salt), &field, || {
                Arc::new(table.addable().into_iter().map(|observable| Offered::new(observable.attribute.clone(), observable.change.clone())).collect())
            });
            if let Some(attribute) = chosen {
                table.add(&attribute);
            }
        }
    }
    if cancel {
        table.adding = None;
    }
    asked
}

/// What a row says when no function in `code/` takes its change.
fn no_function_words(change: Option<&str>) -> String {
    let change = change.unwrap_or("Change<T>");
    format!("No function in the models folder's code/ takes a {change}. Declare one with a parameter such as `change: {change}`, and build it.")
}

/// An observer's rows as they show during a run: each attribute, its function and `with`, where
/// it comes from and, in an object window, its breakpoint.
fn observer_rows_shown(ui: &mut egui::Ui, table: &crabsim_ui::observer::ObserverTable, mut breaks: Option<&mut RowBreaks>) {
    for row in &table.rows {
        ui.horizontal_wrapped(|line| {
            line.label(egui::RichText::new(&row.attribute).monospace().strong());
            line.label(crabsim_ui::observer::row_words(&row.given));
            line.label(egui::RichText::new(row.source()).weak().small());
            if row.calls()
                && let Some(breaks) = breaks.as_deref_mut()
            {
                row_break(line, breaks, &row.attribute);
            }
        });
    }
}

/// A row's breakpoint: halt the run each time it is called.
fn row_break(ui: &mut egui::Ui, breaks: &mut RowBreaks, attribute: &str) {
    let mut on = breaks.on.iter().any(|row| row == attribute);
    let hint = format!("Halt the run each time the row on `{attribute}` is called, with the call done and the full state there");
    if ui.checkbox(&mut on, "halt").on_hover_text(hint).changed() {
        breaks.toggled = Some((attribute.to_string(), on));
    }
}

/// The colour of something written on the canvas, which `crabsim-top-view` names.
fn written([r, g, b]: [u8; 3]) -> egui::Color32 {
    egui::Color32::from_rgb(r, g, b)
}

/// Each object's name under it, and counts of MUs where they aren't drawn, `text_size` pixels
/// tall, clipped to the canvas.
fn labels(ctx: &egui::Context, view: &ViewState, camera: &ViewCamera, canvas: egui::Rect, text_size: f32, shown: Labels) {
    let annotations = shown.shows_annotations();
    // Under every window, such as the help on states, as the canvas itself is.
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("labels"))).with_clip_rect(canvas);
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    for object in view.objects().iter().filter(|object| shown.shows_name(object.kind)) {
        let floor = Point { x: object.centre.x, y: object.lowest() };
        let at = camera.to_screen(floor, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32 + text_size / 4.0);
        let font = egui::FontId::proportional(text_size);
        painter.text(at, egui::Align2::CENTER_TOP, &object.name, font, written(crabsim_top_view::look::NAME));
    }
    // Along each conveyor, its rises, helices and heights, smaller than names, when annotations
    // are shown.
    for (floor, text) in view.top().path_labels().into_iter().filter(|_| annotations) {
        let at = camera.to_screen(floor, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32);
        painter.text(at, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(text_size * 0.85), written(crabsim_top_view::look::PATH_LABEL));
    }
    // Beside each cross conveyor's exit side, the destinations MUs turn there for.
    for (floor, text) in view.top().exit_labels().into_iter().filter(|_| annotations) {
        let at = camera.to_screen(floor, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32);
        painter.text(at, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(text_size * 0.85), written(crabsim_top_view::look::EXIT_LABEL));
    }
    // In the outline of an object whose class can't be worked out, that class's name, cut to fit.
    for (id, why) in view.placeholders() {
        let object = &view.objects()[*id as usize];
        let at = camera.to_screen(object.centre, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32);
        let room = (object.half_extent().x * 2.0 * camera.pixels_per_metre) as f32 - 6.0;
        let mut job = egui::text::LayoutJob::simple_singleline(own_name(placeholder_label(why)).to_string(), egui::FontId::proportional(text_size * 0.85), egui::Color32::LIGHT_GRAY);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(text_size));
        let words = painter.layout_job(job);
        painter.galley(at - words.size() / 2.0, words, egui::Color32::LIGHT_GRAY);
    }
    // Where MUs can't be followed, each holder shows how many it holds, in its middle.
    for (id, count) in view.counts(camera) {
        let at = camera.to_screen(view.objects()[id as usize].centre, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32);
        let font = egui::FontId::proportional(text_size);
        let ink = theme::ink_on(theme::from_floats(rgb(view.shade(id))));
        painter.text(at, egui::Align2::CENTER_CENTER, count.to_string(), font, egui::Color32::from_rgb(ink[0], ink[1], ink[2]));
    }
}

/// When the egui contexts want their next frame, read from their output before bevy_egui takes it.
#[derive(Resource, Default)]
struct EguiRepaint(Repaint);

/// Wakes the window when egui wants a frame later, such as for a text cursor's blink.
#[derive(Resource)]
struct RepaintAlarm(Alarm);

fn set_the_repaint_alarm(mut commands: Commands, proxy: Res<EventLoopProxyWrapper>) {
    let proxy = (**proxy).clone();
    commands.insert_resource(RepaintAlarm(Alarm::new(move || proxy.send_event(WinitUserEvent::WakeUp).is_ok())));
}

/// Reads when each egui context, the main window's and the chat's and Status window's, wants its
/// next frame.
fn read_egui_repaints(outputs: Query<&EguiFullOutput>, mut repaint: ResMut<EguiRepaint>) {
    let delays = outputs.iter().filter_map(|output| output.0.as_ref()).flat_map(|output| output.viewport_output.values().map(|viewport| viewport.repaint_delay));
    repaint.0 = crabsim_ui::pace::soonest(delays);
}

/// bevy_egui asks for a redraw at once whenever egui wants a frame, however much later, and Bevy
/// draws one at once: a blinking cursor in a field, the chat's above all, had the window drawing
/// thousands of frames a second (`crabsim_ui::pace`). So unless egui wants a frame now, its redraw
/// goes, and the alarm wakes the window when egui wants it. Only bevy_egui asks for redraws here:
/// crabsim's own threads wake the window with `WinitUserEvent::WakeUp`.
fn honour_egui_repaints(repaint: Res<EguiRepaint>, mut redraws: ResMut<Messages<RequestRedraw>>, alarm: Option<Res<RepaintAlarm>>) {
    match repaint.0 {
        Repaint::Now => {}
        Repaint::After(delay) => {
            redraws.clear();
            if let Some(alarm) = alarm {
                alarm.0.ask(std::time::Instant::now() + delay);
            }
        }
        Repaint::Never => redraws.clear(),
    }
}

/// A spinner that turns a step a `SPINNER_FRAME`, asking for its next frame then rather than at
/// once, as egui's `Spinner` does: drawn as egui draws it, about ten steps a second rather than
/// sixty while an agent works.
fn spinner(ui: &mut egui::Ui) -> egui::Response {
    let size = ui.style().spacing.interact_size.y;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.ctx().request_repaint_after(SPINNER_FRAME);
        let radius = rect.height().min(rect.width()) / 2.0 - 2.0;
        let points = (radius.round() as u32).clamp(8, 128);
        let time = ui.input(|input| input.time);
        let start = time * std::f64::consts::TAU;
        let end = start + 240f64.to_radians() * time.sin();
        let line = (0..points)
            .map(|point| {
                let (sin, cos) = egui::emath::lerp(start..=end, point as f64 / points as f64).sin_cos();
                rect.center() + radius * egui::vec2(cos as f32, sin as f32)
            })
            .collect();
        ui.painter().add(egui::Shape::line(line, egui::Stroke::new(3.0, ui.visuals().strong_text_color())));
    }
    response
}

/// No two frames begin less than `FRAME_INTERVAL` apart, whatever asks for them: a spinner, egui's
/// animations, or the chat's agent waking the window for every line it sends. Vsync doesn't cap
/// them on the owner's PC.
fn cap_frames(mut frames: Local<Frames>) {
    let wait = frames.wait_before(std::time::Instant::now());
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
}

/// Draws a steady stream of frames while anything can change, and otherwise only on input, so a
/// halted window costs nothing. Asking for vsync didn't cap the frame rate on the owner's PC, so
/// the stream is capped here, and input still draws a frame at once.
fn pace_frames(ui: Res<Ui>, mut winit: ResMut<WinitSettings>, mut streaming: Local<bool>) {
    let wanted = ui.view.wants_frames(ui.clock.elapsed());
    if wanted != *streaming {
        *streaming = wanted;
        *winit = if wanted {
            let frame = UpdateMode::reactive(FRAME_INTERVAL);
            WinitSettings { focused_mode: frame, unfocused_mode: frame }
        } else {
            WinitSettings::desktop_app()
        };
    }
}

/// The chat panel's width to start with, and the narrowest and widest it may be dragged to.
const CHAT_WIDTH: f32 = 380.0;
const CHAT_NARROWEST: f32 = 280.0;
const CHAT_WIDEST: f32 = 760.0;

/// The least the canvas keeps beside the chat, the tabs and the models list.
const CANVAS_LEAST: f32 = 200.0;

/// What the chat panel asks for.
enum ChatAsk {
    /// The user's message, with the open model and the selection that go with it.
    Send(String, crabsim_chat::Attached),
    /// Selects the object named on the canvas, from a link in the agent's message.
    Select(String),
    /// Shows a run in the Runs tab, from a link in the agent's message or a run's tool call.
    OpenRun(String),
    Stop,
    /// Takes back the message kept at a place in the queue, not sent to the agent yet.
    Withdraw(usize),
    Answer(usize, usize),
    /// The user's answer on the request card at a place, with the comment typed on it.
    AnswerCard(usize, crabsim_chat::Answer, String),
    /// Opens the Status window at a request, by its model file and id (spec issue 172, PR 4).
    OpenStatus(String, String),
    Mode(String),
    Setting(String, String),
    Hide,
    /// Unfolds the chat from its strip (spec issue 297, PR 5).
    Unfold,
    /// Take or Release on the open model, from the header (spec issue 297, PR 5).
    Claim(EditAction),
    /// Pops the chat out into a window of its own (spec issue 174, PR 4).
    PopOut,
    /// Docks the popped-out chat back beside the tabs, as closing its window does.
    Dock,
    /// Esc in the popped-out chat's field: the keys go back to the canvas, in the main window.
    GiveBack,
    Restart,
    /// Runs the login on the card at a place, by the login's id.
    LogIn(usize, String),
    /// The user ran the login the card showed in a terminal of their own.
    LoggedIn,
    /// Asks the user to agree to installing the registry's agent, by its id.
    Consent(String),
    /// Asks the user to agree to the update the registry offers.
    Update,
    CancelConsent,
    Install(Box<crabsim_chat::install::Plan>),
    CancelInstall,
    /// Starts an agent given as a command line.
    RunCommand(String),
    /// Starts the registry's agent installed already, by its id, as it is installed.
    UseAgent(String),
    /// Ends the conversation and starts it again with the agent profile named (ADR 0035).
    Profile(String),
    /// Ends the conversation and shows the agents to choose from.
    ChangeAgent,
    ReadRegistry,
    /// The header's Conversations button: the earlier conversations across the chat, or back.
    Conversations,
    /// Folds the conversations sidebar to a strip, or opens it again.
    Fold,
    /// Opens an earlier conversation, by the agent's id (spec issue 174, PR 5).
    OpenEarlier(String),
    NewConversation,
    /// Shows more earlier conversations, asking the agent for its next page if needed.
    MoreConversations,
    /// The header's Context button, for an agent that lists no conversations: the sidebar or none.
    Sidebar,
    /// Folds the sidebar's Context section, or opens it.
    FoldContext,
    /// Asks the agent for its own breakdown of its context (spec issue 174, PR 6).
    Breakdown,
}

/// Opens the chat: the first time, its agent starts (ADR 0031).
fn open_the_chat(ui: &mut Ui) {
    if let Some(waker) = ui.waker.clone() {
        ui.workspace.open_chat(waker);
    }
}

/// Stops the agent's turn, the messages that waited for it going back into the chat's field.
fn stop_the_agent(ui: &mut Ui) {
    if let Some(chat) = ui.workspace.chat_mut() {
        let back = chat.cancel();
        ui.chat.give_back(back);
    }
}

/// Says why something asked of the chat wasn't done: in the main window's strip of notices, and in
/// the chat too while that is out in a window of its own, perhaps on another screen.
fn chat_refused(ui: &mut Ui, why: String) {
    ui.chat.refuse(&why);
    ui.build_error = Some(why);
}

fn chat_asked(ctx: &egui::Context, ui: &mut Ui, asked: ChatAsk) {
    ui.chat.refused = None;
    match asked {
        ChatAsk::Stop => stop_the_agent(ui),
        ChatAsk::Withdraw(at) => {
            if let Some(back) = ui.workspace.chat_mut().and_then(|chat| chat.withdraw(at)) {
                ui.chat.give_back(back);
                ui.chat.want_keyboard();
            }
        }
        ChatAsk::Hide => {
            ui.chat.toggle();
        }
        ChatAsk::Unfold => {
            ui.chat.open();
            open_the_chat(ui);
            ui.chat.want_keyboard();
        }
        ChatAsk::Claim(action) => editors_asked(ui, action),
        ChatAsk::PopOut => {
            ui.chat.pop_out();
            ui.chat.want_keyboard();
        }
        ChatAsk::Dock => {
            ui.chat.dock();
            ui.chat.want_keyboard();
        }
        ChatAsk::GiveBack => ui.main_wanted = true,
        ChatAsk::Restart => {
            if let Some(waker) = ui.waker.clone() {
                ui.workspace.restart_chat(waker);
            }
            ui.chat.comments.clear();
            ui.chat.want_keyboard();
        }
        ChatAsk::Select(name) => {
            if let Some(id) = ui.view.objects().iter().find(|object| object.name == name).map(|object| object.id) {
                ui.view.select(Some(id));
                if let Some(camera) = ui.camera.as_mut() {
                    camera.centre = ui.view.objects()[id as usize].centre;
                    ui.camera_moved = true;
                }
            }
        }
        ChatAsk::OpenRun(run) => open_run(ui, &run),
        ChatAsk::OpenStatus(path, request) => {
            open_status(ui);
            ui.status_tab.open_at(&request);
            if ui.workspace.opened() != Some(path.as_str()) {
                ui.status_tab.say(format!("{request} is in {path}, which isn't the model open here: open it from the Models list"));
            }
        }
        ChatAsk::AnswerCard(at, answer, comment) => {
            // One answer at a time: a second press while the first is being saved is the same one.
            if ui.chat.answering.is_none()
                && let Ok(answered) = ui.workspace.card_answer(at, answer, Some(&comment))
            {
                ui.chat.answering = Some(at);
                let saved = answered.clone();
                save_change(ui, "The answer in the chat", false, move |workspace| workspace.save_card_answer(&saved), move |ui, done| {
                    ui.chat.answering = None;
                    // Refused, the card says why and keeps what was typed.
                    if ui.workspace.card_answered(&answered, done).is_ok() {
                        ui.chat.comments.remove(&at);
                    }
                });
            }
        }
        // Agents from the registry and their logins (spec issue 174, PR 3).
        ChatAsk::LogIn(at, id) => {
            // Refused only for a card or login the conversation no longer has.
            let _ = ui.workspace.log_in(at, &id);
        }
        ChatAsk::LoggedIn => ui.workspace.logged_in(),
        ChatAsk::Consent(id) => ui.chat.consent = ui.workspace.chat_agent().plan(&id).ok(),
        ChatAsk::Update => ui.chat.consent = ui.workspace.chat_agent().update().cloned(),
        ChatAsk::CancelConsent => ui.chat.consent = None,
        ChatAsk::Install(plan) => {
            ui.chat.consent = None;
            ui.chat.comments.clear();
            ui.workspace.install_agent(*plan);
        }
        ChatAsk::CancelInstall => ui.workspace.chat_agent_mut().cancel_install(),
        ChatAsk::RunCommand(line) => match ui.workspace.run_agent_command(&line) {
            Ok(()) => {
                ui.chat.command.clear();
                ui.chat.command_refused = None;
                ui.chat.comments.clear();
                ui.chat.want_keyboard();
            }
            Err(why) => ui.chat.command_refused = Some(why),
        },
        ChatAsk::UseAgent(id) => {
            if ui.workspace.use_agent(&id).is_ok() {
                ui.chat.comments.clear();
                ui.chat.want_keyboard();
            }
        }
        ChatAsk::Profile(name) => {
            if let Some(waker) = ui.waker.clone()
                && let Err(why) = ui.workspace.set_profile(&name, waker) {
                    chat_refused(ui, why);
                }
            ui.servers.read_again();
            ui.chat.comments.clear();
            ui.chat.want_keyboard();
        }
        ChatAsk::ChangeAgent => {
            ui.workspace.change_agent();
            ui.chat.comments.clear();
            ui.chat.consent = None;
        }
        ChatAsk::ReadRegistry => ui.workspace.chat_agent_mut().read_registry(true),
        ChatAsk::Conversations => ui.chat.toggle_list(),
        ChatAsk::Sidebar => ui.chat.toggle_sidebar(),
        ChatAsk::FoldContext => ui.chat.fold_context(),
        ChatAsk::Fold => ui.chat.fold(),
        ChatAsk::OpenEarlier(id) => {
            // While the agent works the list offers none, so what is refused here has a reason to say.
            match ui.workspace.open_earlier(&id) {
                Ok(()) => {
                    ui.chat.chose_conversation();
                    ui.chat.want_keyboard();
                }
                Err(why) => chat_refused(ui, why),
            }
        }
        ChatAsk::NewConversation => match ui.workspace.new_conversation() {
            Ok(()) => {
                ui.chat.chose_conversation();
                ui.chat.want_keyboard();
            }
            Err(why) => chat_refused(ui, why),
        },
        ChatAsk::MoreConversations => {
            let shown = ui.chat.listed.max(crabsim_ui::chat::LISTED);
            ui.chat.listed = shown + crabsim_ui::chat::LISTED;
            if let Some(chat) = ui.workspace.chat_mut()
                && chat.conversation().earlier().len() < shown + crabsim_ui::chat::LISTED
            {
                chat.list_more();
            }
        }
        asked => {
            let Some(chat) = ui.workspace.chat_mut() else { return };
            match asked {
                ChatAsk::Send(text, attached) => {
                    chat.send_attached(&text, &attached);
                }
                ChatAsk::Answer(at, choice) => {
                    let _ = chat.answer(at, choice);
                }
                ChatAsk::Mode(mode) => chat.set_mode(&mode),
                ChatAsk::Breakdown => {
                    let _ = chat.ask_breakdown();
                }
                ChatAsk::Setting(id, value) => chat.set_setting(&id, &value),
                _ => {}
            }
        }
    }
    ctx.request_repaint();
}

/// One of the user's controls on who holds a model, from Settings or the chat's header. Taking
/// the open model from an agent asks first, naming it, its goal and what it's doing.
fn editors_asked(ui: &mut Ui, action: EditAction) {
    let shown = ui.editors.as_ref().and_then(|editors| editors.as_ref().ok()).cloned().unwrap_or_default();
    let holder = ui.workspace.opened().and_then(|path| shown.agent_holding(path)).cloned();
    match (action, holder) {
        (EditAction::Take, Some(agent)) => ui.confirm_take = Some((agent, shown)),
        (action, _) => act_on_editors(ui, shown, action),
    }
}

/// The width of the chat's strip, folded.
const CHAT_STRIP: f32 = 44.0;

/// The chat folded at the window's right edge (spec issue 297, PR 5): a strip with a speech
/// bubble, a dot while the agent works or waits for an answer, and the agent's name down it. A
/// click unfolds it, as `C` and `t9` do.
fn chat_strip(root: &mut egui::Ui, workspace: &Workspace) -> Option<ChatAsk> {
    let conversation = workspace.chat().map(|chat| chat.conversation());
    let name = conversation.and_then(|conversation| conversation.header().agent.clone()).unwrap_or_else(|| "Chat".to_string());
    let working = conversation.is_some_and(|conversation| conversation.working());
    let waiting = conversation.is_some_and(|conversation| !conversation.open_permissions().is_empty() || !conversation.waiting_cards().is_empty());
    egui::Panel::right("chat strip")
        .exact_size(CHAT_STRIP)
        .resizable(false)
        .frame(egui::Frame::new().fill(c32(pal().window)))
        .show(root, |strip| {
            let rect = strip.max_rect();
            let response = strip.interact(rect, egui::Id::new("chat strip"), egui::Sense::click());
            let painter = strip.painter();
            if response.hovered() {
                painter.rect_filled(rect, 0.0, c32(pal().hover));
            }
            let colour = c32(if response.hovered() { pal().text } else { pal().muted });
            // A speech bubble.
            let centre = egui::pos2(rect.center().x, rect.top() + 26.0);
            let bubble = egui::Rect::from_center_size(centre, egui::vec2(20.0, 14.0));
            painter.rect_stroke(bubble, 4.0, egui::Stroke::new(1.6, colour), egui::StrokeKind::Middle);
            painter.add(egui::Shape::convex_polygon(
                vec![egui::pos2(centre.x - 5.0, bubble.bottom()), egui::pos2(centre.x - 1.0, bubble.bottom()), egui::pos2(centre.x - 6.0, bubble.bottom() + 5.0)],
                colour,
                egui::Stroke::NONE,
            ));
            // Working, in the accent, or waiting for the user's answer, in the note's colour.
            let (dot, state) = if waiting {
                (Some(pal().note), "waits for your answer")
            } else if working {
                (Some(pal().accent), "is working")
            } else {
                (None, "is ready")
            };
            if let Some(dot) = dot {
                painter.circle_filled(egui::pos2(bubble.right() + 1.0, bubble.top() - 1.0), 4.0, c32(dot));
            }
            // The agent's name down the strip.
            let galley = strip.painter().layout_no_wrap(name.clone(), egui::FontId::proportional(theme::TEXT_SIZE), colour);
            let at = egui::pos2(rect.center().x + galley.size().y / 2.0, rect.top() + 52.0);
            painter.add(egui::epaint::TextShape::new(at, galley, colour).with_angle(std::f32::consts::FRAC_PI_2));
            response.on_hover_text(format!("{name} {state}. Click to unfold the chat (C).")).clicked().then_some(ChatAsk::Unfold)
        })
        .inner
}

/// The chat in the main window: docked at its right edge while it shows and isn't out in a window
/// of its own, and otherwise nothing, so the canvas has the chat's width (spec issue 174, PR 4).
fn docked_chat(root: &mut egui::Ui, workspace: &Workspace, selected: &[String], state: &mut ChatPanel, markdown: &mut egui_commonmark::CommonMarkCache) -> Option<ChatAsk> {
    if state.docked() {
        return chat_side_panel(root, workspace, selected, state, markdown);
    }
    // Folded while docked, a strip at the window's edge.
    if !state.shown() && !state.out() {
        state.had_keyboard = false;
        return chat_strip(root, workspace);
    }
    // Out, the chat's own window keeps track of its field.
    if !state.window_open() {
        state.had_keyboard = false;
    }
    None
}

/// The chat popped out, filling a window of its own: drawn as docked, with Dock for Pop out. Esc in
/// its field stops the agent while it works, the cursor staying, and otherwise gives the keys back
/// to the canvas, in the main window.
fn chat_in_window(root: &mut egui::Ui, workspace: &Workspace, selected: &[String], state: &mut ChatPanel, markdown: &mut egui_commonmark::CommonMarkCache) -> Option<ChatAsk> {
    let mut escaped = None;
    if state.had_keyboard && root.input(|input| input.key_pressed(egui::Key::Escape)) {
        let working = workspace.chat().is_some_and(|chat| chat.conversation().working());
        escaped = Some(match ChatPanel::escape(working) {
            Escape::Stop => {
                state.want_keyboard();
                ChatAsk::Stop
            }
            Escape::GiveBack => ChatAsk::GiveBack,
        });
    }
    // The strip the main window has for it, which may be on another screen.
    if let Some(why) = &state.refused {
        egui::Panel::top("chat refused").frame(egui::Frame::new().fill(c32(pal().panel))).show(root, |strip| {
            notice(strip, pal().notices.error, |row| error_banner(row, why, false));
        });
    }
    let drawn = egui::CentralPanel::default().show(root, |panel| within_width(panel, |inside| chat_panel(inside, workspace, selected, state, markdown))).inner;
    drawn.or(escaped)
}

/// The chat's header's buttons for where it shows, right to left: Hide, then Pop out while docked
/// or Dock while out.
fn where_the_chat_shows(row: &mut egui::Ui, state: &ChatPanel, asked: &mut Option<ChatAsk>) {
    if row.button("Hide").on_hover_text("Hides the chat, the conversation going on (C)").clicked() {
        *asked = Some(ChatAsk::Hide);
    }
    if state.out() {
        if row.button("Dock").on_hover_text("Docks the chat back beside the tabs, as closing this window does").clicked() {
            *asked = Some(ChatAsk::Dock);
        }
    } else if row.button("Pop out").on_hover_text("Moves the chat into a window of its own, for a second screen; closing that window docks it back").clicked() {
        *asked = Some(ChatAsk::PopOut);
    }
}

/// The chat docked at the window's right edge, resizable, added before the tabs and the models
/// list. It never takes the canvas's last `CANVAS_LEAST`: egui grows a panel to fit what it holds,
/// up to its widest, and keeps that width.
fn chat_side_panel(root: &mut egui::Ui, workspace: &Workspace, selected: &[String], state: &mut ChatPanel, markdown: &mut egui_commonmark::CommonMarkCache) -> Option<ChatAsk> {
    let widest = (root.available_width() - RAIL_WIDTH - LeftPanel::MOST - CANVAS_LEAST).clamp(CHAT_NARROWEST, CHAT_WIDEST);
    egui::Panel::right("chat")
        .resizable(true)
        .default_size(CHAT_WIDTH)
        .size_range(CHAT_NARROWEST..=widest)
        .show(root, |panel| within_width(panel, |inside| chat_panel(inside, workspace, selected, state, markdown)))
        .inner
}

/// Draws `add` in a child exactly `panel`'s width, which `panel` reports whatever `add` draws:
/// egui keeps an overflowing right panel's right edge and moves its left edge, so a panel beside
/// it would be placed over what overflows, as the tabs were over the chat's left side. What
/// overflows is clipped at the panel's edge instead.
fn within_width<R>(panel: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rect = panel.max_rect();
    let mut inside = panel.new_child(egui::UiBuilder::new().id_salt("within width").max_rect(rect).layout(*panel.layout()));
    let added = add(&mut inside);
    panel.expand_to_include_rect(rect);
    added
}

/// The chat: its header with the agent's mode, settings and context, the conversation, and the
/// field to write in, at the foot.
fn chat_panel(panel: &mut egui::Ui, workspace: &Workspace, selected: &[String], state: &mut ChatPanel, markdown: &mut egui_commonmark::CommonMarkCache) -> Option<ChatAsk> {
    let mut asked = None;
    // `t9`, a Stop or a new agent, in whichever window draws the chat.
    if state.take_keyboard_wish() {
        want_focus(panel.ctx(), "chat");
    }
    let agent = workspace.chat_agent();
    if agent.choosing().is_some() || agent.installing().is_some() {
        state.had_keyboard = false;
        return agent_picker(panel, agent, state);
    }
    let Some(chat) = workspace.chat() else {
        state.had_keyboard = false;
        panel.horizontal(|row| {
            row.strong("Chat");
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                where_the_chat_shows(row, state, &mut asked);
                if workspace.profile_refused().is_some() {
                    profile_menu(row, workspace, &mut asked);
                }
            });
        });
        match workspace.profile_refused() {
            Some(why) => panel.add(egui::Label::new(egui::RichText::new(why).color(c32(pal().problem))).wrap()),
            None => panel.label("The chat needs a models folder for its agent to work in."),
        };
        return asked;
    };
    let conversation = chat.conversation();
    let header = conversation.header();
    let working = conversation.working();
    let ended = matches!(conversation.phase(), Phase::Ended(_));
    // Another conversation shows: what was kept by an entry's place goes.
    state.follow(conversation.generation());
    panel.add_space(4.0);
    panel.horizontal(|row| {
        let name = header.agent.clone().unwrap_or_else(|| "Starting the agent".to_string());
        // The buttons first, from the right, and the agent's name in what room is left, cut short
        // with all of it on hover, so the two never overlap at 14 points.
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            where_the_chat_shows(row, state, &mut asked);
            if conversation.lists_earlier() {
                let across = state.list() == crabsim_ui::chat::List::Across;
                let hover = if across { "Back to the conversation, the list in the sidebar" } else { "Your earlier conversations in this models folder, to carry one on, and a new one, with what fills the agent's context beside the conversation" };
                if row.selectable_label(across, "Conversations").on_hover_text(hover).clicked() {
                    asked = Some(ChatAsk::Conversations);
                }
            } else if header.context.is_some() {
                let side = state.list() == crabsim_ui::chat::List::Side;
                if row.selectable_label(side, "Context").on_hover_text("What fills the agent's context, in a sidebar beside the conversation").clicked() {
                    asked = Some(ChatAsk::Sidebar);
                }
            }
            if agent.home().is_some() && row.button("Change agent").on_hover_text("Ends this conversation and shows the agents to choose from").clicked() {
                asked = Some(ChatAsk::ChangeAgent);
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(&name).strong()).truncate())
                    .on_hover_text(format!("{name}, started with: {}", workspace.agent_line()));
            });
        });
    });
    if let Some(title) = &header.title {
        panel.weak(title);
    }
    // Who holds the open model, with Take or Release (spec issue 297, PR 5).
    if let (Some(path), Some((words, action))) = (workspace.opened(), &state.holder) {
        panel.horizontal(|row| {
            let (button, hint) = match action {
                EditAction::Release => ("Release", "Let go of it, giving a paused claim back to its agent"),
                _ => ("Take", "Hold this model until you release it; an agent's claim is paused until then"),
            };
            if row.small_button(button).on_hover_text(hint).clicked() {
                asked = Some(ChatAsk::Claim(action.clone()));
            }
            row.add(egui::Label::new(egui::RichText::new(format!("{path}: {words}")).weak()).truncate());
        });
    }
    // An update is offered, never installed without the user (spec issue 174, PR 3).
    if let Some(update) = agent.update().filter(|_| state.consent.is_none()) {
        panel.horizontal_wrapped(|row| {
            row.weak(format!("{} {} is in the ACP registry.", update.name, update.version));
            if row.button("Update").on_hover_text("Asks before installing it; the conversation then starts again with it").clicked() {
                asked = Some(ChatAsk::Update);
            }
        });
    }
    if let Some(plan) = &state.consent
        && let Some(consent) = consent_card(panel, plan, true)
    {
        return Some(consent);
    }
    panel.horizontal_wrapped(|row| {
        // The agent profile first, wrapping with the agent's own settings (ADR 0035).
        new_row_unless_fits(row, workspace.profile());
        profile_menu(row, workspace, &mut asked);
        if !header.modes.is_empty() {
            let current = header.modes.iter().find(|mode| Some(&mode.value) == header.mode.as_ref()).map_or_else(|| header.mode.clone().unwrap_or_default(), |mode| mode.name.clone());
            new_row_unless_fits(row, &current);
            egui::ComboBox::from_id_salt("chat mode").selected_text(current).show_ui(row, |menu| {
                for mode in &header.modes {
                    if menu.selectable_label(Some(&mode.value) == header.mode.as_ref(), &mode.name).on_hover_text(&mode.description).clicked() {
                        asked = Some(ChatAsk::Mode(mode.value.clone()));
                    }
                }
            })
            .response
            .on_hover_text("The agent's mode, its own: how much it asks before acting");
        }
        // Claude Code's adapter offers its permission mode twice, as its modes and as a setting
        // of category mode: one menu is enough.
        for setting in header.settings.iter().filter(|setting| header.modes.is_empty() || setting.category != "mode") {
            let current = setting.items.iter().find(|item| item.value == setting.current).map_or_else(|| setting.current.clone(), |item| item.name.clone());
            new_row_unless_fits(row, &current);
            egui::ComboBox::from_id_salt(("chat setting", &setting.id)).selected_text(current).show_ui(row, |menu| {
                for item in &setting.items {
                    if menu.selectable_label(item.value == setting.current, &item.name).on_hover_text(&item.description).clicked() {
                        asked = Some(ChatAsk::Setting(setting.id.clone(), item.value.clone()));
                    }
                }
            })
            .response
            .on_hover_text(format!("The agent's {}", setting.name.to_lowercase()));
        }
        if let Some(context) = &header.context {
            let hint = match &context.cost {
                Some(cost) => format!("How much of the agent's context this conversation takes, crabsim's tool list included. The agent's estimate of the cost so far: {cost}"),
                None => "How much of the agent's context this conversation takes, crabsim's tool list included".to_string(),
            };
            row.label(context.text()).on_hover_text(hint);
        }
    });
    panel.separator();
    let lists = conversation.lists_earlier();
    if state.list() == crabsim_ui::chat::List::Side && (lists || header.context.is_some()) {
        conversations_sidebar(panel, conversation, state, markdown, &mut asked);
    }
    egui::Panel::bottom("chat field").show(panel, |foot| {
        foot.add_space(4.0);
        // What the agent hasn't been sent yet, each with Cancel, which puts it back in the field:
        // once sent, only Stop takes it back, with the whole turn.
        let when = if conversation.steers_at_next_step() { "Goes to the agent at its next step" } else { "Waits for the agent's turn to end" };
        for (at, waiting) in conversation.queued().iter().enumerate() {
            foot.horizontal_wrapped(|row| {
                if row.small_button("Cancel").on_hover_text("Takes this message back before the agent is sent it, and puts it in the field").clicked() {
                    asked = Some(ChatAsk::Withdraw(at));
                }
                row.weak(format!("{when}: {waiting}"));
            });
        }
        // Enter sends, taken before the field would read it; Shift+Enter starts a new line, so
        // only an Enter with no modifier is taken (`consume_key` would take Shift+Enter too).
        // Once the agent has ended, Enter sends nothing and what was written stays.
        // What goes with the message: the open model and the selection, as chips to take off.
        let attached = state.attached(workspace.opened(), selected);
        if !attached.is_empty() {
            foot.horizontal_wrapped(|row| {
                row.weak("With");
                for chip in attached.model.iter().chain(&attached.objects) {
                    if row.small_button(format!("{chip} \u{d7}")).on_hover_text("Goes with your message, so the agent knows what you mean. Click to leave it off this message").clicked() {
                        state.take_off(chip);
                    }
                }
            });
        }
        // `@` offers the open model's objects by name; Tab or a click writes the first or the one.
        state.links.names(workspace.file_hash(), || workspace.model().instances.iter().map(|instance| instance.name.clone()).collect());
        let offered = state.at_candidates(state.links.cached());
        // `/` at the start offers the agent's own commands, such as Copilot's `/model`, the same way.
        let commands = state.slash_candidates(&header.commands);
        let mut completed = false;
        if state.had_keyboard && !(offered.is_empty() && commands.is_empty()) && foot.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
            match (offered.first(), commands.first()) {
                (Some(name), _) => state.complete_at(name),
                (None, Some(command)) => state.complete_slash(&command.name),
                (None, None) => {}
            }
            completed = true;
        }
        if state.had_keyboard && foot.input_mut(plain_enter) && !ended {
            asked = state.take_draft().map(|text| ChatAsk::Send(text, attached.clone())).or(asked.take());
        }
        let hint = if ended {
            "The agent ended: what you write waits until you start it again"
        } else if working && header.steers {
            "Write to steer the agent's turn"
        } else if working {
            "Write: it goes once the agent's turn ends"
        } else {
            "Write to the agent. Enter sends, Shift+Enter starts a new line"
        };
        let field = egui::TextEdit::multiline(&mut state.draft)
            .hint_text(hint)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter));
        // Usable after the agent ended too: a field that can't hold the keyboard would let what is
        // typed into the chat run as the canvas's commands.
        let response = foot.add(field);
        focus_if_wanted(foot, &response, "chat");
        state.had_keyboard = response.has_focus();
        if !offered.is_empty() && !completed {
            foot.horizontal_wrapped(|row| {
                row.weak("Objects");
                for name in &offered {
                    if row.small_button(name).on_hover_text("Writes its name (Tab writes the first)").clicked() {
                        state.complete_at(name);
                        completed = true;
                    }
                }
            });
        }
        if !commands.is_empty() && !completed {
            foot.horizontal_wrapped(|row| {
                row.weak("The agent's commands");
                for command in &commands {
                    let takes = command.hint.as_ref().map(|hint| format!(" It takes: {hint}.")).unwrap_or_default();
                    let hover = format!("{}{takes}\n\nWrites it (Tab writes the first). A message starting with / goes to the agent alone, as its own command.", command.description.trim());
                    if row.small_button(format!("/{}", command.name)).on_hover_text(hover).clicked() {
                        state.complete_slash(&command.name);
                        completed = true;
                    }
                }
            });
        }
        // Written by Tab or a click, the cursor goes to the end, after the name.
        if completed {
            if let Some(mut edit) = egui::text_edit::TextEditState::load(foot.ctx(), response.id) {
                let end = egui::text::CCursor::new(state.draft.chars().count());
                edit.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                edit.store(foot.ctx(), response.id);
            }
            // Tab also moves egui's keyboard on to the next widget: the field takes it back.
            want_focus(foot.ctx(), "chat");
        }
        foot.horizontal(|row| {
            if working {
                spinner(row);
                let label = if conversation.cancelling() { "Stopping" } else { "Stop" };
                if row.add_enabled(!conversation.cancelling(), egui::Button::new(label)).on_hover_text("Stops the agent's turn (Esc in the chat)").clicked() {
                    asked = Some(ChatAsk::Stop);
                }
            }
            if ended {
                if row.button("Start the agent again").on_hover_text("A new conversation with a new agent").clicked() {
                    asked = Some(ChatAsk::Restart);
                }
            } else if row.button("Send").on_hover_text("Sends what you wrote (Enter)").clicked()
                && let Some(text) = state.take_draft() {
                    asked = Some(ChatAsk::Send(text, attached.clone()));
                }
        });
        foot.add_space(4.0);
    });
    if lists && state.list() == crabsim_ui::chat::List::Across {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(panel, |list| conversations_list(list, conversation, state, false, &mut asked));
        return asked;
    }
    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(panel, |list| {
        // A new conversation offers to carry on the latest, until the user writes (spec issue 174, PR 5).
        if let Some(latest) = conversation.carry_on() {
            let ago = latest.ago(unix_now()).map(|ago| format!(", {ago}")).unwrap_or_default();
            let button = egui::Button::new(format!("Carry on: {}{ago}", latest.name())).truncate();
            if list.add_sized([list.available_width(), 0.0], button).on_hover_text(format!("Opens “{}” again, with what was said in it, to carry it on", latest.name())).clicked() {
                asked = Some(ChatAsk::OpenEarlier(latest.id.clone()));
            }
        }
        for (at, entry) in conversation.entries().iter().enumerate() {
            chat_entry(list, at, entry, markdown, state, &mut asked);
            if let ChatEntry::Tool(call) = entry
                && !call.hidden
            {
                run_bars(list, workspace, call, &mut asked);
            }
        }
        if conversation.loading() {
            list.horizontal(|row| {
                spinner(row);
                row.weak("Loading the conversation");
            });
        } else if *conversation.phase() == Phase::Starting {
            // Wrapped: the agent's command line, with its paths, is often wider than the chat.
            list.horizontal(|row| {
                spinner(row);
                row.add(egui::Label::new(egui::RichText::new(format!("Starting {}", workspace.agent_line())).weak()).wrap());
            });
        }
    });
    asked
}

/// A progress bar for each run a call of `start_run` or `run_scenarios` started, under its line, as
/// the results store says it stands (spec issue 174, PR 6), with Open in Runs beside it.
fn run_bars(list: &mut egui::Ui, workspace: &Workspace, call: &crabsim_chat::ToolCall, asked: &mut Option<ChatAsk>) {
    for run in call.runs() {
        let Some(progress) = workspace.run_progress(&run) else { continue };
        list.horizontal(|row| {
            let open = row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                let open = row.small_button("Open in Runs").on_hover_text("Shows its results in the Runs tab, so far while it runs").clicked();
                let bar = egui::ProgressBar::new(progress.fraction()).text(progress.text(&run)).desired_width(row.available_width());
                row.add(bar).on_hover_text("How the run stands in the results store");
                open
            });
            if open.inner {
                *asked = Some(ChatAsk::OpenRun(run.clone()));
            }
        });
    }
}

/// Seconds since 1970, for how long ago a conversation was last active.
fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}

/// The conversations sidebar's width, and its strip's when folded.
const SIDEBAR_WIDTH: f32 = 160.0;
const SIDEBAR_FOLDED: f32 = 26.0;
/// The least the conversation keeps beside the sidebar.
const CONVERSATION_LEAST: f32 = 200.0;

/// The conversations in a sidebar at the chat's right edge, beside the conversation, folding to a
/// strip (spec issue 174, PR 5).
fn conversations_sidebar(panel: &mut egui::Ui, conversation: &crabsim_chat::Conversation, state: &mut ChatPanel, markdown: &mut egui_commonmark::CommonMarkCache, asked: &mut Option<ChatAsk>) {
    // Folded, a strip of its own; open, resizable against the conversation, which keeps at least
    // `CONVERSATION_LEAST` (issue 291). Its contents are drawn within its width, so what they draw
    // never moves its edge over the conversation.
    let sidebar = if state.folded() {
        egui::Panel::right("conversations sidebar folded").resizable(false).exact_size(SIDEBAR_FOLDED)
    } else {
        let widest = (panel.available_width() - CONVERSATION_LEAST).max(SIDEBAR_WIDTH);
        egui::Panel::right("conversations sidebar").resizable(true).default_size(SIDEBAR_WIDTH).size_range(SIDEBAR_WIDTH..=widest)
    };
    sidebar.show(panel, |side| within_width(side, |side| {
        if state.folded() {
            if side.button("\u{2039}").on_hover_text("Shows the conversations").clicked() {
                *asked = Some(ChatAsk::Fold);
            }
            return;
        }
        let lists = conversation.lists_earlier();
        side.horizontal(|row| {
            row.strong(if lists { "Conversations" } else { "Context" });
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                if row.small_button("\u{203a}").on_hover_text("Folds the sidebar away, the chat taking the width").clicked() {
                    *asked = Some(ChatAsk::Fold);
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(side, |list| {
            if lists {
                conversations_list(list, conversation, state, true, asked);
                list.add_space(8.0);
                list.separator();
                let open = !state.context_folded();
                let title = format!("{} Context", if open { "\u{25be}" } else { "\u{25b8}" });
                if list.add(egui::Label::new(egui::RichText::new(title).strong()).sense(egui::Sense::click())).on_hover_text("What fills the agent's context now: folds or opens").clicked() {
                    *asked = Some(ChatAsk::FoldContext);
                }
                if open {
                    context_section(list, conversation, markdown, asked);
                }
            } else {
                context_section(list, conversation, markdown, asked);
            }
        });
    }));
}

/// Uses a theme from the next frame on, and keeps it for the next window.
fn set_theme(ui: &mut Ui, theme: Theme) {
    ui.theme = theme;
    ui.key_note = Some(format!("The {} theme", theme.name()));
    if let Some(file) = &ui.remembered_file
        && let Err(error) = theme.write(file)
    {
        ui.build_error = Some(format!("The theme couldn't be kept for next time: {error}"));
    }
}

/// Each part's colour in the Context section.
fn context_colour(kind: crabsim_chat::ContextKind) -> egui::Color32 {
    use crabsim_chat::ContextKind;
    match kind {
        ContextKind::CrabsimTools => egui::Color32::from_rgb(230, 140, 60),
        ContextKind::CrabsimResults => egui::Color32::from_rgb(220, 190, 80),
        ContextKind::AgentTools => egui::Color32::from_rgb(170, 120, 220),
        ContextKind::Messages => egui::Color32::from_rgb(90, 150, 230),
        ContextKind::Replies => egui::Color32::from_rgb(110, 190, 110),
        ContextKind::AgentSetup => egui::Color32::from_rgb(150, 150, 150),
    }
}

/// What fills the agent's context now (spec issue 174, PR 6): what the agent says it uses, as it
/// gives it, then a bar of the parts crabsim works out from what passed through the chat, each in
/// its colour, the estimated ones lighter and marked ≈, and the agent's own breakdown, asked
/// between turns.
fn context_section(list: &mut egui::Ui, conversation: &crabsim_chat::Conversation, markdown: &mut egui_commonmark::CommonMarkCache, asked: &mut Option<ChatAsk>) {
    let header = conversation.header();
    let Some(context) = &header.context else {
        list.weak("The agent hasn't said how much of its context it uses yet");
        return;
    };
    list.label(context.text()).on_hover_text("As the agent says: exact");
    let parts = conversation.context_parts(Workspace::tool_list_bytes());
    let size = context.size.max(context.used).max(1) as f32;
    let (rect, _) = list.allocate_exact_size(egui::vec2(list.available_width(), 12.0), egui::Sense::hover());
    let painter = list.painter_at(rect);
    painter.rect_filled(rect, 2.0, list.visuals().extreme_bg_color);
    let mut left = rect.left();
    for part in &parts {
        let width = rect.width() * part.tokens as f32 / size;
        let colour = context_colour(part.kind);
        let colour = if part.estimated { colour.gamma_multiply(0.55) } else { colour };
        painter.rect_filled(egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2((left + width).min(rect.right()), rect.bottom())), 0.0, colour);
        left += width;
    }
    // What the agent says it uses, drawn solid around the parts.
    let used = rect.width() * context.used as f32 / size;
    painter.rect_stroke(egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + used, rect.bottom())), 2.0, egui::Stroke::new(1.0, list.visuals().strong_text_color()), egui::StrokeKind::Inside);
    for part in &parts {
        list.horizontal(|row| {
            let (swatch, _) = row.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            let colour = context_colour(part.kind);
            row.painter().rect_filled(swatch, 2.0, if part.estimated { colour.gamma_multiply(0.55) } else { colour });
            let amount = if part.estimated { format!("\u{2248}{}", crabsim_chat::conversation::thousands(part.tokens)) } else { crabsim_chat::conversation::thousands(part.tokens) };
            let hover = if part.estimated { "Estimated by crabsim, about four bytes a token, from what passed through the chat" } else { "As the agent says" };
            let hover = match part.kind {
                crabsim_chat::ContextKind::CrabsimTools => format!("{hover}. crabsim's whole tool list and instructions: an agent that loads tools as it needs them, as Claude Code does, may hold less"),
                crabsim_chat::ContextKind::AgentSetup => format!("{hover}: the rest of what the agent says it uses, its own system prompt, tools and memory"),
                _ => hover.to_string(),
            };
            row.add(egui::Label::new(format!("{amount} {}", part.kind.name())).truncate()).on_hover_text(hover);
        });
    }
    let button = list.add_enabled(conversation.can_ask_breakdown(), egui::Button::new("Exact breakdown"));
    let button = button.on_hover_text("Asks the agent for its own breakdown, through its /context; it doesn't show in the conversation").on_disabled_hover_text("The agent gives it between turns, if it offers /context");
    if button.clicked() {
        *asked = Some(ChatAsk::Breakdown);
    }
    if conversation.breakdown_asked() {
        list.horizontal(|row| {
            spinner(row);
            row.weak("Asking the agent");
        });
    } else if let Some(breakdown) = conversation.breakdown() {
        // Its tables as the conversation draws them, their cells wrapping, so the breakdown fits
        // the sidebar (issue 291).
        for block in crabsim_ui::markdown::blocks(breakdown) {
            match block {
                crabsim_ui::markdown::Block::Text(text) => {
                    egui_commonmark::CommonMarkViewer::new().show(list, markdown, &text);
                }
                crabsim_ui::markdown::Block::Table { header, rows } => chat_table(list, &header, &rows),
            }
        }
    }
}

/// New conversation, the open one marked, then the earlier ones newest first, each a click away
/// while the agent waits: across the chat, with when each was last active, or in the sidebar.
fn conversations_list(list: &mut egui::Ui, conversation: &crabsim_chat::Conversation, state: &ChatPanel, narrow: bool, asked: &mut Option<ChatAsk>) {
    let free = conversation.can_switch();
    let busy = "Wait for the agent's turn to end, or stop it";
    let new = list.add_enabled(free, egui::Button::new("New conversation")).on_hover_text("Starts a new conversation with the same agent").on_disabled_hover_text(busy);
    if new.clicked() {
        *asked = Some(ChatAsk::NewConversation);
    }
    list.add_space(4.0);
    let now = unix_now();
    let open = conversation.header().title.clone().unwrap_or_else(|| "This conversation".to_string());
    let width = list.available_width();
    list.add_sized([width, 0.0], egui::Button::selectable(true, open.clone()).truncate()).on_hover_text(format!("{open}\n\nThe one open"));
    let earlier = conversation.earlier();
    let shown = state.listed.max(crabsim_ui::chat::LISTED);
    for one in earlier.iter().take(shown) {
        let name = one.name();
        let ago = one.ago(now).unwrap_or_default();
        let text = if narrow || ago.is_empty() { name.clone() } else { format!("{name} · {ago}") };
        let hover = if ago.is_empty() { name.clone() } else { format!("{name}\n\nLast active {ago}") };
        let button = egui::Button::selectable(false, text).truncate();
        let clicked = list.add_enabled_ui(free, |inside| inside.add_sized([width, 0.0], button).on_hover_text(&hover).on_disabled_hover_text(busy).clicked()).inner;
        if clicked {
            *asked = Some(ChatAsk::OpenEarlier(one.id.clone()));
        }
    }
    if (earlier.len() > shown || conversation.more_earlier()) && list.button("More").on_hover_text("Shows earlier ones").clicked() {
        *asked = Some(ChatAsk::MoreConversations);
    }
    if earlier.is_empty() && !conversation.more_earlier() {
        list.weak("No earlier conversations in this models folder yet");
    }
}

/// Starts a new row of a wrapping `row` unless a combo box showing `text` fits on this one. egui
/// wraps only widgets whose size it knows before placing them, which a combo box isn't, so a row
/// of the agent's menus would otherwise run past the chat's edge. Its width as egui works it out:
/// the text, the icon and the button's padding, at least the standard combo width.
fn new_row_unless_fits(row: &mut egui::Ui, text: &str) {
    let spacing = row.spacing().clone();
    let text = egui::WidgetText::from(text).into_galley(row, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button).size().x;
    let width = (text + spacing.icon_spacing + spacing.icon_width).max(spacing.combo_width - 2.0 * spacing.button_padding.x) + 2.0 * spacing.button_padding.x;
    // What is left of this row: in a wrapping layout `available_width` is a whole row's.
    let left = row.available_size_before_wrap().x;
    let on_the_row = left < row.max_rect().width() - 0.5;
    if on_the_row && left < width {
        row.end_row();
    }
}

/// A link clicked in the agent's message: to an object on the canvas or to a run in the Runs tab.
enum Linked {
    Object(String),
    Run(String),
}

/// The agent's Markdown in its blocks, the open model's objects and the runs linked: the link
/// clicked, if one was. Its links are egui_commonmark's link hooks, so none opens a browser and
/// none shows crabsim's own address on hover.
fn linked_markdown(list: &mut egui::Ui, markdown: &mut egui_commonmark::CommonMarkCache, blocks: &[(crabsim_ui::markdown::Block, Vec<String>)]) -> Option<Linked> {
    let mut clicked = None;
    for (block, names) in blocks {
        match block {
            crabsim_ui::markdown::Block::Text(text) => {
                let runs = crabsim_ui::markdown::linked_runs(text);
                for name in names {
                    markdown.add_link_hook(crabsim_ui::markdown::object_link(name));
                }
                for run in &runs {
                    markdown.add_link_hook(crabsim_ui::markdown::run_link(run));
                }
                egui_commonmark::CommonMarkViewer::new().show(list, markdown, text);
                for name in names {
                    if markdown.get_link_hook(&crabsim_ui::markdown::object_link(name)) == Some(true) {
                        clicked = Some(Linked::Object(name.clone()));
                    }
                }
                for run in runs {
                    if markdown.get_link_hook(&crabsim_ui::markdown::run_link(&run)) == Some(true) {
                        clicked = Some(Linked::Run(run));
                    }
                }
            }
            crabsim_ui::markdown::Block::Table { header, rows } => chat_table(list, header, rows),
        }
    }
    clicked
}

/// A cell's text, bold and code kept, for a wrapping label.
fn cell_text(ui: &egui::Ui, cell: &str, header: bool) -> egui::text::LayoutJob {
    let style = ui.style();
    let mut job = egui::text::LayoutJob::default();
    for span in crabsim_ui::markdown::spans(cell) {
        let strong = header || span.bold;
        let format = egui::TextFormat {
            font_id: if span.code { egui::TextStyle::Monospace.resolve(style) } else { egui::TextStyle::Body.resolve(style) },
            color: if strong { ui.visuals().strong_text_color() } else { ui.visuals().text_color() },
            background: if span.code { ui.visuals().code_bg_color } else { egui::Color32::TRANSPARENT },
            ..Default::default()
        };
        job.append(&span.text, 0.0, format);
    }
    job
}

/// A table in the chat, its columns sharing the width there is, each as wide as its widest
/// cell while they all fit, and its cells wrapping. Laid out in one pass, so nothing depends on
/// an earlier frame's widths.
fn chat_table(list: &mut egui::Ui, header: &[String], rows: &[Vec<String>]) {
    const GAP: f32 = 12.0;
    const NARROWEST: f32 = 48.0;
    let columns = header.len();
    if columns == 0 {
        return;
    }
    let natural = |ui: &egui::Ui, cell: &str, bold: bool| {
        egui::WidgetText::from(cell_text(ui, cell, bold)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x
    };
    let mut wants: Vec<f32> = header.iter().map(|cell| natural(list, cell, true)).collect();
    for row in rows {
        for (want, cell) in wants.iter_mut().zip(row) {
            *want = want.max(natural(list, cell, false));
        }
    }
    // In a room narrower than every column at its narrowest, as the chat's sidebar can be, the
    // columns share what there is rather than run past its edge (issue 291).
    let room = (list.available_width() - GAP * (columns - 1) as f32).max(columns as f32);
    let widths = column_widths(&wants, room, NARROWEST.min(room / columns as f32));
    list.add_space(4.0);
    let draw_row = |list: &mut egui::Ui, cells: &[String], bold: bool| {
        list.horizontal_top(|row| {
            row.spacing_mut().item_spacing.x = GAP;
            for (cell, &width) in cells.iter().zip(&widths) {
                row.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |cell_ui| {
                    cell_ui.set_width(width);
                    let job = cell_text(cell_ui, cell, bold);
                    cell_ui.add(egui::Label::new(job).wrap());
                });
            }
        });
    };
    draw_row(list, header, true);
    list.separator();
    for row in rows {
        draw_row(list, row, false);
    }
    list.add_space(4.0);
}

/// The columns' widths in `room`: each what it `wants` when all fit, otherwise each at most an
/// equal share, the share narrower columns leave given to the wider ones in proportion to what
/// they want beyond it, none narrower than `narrowest`.
fn column_widths(wants: &[f32], room: f32, narrowest: f32) -> Vec<f32> {
    if wants.iter().sum::<f32>() <= room {
        return wants.iter().map(|want| want.max(narrowest)).collect();
    }
    let share = room / wants.len() as f32;
    let mut widths: Vec<f32> = wants.iter().map(|want| want.min(share).max(narrowest)).collect();
    let left = room - widths.iter().sum::<f32>();
    let beyond: Vec<f32> = wants.iter().zip(&widths).map(|(want, width)| (want - width).max(0.0)).collect();
    let total: f32 = beyond.iter().sum();
    if left > 0.0 && total > 0.0 {
        for (width, more) in widths.iter_mut().zip(&beyond) {
            *width += left * more / total;
        }
    }
    widths
}

/// Takes an Enter pressed with no modifier out of the frame's input, saying whether there was one.
fn plain_enter(input: &mut egui::InputState) -> bool {
    let before = input.events.len();
    input.events.retain(|event| !matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.matches_exact(egui::Modifiers::NONE)));
    input.events.len() != before
}

/// One entry of the conversation.
fn chat_entry(list: &mut egui::Ui, at: usize, entry: &ChatEntry, markdown: &mut egui_commonmark::CommonMarkCache, state: &mut ChatPanel, asked: &mut Option<ChatAsk>) {
    match entry {
        ChatEntry::Note(text) => {
            egui::CollapsingHeader::new(egui::RichText::new("What crabsim told the agent").weak()).id_salt(("chat note", at)).default_open(false).show(list, |inside| {
                inside.label(text);
            });
        }
        ChatEntry::User { text, steered, attached, waits } => {
            list.add_space(6.0);
            // A message sent while the agent works shows dimmed until the agent takes it in (#233).
            let fill = if *waits { c32(pal().cards.waiting) } else { c32(pal().cards.mine) };
            egui::Frame::new().fill(fill).inner_margin(6.0).corner_radius(4.0).show(list, |inside| {
                inside.set_width(inside.available_width());
                if *waits {
                    inside.weak(text);
                } else {
                    inside.label(text);
                }
                let mut with: Vec<&str> = attached.model.iter().map(String::as_str).collect();
                with.extend(attached.objects.iter().map(String::as_str));
                if !with.is_empty() {
                    inside.weak(format!("with {}", with.join(", ")));
                }
                if *waits {
                    inside.weak("waiting for the agent").on_hover_text("Sent while the agent works: it shows plainly once the agent takes it in");
                } else if *steered {
                    inside.weak("taken into the agent's running turn");
                }
            });
            list.add_space(4.0);
        }
        ChatEntry::Agent { text, .. } => {
            match linked_markdown(list, markdown, state.links.of_message(at, text)) {
                Some(Linked::Object(name)) => *asked = Some(ChatAsk::Select(name)),
                Some(Linked::Run(run)) => *asked = Some(ChatAsk::OpenRun(run)),
                None => {}
            }
        }
        ChatEntry::Thought { text, .. } => {
            egui::CollapsingHeader::new(egui::RichText::new("Thinking").weak().italics()).id_salt(("chat thought", at)).default_open(false).show(list, |inside| {
                inside.weak(text);
            });
        }
        ChatEntry::Tool(call) if call.hidden => {}
        ChatEntry::Tool(call) => {
            let (mark, colour) = match call.status {
                crabsim_chat::ToolStatus::Pending => ("waits", c32(pal().muted)),
                crabsim_chat::ToolStatus::InProgress => ("runs", c32(pal().working)),
                crabsim_chat::ToolStatus::Completed => ("done", c32(pal().met)),
                crabsim_chat::ToolStatus::Failed => ("failed", c32(pal().problem)),
            };
            // Backticks in the agent's titles, such as Claude Code's, drawn as code (spec issue 174, PR 6).
            let line = marked(list, &format!("{}  ({mark})", call.line()), colour);
            // Not a `CollapsingHeader`, whose title never wraps or shortens and so would widen the
            // chat: the line is cut short to the chat's width, all of it shown on hover.
            let id = list.make_persistent_id(("chat tool", &call.id));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(list.ctx(), id, false);
            let header = list.horizontal(|row| {
                state.show_toggle_button(row, egui::collapsing_header::paint_default_icon);
                row.add(egui::Label::new(line).truncate().sense(egui::Sense::click()))
            });
            if header.inner.clicked() {
                state.toggle(list);
            }
            state.show_body_indented(&header.response, list, |inside| {
                if let crabsim_chat::Whose::Crabsim { operation, .. } = &call.whose {
                    inside.weak(format!("crabsim's {operation}"));
                } else if !call.kind.is_empty() {
                    inside.weak(format!("The agent's own tool ({})", call.kind));
                }
                for place in &call.locations {
                    inside.monospace(place);
                }
                for item in &call.content {
                    inside.monospace(item);
                }
                if !call.input.is_null() {
                    inside.weak("Input");
                    inside.monospace(serde_json::to_string_pretty(&call.input).unwrap_or_default());
                }
                if !call.output.is_null() {
                    inside.weak("Output");
                    inside.monospace(serde_json::to_string_pretty(&call.output).unwrap_or_default());
                }
            });
            if let Some(note) = &call.note {
                header.inner.on_hover_text(note);
            }
        }
        ChatEntry::Plan(steps) => {
            list.add_space(4.0);
            list.strong("Plan");
            for step in steps {
                let mut done = step.done();
                let text = if step.status == "in_progress" { egui::RichText::new(&step.content).strong() } else { egui::RichText::new(&step.content) };
                list.add_enabled(false, egui::Checkbox::new(&mut done, text));
            }
            list.add_space(4.0);
        }
        ChatEntry::Permission(permission) => {
            list.add_space(4.0);
            egui::Frame::group(list.style()).fill(c32(pal().cards.asking)).show(list, |card| {
                card.set_width(card.available_width());
                let whose = match &permission.whose {
                    crabsim_chat::Whose::Crabsim { .. } => "crabsim asks for the agent",
                    crabsim_chat::Whose::Agent => "The agent asks",
                };
                card.weak(whose);
                card.strong(&permission.title);
                for line in &permission.details {
                    card.monospace(line);
                }
                match &permission.answer {
                    Some(answer) => {
                        card.weak(format!("You chose: {answer}"));
                    }
                    None => {
                        card.horizontal_wrapped(|row| {
                            for (index, choice) in permission.choices.iter().enumerate() {
                                if row.button(&choice.label).on_hover_text(&choice.hint).clicked() {
                                    *asked = Some(ChatAsk::Answer(at, index));
                                }
                            }
                        });
                    }
                }
            });
            list.add_space(4.0);
        }
        ChatEntry::Request(card) => request_card(list, at, card, &mut state.comments, asked),
        ChatEntry::Crabsim(text) => {
            list.add_space(6.0);
            egui::Frame::new().fill(c32(pal().cards.plan)).inner_margin(6.0).corner_radius(4.0).show(list, |inside| {
                inside.set_width(inside.available_width());
                inside.weak("crabsim told the agent");
                inside.label(text.trim_start_matches("[crabsim] "));
            });
            list.add_space(4.0);
        }
        ChatEntry::Info(text) => {
            list.weak(egui::RichText::new(text).italics());
        }
        ChatEntry::Login(card) => login_card(list, at, card, asked),
    }
}

/// The agent's logins as a card (spec issue 174, PR 3), offered when it refused a session or a
/// message for want of one: a button for each, run through the agent's own login, a terminal one
/// in a console window of its own, so crabsim never sees a credential.
fn login_card(list: &mut egui::Ui, at: usize, card: &crabsim_chat::LoginCard, asked: &mut Option<ChatAsk>) {
    use crabsim_chat::{LoginKind, LoginState};
    let refused = c32(pal().problem);
    list.add_space(4.0);
    egui::Frame::group(list.style()).fill(c32(pal().cards.asking)).show(list, |inside| {
        inside.set_width(inside.available_width());
        inside.strong("The agent needs you to log in");
        inside.add(egui::Label::new(egui::RichText::new(&card.why).weak()).wrap());
        match &card.state {
            LoginState::Running(name) => {
                inside.horizontal_wrapped(|row| {
                    spinner(row);
                    row.label(format!("Log in with {name} in the window that opened. The chat goes on once it closes."));
                });
            }
            LoginState::ToRun { line, why } => {
                inside.add(egui::Label::new(format!("crabsim can't open a window for it: {why}. Run this in a terminal, in the models folder, then press Done:")).wrap());
                let mut shown = line.clone();
                inside.add(egui::TextEdit::multiline(&mut shown).code_editor().desired_rows(1).desired_width(f32::INFINITY));
                inside.horizontal(|row| {
                    if row.button("Copy").clicked() {
                        row.ctx().copy_text(line.clone());
                    }
                    if row.button("Done").on_hover_text("You logged in: the agent opens its session again").clicked() {
                        *asked = Some(ChatAsk::LoggedIn);
                    }
                });
            }
            LoginState::Done => {
                inside.weak("Logged in.");
            }
            LoginState::Waiting | LoginState::Failed(_) => {
                if let LoginState::Failed(why) = &card.state {
                    inside.add(egui::Label::new(egui::RichText::new(why).color(refused)).wrap());
                }
                inside.horizontal_wrapped(|row| {
                    for method in &card.methods {
                        let runs = !matches!(method.kind, LoginKind::Unknown(_));
                        let hover = match &method.kind {
                            LoginKind::Terminal(_) => format!("{} Runs the agent's own login in a console window of its own.", method.description),
                            LoginKind::Agent => format!("{} The agent runs it itself.", method.description),
                            LoginKind::Unknown(kind) => format!("crabsim can't run a login of the kind {kind}."),
                        };
                        if row.add_enabled(runs, egui::Button::new(&method.name)).on_hover_text(hover.trim()).on_disabled_hover_text(hover.trim()).clicked() {
                            *asked = Some(ChatAsk::LogIn(at, method.id.clone()));
                        }
                    }
                });
            }
        }
        inside.weak("You log in through the agent's own login: crabsim never sees your credentials.");
    });
    list.add_space(4.0);
}

/// The agents to choose from (spec issue 174, PR 3), shown in the chat while none is chosen or the
/// user changes it: the ACP registry's, Claude first, each installed only once the user agreed to
/// what it fetches, and an agent the registry doesn't list given as a command. While one
/// installs, how far it is.
/// The agent profiles to start the chat's agent with (ADR 0035): read only while the menu is
/// open, one that can't be used greyed with why. The user writes them in their own editor.
fn profile_menu(row: &mut egui::Ui, workspace: &Workspace, asked: &mut Option<ChatAsk>) {
    egui::ComboBox::from_id_salt("chat profile")
        .selected_text(workspace.profile())
        .show_ui(row, |menu| {
            for profile in workspace.profiles() {
                let chosen = profile.name == workspace.profile();
                let label = if profile.description.is_empty() { profile.name.clone() } else { format!("{}: {}", profile.name, profile.description) };
                if profile.problems.is_empty() {
                    let where_from = profile.file.as_ref().map_or_else(|| "crabsim's own".to_string(), |file| file.display().to_string());
                    if menu.selectable_label(chosen, label).on_hover_text(format!("Starts the conversation again with this profile. {where_from}")).clicked() && !chosen {
                        *asked = Some(ChatAsk::Profile(profile.name.clone()));
                    }
                } else {
                    menu.add_enabled(false, egui::Button::selectable(chosen, label)).on_disabled_hover_text(format!("Can't be used: {}", profile.problems.join("; ")));
                }
            }
        })
        .response
        .on_hover_text("Which agent, skills and tools the chat's agent has, and its first message. Profiles are files in agent/profiles/");
}

fn agent_picker(panel: &mut egui::Ui, agent: &crabsim_ui::agents::ChatAgent, state: &mut ChatPanel) -> Option<ChatAsk> {
    use crabsim_ui::agents::RegistryShown;
    let refused = c32(pal().problem);
    let mut asked = None;
    panel.add_space(4.0);
    panel.horizontal(|row| {
        row.strong("The chat's agent");
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| where_the_chat_shows(row, state, &mut asked));
    });
    if let Some((plan, progress)) = agent.installing() {
        panel.label(format!("Installing {} {}", plan.name, plan.version));
        match progress {
            Some(progress) => {
                if let Some(total) = progress.total.filter(|total| *total > 0) {
                    panel.add(egui::ProgressBar::new(progress.done as f32 / total as f32));
                }
                panel.horizontal_wrapped(|row| {
                    spinner(row);
                    row.add(egui::Label::new(egui::RichText::new(progress.line()).weak()).wrap());
                });
            }
            None => {
                spinner(panel);
            }
        }
        if panel.button("Cancel").on_hover_text("Stops the install, leaving nothing of it").clicked() {
            asked = Some(ChatAsk::CancelInstall);
        }
        return asked;
    }
    if let Some(plan) = &state.consent {
        return consent_card(panel, plan, false).or(asked);
    }
    if let Some(choosing) = agent.choosing() {
        for why in choosing.why.iter().chain(&choosing.failed) {
            panel.add(egui::Label::new(egui::RichText::new(why).color(refused)).wrap());
        }
    }
    let home = agent.home().map(|home| home.root().display().to_string()).unwrap_or_default();
    panel.add(egui::Label::new(format!("Choose the agent the chat hosts. crabsim installs it into its own folder, {home}, once you agree to what it downloads, and you log in through the agent's own login: crabsim never sees your credentials.")).wrap());
    panel.add_space(4.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(panel, |list| {
        match agent.registry() {
            RegistryShown::Reading => {
                list.horizontal(|row| {
                    spinner(row);
                    row.weak("Reading the ACP registry");
                });
            }
            RegistryShown::Failed(why) => {
                list.add(egui::Label::new(egui::RichText::new(format!("The ACP registry can't be read: {why}")).color(refused)).wrap());
                if list.button("Try again").clicked() {
                    asked = Some(ChatAsk::ReadRegistry);
                }
            }
            RegistryShown::Read(registry) => {
                for listed in registry.in_order() {
                    egui::Frame::group(list.style()).show(list, |card| {
                        card.set_width(card.available_width());
                        card.horizontal_wrapped(|row| {
                            row.strong(&listed.name);
                            row.weak(&listed.version);
                            if listed.suggested() {
                                row.label(egui::RichText::new("Suggested").color(c32(pal().met)));
                            }
                        });
                        if !listed.description.is_empty() {
                            card.add(egui::Label::new(&listed.description).wrap());
                        }
                        let by = if listed.authors.is_empty() { String::new() } else { format!(", by {}", listed.authors.join(", ")) };
                        card.add(egui::Label::new(egui::RichText::new(format!("License: {}{by}", listed.license)).weak().small()).wrap());
                        if let Some(website) = &listed.website {
                            card.hyperlink_to(egui::RichText::new(website).small(), website);
                        }
                        let installed = agent.installed().iter().find(|installed| installed.id == listed.id);
                        if let Some(installed) = installed {
                            card.horizontal_wrapped(|row| {
                                row.weak(format!("Installed: {}", installed.version));
                                if row.button("Use it").on_hover_text("Starts the version installed, downloading nothing").clicked() {
                                    asked = Some(ChatAsk::UseAgent(listed.id.clone()));
                                }
                            });
                        }
                        match agent.plan(&listed.id) {
                            Ok(_) if installed.is_some_and(|installed| installed.version == listed.version) => {}
                            Ok(_) => {
                                let label = if installed.is_some() { format!("Install {}", listed.version) } else { "Install".to_string() };
                                if card.button(label).on_hover_text("Shows what it downloads, and asks").clicked() {
                                    asked = Some(ChatAsk::Consent(listed.id.clone()));
                                }
                            }
                            Err(why) => {
                                card.add(egui::Label::new(egui::RichText::new(why).weak().italics()).wrap());
                            }
                        }
                    });
                    list.add_space(2.0);
                }
            }
        }
        list.add_space(6.0);
        list.add(egui::Label::new("Or an agent the registry doesn't list, as the command that starts it:").wrap());
        let field = list.add(egui::TextEdit::singleline(&mut state.command).hint_text("npx -y @scope/agent@1.0.0").desired_width(f32::INFINITY));
        let entered = field.lost_focus() && list.input(|input| input.key_pressed(egui::Key::Enter));
        if let Some(why) = &state.command_refused {
            list.add(egui::Label::new(egui::RichText::new(why).color(refused)).wrap());
        }
        if (list.add_enabled(!state.command.trim().is_empty(), egui::Button::new("Start")).on_hover_text("Starts it in the models folder, and keeps it as your choice").clicked() || entered) && !state.command.trim().is_empty() {
            asked = Some(ChatAsk::RunCommand(state.command.clone()));
        }
    });
    asked
}

/// What installing an agent downloads, from where and into which folder, with Install and
/// Cancel: nothing is fetched until the user agrees.
fn consent_card(panel: &mut egui::Ui, plan: &crabsim_chat::install::Plan, update: bool) -> Option<ChatAsk> {
    let mut asked = None;
    egui::Frame::group(panel.style()).fill(c32(pal().cards.asking)).show(panel, |card| {
        card.set_width(card.available_width());
        card.strong(format!("Install {} {}?", plan.name, plan.version));
        card.label("crabsim downloads:");
        for fetch in &plan.fetches {
            card.add(egui::Label::new(format!("• {fetch}")).wrap());
        }
        card.add(egui::Label::new(format!("into {}. Its license: {}.", plan.into.display(), plan.license)).wrap());
        if update {
            card.add(egui::Label::new("This conversation ends, and a new one starts with it once it is installed.").wrap());
        }
        card.horizontal(|row| {
            if row.button("Install").clicked() {
                asked = Some(ChatAsk::Install(Box::new(plan.clone())));
            }
            if row.button("Cancel").clicked() {
                asked = Some(ChatAsk::CancelConsent);
            }
        });
    });
    asked
}

/// A request of the agent's as a card (spec issue 174, PR 2): where it comes from, its
/// restatement and draft lines, and while it waits a comment field and the three answers, Ask for
/// changes and Decline once a comment says what or why. Answered, it says what the user said.
fn request_card(list: &mut egui::Ui, at: usize, card: &crabsim_chat::RequestCard, comments: &mut HashMap<usize, String>, asked: &mut Option<ChatAsk>) {
    use crabsim_chat::{Answer, Standing};
    let refused = c32(pal().problem);
    list.add_space(4.0);
    egui::Frame::group(list.style()).fill(c32(pal().cards.request)).show(list, |inside| {
        inside.set_width(inside.available_width());
        let by = if card.agent.is_empty() { String::new() } else { format!(", by {}", card.agent) };
        inside.weak(format!("Request {} in {}{by}", card.id, card.path));
        let origin = card.origin();
        if !origin.is_empty() {
            inside.label(egui::RichText::new(origin).italics());
        }
        if let Some(restatement) = &card.restatement {
            inside.label(restatement);
        }
        if let Some(publish) = &card.publish {
            inside.label(publish);
        }
        for draft in &card.drafts {
            inside.add(egui::Label::new(egui::RichText::new(&draft.text).monospace()).wrap());
            let replaces = draft.replaces.as_ref().map(|line| format!(", replaces {line}")).unwrap_or_default();
            let scenarios = draft.scenarios.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
            let within = if scenarios.is_empty() { "a layout rule, about the model itself".to_string() } else { format!("in {scenarios}") };
            inside.weak(format!("{} {within}{replaces}", draft.id));
            if let Some(why) = &draft.cannot_be_met {
                inside.colored_label(refused, format!("Can't be met: {why}"));
            }
        }
        for line in &card.removes {
            inside.weak(format!("Removes the agreed line {line}"));
        }
        for scenario in &card.scenarios {
            let what = match &scenario.replaces {
                None => "New scenario".to_string(),
                Some(out) if *out == scenario.name => "Changes the scenario".to_string(),
                Some(out) => format!("In the place of the scenario \"{out}\":"),
            };
            inside.add(egui::Label::new(format!("{what} \"{}\": {}", scenario.name, scenario.text)).wrap());
        }
        for name in &card.removes_scenarios {
            inside.weak(format!("Removes the scenario \"{name}\""));
        }
        match &card.standing {
            Standing::Waiting => {
                let comment = comments.entry(at).or_default();
                inside.add(egui::TextEdit::multiline(comment).hint_text("What to change, or why you decline").desired_rows(1).desired_width(f32::INFINITY));
                let written = !comment.trim().is_empty();
                inside.horizontal_wrapped(|row| {
                    for answer in [Answer::Accept, Answer::AskForChanges, Answer::Decline] {
                        let hint = match answer {
                            Answer::Accept => "Agrees the whole request: its drafts become agreed lines, and the agent builds to them",
                            Answer::AskForChanges => "The agent revises the request as your comment says, and it waits for you again",
                            Answer::Decline => "The request stays declined, with your comment as the reason, so no agent proposes it again without knowing",
                        };
                        let button = row.add_enabled(written || !answer.needs_comment(), egui::Button::new(answer.label())).on_hover_text(hint).on_disabled_hover_text("Write in the comment first what to change, or why you decline");
                        if button.clicked() {
                            *asked = Some(ChatAsk::AnswerCard(at, answer, comment.clone()));
                        }
                    }
                });
                if let Some(why) = &card.refusal {
                    inside.colored_label(refused, why);
                }
            }
            Standing::Answered { answer, comment } => {
                inside.strong(match comment {
                    Some(comment) => format!("{}: {comment}", answer.given()),
                    None => answer.given().to_string(),
                });
            }
            Standing::Revised => {
                inside.weak("Changed since: see its card further down");
            }
            Standing::Gone => {
                inside.weak(format!("No longer in {}", card.path));
            }
        }
        // Its drafts change only there; the answers stay here too.
        if !matches!(card.standing, Standing::Gone | Standing::Revised)
            && inside.small_button("Open in Status").on_hover_text("Opens What the model must do at this request, where you can also change its drafts and choices before you answer (t5)").clicked()
        {
            *asked = Some(ChatAsk::OpenStatus(card.path.clone(), card.id.clone()));
        }
    });
    list.add_space(4.0);
}

/// What the user did in the Runs tab.
enum RunsAsk {
    /// Opens a folder in the system's file manager.
    Folder(String),
    /// Shows a run's results or an experiment's table on the right.
    Show(Shown),
    /// Labels a run, or takes its label off.
    Label(String, Option<String>),
    Cancel(String),
    /// Forgets a run, once the user said yes.
    Forget(String),
    /// Selects the object named on the canvas, or opens its window.
    Object(Chosen),
}

/// The Runs tab (spec issue 297, after its stack; issue 292): the results store's runs on the
/// left, the open model's unless every model's are asked for, found by a search, and what was
/// chosen on the right: a run's results or an experiment's table. `model` is the open model's
/// path and `hash` its canonical hash, `objects` the open model's objects by name.
fn runs_tab(panel: &mut egui::Ui, runs: &mut Runs, model: Option<&str>, hash: Option<&str>, objects: &HashMap<String, u32>) -> Option<RunsAsk> {
    let mut asked = None;
    let rows = match &runs.rows {
        None => {
            panel.label("Reading the runs...");
            return None;
        }
        Some(Err(error)) => {
            panel.colored_label(c32(pal().problem), error);
            return None;
        }
        Some(Ok(_)) => runs.visible(model),
    };
    panel.horizontal(|row| {
        if row.checkbox(&mut runs.all_models, "All models").on_hover_text("Lists every model's runs, not only the open model's").changed() {
            runs.close_another_models(model);
        }
        if runs.any_quick(model) {
            let mut shown = !runs.hide_quick;
            if row.checkbox(&mut shown, "Quick runs").on_hover_text("Lists quick runs too: an agent's tries of a model it hadn't validated yet. They never count as a scenario's check").changed() {
                runs.hide_quick = !shown;
            }
        }
        row.add(egui::TextEdit::singleline(&mut runs.search).hint_text("Search by id or label").desired_width(180.0));
    });
    if let Some(refusal) = runs.refusal.clone() {
        panel.horizontal_wrapped(|row| {
            row.colored_label(c32(pal().problem), refusal);
            if row.small_button("\u{d7}").on_hover_text("Hides this").clicked() {
                runs.refusal = None;
            }
        });
    }
    let height = panel.available_height();
    let list_width = (panel.available_width() * 0.35).clamp(220.0, 360.0);
    panel.horizontal_top(|row| {
        row.allocate_ui_with_layout(egui::vec2(list_width, height), egui::Layout::top_down(egui::Align::Min), |left| {
            egui::ScrollArea::vertical().id_salt("runs list").auto_shrink([false, false]).show(left, |left| {
                if rows.is_empty() {
                    left.add(egui::Label::new(egui::RichText::new(runs.why_empty(model)).weak()).wrap());
                }
                for row in &rows {
                    runs_list_row(left, runs, row, hash, &mut asked);
                }
            });
        });
        row.separator();
        row.allocate_ui_with_layout(egui::vec2(row.available_width(), height), egui::Layout::top_down(egui::Align::Min), |right| {
            egui::ScrollArea::both().id_salt("run shown").auto_shrink([false, false]).show(right, |right| match runs.shown.clone() {
                None => {
                    right.label(egui::RichText::new("Choose a run on the left to see its results, or an experiment for its table.").weak());
                }
                Some(Shown::Experiment(experiment)) => match &runs.table {
                    None => {
                        right.label(format!("Reading {experiment}..."));
                    }
                    Some(Err(error)) => {
                        right.colored_label(c32(pal().problem), error);
                    }
                    Some(Ok(table)) => {
                        if let Some(run) = experiment_table(right, table) {
                            asked = Some(RunsAsk::Show(Shown::Run(run)));
                        }
                    }
                },
                Some(Shown::Run(id)) => match &runs.run {
                    None => {
                        right.label(format!("Reading {id}..."));
                    }
                    Some(Err(error)) => {
                        right.colored_label(c32(pal().problem), error);
                    }
                    Some(Ok(run)) => {
                        let mut folder = None;
                        if let Some(chosen) = stored_run_view(right, run, runs.older(&id, hash), objects, &mut folder) {
                            asked = Some(RunsAsk::Object(chosen));
                        }
                        if let Some(folder) = folder {
                            asked = Some(RunsAsk::Folder(folder));
                        }
                    }
                },
            });
        });
    });
    if let Some(id) = runs.forgetting.clone() {
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::new("confirm forgetting")).show(panel.ctx(), |modal| {
            modal.set_max_width(420.0);
            modal.heading(format!("Forget {id}?"));
            modal.label("It deletes the run and all its results from the results store, for good.");
            modal.add_space(8.0);
            if let Some(chosen) = answers(modal, &["Forget", "Keep it"]) {
                answer = Some(chosen == 0);
            }
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        if let Some(yes) = answer {
            runs.forgetting = None;
            if yes {
                asked = Some(RunsAsk::Forget(id));
            }
        }
    }
    asked
}

/// The mark of a quick run, where it is one.
fn quick_mark(line: &mut egui::Ui, quick: bool) {
    if quick {
        line.colored_label(c32(pal().note), "quick").on_hover_text("A quick try of a model that wasn't validated since its last change. It never counts as a scenario's check");
    }
}

/// The mark of results that came from this model's own drafts of libraries, named in `drafts`.
fn draft_mark(line: &mut egui::Ui, drafts: &str) {
    if !drafts.is_empty() {
        line.colored_label(c32(pal().note), format!("draft of {drafts}"))
            .on_hover_text("It ran a library as the model's draft had it, not a published version, so it can only be run again while the draft is unchanged");
    }
}

/// One run in the Runs tab's list, an experiment with its variants folded under it, with its
/// right-click menu and, while it's being labelled, the field for its label.
fn runs_list_row(left: &mut egui::Ui, runs: &mut Runs, row: &RunRow, hash: Option<&str>, asked: &mut Option<RunsAsk>) {
    let line = |left: &mut egui::Ui, runs: &mut Runs, run: &RunRow, indent: bool, asked: &mut Option<RunsAsk>| {
        let chosen = runs.shown_run() == Some(run.id.as_str());
        let model = if runs.all_models { format!("  {}", run.model) } else { String::new() };
        let text = format!("{}{}{model}  {}, {}", if indent { "    " } else { "" }, run.name(), run.state, run.observations_words());
        let response = left
            .horizontal(|line| {
                let response = line.selectable_label(chosen, text).on_hover_text(format!("Started {}. Right-click to label, cancel or forget it", crabsim_ui::status::when(&run.started)));
                quick_mark(line, run.quick && !indent);
                draft_mark(line, if indent { "" } else { &run.drafts });
                // A variant runs the model changed by its commands, so only its base tells.
                if !indent && run.older(hash) {
                    line.weak("older model").on_hover_text("It ran an earlier version of this model: the file changed since");
                }
                response
            })
            .inner;
        if response.clicked() {
            *asked = Some(RunsAsk::Show(Shown::Run(run.id.clone())));
        }
        run_menu(&response, runs, run, asked);
        label_field(left, runs, &run.id, asked);
    };
    if row.is_experiment() {
        let unfolded = runs.is_unfolded(&row.id);
        let chosen = runs.shown_experiment() == Some(row.id.as_str());
        let response = left
            .horizontal(|line| {
                if line.small_button(if unfolded { "\u{25be}" } else { "\u{25b8}" }).on_hover_text("Shows or hides its variants").clicked() {
                    runs.toggle(&row.id);
                }
                let model = if runs.all_models { format!("  {}", row.model) } else { String::new() };
                let text = format!("{}{model}  {} variants, {}", row.name(), row.variants.len(), row.state);
                let response = line.selectable_label(chosen, text).on_hover_text("Shows the experiment's table: each variant's figures beside the base's");
                quick_mark(line, row.quick);
                draft_mark(line, &row.drafts);
                if row.older(hash) {
                    line.weak("older model").on_hover_text("It ran an earlier version of this model: the file changed since");
                }
                response
            })
            .inner;
        if response.clicked() {
            *asked = Some(RunsAsk::Show(Shown::Experiment(row.id.clone())));
        }
        run_menu(&response, runs, row, asked);
        label_field(left, runs, &row.id, asked);
        if unfolded {
            for variant in &row.variants {
                line(left, runs, variant, true, asked);
            }
        }
    } else {
        line(left, runs, row, false, asked);
    }
}

/// A run's right-click menu: Label, Cancel while it goes, and Forget, which asks first.
fn run_menu(response: &egui::Response, runs: &mut Runs, run: &RunRow, asked: &mut Option<RunsAsk>) {
    response.context_menu(|menu| {
        if menu.button("Label...").on_hover_text("Gives it a name of your own, shown beside its id").clicked() {
            runs.labelling = Some((run.id.clone(), run.label.clone().unwrap_or_default()));
            menu.close();
        }
        let going = run.state == "queued" || run.state == "running";
        if menu.add_enabled(going, egui::Button::new("Cancel")).on_hover_text("Stops it: observations that ended keep their results").clicked() {
            *asked = Some(RunsAsk::Cancel(run.id.clone()));
            menu.close();
        }
        if menu.add_enabled(!going, egui::Button::new("Forget...")).on_hover_text("Deletes it and its results for good, asking first").on_disabled_hover_text("Cancel it first").clicked() {
            runs.forgetting = Some(run.id.clone());
            menu.close();
        }
    });
}

/// The field for a run's label while it's being labelled, under its row.
fn label_field(left: &mut egui::Ui, runs: &mut Runs, id: &str, asked: &mut Option<RunsAsk>) {
    let Some((labelling, text)) = runs.labelling.as_mut() else { return };
    if labelling != id {
        return;
    }
    let mut done = false;
    left.horizontal(|row| {
        let field = row.add(egui::TextEdit::singleline(text).hint_text("Its label").desired_width(160.0));
        if !field.has_focus() && !field.lost_focus() {
            field.request_focus();
        }
        let entered = field.lost_focus() && row.input(|input| input.key_pressed(egui::Key::Enter));
        if row.small_button("Save").clicked() || entered {
            let label = text.trim();
            *asked = Some(RunsAsk::Label(id.to_string(), (!label.is_empty()).then(|| label.to_string())));
            done = true;
        }
        if row.small_button("Cancel").clicked() {
            done = true;
        }
    });
    if done {
        runs.labelling = None;
    }
}

/// A verdict of a stored run as a word and its colour, as What the model must do marks a line.
fn stored_verdict_mark(verdict: &str) -> (&'static str, egui::Color32) {
    match verdict {
        "met" => ("met", c32(pal().met)),
        "undecided" => ("undecided", c32(pal().note)),
        "error" => ("error", c32(pal().problem)),
        _ => ("not met", c32(pal().problem)),
    }
}

/// The CSV files a stored run's code read and wrote (spec issue 447): one read that changed since
/// says so, and `open` gets the folder to show.
fn stored_files(ui: &mut egui::Ui, files: &crabsim_ui::stored::Files, open: &mut Option<String>) {
    ui.horizontal(|row| {
        row.label(egui::RichText::new("Files").strong()).on_hover_text("The CSV files the model's code read and wrote");
        if let Some(folder) = &files.folder
            && row.small_button("Open folder").on_hover_text(format!("Where each observation's files are: {}", crabsim_ui::code_window::plain_path(folder))).clicked()
        {
            *open = Some(folder.clone());
        }
    });
    for read in &files.read {
        ui.horizontal_wrapped(|row| {
            row.label(egui::RichText::new("read").weak());
            row.label(&read.file);
            if let Some(why) = &read.why_not {
                row.colored_label(c32(pal().note), why);
            }
            if read.changed_since {
                row.colored_label(c32(pal().note), "changed since").on_hover_text("The file holds something else than this run read: run it again for figures on what it holds now");
            }
        });
    }
    for written in &files.written {
        ui.horizontal_wrapped(|row| {
            row.label(egui::RichText::new("wrote").weak());
            row.label(&written.file);
            row.label(egui::RichText::new(written.words()).weak());
        });
        for (observation, why) in &written.failed {
            ui.add(egui::Label::new(egui::RichText::new(format!("Observation {observation} couldn't write it: {why}")).color(c32(pal().problem))).wrap());
        }
    }
    if files.more > 0 {
        ui.label(egui::RichText::new(format!("and {} more", files.more)).weak());
    }
}

/// A stored run's results, laid out as the Results tab lays out the live session's: its settings,
/// how far it got, failed observations, verdicts, gridlocks, the likely bottleneck and a table per
/// kind of object, `older` when it ran an earlier version of the open model. A name of the open
/// model's objects selects it on a click and opens its window on a double-click.
fn stored_run_view(ui: &mut egui::Ui, run: &crabsim_ui::stored::StoredRun, older: bool, objects: &HashMap<String, u32>, folder: &mut Option<String>) -> Option<Chosen> {
    let mut chosen = None;
    let pick = |ui: &mut egui::Ui, name: &str, chosen: &mut Option<Chosen>| match objects.get(name) {
        Some(&id) => {
            let link = ui.link(name).on_hover_text("Click to select it on the canvas, double-click for its window");
            if link.double_clicked() {
                *chosen = Some(Chosen::Open(id));
            } else if link.clicked() {
                *chosen = Some(Chosen::Select(id));
            }
        }
        None => {
            ui.label(name).on_hover_text("The open model has no object of this name");
        }
    };
    let title = match &run.label {
        Some(label) => format!("{label} ({})", run.id),
        None => run.id.clone(),
    };
    ui.horizontal_wrapped(|row| {
        row.heading(title);
        row.label(format!("{}, {}", run.model, run.state));
        quick_mark(row, run.quick);
        draft_mark(row, &run.drafts);
        if older {
            row.colored_label(c32(pal().note), "older model").on_hover_text("It ran an earlier version of this model: the file changed since");
        }
    });
    ui.add(egui::Label::new(egui::RichText::new(run.settings_words()).weak()).wrap());
    if let Some(progress) = run.progress_words() {
        ui.colored_label(c32(pal().note), progress);
    }
    for failed in &run.failed {
        let at = failed.at.as_deref().map(|at| format!(" at {at}")).unwrap_or_default();
        ui.add(egui::Label::new(egui::RichText::new(format!("Observation {} failed{at}: {}", failed.observation, failed.error)).color(c32(pal().problem))).wrap());
    }
    ui.add_space(6.0);

    if !run.verdicts.is_empty() {
        ui.label(egui::RichText::new("What the model must do").strong()).on_hover_text("Each line's verdict in this run, judged on the observations that ended");
        let names: Vec<String> = objects.keys().cloned().collect();
        for verdict in &run.verdicts {
            let (mark, colour) = stored_verdict_mark(&verdict.verdict);
            ui.horizontal_wrapped(|row| {
                row.colored_label(colour, mark);
                row.strong(&verdict.id);
                if let Some(name) = line_code(row, &verdict.text, &names)
                    && let Some(&id) = objects.get(&name)
                {
                    chosen = Some(Chosen::Select(id));
                }
                if let Some(found) = &verdict.found {
                    row.weak(found);
                }
            });
            if let Some(note) = &verdict.note {
                ui.indent(("verdict note", &verdict.id), |inside| {
                    inside.add(egui::Label::new(egui::RichText::new(note).weak()).wrap());
                });
            }
        }
        ui.add_space(8.0);
    }

    for finding in &run.findings {
        ui.horizontal_wrapped(|row| {
            let label = row.colored_label(c32(pal().note), finding.label());
            if let Some(hover) = finding.hover() {
                label.on_hover_text(hover);
            }
            row.label(&finding.says);
        });
    }
    if !run.findings.is_empty() {
        ui.add_space(8.0);
    }

    if !run.files.is_empty() {
        stored_files(ui, &run.files, folder);
        ui.add_space(8.0);
    }

    if let Some(drains) = run.table("Drains") {
        stored_table(ui, drains, &pick, &mut chosen);
        ui.add_space(8.0);
    }
    if let Some(likely) = &run.bottleneck {
        ui.label(egui::RichText::new("Likely bottleneck").strong()).on_hover_text(crabsim_catalogue::bottleneck::RULE);
        ui.horizontal(|row| {
            pick(row, &likely.instance, &mut chosen);
            row.label(format!("full_or_interrupted_share {}", percent(likely.full_or_interrupted)));
        });
        next_in_line(ui, &likely.next, |row, name| pick(row, name, &mut chosen));
        for (name, blocked) in &likely.upstream {
            ui.label(format!("Upstream {name}: {} {}", Figure::BlockedShare.name(), percent(*blocked)));
        }
        for (name, idle) in &likely.downstream {
            ui.label(format!("Downstream {name}: {} {}", Figure::IdleShare.name(), percent(*idle)));
        }
        ui.label(egui::RichText::new(MAKE_SURE).weak());
        ui.add_space(8.0);
    }
    for table in run.tables.iter().filter(|table| table.heading != "Drains") {
        stored_table(ui, table, &pick, &mut chosen);
        ui.add_space(8.0);
    }
    if run.tables.is_empty() && !run.going() {
        ui.label(egui::RichText::new("No figures: no observation of it ended.").weak());
    }
    chosen
}

/// One kind's table of a stored run: a row per object, a column per figure any of them has, each
/// its mean ± half its 95% interval over the observations.
fn stored_table(ui: &mut egui::Ui, table: &crabsim_ui::stored::KindTable, pick: &impl Fn(&mut egui::Ui, &str, &mut Option<Chosen>), chosen: &mut Option<Chosen>) {
    ui.label(egui::RichText::new(table.heading).strong());
    egui::ScrollArea::horizontal().id_salt(("stored", table.heading)).show(ui, |ui| {
        egui::Grid::new(("stored table", table.heading)).num_columns(table.columns.len() + 1).spacing([10.0, 2.0]).striped(true).show(ui, |grid| {
            grid.label("");
            for column in &table.columns {
                figure_header(grid, column.0);
            }
            grid.end_row();
            for (name, figures) in &table.rows {
                pick(grid, name, chosen);
                for (column, figure) in table.columns.iter().zip(figures) {
                    grid.label(figure.map_or_else(|| "–".to_string(), |figure| figure.text(column.unit())));
                }
                grid.end_row();
            }
        });
    });
}

/// An experiment's table: a row for the base and each variant, a column per figure with its mean,
/// interval and difference from the base, and whether it meets every agreed line. A table only,
/// no charts. A variant's name opens its own results: the run clicked, if one was.
fn experiment_table(panel: &mut egui::Ui, table: &Table) -> Option<String> {
    let mut clicked = None;
    panel.heading(format!("Experiment {}", table.experiment));
    panel.label(format!("{}, {} observations each, same seeds: a difference is paired by observation", table.model, table.observations));
    panel.separator();
    egui::ScrollArea::horizontal().id_salt("experiment rows").show(panel, |panel| {
        egui::Grid::new("experiment rows").striped(true).spacing([16.0, 4.0]).show(panel, |grid| {
            grid.strong("Variant");
            for figure in &table.figures {
                grid.strong(figure);
            }
            grid.strong("Lines");
            grid.end_row();
            for row in &table.rows {
                let label = if row.state == "done" { row.label.clone() } else { format!("{} ({})", row.label, row.state) };
                let text = if row.base { egui::RichText::new(label).strong() } else { egui::RichText::new(label) };
                let hover = if row.changes.is_empty() { format!("{}: click for its results", row.run) } else { format!("{}: {}. Click for its results", row.run, row.changes) };
                if grid.link(text).on_hover_text(hover).clicked() {
                    clicked = Some(row.run.clone());
                }
                for cell in &row.cells {
                    match cell {
                        Some(cell) => {
                            grid.vertical(|column| {
                                column.label(cell.text());
                                if let Some(difference) = cell.difference_text() {
                                    let text = egui::RichText::new(difference).small();
                                    let text = if cell.clear() { text.strong() } else { text.weak() };
                                    column.label(text).on_hover_text(if cell.clear() {
                                        "Its 95% interval leaves out 0: a clear difference from the base"
                                    } else {
                                        "Its 95% interval holds 0: no clear difference from the base"
                                    });
                                }
                            });
                        }
                        None => {
                            grid.label("");
                        }
                    }
                }
                grid.label(row.lines_text());
                grid.end_row();
            }
        });
    });
    clicked
}

/// Carries out what the user did in the Runs tab: an object chosen is given back for the canvas.
fn runs_asked(ui: &mut Ui, asked: RunsAsk) -> Option<Chosen> {
    let done = match asked {
        RunsAsk::Object(chosen) => return Some(chosen),
        RunsAsk::Folder(folder) => {
            open_folder(ui, &folder);
            return None;
        }
        RunsAsk::Show(shown) => {
            ui.runs.show(shown);
            ui.runs_read = None;
            return None;
        }
        RunsAsk::Label(run, label) => ui.workspace.label_run(&run, label.as_deref()).map(|()| run),
        RunsAsk::Cancel(run) => ui.workspace.cancel_run(&run).map(|()| run),
        RunsAsk::Forget(run) => ui.workspace.forget_run(&run).map(|()| {
            if ui.runs.shown_run() == Some(run.as_str()) || ui.runs.shown_experiment() == Some(run.as_str()) {
                ui.runs.close();
            }
            run
        }),
    };
    match done {
        Ok(run) => {
            ui.runs.refusal = None;
            ui.runs.forget_kept(&run);
        }
        Err(error) => ui.runs.refusal = Some(error),
    }
    // The list and what shows are read again at once.
    ui.runs_read = None;
    None
}

/// Keeps the bottom dock's open tab, fold and height for the next window.
fn keep_bottom(ui: &mut Ui) {
    if let Some(file) = &ui.remembered_file
        && let Err(error) = ui.bottom.write(file)
    {
        ui.build_error = Some(format!("The dock couldn't be kept for next time: {error}"));
    }
}

/// Shows `tab` in the bottom dock, unfolding it, as a key or a link does.
fn show_tab(ui: &mut Ui, tab: DockTab) {
    if !ui.bottom.showing(tab) {
        ui.bottom.show(tab);
        keep_bottom(ui);
    }
}

/// Shows the run `id` in the Runs tab, as a link to it does, reading it at once.
fn open_run(ui: &mut Ui, id: &str) {
    show_tab(ui, DockTab::Runs);
    ui.runs.go_to(id);
    ui.runs_read = None;
}

/// Shows what the model must do, `t5`, with the keyboard on its first control, and reads the
/// status again.
fn open_status(ui: &mut Ui) {
    show_tab(ui, DockTab::MustDo);
    ui.status_tab.open();
    ui.workspace.ask_status();
}

/// The height of the dock's row of tabs, all a folded dock shows.
const DOCK_TABS_HEIGHT: f32 = 40.0;

/// What a click on the dock's tab row asked: a tab clicked once, or twice (or Maximize).
#[derive(Clone, Copy, Debug, PartialEq)]
enum DockClick {
    Once(DockTab),
    Twice(DockTab),
    /// The ? beside Maximize: what the open tab is for, under the tabs.
    Help,
}

/// The dock's row of tabs, with fold and Maximize on the right. The buttons are placed first, from
/// the right, and the tabs scroll sideways in the room they leave, so in a narrow window the two
/// never draw over each other.
fn dock_tabs(dock: &mut egui::Ui, bottom: &BottomDock, waiting: usize, explained: bool) -> Option<DockClick> {
    let mut asked = None;
    dock.horizontal(|row| {
        row.set_min_height(DOCK_TABS_HEIGHT - 10.0);
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            let (fold, hint) = if bottom.folded() { ("\u{25b4}", "Unfold the dock") } else { ("\u{25be}", "Fold the dock to its tabs") };
            if row.small_button(fold).on_hover_text(hint).clicked() {
                asked = Some(DockClick::Once(bottom.open()));
            }
            if !bottom.folded() {
                let (words, hint) = if bottom.maximized() { ("Restore", "Back to the height dragged to") } else { ("Maximize", "Over the canvas, as a double-click on a tab does") };
                if row.small_button(words).on_hover_text(hint).clicked() {
                    asked = Some(DockClick::Twice(bottom.open()));
                }
                if row.selectable_label(explained, "?").on_hover_text("What this tab is for").clicked() {
                    asked = Some(DockClick::Help);
                }
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                egui::ScrollArea::horizontal().id_salt("dock tabs").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).auto_shrink([false, true]).show(row, |row| {
                    row.horizontal(|row| {
                        for tab in DockTab::ALL {
                            let waiting = if tab == DockTab::MustDo { waiting } else { 0 };
                            let words = if waiting > 0 { format!("{} \u{b7} {waiting} waiting", tab.name()) } else { tab.name().to_string() };
                            let text = if waiting > 0 && !bottom.showing(tab) { egui::RichText::new(words).color(c32(pal().note)) } else { egui::RichText::new(words) };
                            let response = row.selectable_label(bottom.showing(tab), text).on_hover_text(format!("{} Click the open tab to fold the dock, double-click to maximize it.", tab.hint()));
                            if response.double_clicked() {
                                asked = Some(DockClick::Twice(tab));
                            } else if response.clicked() {
                                asked = Some(DockClick::Once(tab));
                            }
                        }
                    });
                });
            });
        });
    });
    asked
}

/// The panel of the bottom dock, as `bottom` is: folded to its row of tabs, maximized over the
/// canvas, or at the height the user dragged it to, `add` drawing in it. Every tab fills the dock,
/// so the height never follows a tab with little to show, such as an empty Log: egui sizes a
/// resizable panel by its contents. The height kept is the dock's own: when the window was too
/// small for it, egui's kept size is let go once the window has room again.
fn dock_panel<R>(root: &mut egui::Ui, bottom: &BottomDock, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    const RESIZABLE: &str = "bottom dock";
    let available = root.available_rect_before_wrap().height();
    let frame = egui::Frame::new().fill(c32(pal().panel)).inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 6 });
    // Each way of showing it is a panel of its own, so a maximized dock's height isn't kept as the
    // height dragged to.
    let panel = if bottom.folded() {
        egui::Panel::bottom("bottom dock folded").exact_size(DOCK_TABS_HEIGHT).resizable(false)
    } else if bottom.maximized() {
        egui::Panel::bottom("bottom dock maximized").exact_size(available).resizable(false)
    } else {
        let most = (available - 120.0).max(BottomDock::LEAST);
        let height = bottom.height().min(most);
        let id = egui::Id::new(RESIZABLE);
        let kept = egui::PanelState::load(root.ctx(), id).map(|state| state.size().y);
        let dragging = root.ctx().input(|input| input.pointer.any_down());
        if !dragging && kept.is_some_and(|kept| (kept - height).abs() >= 1.0) {
            root.ctx().data_mut(|data| data.remove::<egui::PanelState>(id));
        }
        egui::Panel::bottom(RESIZABLE).resizable(true).default_size(height).size_range(BottomDock::LEAST..=most)
    };
    let folded = bottom.folded();
    panel.frame(frame).show(root, |dock| {
        dock.set_min_width(dock.available_width());
        if !folded {
            dock.set_min_height(dock.available_height());
        }
        add(dock)
    })
}

/// The bottom dock (spec issue 297, PR 4): its row of tabs, "N waiting" on What the model must do
/// while requests wait for the user, fold and maximize at its right, and the open tab's contents
/// unless folded. Returns what a Results or Log line chose and where the dock's top is, where the
/// canvas ends.
fn bottom_dock(ctx: &egui::Context, root: &mut egui::Ui, ui: &mut Ui) -> (Option<Chosen>, f32) {
    let mut chosen = None;
    let mut runs_ask = None;
    let mut status_ask = None;
    let mut clicked = None;
    let mut double = None;
    let resizable = !ui.bottom.folded() && !ui.bottom.maximized();
    let bottom = ui.bottom;
    let shown = dock_panel(root, &bottom, |dock| {
        let waiting = ui.workspace.waiting_for_user();
        match dock_tabs(dock, &ui.bottom, waiting, ui.dock_explained) {
            Some(DockClick::Once(tab)) => clicked = Some(tab),
            Some(DockClick::Twice(tab)) => double = Some(tab),
            Some(DockClick::Help) => ui.dock_explained = !ui.dock_explained,
            None => {}
        }
        if ui.bottom.folded() {
            return;
        }
        if ui.dock_explained {
            dock.label(egui::RichText::new(ui.bottom.open().about()).weak());
        }
        dock.separator();
        match ui.bottom.open() {
            DockTab::MustDo => {
                work_out_facts(ui);
                let names: Vec<String> = ui.workspace.model().instances.iter().map(|instance| instance.name.clone()).collect();
                let status = ui.status.as_ref().map(|(status, _)| status);
                // Checking a scenario builds what its run needs, as a run on the canvas does.
                ui.status_tab.problems = if ui.workspace.flaws().is_some_and(|flaws| !flaws.builds.is_empty()) { 0 } else { ui.workspace.problem_count() };
                let selected = selected_names(&ui.view);
                let open = must_do::Open { path: ui.workspace.opened(), status, model: ui.workspace.latest(), hash: ui.workspace.file_hash(), names: &names, selected: &selected };
                status_ask = status_in_dock(dock, open, &mut ui.status_tab);
            }
            DockTab::Results => {
                let results = ui.view.results().map(|results| (ui.view.results_time(&results), results));
                egui::ScrollArea::both().auto_shrink([false, false]).show(dock, |dock| {
                    let drafts: Vec<String> = ui.workspace.drafts().into_iter().collect();
                    if results.is_some() {
                        draft_mark(dock, &drafts.join(", "));
                    }
                    let status = ui.status.as_ref().and_then(|(status, _)| status.as_ref().ok());
                    let beside = ui.workspace.beside_the_last_check(ui.view.full_state(), results.as_ref().map(|(_, results)| results), status);
                    let compared = beside.as_ref().and_then(|beside| scenario_results(dock, beside));
                    chosen = results_view(dock, results.as_ref().map(|(at, results)| (at.as_str(), results)), &mut ui.results_sort).or(compared);
                });
            }
            DockTab::Runs => {
                let objects: HashMap<String, u32> = ui.view.objects().iter().map(|object| (object.name.clone(), object.id)).collect();
                let model = ui.workspace.opened().map(str::to_owned);
                let hash = ui.workspace.model_hash().map(str::to_owned);
                runs_ask = runs_tab(dock, &mut ui.runs, model.as_deref(), hash.as_deref(), &objects);
            }
            DockTab::Log => chosen = log_contents(dock, ui),
        }
    });
    if let Some(tab) = double {
        ui.bottom.double_click(tab);
        keep_bottom(ui);
    } else if let Some(tab) = clicked {
        ui.bottom.click(tab);
        keep_bottom(ui);
    }
    // Only a drag of its top edge changes the height kept: one tab's contents never do, and
    // neither does a window too small for it for now.
    let dragging = ctx.input(|input| input.pointer.any_down() || input.pointer.any_released());
    if resizable && dragging && ui.bottom.set_height(shown.response.rect.height()) {
        ui.bottom_unsaved = true;
    }
    // The height is kept once the drag that changed it ends.
    if ui.bottom_unsaved && !ctx.input(|input| input.pointer.any_down()) {
        ui.bottom_unsaved = false;
        keep_bottom(ui);
    }
    if let Some(asked) = runs_ask {
        if let Some(object) = runs_asked(ui, asked) {
            chosen = Some(object);
        }
        ctx.request_repaint();
    }
    match status_ask {
        // Esc in a field of the tab gives the keyboard back to the canvas.
        Some(StatusAsk::GiveBack) => ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        }),
        Some(asked) => {
            status_asked(ui, asked);
            ctx.request_repaint();
        }
        None => {}
    }
    (chosen, shown.response.rect.top())
}

/// Keeps the rail's open place and its panel's width for the next window.
fn keep_left(ui: &mut Ui) {
    if let Some(file) = &ui.remembered_file
        && let Err(error) = ui.left.write(file)
    {
        ui.build_error = Some(format!("The panel couldn't be kept for next time: {error}"));
    }
}

/// Opens `place`'s panel, as a key does, and keeps it.
fn show_place(ui: &mut Ui, place: Place) {
    if ui.left.open != Some(place) {
        ui.left.show(place);
        keep_left(ui);
    }
}

/// The icon rail: a button for each place, Settings at the foot, the open one marked. Returns the
/// place clicked.
fn icon_rail(rail: &mut egui::Ui, open: Option<Place>) -> Option<Place> {
    let mut clicked = None;
    let mut button = |rail: &mut egui::Ui, place: Place| {
        let (rect, response) = rail.allocate_exact_size(egui::vec2(RAIL_WIDTH - 12.0, 40.0), egui::Sense::click());
        let active = open == Some(place);
        let painter = rail.painter();
        if active || response.hovered() {
            painter.rect_filled(rect, 6.0, c32(if active { pal().raised } else { pal().hover }));
        }
        if active {
            let bar = egui::Rect::from_min_size(egui::pos2(rect.left() - 6.0, rect.top() + 8.0), egui::vec2(3.0, rect.height() - 16.0));
            painter.rect_filled(bar, 1.5, c32(pal().accent));
        }
        let colour = c32(if active || response.hovered() { pal().text } else { pal().muted });
        paint_place(painter, rect.center(), place, colour);
        if response.on_hover_text(format!("{}: {}", place.name(), place.hint())).clicked() {
            clicked = Some(place);
        }
        rail.add_space(4.0);
    };
    rail.with_layout(egui::Layout::top_down(egui::Align::Center), |rail| {
        for place in Place::ALL.into_iter().filter(|&place| place != Place::Settings) {
            button(rail, place);
        }
        rail.with_layout(egui::Layout::bottom_up(egui::Align::Center), |rail| button(rail, Place::Settings));
    });
    clicked
}

/// Draws a place's icon, about 20 points across, around `centre`.
fn paint_place(painter: &egui::Painter, centre: egui::Pos2, place: Place, colour: egui::Color32) {
    let stroke = egui::Stroke::new(1.6, colour);
    let (x, y) = (centre.x, centre.y);
    match place {
        // A target: what the model must hit.
        Place::Study => {
            painter.circle_stroke(centre, 9.0, stroke);
            painter.circle_stroke(centre, 5.0, stroke);
            painter.circle_filled(centre, 1.8, colour);
        }
        // A page with lines: a model file.
        Place::Models => {
            let page = egui::Rect::from_center_size(centre, egui::vec2(14.0, 18.0));
            painter.rect_stroke(page, 2.0, stroke, egui::StrokeKind::Middle);
            for dy in [-4.0, 0.0, 4.0] {
                painter.line_segment([egui::pos2(x - 4.0, y + dy), egui::pos2(x + 4.0, y + dy)], stroke);
            }
        }
        // Books on a shelf.
        Place::Libraries => {
            for (left, height) in [(-9.0, 16.0), (-3.5, 18.0), (2.0, 14.0)] {
                let book = egui::Rect::from_min_max(egui::pos2(x + left, y + 9.0 - height), egui::pos2(x + left + 4.0, y + 9.0));
                painter.rect_stroke(book, 1.0, stroke, egui::StrokeKind::Middle);
            }
            painter.line_segment([egui::pos2(x + 6.5, y - 4.0), egui::pos2(x + 10.0, y + 9.0)], stroke);
        }
        // A floor plan: walls, one of them inside, with a door.
        Place::Layout => {
            let walls = egui::Rect::from_center_size(centre, egui::vec2(19.0, 16.0));
            painter.rect_stroke(walls, 1.0, stroke, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(x - 1.0, y - 8.0), egui::pos2(x - 1.0, y - 1.0)], stroke);
            painter.line_segment([egui::pos2(x - 1.0, y + 4.0), egui::pos2(x - 1.0, y + 8.0)], stroke);
            painter.line_segment([egui::pos2(x - 1.0, y - 1.0), egui::pos2(x + 4.0, y - 1.0)], stroke);
        }
        // A clock.
        Place::History => {
            painter.circle_stroke(centre, 9.0, stroke);
            painter.line_segment([centre, egui::pos2(x, y - 6.0)], stroke);
            painter.line_segment([centre, egui::pos2(x + 4.5, y + 2.0)], stroke);
        }
        // A cog.
        Place::Settings => {
            painter.circle_stroke(centre, 4.0, stroke);
            for step in 0..8 {
                let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                let (sin, cos) = angle.sin_cos();
                painter.line_segment([egui::pos2(x + 6.5 * cos, y + 6.5 * sin), egui::pos2(x + 9.5 * cos, y + 9.5 * sin)], egui::Stroke::new(2.2, colour));
            }
            painter.circle_stroke(centre, 7.0, stroke);
        }
    }
}

/// The Study panel, until the study's own design round: what a study will be, and the way to
/// what the model must do today. Returns whether the Status window was asked for.
fn study_panel(panel: &mut egui::Ui, workspace: &Workspace) -> bool {
    panel.label(
        egui::RichText::new("A study will hold what the model must do, so models can be swapped underneath and tested against the same goals. It comes after its own design round.")
            .weak(),
    );
    panel.add_space(10.0);
    if workspace.opened().is_none() {
        panel.weak("Open a model to see where it stands.");
        return false;
    }
    let waiting = workspace.waiting_for_user();
    if waiting > 0 {
        panel.colored_label(c32(pal().note), format!("{waiting} request{} wait{} for your answer", plural(waiting), if waiting == 1 { "s" } else { "" }));
    }
    panel
        .button("What the model must do  (t5)")
        .on_hover_text("Its scenarios with what it must do in each, and the requests waiting, in the dock.")
        .clicked()
}

/// The Settings panel's theme and keys. Returns the theme chosen, if another.
fn settings_panel(panel: &mut egui::Ui, theme: Theme, keys_help: &mut bool) -> Option<Theme> {
    let mut chosen = None;
    panel.label(egui::RichText::new("Theme").strong());
    panel.horizontal(|row| {
        for (choice, words) in [(Theme::Dark, "Dark"), (Theme::Light, "Light")] {
            if row.selectable_label(theme == choice, words).on_hover_text("The canvas stays dark in both, so each state keeps its colour.").clicked() && theme != choice {
                chosen = Some(choice);
            }
        }
    });
    panel.add_space(10.0);
    panel.label(egui::RichText::new("Keys").strong());
    if panel.button("The list of keys  (?)").on_hover_text("Every key the canvas takes, by what it does.").clicked() {
        *keys_help = true;
    }
    chosen
}

/// A badge's colour role: the problem colour for not met, the note colour for undecided.
fn badge_role(badge: &Badge) -> theme::Rgb {
    match badge.standing() {
        Standing::NotMet => pal().problem,
        Standing::Undecided => pal().note,
    }
}

/// A badge's colour, dimmed when its verdicts are from before a change.
fn badge_colour(badge: &Badge) -> egui::Color32 {
    let colour = c32(badge_role(badge));
    if badge.stale() { colour.gamma_multiply(0.45) } else { colour }
}

/// Keeps the open windows above the marks on the canvas: egui puts an area that has just come, or
/// was just pressed, over everything of its kind, and a window's figures would be read through the
/// badges of the objects behind it. The windows keep their order among themselves.
fn keep_above(ctx: &egui::Context, windows: &[egui::LayerId], marks: &[egui::LayerId]) {
    ctx.memory_mut(|memory| {
        let (mut in_order, mut covered) = (Vec::new(), false);
        for layer in memory.layer_ids() {
            if windows.contains(&layer) {
                in_order.push(layer);
            } else {
                covered |= !in_order.is_empty() && marks.contains(&layer);
            }
        }
        if covered {
            in_order.into_iter().for_each(|window| memory.areas_mut().move_to_top(window));
        }
    });
}

/// The marks of a model's problems (spec issue 353, PR E3): a triangle in the problem colour at the
/// top left of each object, and in the middle of each connection, that a problem is about.
/// Hovering over one says its first problem, and a click gives what it is on, to select.
fn problem_marks(ctx: &egui::Context, ui: &Ui, camera: &ViewCamera, canvas: egui::Rect, drawn: &mut Vec<egui::LayerId>) -> Option<MarkedOn> {
    const SIZE: f32 = 20.0;
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let mut clicked = None;
    for (at, mark) in ui.view.problem_marks() {
        let at = camera.to_screen(at, size);
        let at = egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32);
        if !canvas.contains(at) {
            continue;
        }
        let area = egui::Area::new(egui::Id::new(("problem mark", mark.on))).fixed_pos(at - egui::Vec2::splat(SIZE / 2.0)).constrain(false).order(egui::Order::Middle).show(ctx, |area| {
            let (rect, response) = area.allocate_exact_size(egui::Vec2::splat(SIZE), egui::Sense::click());
            let points = vec![rect.center_top() + egui::vec2(0.0, 1.0), rect.right_bottom() - egui::vec2(0.0, 2.0), rect.left_bottom() - egui::vec2(0.0, 2.0)];
            area.painter().add(egui::Shape::convex_polygon(points, c32(pal().problem), egui::Stroke::new(1.5, c32(theme::CANVAS))));
            let ink = c32(theme::ink_on(pal().problem));
            area.painter().text(rect.center() + egui::vec2(0.0, 2.5), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(13.0), ink);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, mark.hover()));
            response.on_hover_ui(|hover| {
                hover.set_max_width(HOVER_WIDTH);
                prose(hover, &mark.hover());
            })
        });
        drawn.push(area.response.layer_id);
        if area.inner.clicked() {
            clicked = Some(mark.on);
        }
    }
    clicked
}

/// The verdict badges (spec issue 297, after its stack): a round mark with its count of lines at
/// the top right of each object a line not met or undecided is about, and a chip at the canvas's
/// top right for the lines about the model or a class's mean. Hovering one lists its lines; a
/// click gives the line to open in What the model must do.
fn verdict_badges(ctx: &egui::Context, ui: &Ui, camera: &ViewCamera, canvas: egui::Rect, drawn: &mut Vec<egui::LayerId>) -> Option<(String, Option<String>)> {
    let lines = match &ui.status {
        Some((Ok(status), _)) => status.expectations.as_slice(),
        _ => &[],
    };
    let names: HashSet<&str> = ui.view.objects().iter().map(|object| object.name.as_str()).collect();
    let badges = crabsim_ui::badges::badges(lines, &ui.verdicts.judged, &ui.status_tab.rules, &names);
    if badges.is_empty() {
        return None;
    }
    let mut clicked = None;
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let screen = |point: Point| {
        let at = camera.to_screen(point, size);
        egui::pos2(canvas.min.x + at.x as f32, canvas.min.y + at.y as f32)
    };
    const RADIUS: f32 = 9.0;
    for object in ui.view.objects() {
        let Some(badge) = badges.on.get(&object.name) else { continue };
        let (sin, cos) = object.rotation_degrees.to_radians().sin_cos();
        let half_height = (sin.abs() * object.length + cos.abs() * object.width) / 2.0;
        let half_width = (cos.abs() * object.length + sin.abs() * object.width) / 2.0;
        let corner = screen(Point { x: object.centre.x + half_width, y: object.centre.y + half_height });
        if !canvas.contains(corner) {
            continue;
        }
        let colour = badge_colour(badge);
        let area = egui::Area::new(egui::Id::new(("verdict badge", &object.name))).fixed_pos(corner - egui::vec2(RADIUS, RADIUS)).order(egui::Order::Middle).show(ctx, |area| {
            let (rect, response) = area.allocate_exact_size(egui::vec2(2.0 * RADIUS, 2.0 * RADIUS), egui::Sense::click());
            let painter = area.painter();
            painter.circle(rect.center(), RADIUS, colour, egui::Stroke::new(1.5, c32(theme::CANVAS)));
            let count = badge.count().to_string();
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, count, egui::FontId::proportional(12.0), {
                let ink = c32(theme::ink_on(badge_role(badge)));
                if badge.stale() { ink.gamma_multiply(0.6) } else { ink }
            });
            response.on_hover_text(badge.hover())
        });
        drawn.push(area.response.layer_id);
        if area.inner.clicked() {
            clicked = badge.first().map(|line| (line.id.clone(), line.scenario.clone()));
        }
    }
    if !badges.chip.lines.is_empty() {
        let badge = &badges.chip;
        let at = egui::pos2(canvas.max.x - 10.0, canvas.min.y + 10.0);
        let area = egui::Area::new(egui::Id::new("verdict chip")).fixed_pos(at).pivot(egui::Align2::RIGHT_TOP).order(egui::Order::Middle).show(ctx, |area| {
            egui::Frame::new().fill(c32(pal().panel)).stroke(egui::Stroke::new(1.5, badge_colour(badge))).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 4)).show(area, |frame| {
                let words = match badge.standing() {
                    Standing::NotMet => "not met",
                    Standing::Undecided => "undecided",
                };
                let count = badge.count();
                let text = format!("{count} expectation{} {words}", plural(count));
                frame.add(egui::Label::new(egui::RichText::new(text).color(badge_colour(badge))).sense(egui::Sense::click())).on_hover_text(badge.hover())
            })
        });
        drawn.push(area.response.layer_id);
        if area.inner.inner.clicked() {
            clicked = badge.first().map(|line| (line.id.clone(), line.scenario.clone()));
        }
    }
    clicked
}

/// The Paths bar at the canvas's top left: a toggle for each view, and the settings behind them
/// (`paths_tab`) in a window under the bar while open.
fn paths_bar(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) {
    if !ui.view.has_model() {
        return;
    }
    let at = canvas.left_top() + egui::vec2(10.0, 10.0);
    let bar = egui::Area::new(egui::Id::new("paths bar")).fixed_pos(at).order(egui::Order::Middle).show(ctx, |area| {
        egui::Frame::new().fill(c32(pal().panel)).stroke(egui::Stroke::new(1.0, c32(pal().line))).corner_radius(6.0).inner_margin(4.0).show(area, |frame| {
            frame.horizontal(|row| {
                let paths = &mut ui.paths;
                for (on, words, hint) in [
                    (&mut paths.route_on, "Route", "Highlight a route from one object to another."),
                    (&mut paths.weights_on, "Weights", "Each object's weight, written above it."),
                    (&mut paths.strategies_on, "Strategies", "How each object picks the successor for its MU."),
                ] {
                    if row.selectable_label(*on, words).on_hover_text(hint).clicked() {
                        *on = !*on;
                        // A route needs its ends, chosen in the settings.
                        if words == "Route" && *on {
                            ui.paths_open = true;
                        }
                    }
                }
                if row.selectable_label(ui.verdicts.on(), "Verdicts").on_hover_text("A badge on each object a line not met or undecided is about.").clicked() {
                    ui.verdicts.hidden = !ui.verdicts.hidden;
                    if let Some(file) = &ui.remembered_file
                        && let Err(error) = ui.verdicts.write(file)
                    {
                        ui.build_error = Some(format!("The badges' setting couldn't be kept for next time: {error}"));
                    }
                }
                let more = if ui.paths_open { "Paths \u{25be}" } else { "Paths \u{25b8}" };
                if row.selectable_label(ui.paths_open, more).on_hover_text("What routes and weights weigh, the route's ends and the routes found.").clicked() {
                    ui.paths_open = !ui.paths_open;
                }
            });
        });
    });
    if ui.paths_open {
        let mut open = true;
        let live = ui.view.live_figure("mus_in").is_some();
        let id = egui::Id::new("paths window");
        let window = egui::Window::new("Paths").id(id).default_pos(bar.response.rect.left_bottom() + egui::vec2(0.0, 6.0)).default_width(300.0).collapsible(false);
        above_the_bar(ctx, window, id, canvas_with_bar(ui))
            .open(&mut open)
            .show(ctx, |window| {
                egui::ScrollArea::vertical().show(window, |window| paths_tab(window, &mut ui.paths, ui.view.objects(), live, &ui.workspace));
            });
        ui.paths_open = open;
    }
}


#[cfg(test)]
pub(crate) mod tests {
    /// A context with crabsim's fonts and look, as every pass gives its own.
    /// The rail and the left panel at its widest, as the window draws them beside the chat.
    fn left_column(root: &mut egui::Ui) {
        egui::Panel::left("rail").exact_size(RAIL_WIDTH).show(root, |rail| rail.label("M"));
        egui::Panel::left("left panel").exact_size(LeftPanel::MOST).show(root, |panel| panel.label("line.json"));
    }

    pub(crate) fn styled() -> egui::Context {
        let ctx = egui::Context::default();
        super::style_context(&ctx, super::Theme::Dark);
        ctx
    }

    /// Object windows over a canvas ending at y 730 while the window bar shows, over the dock
    /// (issue 382): enlarged or moved past the bar one stops above it, where it is, and one that
    /// reached past it before the bar came is moved up, then made lower, never over the top bar.
    #[test]
    fn a_window_stays_above_the_window_bar_however_it_is_dragged() {
        let canvas = egui::Rect::from_min_max(egui::pos2(300.0, 60.0), egui::pos2(1500.0, 730.0));
        let floor = canvas.max.y - crabsim_ui::window_bar::HEIGHT;
        struct Stage {
            ctx: egui::Context,
            time: f64,
        }
        impl Stage {
            /// Draws a frame and gives where the window is after it.
            fn frame(&mut self, events: Vec<egui::Event>, bar: Option<egui::Rect>) -> egui::Rect {
                self.time += 0.02;
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
                let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
                let id = egui::Id::new("object window");
                let _ = self.ctx.clone().run_ui(input, |root| {
                    let window = egui::Window::new("Station 1").title_bar(false).id(id).default_pos(egui::pos2(900.0, 100.0)).default_size(egui::vec2(300.0, 300.0));
                    super::above_the_bar(root.ctx(), window, id, bar).resizable(true).vscroll(false).show(root.ctx(), |inside| {
                        inside.label("Station 1");
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(inside, |body| {
                            for row in 0..100 {
                                body.label(format!("row {row}"));
                            }
                        });
                    });
                });
                self.ctx.memory(|memory| memory.area_rect(id)).expect("drawn")
            }

            /// Drags from `from` to `to` in steps and lets go, giving where the window was after each frame.
            fn drag(&mut self, from: egui::Pos2, to: egui::Pos2, bar: Option<egui::Rect>) -> Vec<egui::Rect> {
                let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                self.frame(vec![egui::Event::PointerMoved(from)], bar);
                self.frame(vec![egui::Event::PointerMoved(from)], bar);
                let mut seen = vec![self.frame(vec![button(from, true)], bar)];
                for step in 1..=20 {
                    seen.push(self.frame(vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / 20.0))], bar));
                }
                seen.push(self.frame(vec![button(to, false)], bar));
                for _ in 0..3 {
                    seen.push(self.frame(Vec::new(), bar));
                }
                seen
            }
        }
        let mut stage = Stage { ctx: styled(), time: 0.0 };
        let bar = Some(canvas);
        for _ in 0..3 {
            stage.frame(Vec::new(), bar);
        }
        // Its lower edge dragged past the bar, over the dock.
        let before = stage.frame(Vec::new(), bar);
        let enlarged = stage.drag(egui::pos2(before.center().x, before.max.y - 1.0), egui::pos2(before.center().x, 960.0), bar);
        for rect in &enlarged {
            assert!(rect.max.y <= floor + 1.0, "never past the bar: {rect:?}");
            assert!((rect.min.y - before.min.y).abs() <= 1.0, "its top stays: {rect:?}, from {before:?}");
        }
        let tall = *enlarged.last().unwrap();
        assert!(tall.max.y >= floor - 2.0, "down to the bar: {tall:?}");
        // Its upper edge still goes up.
        let up = *stage.drag(egui::pos2(tall.center().x, tall.min.y + 1.0), egui::pos2(tall.center().x, 80.0), bar).last().unwrap();
        assert!((up.min.y - 80.0).abs() < 4.0 && (up.max.y - tall.max.y).abs() <= 2.0, "{up:?}");
        // Dragged down by its title, it stops too, keeping its size, and goes up again.
        let small = *stage.drag(egui::pos2(up.center().x, up.max.y - 1.0), egui::pos2(up.center().x, 400.0), bar).last().unwrap();
        let title = |rect: egui::Rect| rect.min + egui::vec2(150.0, 14.0);
        let low = *stage.drag(title(small), title(small) + egui::vec2(-100.0, 800.0), bar).last().unwrap();
        assert!((low.max.y - floor).abs() <= 2.0 && (low.height() - small.height()).abs() <= 1.0, "{low:?}, from {small:?}");
        assert!((low.min.x - small.min.x + 100.0).abs() <= 1.0, "sideways as dragged: {low:?}");
        let high = *stage.drag(title(low), title(low) - egui::vec2(0.0, 200.0), bar).last().unwrap();
        assert!((low.min.y - high.min.y - 200.0).abs() <= 1.0, "{high:?}, from {low:?}");
        // With no bar it goes over the dock, and is pushed up when the bar comes.
        let over = *stage.drag(egui::pos2(high.center().x, high.max.y - 1.0), egui::pos2(high.center().x, 980.0), None).last().unwrap();
        assert!(over.max.y > 960.0, "{over:?}");
        // It comes while the button is down on the canvas, as a double-click opens the second window.
        let canvas_pressed = |pressed| egui::Event::PointerButton { pos: egui::pos2(400.0, 300.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        stage.frame(vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0)), canvas_pressed(true)], None);
        stage.frame(Vec::new(), bar);
        stage.frame(vec![canvas_pressed(false)], bar);
        let pushed = stage.frame(Vec::new(), bar);
        assert!(pushed.max.y <= floor + 1.0 && pushed.min.y >= canvas.min.y - 1.0, "{pushed:?}");
    }

    #[test]
    fn the_fonts_have_every_sign_the_bar_and_menus_show() {
        let ctx = styled();
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        let body = egui::FontId::proportional(theme::TEXT_SIZE);
        let mono = egui::FontId::monospace(theme::TEXT_SIZE);
        for sign in ["\u{25be}", "\u{25b4}", "\u{25b8}", "\u{25c2}", "\u{26a0}", "\u{d7}", "\u{b7}", "\u{2026}"] {
            assert!(ctx.fonts_mut(|fonts| fonts.has_glyphs(&body, sign)), "{sign} is missing from the body font");
        }
        assert!(ctx.fonts_mut(|fonts| fonts.has_glyphs(&mono, "00:00:00")));
    }

    use super::*;

    /// Runs one frame of an app with bevy_egui's own output system and the window's handling of
    /// repaints, on an egui context that has drawn `draw` for a few passes, and returns the
    /// redraws left asked for and when egui wants its next frame.
    fn redraws_after(draw: fn(&mut egui::Ui)) -> (usize, Repaint) {
        let mut app = App::new();
        app.add_message::<RequestRedraw>()
            .init_resource::<EguiRepaint>()
            .init_resource::<bevy_egui::EguiGlobalSettings>()
            .init_resource::<bevy_egui::input::WindowToEguiContextMap>()
            .init_resource::<bevy_egui::EguiClipboard>()
            .configure_sets(PostUpdate, (EguiPostUpdateSet::EndPass, EguiPostUpdateSet::ProcessOutput).chain())
            .add_systems(
                PostUpdate,
                (
                    (move |mut contexts: Query<(&mut EguiContext, &mut EguiFullOutput)>| {
                        for (mut context, mut output) in &mut contexts {
                            let ctx = context.get_mut().clone();
                            // egui draws a couple of frames at first, and one more after the
                            // keyboard moves: the last is as an idle window's would be.
                            for _ in 0..4 {
                                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
                                output.0 = Some(ctx.run_ui(input, &draw));
                            }
                        }
                    })
                    .in_set(EguiPostUpdateSet::EndPass),
                    bevy_egui::output::process_output_system.in_set(EguiPostUpdateSet::ProcessOutput),
                    read_egui_repaints.after(EguiPostUpdateSet::EndPass).before(EguiPostUpdateSet::ProcessOutput),
                    honour_egui_repaints.after(EguiPostUpdateSet::ProcessOutput),
                ),
            );
        app.world_mut().spawn(EguiContext::default());
        app.update();
        (app.world().resource::<Messages<RequestRedraw>>().len(), app.world().resource::<EguiRepaint>().0)
    }

    /// The cursor in a field asks egui for a frame at its next blink, which bevy_egui asked Bevy to
    /// draw at once, every frame: the window spun at thousands of frames a second with the cursor
    /// in the chat. egui's spinner wants its frames at once, so crabsim's own asks for one a
    /// `SPINNER_FRAME` instead.
    #[test]
    fn a_blinking_cursor_and_crabsims_spinner_ask_for_their_frames_later() {
        fn field(root: &mut egui::Ui) {
            let id = egui::Id::new("field");
            root.memory_mut(|memory| memory.request_focus(id));
            let mut text = String::from("Add a Buffer");
            root.add(egui::TextEdit::singleline(&mut text).id(id));
        }
        let (redraws, repaint) = redraws_after(field);
        assert!(matches!(repaint, Repaint::After(delay) if delay > Duration::from_millis(100)), "the next blink, not at once: {repaint:?}");
        assert_eq!(redraws, 0, "so no redraw is asked for now");

        let (redraws, repaint) = redraws_after(|root| {
            root.spinner();
        });
        assert_eq!(repaint, Repaint::Now);
        assert_eq!(redraws, 1, "egui's spinner asks for its next frame at once");

        let (redraws, repaint) = redraws_after(|root| {
            spinner(root);
        });
        assert!(matches!(repaint, Repaint::After(delay) if delay <= SPINNER_FRAME && delay > SPINNER_FRAME / 2), "crabsim's spinner turns a step a SPINNER_FRAME: {repaint:?}");
        assert_eq!(redraws, 0, "so no redraw is asked for now");

        let (redraws, repaint) = redraws_after(|root| {
            root.label("crabsim");
        });
        assert_eq!((redraws, repaint), (0, Repaint::Never), "nothing moving asks for nothing");
    }

    /// Bevy's real time is the instant the render world finished the frame before, so the first
    /// frame after an idle spell reads a time as old as the spell (issue 205). Every wall time the
    /// view state is given reads the window's own clock instead, `Ui::clock`.
    #[test]
    fn bevys_real_time_lags_by_the_idle_spell_on_the_first_frame_after_it() {
        let mut app = App::new();
        app.add_plugins(bevy::time::TimePlugin);
        let (sender, receiver) = bevy::time::create_time_channels();
        app.insert_resource(receiver);
        let clock = std::time::Instant::now();
        sender.0.send(bevy::platform::time::Instant::now()).unwrap();
        app.update();
        let first = app.world().resource::<Time<Real>>().elapsed();
        // The render world sends the time as it finishes a frame; the window then idles.
        sender.0.send(bevy::platform::time::Instant::now()).unwrap();
        let idle = Duration::from_millis(300);
        std::thread::sleep(idle);
        let woken = clock.elapsed();
        app.update();
        let real = app.world().resource::<Time<Real>>().elapsed();
        assert!(real < first + idle / 3, "Bevy's real time is still that of the frame before the idle spell: {real:?} after {first:?}");
        assert!(woken >= idle, "the window's own clock has moved on by the spell: {woken:?}");
    }

    /// A workspace on a new folder whose chat's agent is a fake one replaying the first turn,
    /// waiting for its session.
    fn chatting(folder: &std::path::Path) -> Workspace {
        chatting_on(folder, None)
    }

    /// As `chatting`, with the model `(path, text)` written and open, if given.
    fn chatting_on(folder: &std::path::Path, model: Option<(&str, &str)>) -> Workspace {
        let _ = std::fs::remove_dir_all(folder);
        std::fs::create_dir_all(folder).unwrap();
        if let Some((path, text)) = model {
            let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(folder, crabsim_catalogue::Source::Cli)).unwrap();
            user.call("write_model", serde_json::json!({ "path": path, "text": text })).unwrap();
        }
        let mut workspace = Workspace::open(folder);
        if let Some((path, _)) = model {
            assert!(workspace.open_model(path));
        }
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../chat/tests/recordings/first-turn.acp");
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::read(&path).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while *workspace.chat().unwrap().conversation().phase() != Phase::Ready {
            assert!(std::time::Instant::now() < deadline);
            workspace.poll_chat();
            std::thread::sleep(Duration::from_millis(5));
        }
        workspace
    }

    #[test]
    fn enter_in_the_chat_sends_and_shift_enter_starts_a_new_line() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-keys-{}", std::process::id()));
        let workspace = chatting(&folder);
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut frame = |events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = ctx.run_ui(input, |root| {
                asked = egui::Panel::right("chat").show(root, |inside| chat_panel(inside, &workspace, &[], panel, &mut markdown)).inner;
            });
            asked
        };
        want_focus(&ctx, "chat");
        frame(Vec::new(), &mut panel);
        frame(Vec::new(), &mut panel);
        assert!(panel.had_keyboard, "t9 puts the cursor in the chat");
        let typed = vec![egui::Event::Text("Add a Buffer".into()), key(egui::Key::Enter, egui::Modifiers::SHIFT), egui::Event::Text("before the Press".into())];
        assert!(frame(typed, &mut panel).is_none(), "Shift+Enter doesn't send");
        assert_eq!(panel.draft, "Add a Buffer\nbefore the Press");
        let asked = frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut panel);
        assert!(matches!(asked, Some(ChatAsk::Send(text, _)) if text == "Add a Buffer\nbefore the Press"));
        assert_eq!(panel.draft, "", "and Enter didn't add a line either");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// `@` in the chat's field offers the open model's objects, Tab writes the first with the
    /// cursor after it, and the message goes with the open model (spec issue 174, PR 2).
    #[test]
    fn at_in_the_chat_offers_the_objects_and_tab_writes_the_first() {
        const LINE: &str = r#"{"format_version":3,"instances":[
          {"name":"In","class":"Source","attributes":{"interval":"10"}},
          {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
          {"name":"Out","class":"Drain"}],"connections":[
          {"from":"In","to":"Press A","exit":1,"entrance":1},
          {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-at-{}", std::process::id()));
        let workspace = chatting_on(&folder, Some(("line.json", LINE)));
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut frame = |events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = ctx.run_ui(input, |root| {
                asked = egui::Panel::right("chat").show(root, |inside| chat_panel(inside, &workspace, &[], panel, &mut markdown)).inner;
            });
            asked
        };
        want_focus(&ctx, "chat");
        frame(Vec::new(), &mut panel);
        frame(Vec::new(), &mut panel);
        frame(vec![egui::Event::Text("Make @pr".into())], &mut panel);
        assert_eq!(panel.at_candidates(panel.links.cached()), ["Press A"], "the open model's objects");
        frame(vec![key(egui::Key::Tab, egui::Modifiers::NONE)], &mut panel);
        assert_eq!(panel.draft, "Make Press A ");
        frame(Vec::new(), &mut panel);
        assert!(panel.had_keyboard, "the cursor stays in the chat");
        frame(vec![egui::Event::Text("faster".into())], &mut panel);
        assert_eq!(panel.draft, "Make Press A faster", "typing goes on after the name");
        let asked = frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut panel);
        let Some(ChatAsk::Send(text, attached)) = asked else { panic!("Enter sends") };
        assert_eq!(text, "Make Press A faster");
        assert_eq!(attached.model.as_deref(), Some("line.json"), "the open model goes with it");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// `/` at the start of the chat's field offers the agent's own commands, Tab writes the first,
    /// and the message goes with nothing attached, as the agent's command: the chat never showed
    /// them until the owner tried GitHub Copilot, whose model is chosen with `/model` (2026-12-01).
    #[test]
    fn a_slash_in_the_chat_offers_the_agents_commands_and_tab_writes_the_first() {
        const LINE: &str = r#"{"format_version":3,"instances":[{"name":"In","class":"Source","attributes":{"interval":"10"}},{"name":"Out","class":"Drain"}],
          "connections":[{"from":"In","to":"Out","exit":1,"entrance":1}]}"#;
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-slash-{}", std::process::id()));
        let workspace = chatting_on(&folder, Some(("line.json", LINE)));
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut frame = |events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = ctx.run_ui(input, |root| {
                asked = egui::Panel::right("chat").show(root, |inside| chat_panel(inside, &workspace, &[], panel, &mut markdown)).inner;
            });
            asked
        };
        want_focus(&ctx, "chat");
        frame(Vec::new(), &mut panel);
        frame(Vec::new(), &mut panel);
        frame(vec![egui::Event::Text("/co".into())], &mut panel);
        let header = workspace.chat().unwrap().conversation().header().clone();
        let offered: Vec<String> = panel.slash_candidates(&header.commands).into_iter().map(|command| command.name).collect();
        assert_eq!(offered, ["context", "compact"], "the agent's own commands");
        frame(vec![key(egui::Key::Tab)], &mut panel);
        assert_eq!(panel.draft, "/context ");
        frame(Vec::new(), &mut panel);
        frame(vec![egui::Event::Text("now".into())], &mut panel);
        let asked = frame(vec![key(egui::Key::Enter)], &mut panel);
        let Some(ChatAsk::Send(text, attached)) = asked else { panic!("Enter sends") };
        assert_eq!(text, "/context now");
        assert!(attached.is_empty(), "the agent's command goes alone: {attached:?}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// An agent whose one turn runs a tool with a line far wider than the chat, then ends.
    const LONG_TOOL_LINE: &str = r#"
-> {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{},"authMethods":[],"agentInfo":{"name":"fake-agent","title":"A fake agent","version":"1"}}}
-> {"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"*","mcpServers":"*"}}
<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}
-> {"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"s","prompt":"*"}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"`find C:/Users/someone/projects/crabsim-models -name '*.json' -newer C:/Users/someone/projects/crabsim-models/line.json -exec grep -l throughput {} +`","kind":"execute","status":"completed","rawInput":{"command":"find"}}}}
<- {"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
"#;

    /// Polls `workspace`'s chat until `done` holds, or fails after a few seconds.
    fn poll_until(workspace: &mut Workspace, done: impl Fn(&Phase) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done(workspace.chat().unwrap().conversation().phase()) {
            assert!(std::time::Instant::now() < deadline, "{:?}", workspace.chat().unwrap().conversation().phase());
            workspace.poll_chat();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The chat's and the canvas's widths, each frame, in a window `width` wide laid out as the
    /// window is (the chat, the tabs, then the models list): while its agent, started with a
    /// command line as long as a real one, is starting, once it answers, and after a turn that
    /// ran a tool with a long line.
    fn widths_beside_the_chat(width: f32) -> Vec<(f32, f32)> {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-width-{width}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        let line = r"C:\Users\someone\projects\crabsim\target\ui\crabsim-fake-agent.exe C:\Users\someone\AppData\Local\Temp\recordings\changes-any.acp";
        workspace.set_agent_starter(
            line,
            Box::new(|setup, waker| {
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::parse(LONG_TOOL_LINE).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut widths = Vec::new();
        for frame in 0..6 {
            // The agent answers after the second frame, and its turn ends after the fourth.
            if frame == 2 {
                poll_until(&mut workspace, |phase| *phase == Phase::Ready);
            }
            if frame == 4 {
                workspace.chat_mut().unwrap().send("Which models mention throughput?");
                poll_until(&mut workspace, |phase| matches!(phase, Phase::Ended(_)));
            }
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))), ..Default::default() };
            let _ = ctx.run_ui(input, |root| {
                let before = root.available_rect_before_wrap().width();
                chat_side_panel(root, &workspace, &[], &mut panel, &mut markdown);
                let chat = before - root.available_rect_before_wrap().width();
                left_column(root);
                widths.push((chat, root.available_rect_before_wrap().width()));
            });
        }
        let _ = std::fs::remove_dir_all(&folder);
        widths
    }

    #[test]
    fn the_chat_keeps_its_width_and_leaves_the_canvas_room() {
        // As wide as the window that opened on the owner's screen, 1,300 points, and the narrowest
        // the window may be.
        for width in [1300.0, 1000.0] {
            let widths = widths_beside_the_chat(width);
            assert!(widths.iter().all(|&(_, canvas)| canvas >= CANVAS_LEAST), "in a window {width} wide, (chat, canvas) were {widths:?}");
        }
        // With room, the chat keeps the width it starts at, whatever its lines.
        let widths = widths_beside_the_chat(1300.0);
        assert!(widths.iter().all(|&(chat, _)| chat == CHAT_WIDTH), "(chat, canvas) were {widths:?}");
    }

    /// Claude Code's adapter as it answered on the owner's PC on 2026-11-29, written by hand with
    /// nothing of that session: its modes, its four settings (one of them the mode again), how much
    /// context is used, and a reply with a Markdown table and a long path, as its answers had.
    const CLAUDE_LIKE: &str = r#"
-> {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true},"authMethods":[],"agentInfo":{"name":"@agentclientprotocol/claude-agent-acp","title":"Claude Agent","version":"0.113.0"}}}
-> {"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"*","mcpServers":"*"}}
<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","modes":{"currentModeId":"auto","availableModes":[{"id":"default","name":"Manual","description":"Always ask before making changes"},{"id":"acceptEdits","name":"Accept edits","description":"Automatically accept all file edits"},{"id":"plan","name":"Plan","description":"Create a plan before making changes"},{"id":"auto","name":"Auto","description":"Claude handles permission decisions"},{"id":"bypassPermissions","name":"Bypass permissions","description":"Accepts all permissions"}]},"configOptions":[{"id":"model","name":"Model","description":"AI model to use","category":"model","type":"select","currentValue":"default","options":[{"value":"default","name":"Default (recommended)","description":"Opus"},{"value":"sonnet","name":"Sonnet","description":"Most efficient for simpler tasks"}]},{"id":"effort","name":"Effort","description":"Available effort levels for this model","category":"thought_level","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"medium","name":"Medium"}]},{"id":"fast","name":"Fast mode","description":"Faster responses on supported models","category":"speed","type":"select","currentValue":"off","options":[{"value":"off","name":"Off"},{"value":"on","name":"On"}]},{"id":"mode","name":"Mode","description":"Session permission mode","category":"mode","type":"select","currentValue":"auto","options":[{"value":"default","name":"Manual"},{"value":"auto","name":"Auto"}]}]}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"usage_update","used":172000,"size":1000000}}}
-> {"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"s","prompt":"*"}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Before I change the layout, I need a few figures.\n\n| What I need | What I'd assume |\n|---|---|\n| Stator or carrier size | 0.6 m × 0.4 m, crabsim's default MU size |\n| Conveyor speed | 0.5 m/s |\n| Cross conveyor size, and the time before it can take the next MU | 0.6 m × 0.6 m, 2 s to switch, 0 s to release |\n\nThe cleanup is `C:/Users/someone/projects/crabsim-chat-trial/models/demo-buffers.json`, which you'll need to delete yourself because crabsim won't let me."}}}}
<- {"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
"#;

    /// Every row of text the chat drew left of its own edge, under the tabs, or cut off at its
    /// clip, or overlapping another text's row, in one frame's output: what the owner couldn't
    /// read on 2026-11-29. The chat's text is what is clipped somewhere right of the tabs. A row
    /// is where its letters are, so text continuing after another on the same row doesn't count.
    fn unreadable_in_the_chat(output: &egui::FullOutput, chat_left: f32) -> Vec<String> {
        let mut rows: Vec<(usize, egui::Rect, egui::Rect, String)> = Vec::new();
        for (at, clipped) in output.shapes.iter().enumerate().filter(|(_, clipped)| clipped.clip_rect.right() > chat_left + 1.0) {
            let egui::epaint::Shape::Text(shape) = &clipped.shape else { continue };
            for placed in &shape.galley.rows {
                let (Some(first), Some(last)) = (placed.row.glyphs.first(), placed.row.glyphs.last()) else { continue };
                let text: String = placed.row.glyphs.iter().map(|glyph| glyph.chr).collect();
                if text.trim().is_empty() {
                    continue;
                }
                let left = shape.pos.x + placed.pos.x + first.pos.x;
                let top = shape.pos.y + placed.pos.y;
                let rect = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(shape.pos.x + placed.pos.x + last.max_x(), top + placed.row.size.y));
                rows.push((at, rect, clipped.clip_rect, text));
            }
        }
        let mut problems = Vec::new();
        for (_, rect, clip, text) in &rows {
            if rect.left() < chat_left - 1.0 {
                problems.push(format!("under the tabs: {text:?} begins at {:.0}, left of the chat's edge at {chat_left:.0}", rect.left()));
            } else if rect.left() < clip.left() - 1.0 || rect.right() > clip.right() + 1.0 {
                problems.push(format!("cut off: {text:?} spans {:.0} to {:.0}, beyond {:.0} to {:.0}", rect.left(), rect.right(), clip.left(), clip.right()));
            }
        }
        // Only what shows counts: a row scrolled under its clip's edge is hidden there, not overlapping.
        for (index, (shape_a, a, clip_a, text_a)) in rows.iter().enumerate() {
            for (shape_b, b, clip_b, text_b) in &rows[index + 1..] {
                let overlap = a.intersect(*clip_a).intersect(b.intersect(*clip_b));
                if shape_a != shape_b && overlap.width() > 2.0 && overlap.height() > 2.0 {
                    problems.push(format!("overlapping: {text_a:?} and {text_b:?}"));
                }
            }
        }
        problems
    }

    /// In a dock as narrow as the canvas left of a widened chat, Maximize and the fold button
    /// keep their place on the right and the tabs never draw under them (seen in the window on
    /// 2026-12-14, Maximize over the Runs tab).
    /// Every hover text written in the window is one or two sentences, at most 160 characters:
    /// the rest goes behind a ? (spec issue 297, PR 7, Marcus on 2026-12-13).
    #[test]
    fn every_hover_text_is_one_or_two_short_sentences() {
        let source = include_str!("main.rs");
        let source = &source[..source.find("\n#[cfg(test)]").unwrap_or(source.len())];
        let mut long = Vec::new();
        let mut rest = source;
        while let Some(at) = rest.find("hover_text(") {
            rest = &rest[at + "hover_text(".len()..];
            let text = rest.trim_start().trim_start_matches('&').trim_start_matches("format!(").trim_start();
            let Some(text) = text.strip_prefix('"') else { continue };
            let mut end = 0;
            let bytes = text.as_bytes();
            while end < bytes.len() && !(bytes[end] == b'"' && (end == 0 || bytes[end - 1] != b'\\')) {
                end += 1;
            }
            let text = &text[..end];
            let sentences = text.matches(". ").count() + usize::from(text.trim_end().ends_with('.')).max(1);
            if sentences > 2 || text.chars().count() > 160 {
                long.push(format!("{} characters, {sentences} sentences: {text}", text.chars().count()));
            }
        }
        assert!(long.is_empty(), "{}", long.join("\n"));
    }

    #[test]
    fn the_dock_keeps_its_height_whatever_its_tab_shows_and_after_the_window_was_too_small() {
        let ctx = styled();
        let mut dock = crabsim_ui::dock::BottomDock::default();
        dock.set_height(340.0);
        // A tab with a line to show, as an empty Log has, then one that fills it, as Results does.
        let mut heights = Vec::new();
        let frame = |window: f32, fills: bool| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, window))), ..Default::default() };
            let mut height = 0.0;
            let _ = ctx.run_ui(input, |root| {
                let shown = dock_panel(root, &dock, |inside| {
                    if fills {
                        egui::ScrollArea::both().auto_shrink([false, false]).show(inside, |inside| inside.label("Results"));
                    } else {
                        inside.label("The lines your model's code logs show here.");
                    }
                });
                height = shown.response.rect.height();
            });
            height
        };
        for fills in [false, false, false, true, true, false, false] {
            heights.push(frame(900.0, fills));
        }
        assert!(heights.iter().all(|&height| height == 340.0), "the dock was {heights:?} high");
        // A window too small for it squeezes it, and it is as high as before once there is room.
        let squeezed: Vec<f32> = (0..3).map(|_| frame(400.0, false)).collect();
        assert!(squeezed.iter().all(|&height| height < 340.0), "in a small window the dock was {squeezed:?} high");
        let again: Vec<f32> = (0..3).map(|_| frame(900.0, false)).collect();
        assert_eq!(again.last(), Some(&340.0), "after the window grew the dock was {again:?} high");
    }

    /// How high the window of [`Fields`] is.
    const HEIGHT: f32 = 230.0;

    /// The attributes of a Station as its window draws them in too little room, with the pointer,
    /// the keyboard and a model file that takes what is applied.
    struct Fields {
        ctx: egui::Context,
        time: f64,
        attributes: Vec<AttributeView>,
        forms: HashMap<String, Form>,
        folds: Folds,
        /// Each change asked for.
        saved: Vec<AttributeChange>,
        /// Why the model file refuses any change, if it does.
        refuses: Option<String>,
        refused: Option<Refused>,
        unapplied: Unapplied,
        /// The words drawn in the last frame and where.
        drawn: Vec<(String, egui::Rect)>,
    }

    impl Fields {
        fn new(attributes: Vec<AttributeView>, open: Group) -> Fields {
            let mut folds = Folds::default();
            folds.toggle(open);
            let mut fields = Fields { ctx: styled(), time: 0.0, attributes, forms: HashMap::new(), folds, saved: Vec::new(), refuses: None, refused: None, unapplied: Unapplied::default(), drawn: Vec::new() };
            fields.read();
            for _ in 0..3 {
                fields.frame(Vec::new());
            }
            fields
        }

        fn read(&mut self) {
            self.forms = self.attributes.iter().map(|view| (view.attribute.clone(), Form::for_attribute(&view.attribute, view.value.as_ref(), &[], &crabsim_ui::attributes::Names::default()))).collect();
        }

        /// Gives an attribute another value in the model file, which the window then reads again.
        fn set(&mut self, attribute: &str, value: serde_json::Value) {
            self.unapplied.hold(self.attributes.clone(), std::mem::take(&mut self.forms));
            let view = self.attributes.iter_mut().find(|view| view.attribute == attribute).unwrap();
            (view.value, view.from) = (Some(value), ValueFrom::Instance);
            self.read();
            self.unapplied.give_back(&self.attributes, &mut self.forms);
        }

        /// Draws it until nothing moves any more.
        fn settle(&mut self) {
            for _ in 0..40 {
                self.frame(Vec::new());
            }
        }

        /// Whether `words` are drawn where they can be seen.
        fn sees(&self, words: &str) -> bool {
            self.drawn.iter().any(|(drawn, at)| drawn.contains(words) && at.min.y >= 0.0 && at.max.y <= HEIGHT)
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, HEIGHT));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let mut asked = None;
            let (forms, folds, refused, unapplied) = (&mut self.forms, &mut self.folds, &mut self.refused, &mut self.unapplied);
            let attributes = Ok(std::mem::take(&mut self.attributes));
            let output = self.ctx.clone().run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |panel| {
                    egui::ScrollArea::vertical().stick_to_bottom(true).show(panel, |inside| {
                        asked = asked.take().or(attributes_section(inside, &attributes, forms, ("Station", folds), None, &[], (refused.as_mut(), unapplied), "test ", None, None, false));
                    });
                });
            });
            if let Ok(given) = attributes {
                self.attributes = given;
            }
            self.drawn = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::epaint::Shape::Text(shape) => Some((shape.galley.text().to_string(), shape.galley.rect.translate(shape.pos.to_vec2()))),
                    _ => None,
                })
                .collect();
            // Saved, the model is read again before the next frame.
            if let Some((change, _)) = asked {
                if let Some(why) = &self.refuses {
                    self.refused = Some(Refused::new(&change, Refusal::Invalid(why.clone())));
                    return;
                }
                if let AttributeChange::Set(attribute, value) = &change {
                    self.unapplied.applied(attribute);
                    self.set(attribute, value.clone());
                }
                self.saved.push(change);
            }
        }

        /// Where `words` are drawn, the last if more than once.
        fn at(&self, words: &str) -> egui::Pos2 {
            self.drawn.iter().rev().find(|(drawn, _)| drawn == words).unwrap_or_else(|| panic!("no {words:?} in {:?}", self.drawn)).1.center()
        }

        fn click(&mut self, at: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![], vec![]] {
                self.frame(events);
            }
        }

        /// Turns the wheel by `by` points, up for more than 0, and lets it come to rest.
        fn scroll(&mut self, by: f32) {
            let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, by), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 100.0)), wheel]);
            self.settle();
        }

        /// Clicks the field holding `before` and types `text` in its place.
        fn type_over(&mut self, before: &str, text: &str) {
            self.click(self.at(before));
            let key = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
            self.frame(vec![key]);
            self.frame(vec![egui::Event::Text(text.to_string())]);
            self.frame(Vec::new());
        }
    }

    fn not_set(attribute: &str) -> AttributeView {
        AttributeView { attribute: attribute.to_string(), value: None, from: ValueFrom::NotSet }
    }

    /// Leaving a field applies it, and Apply stays where it was, greyed out, so a click where it
    /// was a moment before never lands on Add a profile (issue 389).
    #[test]
    fn apply_keeps_its_place_once_a_field_left_was_applied() {
        let mut fields = Fields::new(vec![not_set("failures")], Group::Failures);
        fields.click(fields.at("Add a profile"));
        assert!(fields.saved.is_empty(), "added, it waits for Apply: {:?}", fields.saved);
        fields.type_over("95", "90");
        let apply = fields.at("Apply");
        let add = fields.at("Add a profile");
        fields.type_over("00:01:00", "0:10:00");
        assert_eq!(fields.saved.len(), 1, "leaving the availability applied it");
        assert_eq!((fields.at("Apply"), fields.at("Add a profile")), (apply, add), "nothing moved");
        fields.click(apply);
        assert_eq!(fields.saved.len(), 2, "{:?}", fields.saved);
        assert_eq!((fields.at("Apply"), fields.at("Add a profile")), (apply, add), "nothing moved");
        // Greyed out, a second click on it does nothing.
        fields.click(apply);
        assert_eq!(fields.saved.len(), 2, "{:?}", fields.saved);
        let AttributeChange::Set(_, value) = &fields.saved[1] else { panic!("{:?}", fields.saved) };
        assert_eq!(value.as_array().unwrap().len(), 1, "{value}");
        assert_eq!((&value[0]["availability"], &value[0]["repair_time"]["constant"]), (&serde_json::json!("90%"), &serde_json::json!("0:10:00")));
    }

    /// A profile added with the cursor still in another's field isn't saved with it, but waits for
    /// Apply as any added does (issue 389).
    #[test]
    fn a_profile_added_from_a_field_waits_for_apply() {
        let mut fields = Fields::new(vec![not_set("failures")], Group::Failures);
        fields.click(fields.at("Add a profile"));
        fields.type_over("95", "90");
        fields.click(fields.at("Add a profile"));
        assert!(fields.saved.is_empty(), "{:?}", fields.saved);
        assert_eq!(fields.forms["failures"].profiles.as_ref().unwrap().len(), 2);
        fields.click(fields.at("Apply"));
        let [AttributeChange::Set(_, value)] = fields.saved.as_slice() else { panic!("{:?}", fields.saved) };
        assert_eq!((&value[0]["availability"], &value[1]["availability"]), (&serde_json::json!("90%"), &serde_json::json!("95%")));
    }

    /// An attribute shows no Apply until it has had something to apply.
    #[test]
    fn apply_shows_only_where_something_was_changed() {
        let time = AttributeView { attribute: "process_time".to_string(), value: Some(serde_json::json!("00:00:45")), from: ValueFrom::Instance };
        let mut fields = Fields::new(vec![time, not_set("capacity")], Group::Work);
        assert!(!fields.drawn.iter().any(|(words, _)| words == "Apply"), "{:?}", fields.drawn);
        fields.type_over("00:00:45", "0:50");
        fields.click(fields.at("Apply"));
        assert_eq!(fields.saved.len(), 1);
        assert_eq!(fields.drawn.iter().filter(|(words, _)| words == "Apply").count(), 1, "only the process time's, greyed out: {:?}", fields.drawn);
    }

    /// An Enter that raises a question, as in the Go to field, doesn't answer it too, nor does the
    /// key held down: the next press does (issue 395).
    #[test]
    fn an_enter_that_raises_a_question_does_not_answer_it() {
        let ctx = styled();
        let (mut time, mut typed, mut asking, mut asked_before) = (0.0, String::new(), false, false);
        // egui works out itself which presses repeat, from the keys not yet let go.
        let key = |key, pressed| vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }];
        let (enter, let_go) = (|| key(egui::Key::Enter, true), || key(egui::Key::Enter, false));
        // Whether the question is there after the frame, and what was answered in it.
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.02;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), time: Some(time), events, ..Default::default() };
            let mut answer = None;
            let _ = ctx.run_ui(input, |root| {
                let field = root.add(egui::TextEdit::singleline(&mut typed));
                asking |= field.lost_focus() && root.input(|input| input.key_pressed(egui::Key::Enter));
                if !asking {
                    field.request_focus();
                    return;
                }
                let shown = question_shown(root.ctx());
                egui::Modal::new(egui::Id::new("go back")).show(root.ctx(), |modal| answer = answers(modal, &["Go back", "Cancel"]));
                assert_eq!(shown, std::mem::replace(&mut asked_before, true), "the canvas leaves the keys to it from the next frame");
                asking = answer.is_none();
                asked_before = asking;
            });
            (asking, answer)
        };
        frame(Vec::new());
        frame(vec![egui::Event::Text("12:00:00".to_string())]);
        assert_eq!(frame(enter()), (true, None), "it asks");
        for _ in 0..3 {
            assert_eq!(frame(enter()), (true, None), "the key held down");
        }
        frame(let_go());
        assert_eq!(frame(key(egui::Key::ArrowRight, true)), (true, None));
        assert_eq!(frame(enter()), (false, Some(1)), "the one marked");
        frame(let_go());
        // The next question starts afresh.
        frame(Vec::new());
        assert_eq!(frame(enter()), (true, None));
        frame(let_go());
        assert_eq!(frame(enter()), (false, Some(0)));
    }

    /// Why a change was refused comes into view with Apply, each time one is, and the window can
    /// be scrolled away from it after (issue 394).
    #[test]
    fn why_apply_was_refused_comes_into_view() {
        let failures = serde_json::json!([{ "name": "Tool", "availability": "95%", "repair_time": { "constant": "00:01:00" } }]);
        let values = vec![not_set("distribution"), not_set("detour"), AttributeView { attribute: "failures".to_string(), value: Some(failures), from: ValueFrom::Instance }];
        let mut fields = Fields::new(values, Group::Routing);
        fields.folds.toggle(Group::Failures);
        fields.refuses = Some("no such successor ".repeat(20));
        // To the top, then on until Apply is the last thing in sight.
        fields.scroll(2000.0);
        fields.click(fields.at("Weighted"));
        for _ in 0..100 {
            if fields.sees("Apply") {
                break;
            }
            fields.scroll(-5.0);
        }
        assert!(fields.at("Apply").y > HEIGHT - 30.0, "Apply is at the lower edge: {:?}", fields.at("Apply"));
        for time in 0..2 {
            fields.click(fields.at("Apply"));
            fields.settle();
            assert!(fields.sees("no such successor") && fields.sees("Apply"), "the {time}th time: {:?}", fields.drawn);
            fields.scroll(80.0);
            assert!(!fields.sees("no such successor"), "scrolled away, it isn't brought back: {:?}", fields.drawn);
        }
    }

    /// What waits for Apply stays when another attribute changes, and a change to its own
    /// replaces it and says so until something is typed there again.
    #[test]
    fn a_change_in_the_file_that_replaces_what_was_typed_says_so() {
        let time = AttributeView { attribute: "process_time".to_string(), value: Some(serde_json::json!("00:00:45")), from: ValueFrom::Instance };
        let mut fields = Fields::new(vec![time, not_set("capacity")], Group::Work);
        fields.type_over("00:00:45", "0:50");
        fields.set("capacity", serde_json::json!(3));
        fields.settle();
        assert!(fields.sees("0:50") && !fields.sees("The model file changed"), "{:?}", fields.drawn);
        fields.set("process_time", serde_json::json!("00:01:10"));
        fields.settle();
        assert!(fields.sees("00:01:10") && fields.sees("The model file changed, which replaced what you typed here: 0:50"), "{:?}", fields.drawn);
        fields.type_over("00:01:10", "0:55");
        assert!(!fields.sees("The model file changed"), "{:?}", fields.drawn);
        // Applying it is no surprise.
        fields.click(fields.at("Apply"));
        assert_eq!(fields.saved.len(), 1);
        assert!(fields.sees("0:55") && !fields.sees("The model file changed"), "{:?}", fields.drawn);
    }

    #[test]
    fn the_docks_buttons_never_draw_over_its_tabs_when_it_is_narrow() {
        let ctx = styled();
        let dock = crabsim_ui::dock::BottomDock::default();
        for width in [390.0, 300.0, 1000.0] {
            let mut output = None;
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 300.0))), ..Default::default() };
                output = Some(ctx.run_ui(input, |root| {
                    egui::CentralPanel::default().show(root, |panel| {
                        let _ = dock_tabs(panel, &dock, 2, false);
                    });
                }));
            }
            let output = output.unwrap();
            let overlapping: Vec<String> = unreadable_in_the_chat(&output, 0.0).into_iter().filter(|problem| problem.starts_with("overlapping")).collect();
            assert!(overlapping.is_empty(), "at {width}: {}", overlapping.join("\n"));
            let drawn: String = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(shape) => Some(shape.galley.text().to_string()),
                _ => None,
            }).collect::<Vec<_>>().join("|");
            assert!(drawn.contains("Maximize"), "at {width}: {drawn}");
        }
    }

    #[test]
    fn a_right_panel_holding_a_row_too_wide_still_takes_only_its_own_width() {
        let ctx = styled();
        let mut edges = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
            let _ = ctx.run_ui(input, |root| {
                egui::Panel::right("chat").resizable(true).default_size(CHAT_WIDTH).size_range(CHAT_NARROWEST..=CHAT_WIDEST).show(root, |panel| {
                    // A row egui can't wrap, such as buttons, far wider than the panel.
                    within_width(panel, |inside| inside.horizontal(|row| row.label("x".repeat(200))));
                });
                edges.push(root.available_rect_before_wrap().right());
            });
        }
        assert!(edges.iter().all(|&edge| edge == 1300.0 - CHAT_WIDTH), "the panel's left edge was at {edges:?}");
    }

    #[test]
    fn everything_in_the_chat_can_be_read_after_a_turn_and_after_hiding_it() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-readable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "npx -y @agentclientprotocol/claude-agent-acp@0.113.0",
            Box::new(|setup, waker| {
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::parse(CLAUDE_LIKE).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut problems = Vec::new();
        // The window on the owner's screen: 1,300 points wide.
        let mut frame = |workspace: &Workspace, shown: bool, label: &str, problems: &mut Vec<String>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
            let mut chat_left = f32::INFINITY;
            let output = ctx.run_ui(input, |root| {
                if shown {
                    chat_side_panel(root, workspace, &[], &mut panel, &mut markdown);
                    chat_left = root.available_rect_before_wrap().right();
                }
                left_column(root);
            });
            if shown {
                problems.extend(unreadable_in_the_chat(&output, chat_left).into_iter().map(|problem| format!("{label}: {problem}")));
                let modes = output.shapes.iter().filter(|clipped| matches!(&clipped.shape, egui::epaint::Shape::Text(text) if text.galley.job.text == "Auto")).count();
                if modes != 1 {
                    problems.push(format!("{label}: the mode shows {modes} times, as its modes and as a setting"));
                }
            }
        };
        poll_until(&mut workspace, |phase| *phase == Phase::Ready);
        for _ in 0..3 {
            frame(&workspace, true, "after opening", &mut problems);
        }
        workspace.chat_mut().unwrap().send("Use conveyors");
        poll_until(&mut workspace, |phase| matches!(phase, Phase::Ended(_)));
        for _ in 0..3 {
            frame(&workspace, true, "after the reply", &mut problems);
        }
        // C, then t9.
        frame(&workspace, false, "hidden", &mut problems);
        for _ in 0..3 {
            frame(&workspace, true, "after reopening", &mut problems);
        }
        problems.dedup();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A message sent while the agent works isn't sent to it yet: it shows under the conversation
    /// with Cancel, which takes it back (Marcus, 2026-12-14).
    #[test]
    fn a_message_kept_for_the_agent_shows_with_cancel_which_takes_it_back() {
        const WORKING: &str = r#"
-> {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{},"authMethods":[],"agentInfo":{"name":"@agentclientprotocol/claude-agent-acp","title":"Claude Agent","version":"0.117.1"}}}
-> {"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"*","mcpServers":"*"}}
<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}
-> {"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"s","prompt":"*"}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Adding a Buffer"}}}}
-> {"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}}
"#;
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-withdraw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::parse(WORKING).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        poll_until(&mut workspace, |phase| *phase == Phase::Ready);
        workspace.chat_mut().unwrap().send("Add a buffer before the Press");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !workspace.chat().unwrap().conversation().entries().iter().any(|entry| matches!(entry, crabsim_chat::Entry::Agent { .. })) {
            assert!(std::time::Instant::now() < deadline);
            workspace.poll_chat();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(workspace.chat_mut().unwrap().send("Make it hold 5"), crabsim_chat::Sent::Queued);
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut frame = |events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))), events, ..Default::default() };
            let mut asked = None;
            let output = ctx.run_ui(input, |root| {
                asked = egui::Panel::right("chat").show(root, |inside| chat_panel(inside, &workspace, &[], panel, &mut markdown)).inner;
            });
            (asked, output)
        };
        frame(Vec::new(), &mut panel);
        let (_, output) = frame(Vec::new(), &mut panel);
        assert!(drawn_text(&output).contains("Goes to the agent at its next step: Make it hold 5"), "{}", drawn_text(&output));
        let cancel = output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(text) if text.galley.job.text == "Cancel" => Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center()),
            _ => None,
        });
        let at = cancel.expect("Cancel shows beside the message");
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(vec![egui::Event::PointerMoved(at)], &mut panel);
        let (asked, _) = frame(vec![press(true), press(false)], &mut panel);
        assert!(matches!(asked, Some(ChatAsk::Withdraw(0))), "Cancel takes it back");
        assert_eq!(workspace.chat_mut().unwrap().withdraw(0).as_deref(), Some("Make it hold 5"));
        assert!(workspace.chat().unwrap().conversation().queued().is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Everything drawn in one frame's output, its texts joined.
    pub(crate) fn drawn_text(output: &egui::FullOutput) -> String {
        output.shapes.iter().filter_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        }).collect::<Vec<_>>().join("\n")
    }

    /// The chat popped out (spec issue 174, PR 4): drawn in its own window's egui context, as the
    /// Claude-like session's reply, it can be read there, and the main window, drawn as `panels`
    /// draws it, gives the canvas the chat's width back and shows none of the conversation; docked
    /// back, the chat takes its width again.
    #[test]
    fn popped_out_the_chat_can_be_read_in_its_own_window_and_the_canvas_gets_its_width_back() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "npx -y @agentclientprotocol/claude-agent-acp@0.113.0",
            Box::new(|setup, waker| {
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::parse(CLAUDE_LIKE).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        poll_until(&mut workspace, |phase| *phase == Phase::Ready);
        workspace.chat_mut().unwrap().send("Use conveyors");
        poll_until(&mut workspace, |phase| matches!(phase, Phase::Ended(_)));
        let main = styled();
        let own = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut main_markdown = egui_commonmark::CommonMarkCache::default();
        // The main window as `panels` lays it out: the chat if docked, the tabs, the models list.
        let mut main_frame = |panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
            let mut canvas = 0.0;
            let output = main.run_ui(input, |root| {
                docked_chat(root, &workspace, &[], panel, &mut main_markdown);
                left_column(root);
                canvas = root.available_rect_before_wrap().width();
            });
            (canvas, drawn_text(&output))
        };
        let reply = "Before I change the layout";
        let without_the_chat = 1300.0 - RAIL_WIDTH - LeftPanel::MOST;
        panel.open();
        for _ in 0..3 {
            let (canvas, text) = main_frame(&mut panel);
            assert_eq!(canvas, without_the_chat - CHAT_WIDTH, "docked, the chat takes its width");
            assert!(text.contains(reply), "docked, the main window shows the conversation");
        }
        panel.pop_out();
        for _ in 0..3 {
            let (canvas, text) = main_frame(&mut panel);
            assert_eq!(canvas, without_the_chat, "out, the canvas gets the chat's width back");
            assert!(!text.contains(reply), "out, the main window shows none of the conversation");
        }
        // Its own window, a size a second screen might give it.
        let mut problems = Vec::new();
        for size in [egui::vec2(480.0, 800.0), egui::vec2(900.0, 1000.0)] {
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
                let output = own.run_ui(input, |root| {
                    chat_in_window(root, &workspace, &[], &mut panel, &mut markdown);
                });
                let text = drawn_text(&output);
                assert!(text.contains(reply), "its own window shows the conversation: {text}");
                assert!(text.contains("Auto"), "and the agent's header");
                problems.extend(unreadable_in_the_chat(&output, 0.0).into_iter().map(|problem| format!("{size:?}: {problem}")));
            }
        }
        problems.dedup();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        // Its window closed, it docks back, taking its width again.
        panel.dock();
        let (canvas, text) = main_frame(&mut panel);
        assert_eq!(canvas, without_the_chat - CHAT_WIDTH);
        assert!(text.contains(reply));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The chat's keys popped out: `t9` puts the cursor in its own window's field, Enter sends with
    /// the chips, Esc stops the agent while it works, the cursor staying, and otherwise gives the
    /// keys back to the canvas in the main window, and Dock and Hide are there as when docked.
    #[test]
    fn popped_out_t6_puts_the_cursor_in_its_window_enter_sends_and_esc_stops_or_gives_the_keys_back() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-out-keys-{}", std::process::id()));
        let mut workspace = chatting(&folder);
        let own = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let selected = ["Press A".to_string()];
        let mut frame = |workspace: &Workspace, events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 800.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = own.run_ui(input, |root| asked = chat_in_window(root, workspace, &selected, panel, &mut markdown));
            asked
        };
        panel.open();
        panel.pop_out();
        // t9 in the main window.
        panel.want_keyboard();
        frame(&workspace, Vec::new(), &mut panel);
        frame(&workspace, Vec::new(), &mut panel);
        assert!(panel.had_keyboard, "t9 puts the cursor in the chat's own window");
        assert!(!panel.take_keyboard_wish(), "taken by the window that drew it");
        frame(&workspace, vec![egui::Event::Text("Which station is the bottleneck?".into())], &mut panel);
        let asked = frame(&workspace, vec![key(egui::Key::Enter)], &mut panel);
        let Some(ChatAsk::Send(text, attached)) = asked else { panic!("Enter sends") };
        assert_eq!(text, "Which station is the bottleneck?");
        assert_eq!(attached.objects, selected, "the selection goes with it, as docked");
        // While the agent works, Esc stops its turn, the cursor staying in the chat.
        workspace.chat_mut().unwrap().send(&text);
        assert!(workspace.chat().unwrap().conversation().working());
        let asked = frame(&workspace, vec![key(egui::Key::Escape)], &mut panel);
        assert!(matches!(asked, Some(ChatAsk::Stop)), "Esc stops the agent");
        frame(&workspace, Vec::new(), &mut panel);
        frame(&workspace, Vec::new(), &mut panel);
        assert!(panel.had_keyboard, "the cursor stays in the chat");
        // Once it ended its turn, Esc gives the keys back to the canvas, in the main window.
        poll_until(&mut workspace, |phase| matches!(phase, Phase::Ended(_)));
        let asked = frame(&workspace, vec![key(egui::Key::Escape)], &mut panel);
        assert!(matches!(asked, Some(ChatAsk::GiveBack)), "Esc gives the keys back to the main window");
        assert!(!panel.had_keyboard);
        // Its header docks it back or hides it.
        let text = {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 800.0))), ..Default::default() };
            drawn_text(&own.run_ui(input, |root| {
                chat_in_window(root, &workspace, &selected, &mut panel, &mut markdown);
            }))
        };
        assert!(text.contains("Dock") && text.contains("Hide") && !text.contains("Pop out"), "{text}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Why a new conversation was refused shows in the chat's own window while it is out, the main
    /// one perhaps being on another screen, until something else is asked of the chat.
    #[test]
    fn popped_out_the_chat_says_why_something_was_refused() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-out-refused-{}", std::process::id()));
        let workspace = chatting(&folder);
        let own = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let why = "The agent profile planner can't be used: its MCP server cad is switched off in Settings. Put that right, or choose another profile.";
        panel.open();
        panel.refuse(why);
        assert_eq!(panel.refused, None, "docked, the main window it is in says it");
        panel.pop_out();
        panel.refuse(why);
        for size in [egui::vec2(480.0, 800.0), egui::vec2(900.0, 1000.0)] {
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
                let output = own.run_ui(input, |root| {
                    chat_in_window(root, &workspace, &[], &mut panel, &mut markdown);
                });
                assert!(drawn_text(&output).contains(why), "{}", drawn_text(&output));
                assert_eq!(unreadable_in_the_chat(&output, 0.0), Vec::<String>::new(), "{size:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Settings' MCP servers and a server's window (spec issue 417) at the narrowest and wider,
    /// one server with 600 tools and long names: nothing is cut off, a window keeps its width, and
    /// the tools out of sight cost no slow frame.
    #[test]
    fn mcp_servers_fit_the_panel_and_their_windows_however_many_tools() {
        use crabsim_ui::mcp_servers::McpServers;
        let folder = std::env::temp_dir().join(format!("crabsim-ui-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models")).unwrap();
        std::fs::create_dir_all(folder.join("home")).unwrap();
        let tools: Vec<_> = (0..600).map(|n| serde_json::json!({ "name": format!("read_the_layout_of_hall_{n}"), "description": "Reads a layout file and gives its objects. ".repeat(40) })).collect();
        let kept = serde_json::json!({ "servers": [
            { "name": "a-server-with-a-rather-long-name-indeed", "command": "npx", "args": ["-y", "@scope/a-rather-long-package-name", "C:\\Users\\me\\my layouts"], "env": [{ "name": "A_RATHER_LONG_VARIABLE_NAME", "value": "a secret key" }], "on": true, "found": tools },
            { "name": "cad", "command": "cad" },
        ] });
        std::fs::write(folder.join("home").join(crabsim_catalogue::MCP_SERVERS_FILE), kept.to_string()).unwrap();
        let mut settings = crabsim_catalogue::Settings::new(folder.join("models"), crabsim_catalogue::Source::Ui);
        settings.home = Some(folder.join("home"));
        let mut workspace = Workspace::open_with(settings);
        let mut servers = McpServers::default();
        workspace.ask_servers(servers.next(true).expect("it is read"));
        workspace.wait_for_runs();
        for came in workspace.came() {
            if let Came::Servers(answered) = came {
                servers.came(answered);
            }
        }
        for name in [Some("a-server-with-a-rather-long-name-indeed"), Some("cad"), None] {
            assert!(servers.open(name));
        }
        let ids: Vec<u64> = servers.windows().iter().map(|window| window.id).collect();
        // Another server's window is open and drawn first, and the new one's Name has the keyboard.
        let ctx = styled();
        let new = *ids.last().unwrap();
        servers.close(new);
        server_windows::does(&ctx, &mut servers, server_windows::Ask::Open(None));
        let new = servers.windows().last().unwrap().id;
        let ids = [ids[0], ids[1], new];
        for events in [Vec::new(), Vec::new(), vec![egui::Event::Text("reader".into())]] {
            let _ = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |root| {
                for id in ids {
                    root.push_id(id, |root| server_windows::contents(root, &mut servers, id, 860.0));
                }
            });
        }
        assert_eq!(servers.window_mut(new).unwrap().name, "reader");
        assert!(!servers.window_mut(ids[0]).unwrap().changed());
        servers.window_mut(new).unwrap().name.clear();
        let mut problems = Vec::new();
        let mut slowest = Duration::ZERO;
        for width in [200.0, 400.0] {
            let ctx = styled();
            for _ in 0..3 {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0));
                let mut took = 0.0;
                let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                    server_windows::section(root, &servers, true);
                    took = root.min_rect().width();
                });
                assert!(took <= width + 0.5, "Settings takes {took} of {width}");
                problems.extend(unreadable_in_the_chat(&output, 0.0));
                assert!(drawn_text(&output).contains("600 tools"));
            }
        }
        for width in [340.0, 560.0] {
            for &id in &ids {
                let ctx = styled();
                for frame in 0..4 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0));
                    let mut took = 0.0;
                    let from = std::time::Instant::now();
                    let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                        server_windows::contents(root, &mut servers, id, 860.0);
                        took = root.min_rect().width();
                    });
                    // The first frame lays out the fonts' letters.
                    if frame > 0 {
                        slowest = slowest.max(from.elapsed());
                    }
                    assert!(took <= width + 0.5, "the window takes {took} of {width}");
                    assert!(!drawn_text(&output).contains("a secret key"));
                    // Fields scroll what is too long for them, so only what stands beside them counts.
                    problems.extend(unreadable_in_the_chat(&output, 0.0).into_iter().filter(|problem| !problem.starts_with("cut off")).map(|problem| format!("window {id} at {width}: {problem}")));
                }
            }
        }
        problems.dedup();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        println!("the slowest frame of a server's window: {slowest:?}");
        if !cfg!(debug_assertions) {
            assert!(slowest < Duration::from_millis(50), "{slowest:?}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Serves the same bytes at every address: the registry's copy in `crabsim-chat`'s tests.
    struct Serving(&'static [u8]);

    impl crabsim_chat::install::Fetch for Serving {
        fn fetch(&self, _url: &str, into: &mut dyn std::io::Write, _progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
            into.write_all(self.0).map_err(|error| error.to_string())
        }
    }

    /// Draws the chat docked in a window 1,300 points wide, three frames, giving what can't be read.
    fn unreadable_frames(workspace: &Workspace, panel: &mut ChatPanel, label: &str) -> Vec<String> {
        let ctx = styled();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut problems = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
            let mut chat_left = f32::INFINITY;
            let output = ctx.run_ui(input, |root| {
                chat_side_panel(root, workspace, &[], panel, &mut markdown);
                chat_left = root.available_rect_before_wrap().right();
                left_column(root);
            });
            problems.extend(unreadable_in_the_chat(&output, chat_left).into_iter().map(|problem| format!("{label}: {problem}")));
        }
        problems.dedup();
        problems
    }

    /// A tool's title with backticks, as Claude Code words its own, draws them as code, the line
    /// cut short to the chat (spec issue 174, PR 6).
    #[test]
    fn backticks_in_a_tool_title_are_drawn_as_code() {
        let call = crabsim_chat::ToolCall {
            id: "toolu_1".to_string(),
            title: "Run `cargo test -p crabsim-chat`".to_string(),
            kind: "execute".to_string(),
            status: crabsim_chat::ToolStatus::Completed,
            whose: crabsim_chat::Whose::Agent,
            content: Vec::new(),
            locations: Vec::new(),
            input: serde_json::Value::Null,
            output: serde_json::Value::Null,
            hidden: false,
            note: None,
        };
        let ctx = styled();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut panel = ChatPanel::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let output = ctx.run_ui(input, |root| {
            let mut asked = None;
            chat_entry(root, 0, &ChatEntry::Tool(call.clone()), &mut markdown, &mut panel, &mut asked);
        });
        let galley = output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(text) if text.galley.job.text.starts_with("Run ") => Some(text.galley.clone()),
            _ => None,
        }).expect("the tool's line is drawn");
        assert_eq!(galley.job.text, "Run cargo test -p crabsim-chat  (done)", "no backticks shown");
        let families: Vec<&egui::FontFamily> = galley.job.sections.iter().map(|section| &section.format.font_id.family).collect();
        assert_eq!(families, [&egui::FontFamily::Proportional, &egui::FontFamily::Monospace, &egui::FontFamily::Proportional], "the code a section of its own");
    }

    /// The Context section (spec issue 174, PR 6) can be read in the sidebar: what the agent says
    /// it uses, each part estimated and marked so, and the agent's own breakdown once asked.
    #[test]
    fn the_context_section_can_be_read_with_its_estimates_marked() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-context-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../chat/tests/recordings/breakdown.acp");
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::read(&path).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let until = |workspace: &mut Workspace, done: &dyn Fn(&crabsim_chat::Conversation) -> bool| {
            while !done(workspace.chat().unwrap().conversation()) {
                assert!(std::time::Instant::now() < deadline);
                workspace.poll_chat();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut workspace, &|conversation| *conversation.phase() == Phase::Ready);
        workspace.chat_mut().unwrap().send("Where does line.json stand?");
        until(&mut workspace, &|conversation| *conversation.phase() == Phase::Ready && conversation.header().context.is_some());
        let ctx = styled();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut frame = |workspace: &Workspace, panel: &mut ChatPanel| {
            let mut texts = String::new();
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
                let output = ctx.run_ui(input, |root| {
                    chat_side_panel(root, workspace, &[], panel, &mut markdown);
                    left_column(root);
                });
                texts = drawn_text(&output);
            }
            texts
        };
        let mut panel = ChatPanel::default();
        assert!(frame(&workspace, &mut panel).contains("Context"), "the header's button, for an agent that lists no conversations");
        panel.toggle_sidebar();
        let drawn = frame(&workspace, &mut panel);
        for shown in ["Context 20k of 200k (10%)", "\u{2248}", "crabsim's tools", "the agent's own setup", "Exact breakdown"] {
            assert!(drawn.contains(shown), "{shown:?} in {drawn}");
        }
        let problems = unreadable_frames(&workspace, &mut panel, "context");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        workspace.chat_mut().unwrap().ask_breakdown().unwrap();
        until(&mut workspace, &|conversation| !conversation.breakdown_asked());
        let drawn = frame(&workspace, &mut panel);
        assert!(drawn.contains("Context Usage") && drawn.contains("MCP tools: 9k tokens"), "{drawn}");
        let problems = unreadable_frames(&workspace, &mut panel, "breakdown");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The agent's breakdown, a table far wider than the sidebar as Claude Code's `/context` gives
    /// it, fits the sidebar, its cells wrapping, and nothing in the sidebar draws over the
    /// conversation (issue 291).
    const WIDE_BREAKDOWN: &str = r###"
-> {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{},"authMethods":[],"agentInfo":{"name":"@agentclientprotocol/claude-agent-acp","title":"Claude Agent","version":"0.115.0"}}}
-> {"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"*","mcpServers":"*"}}
<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"sess-c"}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"context","description":"Show current context usage","input":null}]}}}
-> {"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"sess-c","prompt":"*"}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"tool_call","toolCallId":"toolu_1","title":"mcp__crabsim__get_status","kind":"other","status":"pending","rawInput":{"path":"line.json"},"_meta":{"claudeCode":{"toolName":"mcp__crabsim__get_status"}}}}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"tool_call_update","toolCallId":"toolu_1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"0123456789012345678901234567890123456789"}}]}}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"It is verified."},"messageId":"m1"}}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"usage_update","used":20000,"size":200000}}}
<- {"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
-> {"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":"sess-c","prompt":[{"type":"text","text":"/context"}]}}
<- {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-c","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"## Context Usage\n\n**Estimated usage by category**\n\n| Category | Tokens | Percentage |\n|---|---|---|\n| System prompt | 3.1k tokens | 1.6% |\n| MCP tools | 9.4k tokens | 4.7% |\n| mcp__crabsim__get_status, mcp__crabsim__start_run, mcp__crabsim__query_results | 2.2k tokens | 1.1% |\n"},"messageId":"m2"}}}
<- {"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}
"###;

    #[test]
    fn a_wide_breakdown_fits_the_sidebar_and_stays_off_the_conversation() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-wide-breakdown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::parse(WIDE_BREAKDOWN).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let until = |workspace: &mut Workspace, done: &dyn Fn(&crabsim_chat::Conversation) -> bool| {
            while !done(workspace.chat().unwrap().conversation()) {
                assert!(std::time::Instant::now() < deadline);
                workspace.poll_chat();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut workspace, &|conversation| *conversation.phase() == Phase::Ready);
        workspace.chat_mut().unwrap().send("Where does line.json stand?");
        until(&mut workspace, &|conversation| *conversation.phase() == Phase::Ready && conversation.header().context.is_some());
        workspace.chat_mut().unwrap().ask_breakdown().unwrap();
        until(&mut workspace, &|conversation| !conversation.breakdown_asked());
        let mut panel = ChatPanel::default();
        panel.toggle_sidebar();
        let problems = unreadable_frames(&workspace, &mut panel, "wide breakdown");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The earlier conversations (spec issue 174, PR 5) can be read across the chat, as the sidebar
    /// beside a loaded conversation and folded, with Carry on at the top of a new one.
    #[test]
    fn the_conversations_can_be_read_across_the_chat_in_the_sidebar_and_folded() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-conversations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../chat/tests/recordings/earlier.acp");
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::read(&path).unwrap(), waker);
                crabsim_chat::Chat::on(link, setup)
            }),
        );
        workspace.open_chat(Arc::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let until = |workspace: &mut Workspace, done: &dyn Fn(&crabsim_chat::Conversation) -> bool| {
            while !done(workspace.chat().unwrap().conversation()) {
                assert!(std::time::Instant::now() < deadline);
                workspace.poll_chat();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut workspace, &|conversation| conversation.earlier().len() == 2);
        let ctx = styled();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let mut frame = |workspace: &Workspace, panel: &mut ChatPanel| {
            let mut texts = String::new();
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), ..Default::default() };
                let output = ctx.run_ui(input, |root| {
                    chat_side_panel(root, workspace, &[], panel, &mut markdown);
                    left_column(root);
                });
                texts = drawn_text(&output);
            }
            texts
        };
        let mut panel = ChatPanel::default();
        let drawn = frame(&workspace, &mut panel);
        assert!(drawn.contains("Carry on: Stator line simulation model"), "{drawn}");
        assert!(drawn.contains("Conversations"), "the header's button");
        let problems = unreadable_frames(&workspace, &mut panel, "new");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        panel.toggle_list();
        let drawn = frame(&workspace, &mut panel);
        assert!(drawn.contains("New conversation") && drawn.contains("A conversation of 2 Dec 2026"), "{drawn}");
        assert!(!drawn.contains("Carry on"), "the list takes the conversation's place");
        let problems = unreadable_frames(&workspace, &mut panel, "across");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        workspace.chat_mut().unwrap().list_more();
        until(&mut workspace, &|conversation| conversation.earlier().len() == 3);
        workspace.open_earlier("sess-2").unwrap();
        panel.chose_conversation();
        until(&mut workspace, &|conversation| !conversation.loading());
        let drawn = frame(&workspace, &mut panel);
        assert!(drawn.contains("Build the stator line") && drawn.contains("A conversation of 2 Dec 2026"), "the conversation and the sidebar: {drawn}");
        let problems = unreadable_frames(&workspace, &mut panel, "sidebar");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        panel.fold();
        let drawn = frame(&workspace, &mut panel);
        assert!(!drawn.contains("A conversation of 2 Dec 2026"), "folded to a strip");
        assert!(unreadable_frames(&workspace, &mut panel, "folded").is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_agents_to_choose_from_what_an_install_downloads_and_a_login_card_can_be_read() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-picker-{}", std::process::id()));
        let home = std::env::temp_dir().join(format!("crabsim-ui-chat-picker-home-{}", std::process::id()));
        for made in [&folder, &home] {
            let _ = std::fs::remove_dir_all(made);
            std::fs::create_dir_all(made).unwrap();
        }
        let mut workspace = Workspace::open(&folder);
        workspace.set_agents(crabsim_chat::install::Home::new(&home), Arc::new(Serving(include_bytes!("../../chat/tests/registry/registry.json"))));
        workspace.chat_agent_mut().set_platform(Some("windows-x86_64"));
        assert!(!workspace.open_chat(Arc::new(|| {})));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !matches!(workspace.chat_agent().registry(), crabsim_ui::agents::RegistryShown::Read(_)) {
            assert!(std::time::Instant::now() < deadline, "the registry was never read");
            workspace.poll_chat();
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut panel = ChatPanel::default();
        let mut problems = unreadable_frames(&workspace, &mut panel, "the agents to choose from");
        // Claude on Windows: Node.js, then its package through npm, with their long addresses.
        panel.consent = Some(workspace.chat_agent().plan("claude-acp").unwrap());
        problems.extend(unreadable_frames(&workspace, &mut panel, "what installing Claude downloads"));

        // A login card, and the command shown when no window can be opened for it.
        struct NoWindow;
        impl crabsim_chat::login::Terminal for NoWindow {
            fn open(&self, _: &AgentCommand, _: &std::path::Path, _: Waker) -> Result<Box<dyn crabsim_chat::login::LoginWindow>, String> {
                Err("crabsim can't open a terminal window on this platform yet".to_string())
            }
        }
        // The window before holds the folder until it ends.
        drop(workspace);
        let mut workspace = Workspace::open(&folder);
        workspace.set_agent_starter(
            "fake agent",
            Box::new(|setup, waker| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../chat/tests/recordings/login.acp");
                let (_, link) = crabsim_chat::FakeAgent::start(crabsim_chat::Recording::read(&path).unwrap(), waker);
                let agent = AgentCommand::parse(r"C:\Users\someone\AppData\Local\crabsim\node\26.13.1\node.exe C:\Users\someone\AppData\Local\crabsim\agents\claude-acp\0.113.0\node_modules\@agentclientprotocol\claude-agent-acp\dist\index.js").unwrap();
                crabsim_chat::Chat::on(link, setup).with_agent(agent)
            }),
        );
        workspace.set_terminal(Box::new(NoWindow));
        workspace.open_chat(Arc::new(|| {}));
        poll_until(&mut workspace, |phase| *phase == Phase::LoggingIn);
        let mut panel = ChatPanel::default();
        problems.extend(unreadable_frames(&workspace, &mut panel, "the logins"));
        let at = workspace.chat().unwrap().conversation().entries().iter().position(|entry| matches!(entry, ChatEntry::Login(_))).unwrap();
        workspace.log_in(at, "claude-ai-login").unwrap();
        problems.extend(unreadable_frames(&workspace, &mut panel, "the login to run"));
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        for made in [&folder, &home] {
            let _ = std::fs::remove_dir_all(made);
        }
    }

    #[test]
    fn once_the_agent_has_ended_the_chat_keeps_the_keyboard_and_what_is_typed() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-chat-ended-{}", std::process::id()));
        let mut workspace = chatting(&folder);
        workspace.chat_mut().unwrap().send("Which station is the bottleneck in line.json?");
        poll_until(&mut workspace, |phase| matches!(phase, Phase::Ended(_)));
        let ctx = styled();
        let mut panel = ChatPanel::default();
        let mut markdown = egui_commonmark::CommonMarkCache::default();
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut frame = |events: Vec<egui::Event>, panel: &mut ChatPanel| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 800.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = ctx.run_ui(input, |root| asked = chat_side_panel(root, &workspace, &[], panel, &mut markdown));
            asked
        };
        // t9
        want_focus(&ctx, "chat");
        frame(Vec::new(), &mut panel);
        frame(Vec::new(), &mut panel);
        assert!(panel.had_keyboard, "t9 puts the cursor in the chat after its agent ended too");
        assert!(ctx.memory(|memory| memory.focused().is_some()), "so the canvas, which takes keys while nothing has the keyboard, doesn't");
        assert!(frame(vec![egui::Event::Text("Try again".into())], &mut panel).is_none());
        assert_eq!(panel.draft, "Try again");
        assert!(frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut panel).is_none(), "nothing to send to");
        assert_eq!(panel.draft, "Try again", "what was written waits for the agent to start again");
        assert!(panel.had_keyboard, "and the cursor stays");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_holds_line_counts_the_mus_and_lists_at_most_fifty() {
        assert_eq!(held(&[]), (None, &[][..], None));
        assert_eq!(held(&[7]), (None, &[7][..], None));
        assert_eq!(held(&[126, 127, 128]), (Some("3 MUs:".to_string()), &[126, 127, 128][..], None));
        let many: Vec<u32> = (0..53).collect();
        let (count, listed, more) = held(&many);
        assert_eq!((count.as_deref(), listed.len(), more.as_deref()), (Some("53 MUs:"), 50, Some("and 3 more")));
    }

    /// A status as `get_status` gives it: a scenario that hasn't run as it is now and one that
    /// can't, a request waiting for the user's answer with one draft, and two agreed lines, one of
    /// them the user's own.
    fn waiting_status() -> Status {
        let settings = |length: &str, warm_up: &str, observations: u32| serde_json::json!({ "length": length, "warm_up": warm_up, "observations": observations });
        Status::from_json(&serde_json::json!({
            "summary": "0 of 2 scenarios met",
            "scenarios": [
                { "name": "Without breakdowns", "verdict": "met", "current": false, "run": "run-1", "summary": "met by run-1, not checked since change 3", "settings": settings("1d 00:00:00", "00:00:00", 1) },
                { "name": "With breakdowns", "verdict": "undecided", "current": true, "run": "run-2", "observations_needed": 40, "summary": "undecided in run-2", "settings": settings("20d 00:00:00", "04:00:00", 10) }
            ],
            "requests": [{ "id": "r1", "words": "ship 300 an hour", "agent": "claude-code", "state": "waiting", "waiting_for": "user",
                "scenarios": [{ "scenario": { "name": "A bad month", "length": "20d", "observations": 20, "changes": [{ "classes": ["Station"], "attribute": "availability", "value": "94%" }] } }],
                "drafts": [{ "id": "out", "text": "model.throughput_per_hour since start >= 300/h", "scenarios": [{ "scenario": "Without breakdowns", "current": false }, { "scenario": "A bad month", "proposed": true }] }] }],
            "expectations": [
                { "id": "busy", "text": "Press.working_share since start >= 70%", "scenarios": [{ "scenario": "Without breakdowns", "verdict": "met", "current": false }], "request": "r0" },
                { "id": "mine", "text": "Press.blocked_share since start <= 5%", "scenarios": [{ "scenario": "With breakdowns", "verdict": "undecided", "current": true }] }
            ],
            "next": "check Without breakdowns: run_scenarios",
            "next_step": { "kind": "check", "whose": "anyone", "scenarios": ["Without breakdowns"] }
        }))
    }

    /// The model `waiting_status` is of.
    fn waiting_model() -> crabsim_model::Model {
        let text = r#"{"format_version":4,"instances":[
            {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
            {"name":"Press","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"8"}},
            {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],
            "connections":[{"from":"In","to":"Press","exit":1,"entrance":1},{"from":"Press","to":"Out","exit":1,"entrance":1}],
            "scenarios":[{"name":"Without breakdowns","changes":[{"all":true,"attribute":"breakdowns","value":"off"}]},
                {"name":"With breakdowns","length":"20d","warm_up":"4h","observations":10,"changes":[{"objects":["Press"],"attribute":"process_time","value":"+10%"}]}]}"#;
        crabsim_model::load(text).unwrap()
    }

    /// `status_in_dock` of `waiting_status` as it would be drawn, with Press selected.
    fn status_frame(root: &mut egui::Ui, status: &Result<Status, String>, model: &crabsim_model::Model, state: &mut StatusTab) -> Option<StatusAsk> {
        let press = ["Press".to_string()];
        state.facts = crabsim_ui::scenarios::Facts::worked_out(model, Some("a hash"));
        status_in_dock(root, must_do::Open { path: Some("line.json"), status: Some(status), model, hash: Some("a hash"), names: &press, selected: &press }, state)
    }

    /// The Status window's keys (spec issue 172, PR 4): `t5` puts the keyboard on the user's move,
    /// Enter presses it, Tab moves on to the next control, the answer card's pencil, which Enter
    /// presses too, and Esc gives the keys back to the main window. No keys of its own beyond.
    #[test]
    fn t5_puts_the_keyboard_on_the_next_step_tab_moves_on_enter_presses_and_esc_gives_the_keys_back() {
        let ctx = styled();
        let status = Ok(waiting_status());
        let model = waiting_model();
        let mut state = StatusTab::new();
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let frame = |events: Vec<egui::Event>, state: &mut StatusTab| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 900.0))), events, ..Default::default() };
            let mut asked = None;
            let _ = ctx.run_ui(input, |root| asked = status_frame(root, &status, &model, state));
            asked
        };
        // t5.
        state.open();
        frame(Vec::new(), &mut state);
        frame(Vec::new(), &mut state);
        assert!(state.had_keyboard, "t5 puts the keyboard in the tab");
        assert_eq!(frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut state), Some(StatusAsk::Act(Box::new(StatusAction::Run(vec!["Without breakdowns".to_string()])))), "on the next step's Run");
        frame(vec![key(egui::Key::Tab, egui::Modifiers::NONE)], &mut state);
        assert!(frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut state).is_none());
        frame(Vec::new(), &mut state);
        assert!(state.drafts.contains_key(&("r1".to_string(), "out".to_string())), "Tab went on to the card's pencil, which Enter pressed");
        assert_eq!(frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)], &mut state), Some(StatusAsk::GiveBack));
        // A question takes Esc for itself: it says no.
        state.asking = Some(Question { text: "Remove r2 from the record?".to_string(), yes: "Remove".to_string(), action: StatusAction::RemoveRequests(vec!["r2".to_string()]), take_over: false });
        frame(Vec::new(), &mut state);
        assert_eq!(frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)], &mut state), Some(StatusAsk::Confirm(true)), "Enter answers the question's first button");
        assert_eq!(frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)], &mut state), Some(StatusAsk::Confirm(false)));
    }

    /// Add an expectation beside Next asks which scenario it counts in: a target meant with
    /// breakdowns, put into the first scenario by itself, read as met without them.
    #[test]
    fn an_expectation_added_beside_next_goes_into_the_scenario_the_user_says() {
        let ctx = styled();
        let status = Ok(Status::from_json(&serde_json::json!({
            "summary": "nothing agreed yet",
            "scenarios": [{ "name": "Without breakdowns" }, { "name": "With breakdowns" }],
            "next_step": { "kind": "agree", "whose": "anyone" }
        })));
        let model = waiting_model();
        let mut state = StatusTab::new();
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let frame = |events: Vec<egui::Event>, state: &mut StatusTab| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 900.0))), events, ..Default::default() };
            drawn_text(&ctx.run_ui(input, |root| {
                status_frame(root, &status, &model, state);
            }))
        };
        state.open();
        frame(Vec::new(), &mut state);
        frame(Vec::new(), &mut state);
        frame(vec![press(egui::Key::Enter)], &mut state);
        assert!(frame(Vec::new(), &mut state).contains("In which scenario must it be met?"), "t5 and Enter open the menu");
        assert!(state.new_line.is_none(), "and nothing is chosen by opening it");
        frame(vec![press(egui::Key::Tab)], &mut state);
        frame(vec![press(egui::Key::Enter)], &mut state);
        let line = state.new_line.as_ref().expect("the field for it opens");
        assert_eq!((line.within.as_str(), line.scenarios.as_slice()), ("With breakdowns", &["With breakdowns".to_string()][..]), "the second, which Tab went to");
        assert!(!frame(Vec::new(), &mut state).contains("In which scenario must it be met?"), "the menu closes");
    }

    /// The Status window can be read at the sizes it opens at and a second screen gives it, its
    /// marks drawn in glyphs its font has, and backticks drawn as code rather than shown.
    #[test]
    fn the_status_window_can_be_read_with_backticks_drawn_as_code() {
        let ctx = styled();
        let status = Ok(waiting_status());
        let model = waiting_model();
        let mut state = StatusTab::new();
        state.unfolded.insert(crabsim_ui::status::line_key("mine", "With breakdowns"));
        // Every form open, with something typed that can't be right.
        state.want_scenario();
        state.want_line("With breakdowns");
        let table = state.tables.entry("With breakdowns".to_string()).or_default();
        table.refused = Some("Press, process_time: it can't be `quick`".to_string());
        let mut problems = Vec::new();
        let mut text = String::new();
        // The last one tall enough to draw all of it.
        for size in [egui::vec2(420.0, 600.0), egui::vec2(640.0, 900.0), egui::vec2(1200.0, 1000.0), egui::vec2(420.0, 4000.0), egui::vec2(1200.0, 3000.0)] {
            for settling in [true, true, true, false, false] {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
                // Without the keyboard in it a field's list closes, which lies over what is under it.
                if let Some(id) = ctx.memory(|memory| memory.focused()) {
                    ctx.memory_mut(|memory| memory.surrender_focus(id));
                }
                let output = ctx.run_ui(input, |root| {
                    status_frame(root, &status, &model, &mut state);
                });
                if !settling {
                    problems.extend(unreadable_in_the_chat(&output, 0.0).into_iter().map(|problem| format!("{size:?}: {problem}")));
                }
                text = drawn_text(&output);
            }
        }
        problems.dedup();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        assert!(text.contains("Run \"Without breakdowns\": it hasn't run as it is now"), "{text}");
        assert!(text.contains("1 day, 1 run") && text.contains("20 days after 4 h warm-up, average of 10 runs"), "{text}");
        assert!(text.contains("Run it 40 times") && text.contains("Use the selected object"), "{text}");
        for words in ["changed here", "Station", "Press", "process_time", "+10%", "8.8s", "+ value", "+ object or class"] {
            assert!(text.contains(words), "the scenario's table ({words}): {text}");
        }
        assert!(text.contains("New scenario \"A bad month\"") && text.contains("judged once you accept the scenario"), "{text}");
        for words in ["Object or class", "Figure", "Expected", "Found", "at least 70%", "working_share", "at most 5%", "at least 300/h", "Edit as text"] {
            assert!(text.contains(words), "a table of expectations and the fields of one ({words}): {text}");
        }
        assert!(!text.contains("since start"), "no line that has fields is shown as its text: {text}");
        assert!(!text.contains('`'), "backticks are drawn as code: {text}");
        assert!(text.contains("Nothing more to say until its scenario has run"), "a line unfolded: {text}");
        let missing: Vec<char> = ['\u{1f58a}', '\u{d7}', '\u{2026}', '\u{b7}', '\u{b1}']
            .into_iter()
            .filter(|&glyph| !ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::proportional(14.0), glyph)))
            .collect();
        assert!(missing.is_empty(), "the font lacks {missing:?}");
    }

    /// Where this text is drawn, its middle: of several the last.
    fn drawn_at(output: &egui::FullOutput, words: &str) -> Option<egui::Pos2> {
        output.shapes.iter().rev().find_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(shape) if shape.galley.text() == words && clipped.clip_rect.contains(shape.visual_bounding_rect().center()) => Some(shape.visual_bounding_rect().center()),
            _ => None,
        })
    }

    /// A scenario's table by the pointer and the keys: a click chooses a cell, typing opens it, Enter
    /// saves it for every line chosen, a list offers what it can have besides, and Esc leaves only
    /// the field.
    #[test]
    fn a_cell_of_a_scenarios_table_is_changed_with_the_pointer_and_the_keys() {
        use crabsim_ui::scenario_table::{Change, Named, To};
        let ctx = styled();
        let status = Ok(waiting_status());
        let model = waiting_model();
        let mut state = StatusTab::new();
        let frame = |events: Vec<egui::Event>, state: &mut StatusTab| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 3000.0))), events, ..Default::default() };
            let mut asked = None;
            let output = ctx.run_ui(input, |root| asked = status_frame(root, &status, &model, state));
            (output, asked)
        };
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let click = |at: egui::Pos2, state: &mut StatusTab| {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(vec![egui::Event::PointerMoved(at)], state);
            frame(vec![button(true)], state);
            frame(vec![button(false)], state);
            frame(Vec::new(), state).0
        };
        let changed = |asked: Option<StatusAsk>| match asked {
            Some(StatusAsk::Act(action)) => match *action {
                StatusAction::ChangeTable { change: Change::Set { lines, what, to }, scenario } => (scenario, lines, what.label(), to),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let press_line = Named::Object("Press".to_string());
        frame(Vec::new(), &mut state);
        let at = drawn_at(&frame(Vec::new(), &mut state).0, "+10%").expect("the cell");
        click(at, &mut state);
        assert!(scenario_grid::has_keyboard(&ctx), "a click gives the table the keyboard");
        // A letter opens the cell with it, and what is typed goes nowhere else.
        frame(vec![egui::Event::Text("9".into())], &mut state);
        frame(Vec::new(), &mut state);
        frame(vec![egui::Event::Text("s".into())], &mut state);
        assert_eq!(state.tables["With breakdowns"].typing.as_ref().map(|typing| typing.text.as_str()), Some("9s"));
        let (_, asked) = frame(vec![press(egui::Key::Enter)], &mut state);
        let (scenario, lines, what, to) = changed(asked);
        assert_eq!((scenario.as_str(), lines, what.as_str()), ("With breakdowns", vec![press_line.clone()], "process_time"));
        assert!(matches!(to, To::Value(_)));
        let output = frame(Vec::new(), &mut state).0;
        assert!(drawn_at(&output, "9s").is_some() && drawn_at(&output, "+10%").is_none(), "it shows at once: {}", drawn_text(&output));
        // Enter opens it too, Esc leaves it as it was, and the table keeps the keyboard.
        frame(vec![press(egui::Key::Enter)], &mut state);
        frame(Vec::new(), &mut state);
        assert!(state.tables["With breakdowns"].typing.is_some());
        let (_, asked) = frame(vec![press(egui::Key::Escape)], &mut state);
        assert!(asked.is_none(), "Esc leaves the field, not the tab: {asked:?}");
        frame(Vec::new(), &mut state);
        assert!(state.tables["With breakdowns"].typing.is_none() && scenario_grid::has_keyboard(&ctx));
        // Enter twice changes nothing, and Delete empties it.
        frame(vec![press(egui::Key::Enter)], &mut state);
        frame(Vec::new(), &mut state);
        assert!(frame(vec![press(egui::Key::Enter)], &mut state).1.is_none());
        frame(Vec::new(), &mut state);
        assert_eq!(changed(frame(vec![press(egui::Key::Delete)], &mut state).1).3, To::Nothing);
        let undo = egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        assert_eq!(frame(vec![undo], &mut state).1, Some(StatusAsk::Act(Box::new(StatusAction::Step { redo: false }))));
        frame(Vec::new(), &mut state);

        // Another object: chosen from the list, it gets a line and the keyboard.
        let at = drawn_at(&frame(Vec::new(), &mut state).0, "+ object or class").expect("the last line");
        click(at, &mut state);
        frame(vec![egui::Event::Text("Sou".into())], &mut state);
        frame(Vec::new(), &mut state);
        frame(vec![press(egui::Key::Enter)], &mut state);
        for _ in 0..3 {
            frame(Vec::new(), &mut state);
        }
        let table = &state.tables["With breakdowns"];
        assert!(table.place(&Named::Class("Source".to_string())).is_some(), "{:?}", table.lines());
        // It has none of the attributes changed, so what to change of it is next, whose cell opens then.
        frame(vec![egui::Event::Text("inter".into())], &mut state);
        frame(Vec::new(), &mut state);
        frame(vec![press(egui::Key::Enter)], &mut state);
        for _ in 0..3 {
            frame(Vec::new(), &mut state);
        }
        let table = &state.tables["With breakdowns"];
        assert!(table.columns().iter().any(|what| what.label() == "interval"), "{:?}", table.columns());
        assert!(table.typing.is_some(), "its cell opens: {:?} {:?}", table.at, table.refused);
    }

    /// The pencil turns a row into its fields, which write its line; Edit as text shows the line
    /// itself, and one without fields can't go back to them.
    #[test]
    fn a_row_turns_into_its_fields_and_into_its_text() {
        let ctx = styled();
        let status = Ok(waiting_status());
        let model = waiting_model();
        let mut state = StatusTab::new();
        let frame = |state: &mut StatusTab| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 3000.0))), ..Default::default() };
            drawn_text(&ctx.run_ui(input, |root| drop(status_frame(root, &status, &model, state))))
        };
        let line = status.as_ref().unwrap().expectations.iter().find(|line| line.id == "mine").unwrap().clone();
        state.edit_line(&line, "With breakdowns");
        frame(&mut state);
        let edit = state.lines.get_mut("mine").unwrap();
        let fields = edit.fields.as_mut().expect("the line in fields");
        assert_eq!((fields.subject.as_str(), fields.value.as_str()), ("Press", "5"));
        fields.value = "7".to_string();
        let text = frame(&mut state);
        assert!(text.contains("at most") && text.contains("over the whole run"), "{text}");
        assert_eq!(state.lines["mine"].text, "Press.blocked_share since start <= 7%", "the fields write the line");
        // A value of the wrong type is said under them.
        state.lines.get_mut("mine").unwrap().fields.as_mut().unwrap().value = "seven".to_string();
        assert!(frame(&mut state).contains("A share is written as a percentage"));
        let edit = state.lines.get_mut("mine").unwrap();
        (edit.fields, edit.text) = (None, "Press.entering_mu.class = MU".to_string());
        let text = frame(&mut state);
        assert!(text.contains("Edit in fields") && text.contains("Press.entering_mu.class = MU"), "{text}");
        assert_eq!(state.lines["mine"].text, "Press.entering_mu.class = MU", "and it stays as typed");
    }

    /// A model with a bend, an overlap and an MU class, and three agreed layout rules: judged as the
    /// window judges them, but at once.
    fn with_layout_rules() -> (Result<Status, String>, crabsim_model::Model, StatusTab) {
        let text = r#"{"format_version":5,"classes":[{"name":"Pallet","parent":"MU","attributes":{"length":1.2}}],"instances":[
            {"name":"Bend","class":"Conveyor","position":{"x":5,"y":5},"attributes":{"path":[{"straight":3},{"arc":{"radius":2,"angle":90}}]}},
            {"name":"Saw","class":"Station","position":{"x":30,"y":5}},
            {"name":"Press","class":"Station","position":{"x":30.5,"y":5}}],
            "scenarios":[{"name":"Normal day"}],
            "expectations":[{"id":"small","text":"model.floor_space_m2 <= 2000"},{"id":"apart","text":"model.overlaps = 0","source":"the planner"},{"id":"straight","text":"model.curves = 0","request":"r1"}],
            "requests":[{"id":"r1","words":"no curves","agent":"claude-code","state":"accepted","drafts":[]},
                {"id":"r2","words":"the pallets are 1.2 m","agent":"claude-code","drafts":[{"id":"pallet","text":"Pallet.length = 1.2 m"}]}]}"#;
        let model = crabsim_model::load(text).unwrap();
        let status = Status::from_json(&serde_json::json!({
            "summary": "1 of 3 layout rules met",
            "scenarios": [{ "name": "Normal day" }],
            "requests": [{ "id": "r2", "words": "the pallets are 1.2 m", "agent": "claude-code", "state": "waiting", "waiting_for": "user", "drafts": [{ "id": "pallet", "text": "Pallet.length = 1.2 m", "scenarios": [] }] }],
            "expectations": [{ "id": "small", "text": "model.floor_space_m2 <= 2000", "scenarios": [] }, { "id": "apart", "text": "model.overlaps = 0", "scenarios": [] }, { "id": "straight", "text": "model.curves = 0", "scenarios": [], "request": "r1" }],
            "next_step": { "kind": "layout_rules", "whose": "agent", "lines": ["apart", "straight"] }
        }));
        let mut state = StatusTab::new();
        judge_now(&model, &mut state);
        (Ok(status), model, state)
    }

    fn judge_now(model: &crabsim_model::Model, state: &mut StatusTab) {
        let reads = state.rule_reads();
        state.rules.read(reads);
        state.rules.follow(Some("a hash"), model, None, true);
        if let Some(question) = state.rules.question() {
            state.rules.came(question.judge(model, None));
        }
    }

    /// The Layout block stands above the scenarios with every rule's verdict, what broke one
    /// unfolded, and can be read at the sizes the tab opens at.
    #[test]
    fn layout_rules_stand_above_the_scenarios_with_their_verdicts() {
        let ctx = styled();
        let (status, model, mut state) = with_layout_rules();
        state.unfolded.insert(crabsim_ui::status::rule_key("apart"));
        state.want_rule();
        state.new_rule.as_mut().unwrap().fields.as_mut().unwrap().choose("cross_conveyors");
        judge_now(&model, &mut state);
        let mut problems = Vec::new();
        let mut text = String::new();
        for size in [egui::vec2(420.0, 600.0), egui::vec2(640.0, 900.0), egui::vec2(420.0, 4000.0), egui::vec2(1200.0, 3000.0)] {
            for settling in [true, true, true, false, false] {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
                if let Some(id) = ctx.memory(|memory| memory.focused()) {
                    ctx.memory_mut(|memory| memory.surrender_focus(id));
                }
                let output = ctx.run_ui(input, |root| drop(status_frame(root, &status, &model, &mut state)));
                if !settling {
                    problems.extend(unreadable_in_the_chat(&output, 0.0).into_iter().map(|problem| format!("{size:?}: {problem}")));
                }
                text = drawn_text(&output);
            }
        }
        problems.dedup();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        for words in ["1 of 3 layout rules met", "judged after each change, without a run", "floor_space_m2", "at most 2000 m\u{b2}", "equal to 0", "not met", "Select the 2 objects on the canvas", "Source: the planner", "now 0", "Show why", "a layout rule, about the model itself"] {
            assert!(text.contains(words), "{words}: {text}");
        }
        assert!(text.find("Add a layout rule").unwrap() < text.find("Normal day").unwrap(), "above the scenarios: {text}");
        assert!(!text.contains("0 of 0"), "no scenario judges anything: {text}");
        state.layout_folded = true;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 3000.0))), ..Default::default() };
        let folded = drawn_text(&ctx.run_ui(input, |root| drop(status_frame(root, &status, &model, &mut state))));
        assert!(!folded.contains("floor_space_m2") && folded.contains("1 of 3 layout rules met"), "{folded}");
    }

    /// A layout rule written with the keyboard alone: from the button's first field to Enter in the
    /// value, no key reaches the canvas.
    #[test]
    fn a_layout_rule_is_typed_from_its_first_field_to_its_value() {
        let (status, model, mut state) = with_layout_rules();
        state.want_rule();
        let mut typing = Typing { ctx: styled(), time: 0.0, status, model, state, drawn: Vec::new() };
        for _ in 0..4 {
            typing.frame(Vec::new());
        }
        typing.types("cross");
        typing.enter();
        for _ in 0..3 {
            typing.frame(Vec::new());
        }
        typing.types("4");
        let edit = typing.state.new_rule.as_ref().unwrap();
        assert_eq!(edit.text, "model.cross_conveyors <= 4");
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 3000.0))), time: Some(typing.time + 0.02), events: vec![key(true), key(false)], ..Default::default() };
        let mut asked = None;
        let _ = typing.ctx.clone().run_ui(input, |root| asked = status_frame(root, &typing.status, &typing.model, &mut typing.state));
        let Some(StatusAsk::Act(action)) = asked else { panic!("Enter in the value adds it: {asked:?}") };
        let StatusAction::AddRule(rule) = *action else { panic!("{action:?}") };
        assert_eq!(rule.text, "model.cross_conveyors <= 4");
    }

    /// The fields of an expectation with a pointer and a keyboard. A key pressed while nothing has
    /// the keyboard fails the test: the canvas would read it as a command.
    struct Typing {
        ctx: egui::Context,
        time: f64,
        status: Result<Status, String>,
        model: crabsim_model::Model,
        state: StatusTab,
        drawn: Vec<(String, egui::Rect)>,
    }

    impl Typing {
        /// The fields of a new expectation, just opened.
        fn new() -> Typing {
            let mut state = StatusTab::new();
            state.want_line("With breakdowns");
            let mut typing = Typing { ctx: styled(), time: 0.0, status: Ok(waiting_status()), model: waiting_model(), state, drawn: Vec::new() };
            for _ in 0..4 {
                typing.frame(Vec::new());
            }
            typing
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 3000.0))), time: Some(self.time), events, ..Default::default() };
            let output = self.ctx.clone().run_ui(input, |root| drop(status_frame(root, &self.status, &self.model, &mut self.state)));
            self.drawn = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::epaint::Shape::Text(shape) => Some((shape.galley.text().to_string(), shape.galley.rect.translate(shape.pos.to_vec2()))),
                    _ => None,
                })
                .collect();
        }

        fn types(&mut self, text: &str) {
            for letter in text.chars() {
                assert!(self.ctx.memory(|memory| memory.focused().is_some()), "{letter:?} of {text:?} would go to the canvas");
                self.frame(vec![egui::Event::Text(letter.to_string())]);
            }
        }

        fn enter(&mut self) {
            assert!(self.ctx.memory(|memory| memory.focused().is_some()), "Enter would go to the canvas");
            let press = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            self.frame(vec![press(true), press(false)]);
        }

        /// Clicks `words`, drawn last where they are drawn more than once.
        fn click(&mut self, words: &str) {
            let at = self.drawn.iter().rev().find(|(drawn, _)| drawn == words).unwrap_or_else(|| panic!("no {words:?} in {:?}", self.drawn)).1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            // What it opens is drawn a frame or two later.
            for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                self.frame(events);
            }
        }

        fn line(&self) -> &str {
            &self.state.new_line.as_ref().expect("a line being written").text
        }

        fn sees(&self, words: &str) -> bool {
            self.drawn.iter().any(|(drawn, _)| drawn.contains(words))
        }
    }

    /// With the keyboard nowhere, what is typed after a choice runs as the canvas's keys, some of
    /// which change the model. So each choice gives it to the field that comes next.
    #[test]
    fn an_expectation_is_typed_from_its_first_field_to_its_last_without_the_mouse() {
        let mut typing = Typing::new();
        typing.types("Press");
        // The object, not `every Station` and the like.
        while typing.state.new_line.as_ref().unwrap().fields.as_ref().unwrap().subject.is_empty() {
            typing.enter();
        }
        // A name no figure has: the list says so, and it is put right there.
        typing.types("blockade");
        typing.enter();
        assert!(typing.sees("Nothing is called `blockade`"));
        let back = |pressed| egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        for _ in 0.."ade".len() {
            typing.frame(vec![back(true), back(false)]);
        }
        typing.types("ed_share");
        typing.enter();
        assert!(typing.sees("Type a value, such as 80"), "why Add is greyed stands beside it");
        typing.types("5");
        assert_eq!(typing.line(), "Press.blocked_share since start >= 5%");
        assert!(!typing.sees("Type a value"));
    }

    /// The same with the mouse: a click in a list or a menu, and on the buttons between fields and
    /// text.
    #[test]
    fn a_click_that_chooses_gives_the_keyboard_to_the_field_that_comes_next() {
        let mut typing = Typing::new();
        typing.click("Press");
        typing.click("blocked_share");
        typing.types("5");
        typing.click("at least");
        typing.click("at most");
        typing.types("0");
        assert_eq!(typing.line(), "Press.blocked_share since start <= 50%");
        typing.click("over the whole run");
        typing.click("in the last \u{2026}");
        typing.types("8h");
        assert_eq!(typing.line(), "Press.blocked_share last 8h <= 50%");
        typing.click("Edit as text");
        typing.types(" ");
        assert_eq!(typing.line(), "Press.blocked_share last 8h <= 50% ");
        typing.click("Edit in fields");
        typing.types("1");
        assert_eq!(typing.line(), "Press.blocked_share last 8h <= 501%");
        // A state is chosen, not typed: its menu has the keyboard.
        typing.click("blocked_share");
        typing.types("state");
        typing.click("state");
        assert!(typing.sees("Choose a state"));
        assert!(typing.ctx.memory(|memory| memory.focused().is_some()));
    }

    /// During a run the figures come first in Statistics, with the scenario and what is said of it
    /// under them: above, they pushed a Drain's count of MUs out of its window. Before one the
    /// scenario stands on top, since it says which check the figures are of.
    #[test]
    fn during_a_run_the_figures_stand_above_the_scenario() {
        use crabsim_ui::at_object::{InWhich, Values, What};
        let ctx = styled();
        let model = waiting_model();
        let of = About::Object("Out".to_string());
        let scenarios: Vec<String> = model.scenarios.iter().map(|scenario| scenario.name.clone()).collect();
        for running in [true, false] {
            let mut checks = crabsim_ui::status::LineChecks::default();
            let mut drawn = Vec::new();
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 600.0))), ..Default::default() };
                let output = ctx.run_ui(input, |root| {
                    let in_which = if running { InWhich::Unsaid } else { InWhich::Chosen(scenarios[0].clone()) };
                    let mut shown = expected_section::Shown {
                        of: &of, in_which, scenarios: scenarios.clone(), block: None, lines: Arc::default(), checked: None, unread: None, model: &model, hash: None,
                        setting: None, wanted: false, checks: &mut checks, starting: false,
                    };
                    let live = |_: &What| None;
                    let values = if running { Values::Live(vec![(What::Figure(crabsim::figures::Figure::MusIn), "12".to_string())], &live) } else { Values::Check(None) };
                    expected_section::section(root, &mut shown, Some(crabsim::ObjectKind::Drain), values, running);
                });
                drawn = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::epaint::Shape::Text(shape) => Some((shape.galley.text().to_string(), shape.pos.y)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
            let at = |words: &str| drawn.iter().find(|(text, _)| text.starts_with(words)).unwrap_or_else(|| panic!("no {words:?} in {drawn:?}")).1;
            assert_eq!(at("mus_in") < at("In scenario"), running, "{drawn:?}");
            if running {
                assert!(at("mus_in") < at("Choose one to see") && at("mus_in") < 60.0, "{drawn:?}");
            }
        }
    }

    /// Measures what an object window and an MU class's window cost: made when it opens, and drawn
    /// each frame with every group open, over every object of a model. On demand:
    /// `CRABSIM_MEASURE=<model file> cargo test -p crabsim-ui --profile ui -- --ignored --nocapture what_the_fields_cost`.
    #[test]
    #[ignore = "a measurement, on demand"]
    fn what_the_fields_cost() {
        let file = std::path::PathBuf::from(std::env::var("CRABSIM_MEASURE").expect("a model file in CRABSIM_MEASURE"));
        let mut workspace = crabsim_ui::workspace::Workspace::open(file.parent().unwrap());
        assert!(workspace.open_model(file.file_name().unwrap().to_str().unwrap()));
        let ms = |started: std::time::Instant| started.elapsed().as_secs_f64() * 1e3;
        let said = |what: &str, mut took: Vec<(f64, String)>| {
            if took.is_empty() {
                return;
            }
            took.sort_by(|a, b| a.0.total_cmp(&b.0));
            println!("{what}: {} measured, median {:.2} ms, 95 % {:.2} ms, most {:.2} ms ({})", took.len(), took[took.len() / 2].0, took[took.len() * 95 / 100].0, took[took.len() - 1].0, took[took.len() - 1].1);
        };
        let ctx = styled();
        let drawn = |name: &str, built_in: &str, attributes: Result<Vec<AttributeView>, String>, mut forms: HashMap<String, Form>| {
            let mut folds = Folds::default();
            for (group, _) in crabsim_ui::groups::grouped(attributes.as_ref().unwrap(), built_in) {
                if !folds.is_open(group) {
                    folds.toggle(group);
                }
            }
            let mut unapplied = Unapplied::default();
            let mut frames = Vec::new();
            for _ in 0..12 {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 900.0));
                let started = std::time::Instant::now();
                let _ = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                    egui::CentralPanel::default().show(root, |panel| {
                        egui::ScrollArea::vertical().show(panel, |inside| {
                            attributes_section(inside, &attributes, &mut forms, (built_in, &mut folds), None, &[], (None, &mut unapplied), name, None, None, false);
                        });
                    });
                });
                frames.push(ms(started));
            }
            frames.sort_by(f64::total_cmp);
            frames[frames.len() / 2]
        };
        let (mut made, mut frames) = (Vec::new(), Vec::new());
        let objects: Vec<String> = workspace.model().instances.iter().map(|instance| instance.name.clone()).collect();
        // Some 200 of them, evenly, in a large model.
        for name in objects.iter().step_by(objects.len().div_ceil(200)) {
            let built_in = workspace.built_in_of(workspace.class_of(name).unwrap()).unwrap().to_string();
            let mut window = crabsim_ui::inspector::Inspector::new(0);
            let started = std::time::Instant::now();
            window.read(&workspace, name, &built_in);
            made.push((ms(started), name.clone()));
            frames.push((drawn(name, &built_in, window.attributes.clone().unwrap(), std::mem::take(&mut window.forms)), name.clone()));
        }
        said("an object's window made", made);
        said("an object's window drawn", frames);
        let (mut made, mut frames) = (Vec::new(), Vec::new());
        for class in workspace.model().classes.iter().map(|class| class.name.clone()).collect::<Vec<_>>() {
            let Some(built_in) = workspace.built_in_of(&class).map(|built_in| built_in.to_string()) else { continue };
            let started = std::time::Instant::now();
            let attributes = workspace.class_attributes(&class);
            let names = workspace.names_of_class(&class);
            let forms = attributes.as_ref().unwrap().iter().map(|view| (view.attribute.clone(), Form::for_attribute(&view.attribute, view.value.as_ref(), crabsim_model::State::of(&built_in), &names))).collect();
            made.push((ms(started), class.clone()));
            frames.push((drawn(&class, &built_in, attributes, forms), class));
        }
        said("a class's window made", made);
        said("a class's window drawn", frames);
        // The Selected objects window with ever more objects of the commonest kind in it, every
        // group open.
        let kind_of = |id: u32| workspace.built_in_of(&workspace.model().instances[id as usize].class).map(str::to_string);
        let mut kinds: HashMap<Option<String>, Vec<u32>> = HashMap::new();
        for id in 0..objects.len() as u32 {
            kinds.entry(kind_of(id)).or_default().push(id);
        }
        let alike = kinds.into_values().max_by_key(Vec::len).unwrap();
        for count in [10, 50, 1000].map(|count| alike.len().min(count)) {
            let mut several = Several::default();
            let selection: Vec<u32> = alike[..count].to_vec();
            let started = std::time::Instant::now();
            let question = several.follow(&selection, |id| objects[id as usize].clone()).unwrap();
            let number = question.number;
            workspace.read_behind(move |workspace| Box::new(question.read(workspace)));
            println!("{count} selected: the reading handed over in {:.2} ms", ms(started));
            let read = loop {
                if let Some(Came::Read(read)) = workspace.came().pop() {
                    break read.downcast::<Option<crabsim_ui::several::SharedValues>>().unwrap();
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            println!("{count} selected: their values came after {:.2} ms", ms(started));
            several.came(number, *read);
            assert!(!several.drawn().values.unwrap().is_empty());
            for group in Group::ALL {
                several.folds.open(group);
            }
            let ctx = styled();
            let mut frames = Vec::new();
            for frame in 0..12 {
                let started = std::time::Instant::now();
                let names: Vec<String> = selection.iter().map(|&id| objects[id as usize].clone()).collect();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 900.0));
                let _ = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                    egui::CentralPanel::default().show(root, |panel| {
                        egui::ScrollArea::vertical().show(panel, |inside| several_view(inside, &names, &mut several, true));
                    });
                });
                frames.push((ms(started), format!("frame {frame}")));
            }
            println!("{count} selected: the first frame {:.2} ms", frames[0].0);
            said("the Selected objects window drawn", frames);
        }
    }

    /// The Selected objects window over a model of its own, with a pointer and a keyboard.
    struct Selected {
        ctx: egui::Context,
        time: f64,
        workspace: Workspace,
        several: Several,
        selection: Vec<u32>,
        asked: Vec<SeveralAsk>,
        drawn: Vec<(String, egui::Rect)>,
        folder: std::path::PathBuf,
    }

    impl Drop for Selected {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    impl Selected {
        fn new(name: &str) -> Selected {
            let folder = std::env::temp_dir().join(format!("crabsim-ui-selected-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let station = |name: &str, x: u32| serde_json::json!({ "name": name, "class": "Station", "position": { "x": x, "y": 0 }, "attributes": { "process_time": "0:45" } });
            let text = serde_json::json!({ "format_version": 5, "instances": [station("Mill", 0), station("Press", 5), station("Saw", 10)], "connections": [] }).to_string();
            std::fs::write(folder.join("line.json"), text).unwrap();
            let mut workspace = Workspace::open(&folder);
            assert!(workspace.open_model("line.json"));
            Selected { ctx: styled(), time: 0.0, workspace, several: Several::default(), selection: Vec::new(), asked: Vec::new(), drawn: Vec::new(), folder }
        }

        /// Selects these, what is read for them not having come yet.
        fn select(&mut self, selection: &[u32]) -> crabsim_ui::several::Question {
            self.selection = selection.to_vec();
            self.several.follow(selection, |id| self.workspace.model().instances[id as usize].name.clone()).unwrap()
        }

        fn read(&mut self, question: crabsim_ui::several::Question) {
            self.several.came(question.number, question.read(&self.workspace));
            for _ in 0..3 {
                self.frame(Vec::new());
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 900.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let names: Vec<String> = self.selection.iter().map(|&id| self.workspace.model().instances[id as usize].name.clone()).collect();
            let (several, asked) = (&mut self.several, &mut self.asked);
            let output = self.ctx.clone().run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |panel| asked.extend(several_view(panel, &names, several, true)));
            });
            let text = |clipped: &egui::epaint::ClippedShape| match &clipped.shape {
                egui::epaint::Shape::Text(shape) => Some((shape.galley.text().to_string(), shape.galley.rect.translate(shape.pos.to_vec2()))),
                _ => None,
            };
            self.drawn = output.shapes.iter().filter_map(text).collect();
        }

        fn click(&mut self, words: &str) {
            let at = self.drawn.iter().find(|(drawn, _)| drawn.contains(words)).unwrap_or_else(|| panic!("no {words:?} in {:?}", self.drawn)).1.left_center() + egui::vec2(4.0, 0.0);
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                self.frame(events);
            }
        }

        fn press(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
            self.frame(Vec::new());
        }

        fn open(&self) -> Vec<Group> {
            Group::ALL.iter().copied().filter(|&group| self.several.folds.is_open(group)).collect()
        }
    }

    /// Ctrl+Down and Ctrl+Up go through the groups of the Selected objects window as in an
    /// object's.
    #[test]
    fn ctrl_down_steps_through_the_groups_of_several_objects() {
        let mut window = Selected::new("steps");
        let question = window.select(&[0, 1]);
        window.read(question);
        window.press(egui::Key::ArrowDown, egui::Modifiers::COMMAND);
        assert_eq!(window.open(), [], "the keyboard isn't in the window");
        window.click(Group::Work.title("Station"));
        assert_eq!(window.open(), [Group::Work]);
        window.click("00:00:45");
        assert!(window.ctx.memory(|memory| memory.focused().is_some()));
        window.press(egui::Key::ArrowDown, egui::Modifiers::COMMAND);
        let next = window.open();
        assert!(next.len() == 1 && next != [Group::Work], "{next:?}");
        assert!(window.ctx.memory(|memory| memory.focused().is_some()), "the header has the keyboard, so the next press counts too");
        window.press(egui::Key::ArrowUp, egui::Modifiers::COMMAND);
        assert_eq!(window.open(), [Group::Work]);
    }

    /// While the values of the objects selected now are read, those of the ones before keep their
    /// place and take nothing, or a value meant for some would go to others.
    #[test]
    fn values_of_the_objects_selected_before_take_nothing() {
        let mut window = Selected::new("before");
        let question = window.select(&[0, 1]);
        window.read(question);
        window.click(Group::Work.title("Station"));
        let before: Vec<_> = window.drawn.iter().filter(|(words, _)| words.contains("00:00:45")).cloned().collect();
        assert!(!before.is_empty());
        let question = window.select(&[0, 1, 2]);
        window.frame(Vec::new());
        let now: Vec<_> = window.drawn.iter().filter(|(words, _)| words.contains("00:00:45")).cloned().collect();
        assert_eq!(before, now, "nothing moves");
        window.click(Group::Work.title("Station"));
        assert_eq!(window.open(), [Group::Work], "a click does nothing yet");
        window.click("00:00:45");
        window.frame(vec![egui::Event::Text("9".to_string())]);
        assert!(window.asked.is_empty() && window.several.forms["process_time"].parts[0].text == "00:00:45");
        std::thread::sleep(super::SEVERAL_BEHIND);
        window.frame(Vec::new());
        assert!(window.drawn.iter().any(|(words, _)| words.starts_with("Reading their values")));
        window.read(question);
        window.click(Group::Work.title("Station"));
        assert_eq!(window.open(), []);
    }

    /// Every attribute's fields, with values in all their rows, in a window as narrow as one
    /// opens and a wide one: a field past its edge would widen the window with every frame, as a
    /// rule's row did (2026-12-24).
    #[test]
    fn no_attributes_fields_run_past_the_windows_edge() {
        use serde_json::json;
        let names = crabsim_ui::attributes::Names { mu_classes: vec!["Frame".into()].into(), instances: vec!["Paint booth 1".into()].into(), ..Default::default() };
        let long = "when mu.colour = black and time > 14:00 then smallest working_share of Paint booth 1, Paint booth 2";
        let values = [
            ("distribution", json!({ "rules": ["when class = Frame then to Paint booth 1", long], "default": { "weighted": { "by": "process_time", "order": "smallest", "rank": "route" } } })),
            ("process_time", json!({ "code": { "function": "a_long_module.with_a_long_function_name", "with": { "setup": "0:30" } }, "default": "0:40" })),
            ("distribution", json!({ "code": { "function": "routing.every_nth", "with": { "n": 3, "left": "Paint booth 1" } }, "default": { "rules": [long], "default": "round_robin" }, "asked_on_entry": "booking_point" })),
            ("process_time", json!({ "rules": ["when class = Frame then 0:30", "when class = Frame and time > 14:00 then default"], "default": "0:40" })),
            ("work_plan", json!([{ "at": "Paint booth 1", "process_time": "0:40" }, { "at": "Out" }, { "at": "Out" }])),
            ("mu_values", json!({ "length": 1.2, "work_plan": [{ "at": "Paint booth 1" }] })),
            ("parts", json!([{ "class": "Frame", "count": "mu.doors", "process_time": "0:20", "match": "colour" }])),
            ("unload", json!([{ "where": { "attribute": "colour", "equals": "red" }, "exit": 1 }])),
            ("own_attributes", json!({ "a_rather_long_name": { "type": "String", "default": "a rather long text" } })),
            ("places", json!([{ "process_time": "0:20" }, { "process_time": "0" }])),
            ("failures", json!([{ "name": "Robot", "stream": 0, "availability": "97%", "repair_time": { "normal": { "mean": "0:05:00", "std": "0:01:00" } }, "time_between_failures": { "uniform": { "min": "1h", "max": "2h" } } }])),
            ("exits", json!({ "left": ["Paint booth 1"] })),
            ("turns", json!(["left"])),
            ("dimensions", json!({ "length": 1, "width": 1, "height": 1, "rotation_degrees": 90 })),
            ("on_entry", json!({ "function": "routing.every_nth", "with": { "n": 3 } })),
            ("start", json!("batch")),
            ("booking_point", json!("50%")),
            ("limit", json!(null)),
            ("main", json!({ "entrance": 1 })),
        ];
        let ctx = styled();
        for width in [288.0, 560.0] {
            for (attribute, value) in &values {
                let mut form = Form::for_attribute(attribute, Some(value), &[], &names);
                let mut took = 0.0;
                let mut wide: Vec<egui::Rect> = Vec::new();
                for _ in 0..3 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
                    let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                        root.set_max_width(width);
                        form_fields(root, &mut form, (1.0, None, 10.0), attribute);
                        took = root.min_rect().width();
                    });
                    wide = output.shapes.iter().map(|clipped| clipped.shape.visual_bounding_rect()).filter(|at| at.right() > width).collect();
                }
                assert!(took <= width + 0.5, "{attribute} takes {took} of {width}: {wide:?}");
            }
        }
    }

    /// A grid gives a cell no more room than it took the frame before, so its fields say how wide
    /// they are at least: an MU class's `x`, `y` and `z` stood 40 wide in the window.
    #[test]
    fn fields_in_a_grid_are_as_wide_as_they_ask_to_be() {
        let ctx = styled();
        let names = crabsim_ui::attributes::Names { built_in: "MU".into(), ..Default::default() };
        let mut form = Form::for_attribute("capacity", Some(&serde_json::json!({ "x": 2, "y": 1, "z": 1 })), &[], &names);
        let mut took = 0.0;
        for _ in 0..3 {
            let _ = ctx.run_ui(egui::RawInput::default(), |root| {
                took = root.scope(|scope| form_fields(scope, &mut form, (1.0, None, 10.0), "capacity")).response.rect.width();
            });
        }
        assert!(took > 140.0, "its name, a field of 100 and its type take {took}");
    }

    /// The MU class of a trial model has a work plan of 65,535 steps, whose window took 1.6 s to
    /// draw each frame: only the steps in view are drawn, and what waits is worked out once.
    #[test]
    fn a_work_plan_of_thousands_of_steps_costs_no_slow_frame() {
        let steps: Vec<serde_json::Value> = (0..65_535).map(|_| serde_json::json!({ "at": "Shipping" })).collect();
        let plan = AttributeView { attribute: "work_plan".to_string(), value: Some(steps.into()), from: ValueFrom::Instance };
        let mut fields = Fields::new(vec![plan], Group::Routing);
        assert!(fields.sees("Add step"), "{:?}", fields.drawn);
        let took = (0..5).map(|_| {
            let started = std::time::Instant::now();
            fields.frame(Vec::new());
            started.elapsed().as_secs_f64() * 1e3
        }).fold(f64::MAX, f64::min);
        println!("a frame of a plan of 65,535 steps: {took:.1} ms");
        assert!(took < 8.0, "{took} ms");
    }

    /// A long plan's steps are as high as its list takes them to be, or scrolling would jump, and
    /// scrolled to its end it shows the last one whole.
    #[test]
    fn a_long_work_plan_scrolls_to_its_last_step() {
        let steps: Vec<serde_json::Value> = (0..2_000).map(|_| serde_json::json!({ "at": "Shipping" })).collect();
        let plan = AttributeView { attribute: "work_plan".to_string(), value: Some(steps.into()), from: ValueFrom::Instance };
        let mut fields = Fields::new(vec![plan], Group::Routing);
        let at = |fields: &Fields, words: &str| fields.drawn.iter().find(|(drawn, _)| drawn == words).map(|(_, at)| *at);
        assert_eq!(at(&fields, "2000"), None, "it begins at its first step");
        let spacing = &fields.ctx.global_style().spacing;
        assert_eq!(at(&fields, "2").unwrap().min.y - at(&fields, "1").unwrap().min.y, spacing.interact_size.y + spacing.item_spacing.y);
        fields.frame(vec![egui::Event::PointerMoved(egui::pos2(60.0, 150.0))]);
        for _ in 0..40 {
            fields.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1e5),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let (last, add) = (at(&fields, "2000"), at(&fields, "Add step").unwrap());
        assert!(last.is_some_and(|last| last.max.y <= add.min.y), "{last:?} above {add:?}: {:?}", fields.drawn);
    }
}
