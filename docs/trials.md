# Setting up a crabsim trial fast

A trial is a real piece of modelling work done in crabsim's chat, with the session recorded, so we can measure what crabsim costs an agent and find where it breaks (issue 58). These steps are for Windows PowerShell.

## Once

1. **Build the window and the MCP server**, and again after every pull. Nothing else rebuilds them, and a stale `crabsim-mcp` makes the trial measure an old version.

   ```powershell
   cd C:\Users\marcu\projects\crabsim
   git pull
   cargo build --release -p crabsim-mcp
   cargo build --release --bin crabsim
   cargo build -p crabsim-ui --profile ui
   ```

   The window is `target\ui\crabsim-ui.exe`. It finds `crabsim-mcp` in `target\release` by itself.

2. **Allow your own scripts to run**, or Windows refuses to load your profile:

   ```powershell
   Set-ExecutionPolicy -Scope CurrentUser RemoteSigned
   ```

3. **Add two functions to your PowerShell profile.** Run `if (!(Test-Path $PROFILE)) { New-Item -ItemType File -Path $PROFILE -Force }` and then `notepad $PROFILE`, paste this, save, and run `. $PROFILE`. Change `$crabsim` if your checkout is elsewhere.

   ```powershell
   $crabsim = "$HOME\projects\crabsim"
   $trials = "$HOME\projects\crabsim-trials"

   function New-CrabsimTrial([string]$Name, [string]$Agent) {
       $trial = "$trials\$(Get-Date -Format 'yyyy-MM-dd-HHmm')-$Name"
       New-Item -ItemType Directory -Force "$trial" | Out-Null
       & "$crabsim\target\release\crabsim.exe" new "$trial\trial.crabsim"
       New-Item -ItemType File -Force "$trial\notes.md" | Out-Null
       $arguments = @("$trial\trial.crabsim", "--chat-log", "$trial\chat-$(Get-Date -Format 'HHmmss').acp")
       if ($Agent) { $arguments += @("--agent", $Agent) }
       & "$crabsim\target\ui\crabsim-ui.exe" @arguments
   }

   function Resume-CrabsimTrial([string]$Name, [string]$Agent) {
       $trial = Get-ChildItem $trials -Directory | Where-Object Name -like "*$Name*" | Sort-Object Name | Select-Object -Last 1
       if (!$trial) { Write-Error "no trial matching $Name"; return }
       $arguments = @("$($trial.FullName)\trial.crabsim", "--chat-log", "$($trial.FullName)\chat-$(Get-Date -Format 'HHmmss').acp")
       if ($Agent) { $arguments += @("--agent", $Agent) }
       & "$crabsim\target\ui\crabsim-ui.exe" @arguments
   }
   ```

## Each trial

```powershell
New-CrabsimTrial conveyor-line
```

This makes a folder `crabsim-trials\<date>-conveyor-line` with an empty crabsim file, `trial.crabsim`, and a `notes.md`, and opens the window on it. Press `t9` to open the chat and work as you would.

- The recording, `chat-<time>.acp`, is made by the window when the chat opens. You don't create it. If you never open the chat, there is none.
- The agent is the one you chose in the chat. To use another, add `-Agent "npx -y @agentclientprotocol/claude-agent-acp@0.113.0"`.
- To start from a model you already have, put its `.json` file in a folder and make the trial's file of that instead: `crabsim new trial.crabsim --from <folder>`.

## Continuing a trial

```powershell
Resume-CrabsimTrial conveyor-line
```

It opens the newest trial whose name contains the text, with a new recording file beside the old ones. The model, its requests and its runs are all there. The conversation is not: resuming one isn't built yet (#174, PR 5), so the agent starts fresh. Say what you were doing, and it reads where the model stands with `get_status`.

## While you work

Write into `notes.md` as you go, in a few lines each:

- **What you set out to do** and where the data came from (a paper, a book, your own plant).
- **Where crabsim couldn't say or do something:** a figure, a kind of randomness, setups, workers, shifts. These gaps are data too.
- **Anything that felt slow or wrong,** with what was open at the time: the chat, the Status window, a run. Note the CPU use if you see crabsim-ui busy while the model is halted (#205).

## Afterwards

Send the `chat-*.acp` files and `notes.md`, or measure them yourself:

```powershell
cd C:\Users\marcu\projects\crabsim
cargo run -p crabsim-chat --bin crabsim-measure -- (Get-ChildItem "$HOME\projects\crabsim-trials\<trial>\chat-*.acp").FullName
```

(PowerShell doesn't expand `*` for programs, so the files are listed first.)

It prints, per operation, how many calls and bytes crabsim sent the agent, and replays the statuses folded and with a cache. Running it on trials of different kinds is how we find out whether the cache that was dropped in #58 helps elsewhere.

A recording holds everything said in the chat, and a crabsim file holds the models, so leave out anything you wouldn't want in a shared file.

## Kinds of trial worth covering

- building a model from scratch;
- changing a large existing model;
- experiments: comparing runs, finding the bottleneck;
- validating against reference figures, with several observations;
- conveyors and cross conveyors;
- rules or user code;
- a model from a paper or book with published input data: Gershwin's unreliable transfer lines, a job shop with work plans, a baggage or sorting system.
