#!/bin/sh
# Installs lurktui on Linux, with mpv and a current streamlink if they are missing:
#
#   curl -fsSL https://raw.githubusercontent.com/Veeti4242/lurktui/main/install.sh | sh
#
# lurktui goes to ~/.local/bin (or $LURKTUI_BIN). Running it again updates it.
# Missing programs are installed with the package manager, which needs sudo;
# LURKTUI_NO_DEPS=1 skips that and only says what is missing.
set -eu

repo=Veeti4242/lurktui
bin=${LURKTUI_BIN:-$HOME/.local/bin}

say() { printf '%s\n' "$*"; }
fail() { say "lurktui: $*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

[ "$(uname -s)" = Linux ] || fail "this installs the Linux version; see https://github.com/$repo#install"
[ "$(uname -m)" = x86_64 ] || fail "there is no download for $(uname -m); build it: cargo install --git https://github.com/$repo"
has curl || fail "needs curl"
has tar || fail "needs tar"

# --- lurktui -----------------------------------------------------------------
# The file name holds the version, which the address of the latest release tells.
latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")
tag=${latest##*/}
case $tag in v[0-9]*) ;; *) fail "cannot find the latest release" ;; esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL "https://github.com/$repo/releases/download/$tag/lurktui-$tag-linux-x64.tar.xz" -o "$tmp/lurktui.tar.xz" \
    || fail "cannot download lurktui $tag"
tar -xJf "$tmp/lurktui.tar.xz" -C "$tmp" stream || fail "cannot unpack lurktui (xz missing?)"
mkdir -p "$bin"
# A new file, so a running list keeps the old one.
install -m 755 "$tmp/stream" "$bin/stream.new" && mv -f "$bin/stream.new" "$bin/stream"
say "installed lurktui $tag to $bin/stream"

# --- mpv, streamlink, notify-send ---------------------------------------------
# Where pipx and uv put programs, which may not be on PATH yet.
user_path=$PATH
PATH="$HOME/.local/bin:$PATH"
packages=""
has mpv || packages="$packages mpv"
if ! has notify-send; then
    if has apt-get; then packages="$packages libnotify-bin"; else packages="$packages libnotify"; fi
fi
need_streamlink=false
has streamlink || need_streamlink=true
# Distributions often have an old streamlink; pipx or uv get the current one.
if $need_streamlink && ! has pipx && ! has uv; then
    if has pacman; then packages="$packages streamlink"; need_streamlink=false
    elif has apt-get || has dnf || has zypper; then packages="$packages pipx"
    fi
fi

if [ -n "$packages" ]; then
    if has apt-get; then install_cmd="apt-get install -y$packages"
    elif has dnf; then install_cmd="dnf install -y$packages"
    elif has pacman; then install_cmd="pacman -S --needed --noconfirm$packages"
    elif has zypper; then install_cmd="zypper --non-interactive install$packages"
    else install_cmd=""
    fi
    if [ -z "$install_cmd" ]; then
        say "install these with your package manager:$packages"
    elif [ "${LURKTUI_NO_DEPS:-}" = 1 ]; then
        say "missing:$packages (install: sudo $install_cmd)"
    else
        say "installing$packages"
        sudo=""
        [ "$(id -u)" = 0 ] || sudo=sudo
        # apt needs a fresh package list on a new system.
        if has apt-get; then $sudo apt-get update -qq || true; fi
        # shellcheck disable=SC2086
        $sudo $install_cmd || say "could not install$packages; try: sudo $install_cmd"
        case $packages in *mpv*) has mpv || say "mpv is still missing; on Fedora it comes from RPM Fusion" ;; esac
    fi
fi

if $need_streamlink && ! has streamlink; then
    if [ "${LURKTUI_NO_DEPS:-}" = 1 ]; then
        say "missing: streamlink (install: pipx install streamlink)"
    elif has uv; then
        uv tool install streamlink
    elif has pipx; then
        pipx install streamlink
    else
        say "streamlink is missing; install it with pipx install streamlink"
    fi
fi

# --- done ----------------------------------------------------------------------
case ":$user_path:" in
    *":$bin:"*) ;;
    *) say "add $bin to your PATH, for example: echo 'export PATH=\"$bin:\$PATH\"' >> ~/.bashrc" ;;
esac
say "next: stream login, then stream (stream doctor checks the setup)"
