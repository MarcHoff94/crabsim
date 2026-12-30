#!/usr/bin/env bash
# Prepares and leads a round of user tests on a cloud machine (ADR 0042). In order:
#
#   round.sh prepare          installs what's needed, builds the window, copies what the round uses to /opt/user-test
#   /opt/user-test/round.sh lock             deletes the checkout, hides the project's shared folder, checks that no source is left
#   /opt/user-test/round.sh start <task>     opens the window fresh on a crabsim file of a task's models, and prints the simulated user's prompt
#   /opt/user-test/round.sh stop             closes the window and keeps the record in /opt/user-test/records/<task>
#   /opt/user-test/round.sh unlock           brings the shared folder and the checkout back
#
# Between lock and unlock the machine holds no crabsim source. It deletes the checkout, .git included,
# so lock refuses unless everything is committed and pushed.
set -euo pipefail

kit=/opt/user-test
desk=/tmp/user-test
screen=:99
shared=/mnt/attach/project-files

say() { echo "round.sh: $*"; }
fail() { say "$*" >&2; exit 1; }

# Files that hold crabsim's source or its design. A task's models may hold user code, which its user may see.
leftovers() {
    grep -rlIE 'use crabsim(_[a-z]+)?::|crabsim-(catalogue|guest|code)|docs/adr/00' \
        --exclude-dir=proc --exclude-dir=sys \
        /home /root /tmp /opt /mnt /srv /var/tmp /usr/local 2>/dev/null \
        | grep -v -e "^$kit/round.sh$" -e "^$kit/tasks/.*/models/" || true
}

prepare() {
    local here; here=$(cd "$(dirname "$0")/.." && pwd)
    [ -f "$here/ui/Cargo.toml" ] || fail "run prepare from crabsim's checkout: user-tests/round.sh prepare"
    say "installing what the window and its tools need"
    apt-get update -qq
    apt-get install -y -qq libasound2-dev libudev-dev mesa-vulkan-drivers libxkbcommon-x11-0 \
        xvfb xdotool imagemagick xterm >/dev/null
    python3 -c 'import PIL' 2>/dev/null || pip install -q pillow
    say "building the window (about 11 minutes on a fresh machine)"
    (cd "$here" && CARGO_INCREMENTAL=0 cargo build -q -p crabsim-ui -p crabsim-cli --profile ui)
    local module name
    # Modules shared in code/, which crabsim reads in as libraries, and a model's own in code/models/<model>/.
    for module in "$here"/user-tests/tasks/*/models/code/{*,models/*/*}/Cargo.toml; do
        [ -f "$module" ] || continue
        module=$(dirname "$module"); name=$(basename "$module")
        say "building the code module $name"
        (cd "$module" && cargo build -q --release --target wasm32-unknown-unknown)
        cp "$module/target/wasm32-unknown-unknown/release/$name.wasm" "$module/../$name.wasm"
    done
    rm -rf "$kit"
    mkdir -p "$kit/tasks" "$kit/records"
    cp "$here/target/ui/crabsim-ui" "$here/target/ui/crabsim" "$here/user-tests/window.py" "$here/user-tests/round.sh" "$kit/"
    [ -d "$here/user-tests/characters" ] && cp -r "$here/user-tests/characters" "$kit/"
    # The right answers stay behind in the checkout, which lock deletes.
    for task in "$here"/user-tests/tasks/*/; do
        [ -d "$task" ] || continue
        cp -r "$task" "$kit/tasks/"
        rm -f "$kit/tasks/$(basename "$task")/answer.md"
        # A built module older than its source would make crabsim ask to build it again.
        rm -rf "$kit/tasks/$(basename "$task")"/models/code/{*,models/*/*}/target
        find "$kit/tasks/$(basename "$task")" -name '*.wasm' -exec touch {} +
    done
    echo "$here" > "$kit/checkout"
    git -C "$here" remote get-url origin > "$kit/origin"
    git -C "$here" rev-parse HEAD > "$kit/commit"
    say "ready, built from $(git -C "$here" log -1 --format='%h %s')"
}

