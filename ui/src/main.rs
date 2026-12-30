//! crabsim's program: the window of `crabsim-window` in a Bevy application (ADR 0006, ADR 0050).
//! This holds what only Bevy can do: the shapes and lines on the canvas, as flat meshes under an
//! orthographic 3D camera, the way a 3D view will draw them too, the operating system's windows,
//! and waking and pacing. Everything else, and what a frame does in which order, is in
//! `crabsim_window::window`, where tests open the same window without Bevy.
//!
//! cargo run -p crabsim-ui --profile ui -- "Seat line.crabsim"
//!
//! The window works on one crabsim file (ADR 0049), or without one starts on what there is to open.
//! With `--models` it works on a models folder instead, such as the repository's `models`.

// On Windows a program of its own rather than a terminal's, which would open beside the window.
// Started from a terminal it still writes there (`on_windows::write_to_the_terminal`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod drawing_scene;
#[cfg(windows)]
mod file_dialog;
mod hall_scene;
#[cfg(windows)]
mod on_windows;

use bevy::{
    camera::RenderTarget,
    ecs::schedule::ScheduleLabel,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit},
    log::LogPlugin,
    prelude::*,
    window::{ExitCondition, ExitSystems, Monitor, MonitorSelection, OnMonitor, PrimaryWindow, RequestRedraw, WindowCloseRequested, WindowPosition, WindowRef, WindowResolution},
    winit::{EventLoopProxyWrapper, UpdateMode, WinitSettings, WinitUserEvent},
};
use bevy::render::{Render, RenderApp, RenderSystems, render_resource::PipelineCache};
use bevy_egui::{EguiContext, EguiContexts, EguiFullOutput, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass, EguiSchedule, egui, input::EguiWantsInput};
use clap::Parser;
use crabsim_chat::AgentCommand;
use crabsim_top_view::look;
use crabsim_window::chat::{Placement, Remembered, Screen, WindowPlace};
use crabsim_window::pace::{Alarm, FRAME_INTERVAL, Frames, Repaint};
use crabsim_window::{logo, theme};
use crabsim_window::view::{rgb, Point, Shade, ViewState};
use crabsim_window::updates::{Install, Source};
use crabsim_window::window::{self, stamp_of, Mouse, Overlay, CHAT_NARROWEST, HANDLE_PIXELS, PERFORMANCE_REMEMBERED};
use crabsim_window::workspace::Workspace;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The window, as Bevy keeps it.
#[derive(Resource, Deref, DerefMut)]
struct Ui(window::Ui);

/// The session of the model it holds.
#[derive(Resource, Deref)]
struct Session(window::Session);

/// The objects dragged on the canvas this frame, and where to.
#[derive(Resource, Default)]
struct Dragged(Vec<(u32, Point)>);

const fn seen_through([r, g, b, solid]: look::Colour) -> Color {
    Color::srgba(r, g, b, solid)
}

/// The chat's own window's size the first time it pops out, in logical points.
const CHAT_WINDOW_SIZE: (f32, f32) = (480.0, 800.0);

/// The least height the chat's own window may be made, enough for its header and field.
const CHAT_WINDOW_LOWEST: f32 = 320.0;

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

/// How often the watcher looks at the open file while the window is idle.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(
    name = "crabsim-ui",
    about = "crabsim's window: builds models, runs them live and draws them in 2D",
    after_help = "Example: crabsim-ui \"Seat line.crabsim\""
)]
struct Opts {
    /// The crabsim file to open. Left out, the window offers the files opened before, a new one and
    /// opening one. A file a window has open already brings that window to the front.
    #[arg(conflicts_with = "models")]
    file: Option<PathBuf>,
    /// A models folder to work on instead of a crabsim file, such as the repository's `models`. It
    /// must not hold source code.
    #[arg(long)]
    models: Option<PathBuf>,
    /// The agent the chat hosts over the Agent Client Protocol, as a command started in the
    /// project's folder, such as `npx -y @agentclientprotocol/claude-agent-acp@0.113.0`, which needs Node.js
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
    /// The `crabsim-mcp` the chat's agent starts on the project, when not the one built
    /// beside the window (`cargo build --release -p crabsim-mcp`).
    #[arg(long)]
    mcp: Option<PathBuf>,
    /// Records the chat's session, every line both ways, to this file, which crabsim-chat's fake
    /// agent replays in tests.
    #[arg(long)]
    chat_log: Option<PathBuf>,
    /// Where crabsim looks for a newer one, when not at its releases on GitHub, such as a `file://`
    /// address of an answer of one's own, to try an update. Given, one built from its source looks
    /// too.
    #[arg(long, hide = true)]
    updates: Option<String>,
}

