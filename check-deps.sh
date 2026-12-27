#!/usr/bin/env bash
# Checks what HookEcho needs on Ubuntu, Debian or Mint. It only looks; it installs nothing.

need_rust="1.96"
packages=(
    build-essential cmake pkg-config curl unzip
    libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
    libxkbcommon-dev libssl-dev
)
# Not needed to build: "Find me", the spoken warning, and the alarm tone.
optional=(geoclue-2-demo espeak-ng pulseaudio-utils)

ok=true

# "--missing" prints only the names of missing packages, for menu.sh.
exec 3>&1
if [ "${1:-}" = "--missing" ]; then exec >/dev/null; fi

echo "== Rust"
# A fresh install may not be on PATH until you open a new terminal.
PATH="$PATH:$HOME/.cargo/bin"
if command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1; then
    have=$(rustc --version 2>/dev/null | awk '{print $2}')
    have=${have%%-*}
    if [ -z "$have" ]; then
        ok=false
        echo "  BROKEN   rustc is there but will not run. Try: rustup default stable"
    elif [ "$(printf '%s\n%s\n' "$need_rust" "$have" | sort -V | head -n1)" = "$need_rust" ]; then
        echo "  OK       Rust $have"
    else
        ok=false
        echo "  TOO OLD  Rust $have (need $need_rust or newer)"
        if command -v rustup >/dev/null 2>&1; then
            echo "           Fix: rustup update stable && rustup default stable"
        else
            echo "           This one did not come from rustup. Remove it (sudo apt remove rustc cargo),"
            echo "           then: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
        fi
    fi
else
    ok=false
    echo "  MISSING  Rust"
    echo "           Install: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
fi

echo
echo "== Packages"
if ! command -v dpkg-query >/dev/null 2>&1; then
    echo "  This system does not use apt, so packages cannot be checked here."
    exit 2
fi

installed() {
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null)" = "installed" ]
}

missing=()
for p in "${packages[@]}"; do
    if installed "$p"; then
        echo "  OK       $p"
    else
        echo "  MISSING  $p"
        missing+=("$p")
    fi
done
for p in "${optional[@]}"; do
    if installed "$p"; then
        echo "  OK       $p (optional)"
    else
        case $p in
            espeak-ng) use="the spoken warning" ;;
            pulseaudio-utils) use="the alarm tone" ;;
            *) use="Find me" ;;
        esac
        echo "  MISSING  $p (optional, for $use)"
        missing+=("$p")
    fi
done

if [ "${1:-}" = "--missing" ]; then
    echo "${missing[*]}" >&3
    exit 0
fi

echo
if [ ${#missing[@]} -gt 0 ]; then
    echo "To install what is missing:"
    echo "  sudo apt update && sudo apt install ${missing[*]}"
    # Missing only optional packages does not stop the build.
    for p in "${missing[@]}"; do
        [[ " ${optional[*]} " == *" $p "* ]] || ok=false
    done
fi

if $ok; then
    echo "Ready to build: cargo run --release"
else
    echo "Fix the items above, then run this script again."
    exit 1
fi