lock() {
    [ -x "$kit/crabsim-ui" ] || fail "prepare first"
    local here; here=$(cat "$kit/checkout")
    cd /
    if [ -d "$here/.git" ]; then
        [ -z "$(git -C "$here" status --porcelain)" ] || fail "$here has changes that aren't committed"
        local ignored; ignored=$(git -C "$here" status --porcelain --ignored | grep -v -e 'target/$' -e '__pycache__/$' -e 'user-tests/tasks/.*wasm$' || true)
        [ -z "$ignored" ] || fail "$here has files git ignores, move away what you need first: $ignored"
        git -C "$here" fetch -q origin
        [ -n "$(git -C "$here" branch -r --contains HEAD)" ] || fail "$here has commits that aren't pushed"
        [ -z "$(git -C "$here" stash list)" ] || fail "$here has stashed changes"
        say "deleting $here, except the simulated user's definition"
        # The definition stays: Claude Code watches the folder, and an agent whose file goes, goes too.
        find "$here" -mindepth 1 -maxdepth 1 ! -name .claude -exec rm -rf {} +
        find "$here/.claude" -mindepth 1 -maxdepth 1 ! -name agents -exec rm -rf {} +
        find "$here/.claude/agents" -mindepth 1 ! -name simulated-user.md -exec rm -rf {} +
    fi
    if [ -d "$shared" ] && ! mount | grep -q "tmpfs on $shared "; then
        say "hiding the project's shared folder"
        mount -t tmpfs -o ro tmpfs "$shared"
    fi
    local left; left=$(leftovers)
    if [ -n "$left" ]; then
        echo "$left"
        fail "these files still hold source: delete them if they are yours, then lock again"
    fi
    touch "$kit/locked"
    say "locked: no crabsim source is left on this machine"
}

# Makes the crabsim file a task's window opens on, and prints its path: of the task's models, called as
# its model is, or an empty one for a task that starts from nothing.
make_file() {
    local models="$kit/tasks/$1/models" name="New line" model
    if [ -d "$models" ]; then
        for model in "$models"/*.json; do name=$(basename "$model" .json); done
        HOME="$desk.home" "$kit/crabsim" new "$desk.files/$name.crabsim" --from "$models" >&2
    else
        HOME="$desk.home" "$kit/crabsim" new "$desk.files/$name.crabsim" >&2
    fi
    echo "$desk.files/$name.crabsim"
}

start() {
    local task=${1:-}; [ -n "$task" ] || fail "start which task? $(ls "$kit/tasks")"
    [ -f "$kit/locked" ] || fail "lock first: the simulated user mustn't be able to reach the source"
    [ -d "$kit/tasks/$task" ] || fail "no task $task, only: $(ls "$kit/tasks")"
    [ ! -e "$kit/records/$task" ] || fail "$kit/records/$task is there already: move it away first"
    stop
    # A home and a crabsim file of its own, so the window opens as it does for someone new. What an earlier
    # task left goes, also when it was cut off before stop.
    rm -rf "$desk" "$desk.home" "$desk.files"
    mkdir -p "$desk/do" "$desk/seen" "$kit/records/$task"
    mkdir -p "$desk.home" "$desk.files"
    local file; file=$(make_file "$task")
    [ -d "$kit/tasks/$task/papers" ] && cp -r "$kit/tasks/$task/papers" "$desk/papers"
    Xvfb "$screen" -screen 0 1600x1000x24 >/dev/null 2>&1 &
    echo $! > "$kit/pids"
    sleep 2
    HOME="$desk.home" DISPLAY="$screen" nohup "$kit/crabsim-ui" "$file" \
        > "$kit/records/$task/window.log" 2>&1 &
    echo $! >> "$kit/pids"
    export DISPLAY="$screen"
    local window="" tries=0
    until window=$(xdotool search --name crabsim 2>/dev/null | head -1) && [ -n "$window" ]; do
        tries=$((tries + 1)); [ "$tries" -lt 60 ] || fail "the window didn't open: see $kit/records/$task/window.log"
        sleep 0.5
    done
    xdotool windowmove "$window" 0 0; xdotool windowsize "$window" 1600 1000
    sleep 3
    nohup python3 "$kit/window.py" "$desk" "$kit/records/$task" >> "$kit/records/$task/window.log" 2>&1 &
    echo $! >> "$kit/pids"
    say "the window is open. Give the simulated user this prompt, word for word:"
    echo "----"
    local character; character=$(sed -n 's/^character: *//p' "$kit/tasks/$task/task.md")
    cat "$kit/characters/$character.md"
    echo
    sed '1,/^---$/d' "$kit/tasks/$task/task.md"
}

stop() {
    [ -f "$kit/pids" ] || return 0
    # Only what start started, the last first.
    tac "$kit/pids" | while read -r pid; do kill "$pid" 2>/dev/null || true; done
    rm -f "$kit/pids"
    sleep 1
    rm -rf "$desk.home" "$desk.files"
}

unlock() {
    stop
    local here; here=$(cat "$kit/checkout")
    if mount | grep -q "tmpfs on $shared "; then umount "$shared"; fi
    if [ ! -d "$here/.git" ]; then
        find "$here" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
        git clone -q "$(cat "$kit/origin")" "$here"
    fi
    rm -f "$kit/locked"
    say "the shared folder and $here are back, on $(git -C "$here" log -1 --format='%h')"
}

case ${1:-} in
    prepare|lock|start|stop|unlock) "$@" ;;
    *) sed -n '2,12s/^# \{0,1\}//p' "$0"; exit 1 ;;
esac