/// The crabsim file the installer puts beside the program, which the start screen's demo is a copy
/// of (`ui/installer/`).
const EXAMPLE: &str = "example.crabsim";

/// The models folder that crabsim made in Documents before it had crabsim files.
const OLD_MODELS_FOLDER: &str = "crabsim-models";

/// The schedule the chat's own window's egui context runs in, as bevy_egui's `two_windows` example
/// runs a second window's (spec issue 174, PR 4).
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ChatWindowPass;

/// The chat's own window and the camera its egui context is on, while it is open.
#[derive(Resource, Default)]
struct ChatWindow(Option<(Entity, Entity)>);

/// The schedule the Performance window's egui context runs in (spec issue 156, PR 4).
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct PerformanceWindowPass;

/// The Performance window and the camera its egui context is on, while it is open.
#[derive(Resource, Default)]
struct PerformanceWindowOwn(Option<(Entity, Entity)>);

/// The model file open and the edit state, which a thread of its own watches while the window is
/// idle.
#[derive(Resource)]
struct WatchedFile(Arc<Mutex<Vec<PathBuf>>>);

/// The crabsim file the program was started on, until the window opens it.
#[derive(Resource)]
struct FirstFile(Option<PathBuf>);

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

/// When the egui contexts want their next frame, read from their output before bevy_egui takes it.
#[derive(Resource, Default)]
struct EguiRepaint(Repaint);

/// Wakes the window when egui wants a frame later, such as for a text cursor's blink.
#[derive(Resource)]
struct RepaintAlarm(Alarm);

/// The canvas's ground, the same in both themes, so a state keeps its colour (`theme::CANVAS`).
const BACKGROUND: Color = Color::srgb_u8(theme::CANVAS[0], theme::CANVAS[1], theme::CANVAS[2]);

const CONNECTION: Color = seen_through(look::CONNECTION);

const PLACEHOLDER: Color = seen_through(look::PLACEHOLDER);

const HANDLE_COLOUR: Color = Color::srgb(0.45, 0.75, 1.0);

/// Objects matching a search.
const SEARCHED: Color = Color::srgb(0.95, 0.85, 0.3);

/// What an agent changed, lit for a moment.
const LIT: Color = Color::srgb(0.45, 0.95, 0.75);

/// The highlighted route in the Paths tab.
const ROUTE: Color = Color::srgb(1.0, 0.62, 0.2);

/// How long a dash of a route's step is that depends on the run, in metres.
const ROUTE_DASH: f32 = 0.3;

/// A weighted object's preferred successors in the Paths tab's Strategies view.
const PREFERRED: Color = Color::srgb(0.55, 0.9, 0.55);

const SELECTION: Color = Color::srgb(1.0, 1.0, 1.0);

const MISFIT: Color = seen_through(look::MISFIT);

const BELT_DIRECTION: Color = seen_through(look::BELT_DIRECTION);

const STRAIGHT_WAY: Color = seen_through(look::STRAIGHT_WAY);

const TABLE_GRID: Color = seen_through(look::TABLE_GRID);

