#!/bin/sh
# sh tests/install.sh   (Linux, offline, no root or real install paths)
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
export HOME="$sandbox/user home" XDG_DATA_HOME="$sandbox/user data" TMPDIR="$sandbox/tmp"
export PATH="$sandbox/mock:$PATH" RELEASE="$sandbox/release" OS=Linux ARCH=x86_64
export LATEST_TAG=agent-daw-v0.2.0
unset AGENT_DAW_VERSION AGENT_DAW_APP_DIR AGENT_DAW_BIN_DIR
mkdir -p "$sandbox/mock" "$RELEASE" "$TMPDIR" "$HOME"
script="$root/install.sh"
bin="$HOME/.local/bin"
app="$HOME/.local/opt/agent-daw"
desktop="$XDG_DATA_HOME/applications/agent-daw.desktop"

fail_install() {
	if sh "$script" "$@" > "$sandbox/log" 2>&1; then
		echo "unexpected success: $*" >&2
		exit 1
	fi
}

cat > "$sandbox/mock/curl" <<'EOF'
#!/bin/sh
set -eu
while [ "$1" != -o ]; do shift; done
case "$3" in
	https://api.github.com/repos/itsoltech/agent-daw/releases/latest)
		printf '{"tag_name":"%s"}' "$LATEST_TAG" > "$2" ;;
	https://github.com/itsoltech/agent-daw/releases/download/agent-daw-v0.2.0/*)
		touch "$RELEASE/downloaded"
		cp "$RELEASE/${3##*/}" "$2" ;;
	*) exit 1 ;;
esac
EOF
cat > "$sandbox/mock/uname" <<'EOF'
#!/bin/sh
case "$1" in -s) echo "$OS" ;; -m) echo "$ARCH" ;; *) exit 1 ;; esac
EOF
cat > "$sandbox/mock/hdiutil" <<'EOF'
#!/bin/sh
set -eu
case "$1" in
	attach)
		[ "$4" = -readonly ] && [ "$5" = -mountpoint ] || exit 1
		cp -R "$RELEASE/Agent DAW.app" "$6/" ;;
	detach) touch "$RELEASE/detached" ;;
	*) exit 1 ;;
esac
EOF
cat > "$sandbox/mock/codesign" <<'EOF'
#!/bin/sh
[ "$1" = --verify ] && [ -x "$4/Contents/MacOS/agent-daw-gui" ] && [ ! -e "$RELEASE/unsigned" ]
EOF
cat > "$sandbox/mock/spctl" <<'EOF'
#!/bin/sh
set -eu
[ "$1" = --assess ] && [ "$2" = --type ] && [ "$3" = execute ] && [ "$4" = --verbose=4 ] || exit 1
[ -x "$5/Contents/MacOS/agent-daw-gui" ]
touch "$RELEASE/assessed"
[ ! -e "$RELEASE/rejected" ]
EOF
printf '#!/bin/sh\nexit 0\n' > "$sandbox/mock/update-desktop-database"
chmod +x "$sandbox/mock/"*

name=agent-daw-0.2.0-linux-x86_64
asset="$name.tar.gz"
src="$RELEASE/$name"
mkdir -p "$src/samples" "$src/licenses"
cp "$root/packaging/linux/cadenza.desktop" "$src/agent-daw.desktop"
touch "$src/agent-daw.svg" "$src/samples/Kit 1.flac" "$src/licenses/notice"
cat > "$src/agent-daw" <<'EOF'
#!/bin/sh
echo "$1"
EOF
cp "$src/agent-daw" "$src/agent-daw-gui"
chmod +x "$src/agent-daw" "$src/agent-daw-gui"
tar -C "$RELEASE" -czf "$RELEASE/$asset" "$name"
sums="$RELEASE/SHA256SUMS"
hash=$(sha256sum < "$RELEASE/$asset" | cut -d' ' -f1)
printf '%s  %s\n' "$hash" "agent-daw-0x2x0-linux-x86_64.tar.gz" > "$sums"
for tag in v0.2.0 0.2.0 agent-daw-V0.2.0 agent-daw-v0.2; do
	LATEST_TAG="$tag" fail_install
	grep -q 'expected a release tag' "$sandbox/log"
