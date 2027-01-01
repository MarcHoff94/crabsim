# crabsim's installer for Windows

`crabsim-0.1.0-setup.exe` installs crabsim for the user alone, without admin rights, in `%LOCALAPPDATA%\Programs\crabsim` (ADR 0049, spec issue 478, F12): the window (`crabsim-ui`), the command line (`crabsim`), the MCP server (`crabsim-mcp`), an example file and the licences of what crabsim is built on. A double-click on a `.crabsim` file opens it from then on. Node.js and Rust aren't in it: crabsim fetches them when they are first needed, after asking.

| File | Is |
|---|---|
| `crabsim.iss` | The installer, for [Inno Setup 6](https://jrsoftware.org/isinfo.php) |
| `build.ps1` | Builds the programs, makes what goes in beside them, and the installer |
| `example-expects.json` | What the example, `models/demo.json`, must do, so that it comes with checked results |
| `about.toml`, `about.hbs` | What [cargo-about](https://github.com/EmbarkStudios/cargo-about) puts into `licences.html`. A crate under a licence nobody looked at stops the build |
| `try.ps1`, `try-as-user.ps1` | Trying the installer as a new Windows user without admin rights, on GitHub's machine only: installing, a double-click, an update from the window and over an open one, and removing it. Its pictures lie with the run as `tried` |

## Building it

On Windows, with Inno Setup 6 and `cargo install --locked cargo-about@0.9.3 --features cli`, in PowerShell 7:

```powershell
./ui/installer/build.ps1                     # as it is shipped, into target/installer
./ui/installer/build.ps1 -BuildProfile ui    # sooner, to try the installer itself
```

GitHub builds and tries it on every pull request that touches it (`.github/workflows/installer.yml`), and on demand under Actions. The installer lies there for whoever is signed in to GitHub: for 7 days from a pull request, for 90 from a run started by hand.

Until the first release, the download in the root `README.md` leads to the runs on `master`. None starts there by itself, so start one after a change people should get, and before the last one is 90 days old: `gh workflow run installer.yml --ref master`.

## Making a release

Not before the licence is decided and Anthropic answered about subscription logins (issue 201).

1. Raise `version` under `[workspace.package]` in the root `Cargo.toml`, build once so that `Cargo.lock` follows (and those of `code-examples/` and `code-host/tests/modules/`, when their tests run), and merge that.
2. Push a tag of that version: `git tag v0.2.0 && git push origin v0.2.0`.
3. `.github/workflows/release.yml` builds and tries the installer and puts it into a draft on the [releases page](https://github.com/MarcHoff94/crabsim/releases), with a list of what was merged. Only the owner sees it.
4. Edit what it says, and publish it. From then on every installed crabsim hears of it within a day.
5. After the first release, point `[installer]` in the root `README.md` to `https://github.com/MarcHoff94/crabsim/releases/latest` and take out the three steps about GitHub's runs, all but the warning.

The installer isn't signed yet, so Windows warns before it runs one that was downloaded with a browser ("Windows protected your PC", then More info and Run anyway).

## Updates

An installed crabsim asks GitHub at most once a day for the newest release (`ui/window/src/updates.rs`). It sends nothing but the question. A newer one shows as a note, and Settings switches the question off. Download fetches the installer into crabsim's home and checks it against the SHA-256 GitHub gives. "Close and install" closes the window as its × does, starts the installer, where only Install and Finish are left to press, and opens the file again. Only an installed crabsim asks: it finds its uninstaller beside itself. Drafts, pre-releases and tags that aren't three numbers are passed over.

To try it with a release of one's own, give the program an answer in the form of [GitHub's](https://docs.github.com/en/rest/releases/releases#get-the-latest-release):

```powershell
crabsim-ui --updates file:///C:/trial/latest.json
```

## What it leaves

Removing crabsim takes away its programs and the registration of `.crabsim`. The user's crabsim files stay, and so does crabsim's home, `%LOCALAPPDATA%\crabsim`, with settings, libraries, safety copies and installed agents. The last page of removing it says so.
