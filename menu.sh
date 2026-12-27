#!/usr/bin/env bash
# HookEcho menu: check, install, build and run. For Ubuntu, Debian and Mint.

cd "$(dirname "$(readlink -f "$0")")" || exit 1
PATH="$PATH:$HOME/.cargo/bin"

binary="${CARGO_TARGET_DIR:-target}/release/hookecho"
bin_dir="$HOME/.local/bin"
apps_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
entry="$apps_dir/hookecho.desktop"

yes_no() {
    local answer
    read -r -p "$1 [y/N] " answer || return 1
    [[ $answer == [yY]* ]]
}

check() {
    bash ./check-deps.sh
}

install_packages() {
    if ! command -v apt >/dev/null 2>&1; then
        echo "This system does not use apt. Install the packages with your own package manager."
        return 1
    fi
    local missing
    read -r -a missing <<<"$(bash ./check-deps.sh --missing)"
    if [ ${#missing[@]} -eq 0 ]; then
        echo "No packages are missing."
        return 0
    fi
    echo "Installing: ${missing[*]}"
    echo "You may be asked for your password."
    sudo apt update
    sudo apt install "${missing[@]}"
}

install_rust() {
    if command -v rustup >/dev/null 2>&1; then
        echo "Updating Rust..."
        rustup update stable && rustup default stable
        return
    fi
    if command -v rustc >/dev/null 2>&1; then
        echo "You have a Rust that did not come from rustup. If it is too old, remove it first:"
        echo "  sudo apt remove rustc cargo"
    fi
    echo "This downloads and runs the official installer from https://sh.rustup.rs"
    yes_no "Install Rust now?" || return 1
    local installer
    installer=$(mktemp) || return 1
    if curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o "$installer"; then
        sh "$installer" -y
    else
        echo "Download failed. Is curl installed and are you online?"
        rm -f "$installer"
        return 1
    fi
    local result=$?
    rm -f "$installer"
    return $result
}

build() {
    if ! command -v cargo >/dev/null 2>&1; then
        echo "Rust is not installed. Choose 3 first."
        return 1
    fi
    echo "Building. The first time can take several minutes."
    cargo build --release
}

run() {
    [ -x "$binary" ] || build || return 1
    echo "HookEcho is running. Close its window to come back to the menu."
    "$binary"
}

tests() {
    command -v cargo >/dev/null 2>&1 || { echo "Rust is not installed. Choose 3 first."; return 1; }
    cargo test --release
}

add_to_apps() {
    build || return 1
    mkdir -p "$bin_dir" "$apps_dir" || return 1
    install -m 755 "$binary" "$bin_dir/hookecho" || return 1
    cat >"$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=HookEcho
Comment=NEXRAD radar viewer
Exec="$bin_dir/hookecho"
Terminal=false
Categories=Science;Education;
DESKTOP
    echo "Installed. Look for HookEcho in your applications."
    echo "You may need to log out and in before it shows up."
}

# The installed copy if there is one, so that startup keeps working after "clean".
program() {
    if [ -x "$bin_dir/hookecho" ]; then
        echo "$bin_dir/hookecho"
    else
        echo "$binary"
    fi
}

test_alarm() {
    [ -x "$(program)" ] || build || return 1
    echo "This makes a loud tone and speaks. Do not play it on a stream, radio or video."
    echo "It also minimises your windows if that setting is on. Close the alarm window to come back."
    yes_no "Test the alarm now?" || return 0
    "$(program)" --test-alarm
}

startup() {
    [ -x "$(program)" ] || build || return 1
    if yes_no "Start watching for warnings every time you log in? (No turns it off)"; then
        "$(program)" --startup on || return 1
        # Start now too. A second copy notices the first and leaves.
        nohup "$(program)" --watch >/dev/null 2>&1 &
        echo "Watching now. Set your location in HookEcho (Find me) if you have not."
    else
        "$(program)" --startup off
    fi
}

uninstall() {
    echo "This removes:"
    echo "  $bin_dir/hookecho"
    echo "  $entry"
    yes_no "Remove them?" || return 0
    # Also stops the watcher that starts at login.
    [ -x "$bin_dir/hookecho" ] && "$bin_dir/hookecho" --startup off
    rm -f "$bin_dir/hookecho" "$entry"
    echo "Removed. Rust, the packages and your saved settings were left alone."
}

everything() {
    install_packages || return 1
    # Only touch Rust when the check says it is missing, old or broken.
    if ! bash ./check-deps.sh | grep -q 'OK *Rust'; then
        install_rust || return 1
    fi
    add_to_apps
}

clean() {
    command -v cargo >/dev/null 2>&1 || { echo "Rust is not installed."; return 1; }
    yes_no "Delete the build files? The next build will be slow." && cargo clean
}

# Colours only when writing to a terminal that supports them.
if [ -t 1 ] && [ "$(tput colors 2>/dev/null || echo 0)" -ge 8 ]; then
    bold=$(tput bold) dim=$(tput dim) green=$(tput setaf 2) yellow=$(tput setaf 3) red=$(tput setaf 1) cyan=$(tput setaf 6) off=$(tput sgr0)
else
    bold='' dim='' green='' yellow='' red='' cyan='' off=''
fi

good() { printf '%s%s%s' "$green" "$1" "$off"; }
warn() { printf '%s%s%s' "$yellow" "$1" "$off"; }

# This computer against the recommended specs.
specs() {
    local cores ram_gb
    cores=$(nproc 2>/dev/null || echo 1)
    ram_gb=$(awk '/MemTotal/ {printf "%d", $2 / 1048576 + 0.5}' /proc/meminfo 2>/dev/null || echo 0)
    echo
    echo "${bold}Your computer${off}"
    printf '  Processor cores: %s   ' "$cores"
    if [ "$cores" -ge 4 ]; then good "recommended"; elif [ "$cores" -ge 2 ]; then warn "works; 3D view will be slow"; else printf '%sbelow minimum%s' "$red" "$off"; fi
    echo
    printf '  Memory:          %s GB   ' "$ram_gb"
    if [ "$ram_gb" -ge 8 ]; then good "recommended"; elif [ "$ram_gb" -ge 4 ]; then warn "works; use 6 or 10 scan loops"; else printf '%sbelow minimum%s' "$red" "$off"; fi
    echo
    echo
    echo "${bold}Recommended${off}: 4 or more cores, 8 GB memory, 1920x1080 screen, broadband internet."
    echo "${bold}Minimum${off}:     2 cores, 4 GB memory, 1366x768 screen, any graphics that runs OpenGL 2."
    echo "Building needs about 3 GB of free disk space the first time."
    echo "${dim}The 3D view is drawn by the processor, so more cores make it smoother.${off}"
}

# One line each: is it installed, built, starting at login.
status() {
    local rust built login
    if command -v cargo >/dev/null 2>&1; then rust=$(good "installed"); else rust=$(warn "not installed"); fi
    if [ -x "$(program)" ]; then built=$(good "yes"); else built=$(warn "not yet"); fi
    if [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/hookecho.desktop" ]; then login=$(good "on"); else login="off"; fi
    echo "  Rust: $rust    Built: $built    Watching at login: $login"
}

pause() {
    [ -t 0 ] || return 0
    read -r -p "${dim}Press Enter to go back to the menu.${off}" _ || true
}

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
while true; do
    [ -t 1 ] && clear
    echo "${bold}${cyan}HookEcho ${version}${off}  ${dim}free weather radar${off}"
    status
    cat <<MENU

${bold}Get started${off}
  1) Full install ${dim}(packages, Rust, build, add to apps)${off}
  6) Run HookEcho
  a) Test the warning alarm
  s) Start watching for warnings at login ${dim}(on or off)${off}

${bold}Check${off}
  2) What is missing
  h) Your computer vs recommended specs
  7) Run the tests

${bold}One step at a time${off}
  3) Install or update Rust     4) Install missing packages
  5) Build                      8) Add to applications

${bold}Remove${off}
  9) Remove from applications   c) Delete build files

  q) Quit
MENU
    read -r -p "${bold}Choose:${off} " choice || break
    echo
    case $choice in
        1) everything ;;
        2) check || true ;;
        3) install_rust ;;
        4) install_packages ;;
        5) build ;;
        6) run ;;
        7) tests ;;
        8) add_to_apps ;;
        9) uninstall ;;
        h | H) specs ;;
        a | A) test_alarm ;;
        s | S) startup ;;
        c | C) clean ;;
        q | Q) break ;;
        *) echo "Type one of the numbers or letters in the list." ;;
    esac || echo "${red}That step did not finish.${off} Read the messages above."
    [ "$choice" = q ] || [ "$choice" = Q ] || pause
done