/// Gives each window crabsim's icon, in its title bar and the taskbar, once winit has made it:
/// Bevy has no setting for it. Runs on the main thread, where winit's windows are.
fn give_windows_the_icon(_main_thread: bevy::ecs::system::NonSendMarker, windows: Query<Entity, With<Window>>, mut given: Local<std::collections::HashSet<Entity>>, #[cfg(windows)] primary: Query<(), With<PrimaryWindow>>) {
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
            #[cfg(windows)]
            if primary.contains(entity) {
                file_dialog::asked_from(window);
            }
            given.insert(entity);
        });
    }
}

fn main() {
    #[cfg(windows)]
    on_windows::write_to_the_terminal();
    let opts = Opts::parse();
    let agent = match opts.agent.as_deref().map(AgentCommand::parse) {
        Some(Ok(command)) => Some(command),
        Some(Err(why)) => {
            eprintln!("The agent's command can't be read: {why}");
            std::process::exit(2);
        }
        None => None,
    };
    let file = opts.file.map(|file| std::path::absolute(&file).unwrap_or(file));
    // Before anything is shown: the window that has the file is the one to work in.
    if file.as_deref().is_some_and(|file| crabsim_window::project_file::bring_forward(file, &crabsim_catalogue::default_home())) {
        return;
    }
    let mut workspace = opts.models.as_deref().map_or_else(Workspace::empty, Workspace::open);
    if let Some(agent) = agent {
        workspace.set_agent(agent, None);
    }
    workspace.set_chat_log(opts.chat_log);
    // The agents the user installs and the one they chose are theirs, not a models folder's
    // (spec issue 174, PR 3). Without a folder for them, the chat starts Claude through npx.
    let home = opts.agents.or_else(|| dirs::data_local_dir().map(|data| data.join("crabsim")));
    if let Some(home) = &home {
        workspace.set_agents(crabsim_chat::install::Home::new(home), Arc::new(crabsim_window::fetch::Https::default()));
    }
    // Whether the chat was out in a window of its own, and where that window was, kept beside the
    // agents (spec issue 174, PR 4).
    let remembered_file = home.map(|home| home.join(crabsim_window::chat::REMEMBERED_FILE));
    if let Some(registry) = opts.registry {
        workspace.chat_agent_mut().set_registry_url(registry);
    }
    if let Some(mcp) = opts.mcp {
        workspace.set_mcp(mcp);
    }
    let (mut window, session) = window::Ui::open(workspace, remembered_file.clone());
    let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf()));
    // The installer leaves its uninstaller beside the program. One built from its source is
    // renewed by building it again.
    let installed = cfg!(windows) && beside.as_ref().is_some_and(|folder| folder.join("unins000.exe").is_file());
    let fetch = || Arc::new(crabsim_window::fetch::Https::default());
    let releases = match opts.updates {
        Some(latest) => Some(Source::trial(fetch(), latest)),
        None => installed.then(|| Source::github(fetch())),
    };
    if let Some(releases) = releases {
        window.updates.look_at(releases, remembered_file);
    }
    let install = window.updates.at_the_end();
    let documents = dirs::document_dir();
    window.files.old_folder = documents.as_ref().map(|documents| documents.join(OLD_MODELS_FOLDER)).filter(|folder| folder.is_dir());
    window.files.documents = documents;
    window.files.another = Some(Arc::new(open_another));
    window.files.example = beside.map(|folder| folder.join(EXAMPLE)).filter(|example| example.is_file());
    #[cfg(windows)]
    {
        window.files.picker = Some(Arc::new(file_dialog::ask));
    }

    let mut app = App::new();
    app.insert_resource(ClearColor(BACKGROUND))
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
        .insert_resource(Ui(window))
        .insert_resource(Session(session))
        .init_resource::<drawing_scene::DrawingScene>()
        .init_resource::<hall_scene::HallScene>()
        .insert_resource(WatchedFile(Arc::new(Mutex::new(Vec::new()))))
        .insert_resource(FirstFile(file))
        .init_resource::<Dragged>()
        .init_resource::<ChatWindow>()
        .init_resource::<PerformanceWindowOwn>()
        .init_resource::<EguiRepaint>()
        .add_systems(Startup, (setup, watch_the_open_file, set_the_repaint_alarm, set_the_waker))
        .add_systems(First, cap_frames.before(bevy::time::TimeSystems))
        .add_systems(PostUpdate, (read_egui_repaints.after(EguiPostUpdateSet::EndPass).before(EguiPostUpdateSet::ProcessOutput), honour_egui_repaints.after(EguiPostUpdateSet::ProcessOutput)))
        .add_systems(
            Update,
            (
                begin_the_frame,
                rebuild_scene,
                drawing_scene::draw_drawings,
                apply_shades,
                place_the_dragged,
                place_camera,
                hall_scene::draw_hall,
                draw_connections,
                place_mus,
            )
                .chain(),
        )
        .add_systems(Update, (chat_window, drop_a_drawing))
        // After what reads that a window is closing, in the same frame.
        .add_systems(Last, close_windows.before(ExitSystems))
        .add_systems(Update, (give_windows_the_icon, name_the_window))
        .add_systems(Update, performance_window)
        .add_systems(EguiPrimaryContextPass, panels)
        .add_systems(ChatWindowPass, chat_window_pass)
        .add_systems(PerformanceWindowPass, performance_window_pass)
        .add_systems(Last, (pace_frames, remember_the_chat.after(ExitSystems), remember_the_performance_window.after(ExitSystems)));
    draw_until_ready(&mut app);
    #[cfg(windows)]
    on_windows::say_why_it_ended(move || {
        app.run();
    });
    #[cfg(not(windows))]
    app.run();
    // The window is gone, and its chat with it: an agent that doesn't end by itself is ended
    // before crabsim's threads end.
    crabsim_chat::wait_for_ended_agents();
    // Last, so that the installer finds crabsim gone.
    if let Some(install) = install.lock().ok().and_then(|mut install| install.take())
        && let Err(error) = start_installer(&install)
    {
        let why = format!("The installer of the newer crabsim couldn't be started: {error}. It is {}", install.installer.display());
        #[cfg(windows)]
        on_windows::say(&why);
        #[cfg(not(windows))]
        eprintln!("{why}");
    }
}

