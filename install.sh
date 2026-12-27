#!/bin/sh
# Installs greybox from a GitHub release:
#   curl -fsSL https://raw.githubusercontent.com/mrRedSun/greybox/main/install.sh | sh
#
# GREYBOX_VERSION      version to install, such as v0.1.0 (default: the latest)
# GREYBOX_INSTALL_DIR  directory for the program (default: ~/.local/bin)
set -eu

fail() {
    echo "greybox: $*" >&2
    exit 1
}

main() {
    base=${GREYBOX_RELEASES:-https://github.com/mrRedSun/greybox/releases}
    version=${GREYBOX_VERSION:-latest}
    directory=${GREYBOX_INSTALL_DIR:-${HOME:?}/.local/bin}

    system=$(uname -s)
    [ "$system" = Linux ] || fail "only Linux is supported so far, this is $system; nothing was installed"
    case $(uname -m) in
        x86_64 | amd64) architecture=x86_64 ;;
        aarch64 | arm64) architecture=aarch64 ;;
        *) fail "there is no build for $(uname -m); nothing was installed" ;;
    esac
    for tool in curl tar sha256sum; do
        command -v "$tool" >/dev/null || fail "$tool is needed to install; nothing was installed"
    done

    if [ "$version" = latest ]; then
        source=$base/latest/download
    else
        source=$base/download/$version
    fi
    archive=greybox-$architecture-linux.tar.gz
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    for file in "$archive" SHA256SUMS; do
        curl -fsSL --retry 3 --max-time 300 -o "$work/$file" "$source/$file" ||
            fail "cannot download $source/$file; nothing was installed"
    done
    (cd "$work" && grep " $archive\$" SHA256SUMS | sha256sum -c - >/dev/null 2>&1) ||
        fail "the checksum of $archive is wrong; nothing was installed"

    tar -xzf "$work/$archive" -C "$work" greybox
    mkdir -p "$directory"
    # A rename replaces a running program safely.
    cp "$work/greybox" "$directory/.greybox-new"
    chmod 755 "$directory/.greybox-new"
    mv "$directory/.greybox-new" "$directory/greybox"
    echo "Installed $("$directory/greybox" --version) in $directory"

    case ":$PATH:" in
        *":$directory:"*) ;;
        *) echo "Add $directory to your PATH." ;;
    esac
    missing=
    command -v git >/dev/null || missing="$missing git"
    command -v bwrap >/dev/null || missing="$missing bubblewrap"
    command -v fusermount3 >/dev/null || missing="$missing fuse3"
    [ -z "$missing" ] || echo "Install these system packages too:$missing"
    command -v xdg-dbus-proxy >/dev/null ||
        echo "For GUI programs in the sandbox, install xdg-dbus-proxy as well."
    echo "Next: greybox guide"
}

# Runs only when the whole script has arrived.
main
