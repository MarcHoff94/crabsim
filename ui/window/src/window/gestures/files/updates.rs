//! What a person does about a newer crabsim (spec issue 478, F12), with GitHub's answer given by
//! the test.

use super::*;
use crate::updates::{Install, Source};
use crabsim_chat::install::Fetch;

struct Releases {
    answer: Value,
    installer: Vec<u8>,
}

impl Fetch for Releases {
    fn fetch(&self, url: &str, into: &mut dyn std::io::Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        let answer = self.answer.to_string();
        let served = if url == "trial" { answer.as_bytes() } else { &self.installer };
        into.write_all(served).map_err(|error| error.to_string())?;
        progress(served.len() as u64, None);
        Ok(())
    }
}

/// Has the window look at a release 9.1.0.
fn a_newer_one(stage: &mut Stage) -> Arc<Mutex<Option<Install>>> {
    use sha2::{Digest, Sha256};
    let installer = b"an installer".to_vec();
    let digest: String = Sha256::digest(&installer).iter().map(|byte| format!("{byte:02x}")).collect();
    let asset = json!({ "name": "crabsim-9.1.0-setup.exe", "browser_download_url": "the installer", "size": 61_000_000, "digest": format!("sha256:{digest}") });
    let answer = json!({ "tag_name": "v9.1.0", "html_url": "https://example.org/v9.1.0", "assets": [asset] });
    stage.ui.updates.look_at(Source::trial(Arc::new(Releases { answer, installer }), "trial".to_string()), stage.ui.remembered_file.clone());
    stage.until("the note", |stage| stage.says("crabsim 9.1.0 is there"));
    stage.ui.updates.at_the_end()
}

/// The program goes on with a closing the window asked for. Whether it closed.
fn closes(stage: &mut Stage) -> bool {
    (0..5).any(|_| {
        stage.settle();
        may_close(&mut stage.ui, &stage.session, false)
    })
}

#[test]
fn the_start_screen_offers_a_newer_crabsim_and_installs_it_as_it_closes() {
    let (mut stage, _) = Stage::start("newer-start");
    let end = a_newer_one(&mut stage);
    stage.click("Download (61.0 MB)");
    stage.until("the download", |stage| stage.says("crabsim 9.1.0 is downloaded"));
    assert!(!stage.ui.closing && end.lock().unwrap().is_none(), "nothing starts by itself");
    stage.click("Close and install");
    assert!(may_close(&mut stage.ui, &stage.session, false));
    let install = end.lock().unwrap().take().expect("the installer starts");
    assert_eq!((std::fs::read(install.installer).unwrap(), install.reopen), (b"an installer".to_vec(), None));
}

#[test]
fn installing_asks_about_what_isnt_saved_and_cancel_forgets_it() {
    let (mut stage, _) = Stage::on_a_file("newer-unsaved", &[("line.json", LINE)]);
    let end = a_newer_one(&mut stage);
    stage.save_by_hand();
    stage.move_down("Press");
    stage.click("Download (61.0 MB)");
    stage.until("the download", |stage| stage.says("crabsim 9.1.0 is downloaded"));
    stage.click("Close and install");
    assert!(!closes(&mut stage));
    assert!(stage.says("Save Line before closing?"));
    stage.click("Cancel");
    assert!(!may_close(&mut stage.ui, &stage.session, false), "the window stays open");
    // Closed later for itself, it installs nothing.
    assert!(!stage.close_window());
    stage.rest();
    stage.key(Pressed::Enter, "");
    stage.settle();
    assert!(closes(&mut stage));
    assert!(end.lock().unwrap().is_none());
    // Asked again, it opens the file after.
    stage.click("Close and install");
    stage.settle();
    assert!(closes(&mut stage));
    let install = end.lock().unwrap().take().expect("the installer starts");
    assert_eq!(install.reopen.as_deref(), stage.ui.workspace.crabsim_file());
}

#[test]
fn a_note_put_away_is_in_settings_where_looking_is_switched_off() {
    let (mut stage, _) = Stage::on_a_file("newer-settings", &[("line.json", LINE)]);
    a_newer_one(&mut stage);
    stage.click("Not now");
    stage.settle();
    assert!(!stage.says("crabsim 9.1.0 is there"));
    show_place(&mut stage.ui, Place::Settings);
    stage.rest();
    assert!(stage.says("crabsim 9.1.0 is there"));
    stage.click("Look for a newer crabsim");
    stage.settle();
    assert!(!stage.ui.updates.by_itself());
}