/// Starts the installer of a newer crabsim, which opens the file again once it is done.
fn start_installer(install: &Install) -> std::io::Result<()> {
    let mut command = std::process::Command::new(&install.installer);
    if let Some(file) = &install.reopen {
        command.arg(format!("/OPEN={}", crabsim_window::project_file::plain(file)));
    }
    command.stdin(std::process::Stdio::null()).spawn().map(|_| ())
}

/// Opens a crabsim file in another window, a program of its own started as this one was.
fn open_another(file: &std::path::Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("another crabsim couldn't be started: {error}");
    let mut words = std::env::args_os().skip(1).peekable();
    let mut command = std::process::Command::new(std::env::current_exe().map_err(failed)?);
    // The options but for what this one was opened on. A session's record is one window's.
    while let Some(word) = words.next() {
        let text = word.to_string_lossy();
        let (name, value) = text.split_once('=').map_or((text.as_ref(), None), |(name, value)| (name, Some(value)));
        let taken = if value.is_none() && name.starts_with("--") { words.next() } else { None };
        if name.starts_with("--") && !matches!(name, "--models" | "--chat-log") {
            command.arg(&word).args(taken);
        }
    }
    command.arg(file).stdin(std::process::Stdio::null()).spawn().map(|_| ()).map_err(failed)
}