done
[ ! -e "$RELEASE/downloaded" ]
fail_install
printf '%064d  %s\n' 0 "$asset" > "$sums"
fail_install
grep -q 'checksum mismatch' "$sandbox/log"
printf '%s *%s\r\n' "$hash" "$asset" "$hash" "$asset" > "$sums"
fail_install
[ ! -e "$app" ]
printf '%s *%s\r\n' "$hash" "$asset" > "$sums"
fail_install --version '../invalid'
grep -q 'invalid release tag' "$sandbox/log"

# Protect upstream user data, manually created files and dangling links.
mkdir -p "$bin" "$XDG_DATA_HOME/cadenza"
touch "$XDG_DATA_HOME/cadenza/cadenza-app"
ln -s "$sandbox/unrelated" "$bin/agent-daw"
fail_install
[ -L "$bin/agent-daw" ]
rm "$bin/agent-daw"
mkdir -p "$app"
touch "$app/.user"
fail_install
fail_install --uninstall
rm "$app/.user"
ln -s "$app" "$HOME/alias"
fail_install --bin-dir "$HOME/alias/commands"
grep -q 'cannot place' "$sandbox/log"
[ ! -e "$app/commands" ]

sh "$script"
[ "$("$bin/agent-daw" 'a b')" = 'a b' ]
[ "$("$bin/agent-daw-gui" gui)" = gui ]
grep -Fxq "Exec=\"$app/agent-daw-gui\" %f" "$desktop"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$desktop"; fi
for version in 0.2.0 v0.2.0 agent-daw-v0.2.0; do
	LATEST_TAG=v0.2.0 sh "$script" --version "$version"
done
touch "$app/samples/my song.cdz"
fail_install --uninstall
fail_install --version v0.2.0
rm "$app/samples/my song.cdz"
echo modified > "$app/licenses/notice"
fail_install --uninstall
: > "$app/licenses/notice"
ln -s "$HOME" "$app/link"
fail_install --uninstall
rm "$app/link"
rm "$bin/agent-daw"
echo mine > "$bin/agent-daw"
sh "$script" --uninstall
[ "$(cat "$bin/agent-daw")" = mine ]
[ ! -e "$app" ]
[ ! -L "$desktop" ]
[ ! -L "$bin/agent-daw-gui" ]
[ -f "$XDG_DATA_HOME/cadenza/cadenza-app" ]
rm "$bin/agent-daw"

# Check paths containing spaces and shell metacharacters.
custom="$HOME/DAW & friends"
sh "$script" --app-dir "$custom" --bin-dir "$HOME/extra bin"
grep -Fxq "Exec=\"$custom/agent-daw-gui\" %f" "$desktop"
rm "$HOME/extra bin/agent-daw"
ln -s "$custom/agent-daw
" "$HOME/extra bin/agent-daw"
AGENT_DAW_APP_DIR="$custom" AGENT_DAW_BIN_DIR="$HOME/extra bin" sh "$script" --uninstall
[ ! -e "$custom" ]
[ -L "$HOME/extra bin/agent-daw" ]

# macOS exercises mount, signature verification, bundle copy, links and cleanup.
export OS=Darwin ARCH=arm64
mac="$HOME/Applications/Agent DAW.app"
asset=agent-daw-0.2.0-macos-universal.dmg
mkdir -p "$RELEASE/Agent DAW.app/Contents/MacOS"
cp "$src/agent-daw" "$src/agent-daw-gui" "$RELEASE/Agent DAW.app/Contents/MacOS/"
touch "$RELEASE/$asset" "$RELEASE/unsigned"
(cd "$RELEASE" && sha256sum "$asset") > "$sums"
fail_install
[ ! -e "$mac" ]
[ -f "$RELEASE/detached" ]
[ ! -e "$RELEASE/assessed" ]
rm "$RELEASE/unsigned" "$RELEASE/detached"
sh "$script"
[ -f "$RELEASE/detached" ]
[ -f "$RELEASE/assessed" ]
rm "$RELEASE/assessed" "$RELEASE/detached"
touch "$RELEASE/rejected" "$RELEASE/Agent DAW.app/rejected-update"
fail_install
grep -q 'Gatekeeper' "$sandbox/log"
[ -f "$RELEASE/assessed" ]
[ -f "$RELEASE/detached" ]
[ ! -e "$mac/rejected-update" ]
[ "$("$bin/agent-daw-gui" gui)" = gui ]
sh "$script" --uninstall
[ ! -e "$mac" ]
[ -z "$(ls -A "$TMPDIR")" ]
echo 'install.sh checks passed'
