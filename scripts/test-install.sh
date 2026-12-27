#!/bin/sh
# Tests install.sh against a local release: a good one, then a corrupt one.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Linux ] || { echo "The installer is tested on Linux only."; exit 0; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
release=$work/releases/latest/download
mkdir -p "$release"
printf '#!/bin/sh\necho greybox test\n' > "$work/greybox"
chmod 755 "$work/greybox"
for architecture in x86_64 aarch64; do
    tar -czf "$release/greybox-$architecture-linux.tar.gz" -C "$work" greybox
done
(cd "$release" && sha256sum ./*.tar.gz | sed 's# \./# #' > SHA256SUMS)
export GREYBOX_RELEASES="file://$work/releases" GREYBOX_INSTALL_DIR="$work/bin"

sh install.sh | grep -q "Installed greybox test"
[ "$("$work/bin/greybox")" = "greybox test" ]

for archive in "$release"/*.tar.gz; do echo corrupt >> "$archive"; done
if sh install.sh 2> "$work/errors"; then
    echo "a corrupt download was installed" >&2
    exit 1
fi
grep -q "checksum" "$work/errors"
[ "$("$work/bin/greybox")" = "greybox test" ]
echo "Installer checks passed."