/// Shows the project's file in the title bar and the taskbar.
fn name_the_window(ui: Res<Ui>, mut primary: Query<&mut Window, With<PrimaryWindow>>) {
    let title = window::title(&ui);
    for mut window in &mut primary {
        if window.title != title {
            window.title.clone_from(&title);
        }
    }
}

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
    let ui = &mut **ui;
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
            let position = match crabsim_window::chat::placement(ui.chat.place(), &listed, main) {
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
        // As when it was asked for by another crabsim, on a file it has open.
        window.set_minimized(false);
        window.focused = true;
    }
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
            let position = match crabsim_window::chat::placement_or(ui.performance_place.as_ref(), &listed, main_screen, Placement::Automatic) {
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

/// Writes where the Performance window was, as the Status window's is written: once it closed, or
/// as crabsim ends with it open.
fn remember_the_performance_window(ui: Res<Ui>, mut saved: Local<Option<Option<WindowPlace>>>, mut exits: MessageReader<AppExit>, mut closing: MessageReader<WindowCloseRequested>, primary: Query<(), With<PrimaryWindow>>) {
    let Some(file) = &ui.remembered_file else { return };
    let ending = exits.read().count() > 0 || closing.read().any(|request| primary.contains(request.window));
    let now = ui.performance_place.clone();
    let saved = saved.get_or_insert_with(|| now.clone());
    if *saved != now && (ending || !ui.performance_open) {
        if let Some(place) = &now
            && let Err(why) = crabsim_window::chat::write_place(file, PERFORMANCE_REMEMBERED, place)
        {
            warn!("{why}");
        }
        *saved = now;
    }
}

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
fn band_mesh(shape: &crabsim_window::view::Shape) -> Mesh {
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

/// Points the Bevy camera so that the view camera's centre sits in the middle of the canvas. The
/// camera covers the whole window, and the panels cover the rest.
fn place_camera(
    ui: Res<Ui>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<WorldCamera>>,
) {
    let Some(canvas) = ui.canvas else { return };
    if canvas.width() < 1.0 || canvas.height() < 1.0 {
        return;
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
        if role != crabsim_window::view::PlaceRole::Work {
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

fn set_the_repaint_alarm(mut commands: Commands, proxy: Res<EventLoopProxyWrapper>) {
    let proxy = (**proxy).clone();
    commands.insert_resource(RepaintAlarm(Alarm::new(move || proxy.send_event(WinitUserEvent::WakeUp).is_ok())));
}

/// Reads when each egui context, the main window's and the chat's and Status window's, wants its
/// next frame.
fn read_egui_repaints(outputs: Query<&EguiFullOutput>, mut repaint: ResMut<EguiRepaint>) {
    let delays = outputs.iter().filter_map(|output| output.0.as_ref()).flat_map(|output| output.viewport_output.values().map(|viewport| viewport.repaint_delay));
    repaint.0 = crabsim_window::pace::soonest(delays);
}

/// bevy_egui asks for a redraw at once whenever egui wants a frame, however much later, and Bevy
/// draws one at once: a blinking cursor in a field, the chat's above all, had the window drawing
/// thousands of frames a second (`crabsim_window::pace`). So unless egui wants a frame now, its redraw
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

/// Draws on while something can't be drawn yet. The graphics card's programs are made on threads
/// after a frame first asks for them, and what they draw is left out until they are there. An idle
/// window draws no other frame, so on a slow computer it stayed black, or showed a model's labels
/// without its objects, until the mouse came by.
fn draw_until_ready(app: &mut App) {
    let Some(proxy) = app.world().get_resource::<EventLoopProxyWrapper>().map(|proxy| (**proxy).clone()) else { return };
    let Some(drawing) = app.get_sub_app_mut(RenderApp) else { return };
    let still_waits = move |programs: Res<PipelineCache>| {
        if programs.waiting_pipelines().next().is_some() {
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        }
    };
    drawing.add_systems(Render, still_waits.in_set(RenderSystems::Cleanup));
}

fn shade_colour(shade: Shade) -> Color {
    let [r, g, b] = rgb(shade);
    Color::srgb(r, g, b)
}

/// Gives the window what wakes it while it is idle.
fn set_the_waker(mut ui: ResMut<Ui>, proxy: Res<EventLoopProxyWrapper>, mut first: ResMut<FirstFile>) {
    let proxy = (**proxy).clone();
    ui.set_waker(Arc::new(move || {
        let _ = proxy.send_event(WinitUserEvent::WakeUp);
    }));
    if let Some(file) = first.0.take() {
        window::open_file(&mut ui, file);
    }
}

/// The first part of the window's frame, with what the mouse did since the last.
#[allow(clippy::too_many_arguments)]
fn begin_the_frame(
    mut ui: ResMut<Ui>,
    session: Res<Session>,
    watched: Res<WatchedFile>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    buttons: Res<ButtonInput<MouseButton>>,
    primary: Query<&Window, With<PrimaryWindow>>,
    egui_wants: Res<EguiWantsInput>,
    mut dragged: ResMut<Dragged>,
) {
    let button = |button| window::MouseButton { held: buttons.pressed(button), pressed: buttons.just_pressed(button), released: buttons.just_released(button) };
    let control = [KeyCode::ControlLeft, KeyCode::ControlRight];
    let mouse = Mouse {
        at: primary.single().ok().and_then(Window::cursor_position).map(|at| egui::vec2(at.x, at.y)),
        moved: egui::vec2(motion.delta.x, motion.delta.y),
        notches: match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        },
        left: button(MouseButton::Left),
        right: button(MouseButton::Right),
        middle: button(MouseButton::Middle),
        ctrl: keys.any_pressed(control) || keys.any_just_pressed(control) || keys.any_just_released(control),
    };
    dragged.0 = window::before_panels(&mut ui, &session, &mouse, egui_wants.wants_any_pointer_input());
    let files = window::watched_files(&ui);
    let mut watching = watched.0.lock().expect("the watched paths' lock is never poisoned");
    if *watching != files {
        *watching = files;
    }
}

/// Draws the objects dragged where they are now, keeping their rotation.
fn place_the_dragged(dragged: Res<Dragged>, scene: Res<Scene>, mut transforms: Query<&mut Transform>) {
    for &(id, at) in &dragged.0 {
        if let Some(&entity) = scene.entities.get(id as usize)
            && let Ok(mut transform) = transforms.get_mut(entity)
        {
            transform.translation.x = at.x as f32;
            transform.translation.y = at.y as f32;
        }
    }
}

/// The second part of the window's frame, in its egui pass.
fn panels(mut contexts: EguiContexts, mut ui: ResMut<Ui>, session: Res<Session>) -> Result {
    window::panels(contexts.ctx_mut()?, &mut ui, &session);
    Ok(())
}

/// Draws the chat in its own window's egui context, when it is out.
fn chat_window_pass(mut contexts: Query<&mut EguiContext>, own: Res<ChatWindow>, mut ui: ResMut<Ui>) {
    if let Some((_, camera)) = own.0
        && let Ok(mut context) = contexts.get_mut(camera)
    {
        window::chat_window_pass(context.get_mut(), &mut ui);
    }
}

/// Draws the Performance window in its own egui context, while it is open.
fn performance_window_pass(mut contexts: Query<&mut EguiContext>, own: Res<PerformanceWindowOwn>, ui: Res<Ui>) {
    if let Some((_, camera)) = own.0
        && let Ok(mut context) = contexts.get_mut(camera)
    {
        window::performance_window_pass(context.get_mut(), &ui);
    }
}

/// A file dropped on the window.
fn drop_a_drawing(mut dropped: MessageReader<bevy::window::FileDragAndDrop>, mut ui: ResMut<Ui>) {
    for drop in dropped.read() {
        if let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = drop {
            window::file_dropped(&mut ui, path_buf);
        }
    }
}

/// Closes a window the user closes: the chat's own at once, and the main one, with which crabsim
/// ends, once the window says it may.
fn close_windows(mut commands: Commands, mut ui: ResMut<Ui>, mut requests: MessageReader<WindowCloseRequested>, primary: Query<Entity, With<PrimaryWindow>>, session: Res<Session>) {
    let mut asked = false;
    for request in requests.read() {
        if primary.contains(request.window) {
            asked = true;
        } else if let Ok(mut window) = commands.get_entity(request.window) {
            window.try_despawn();
        }
    }
    if window::may_close(&mut ui, &session, asked) {
        for window in &primary {
            commands.entity(window).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_window::pace::SPINNER_FRAME;
    use crabsim_window::window::spinner;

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
}
