//! Windows' own file dialogs (spec issue 478, F8), asked on a thread beside the window, which they
//! belong to: it takes no clicks until they are answered.

use crabsim_window::project_file::{Pick, PickKind};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};

/// The main window, as Windows numbers it, 0 before there is one.
static MAIN: AtomicIsize = AtomicIsize::new(0);

/// Has the dialogs belong to `window` from now on.
pub fn asked_from(window: &winit::window::Window) {
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        MAIN.store(handle.hwnd.get(), Ordering::Relaxed);
    }
}

struct Main(NonZeroIsize);

impl HasWindowHandle for Main {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the main window is there for as long as crabsim runs, and closing it waits for
        // what a dialog was asked for (`window::may_close`).
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

impl HasDisplayHandle for Main {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

/// Asks the user for a place, none if they cancel.
pub fn ask(pick: &Pick) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(&pick.title);
    if let Some(folder) = &pick.folder {
        // A dialog takes no path with `\\?\`.
        dialog = dialog.set_directory(crabsim_window::project_file::plain(folder));
    }
    if let Some(main) = NonZeroIsize::new(MAIN.load(Ordering::Relaxed)) {
        dialog = dialog.set_parent(&Main(main));
    }
    if pick.kind != PickKind::Folder {
        dialog = dialog.add_filter("crabsim file", &["crabsim"]);
    }
    match pick.kind {
        PickKind::Open => dialog.pick_file(),
        PickKind::Save => dialog.set_file_name(format!("{}.crabsim", pick.name)).save_file(),
        PickKind::Folder => dialog.pick_folder(),
    }
}
