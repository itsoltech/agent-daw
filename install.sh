#!/bin/sh
# Agent DAW per-user installer. Run "sh install.sh --help" for options.
set -eu

REPO=itsoltech/agent-daw
VERSION="${AGENT_DAW_VERSION:-latest}"
BIN_DIR="${AGENT_DAW_BIN_DIR:-$HOME/.local/bin}"
APP_DIR="${AGENT_DAW_APP_DIR:-}"
UNINSTALL=0

say() { printf '%s\n' "agent-daw: $*"; }
die() { say "error: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
	case "$1" in
		--version) [ $# -ge 2 ] || die "--version needs a value"; VERSION="$2"; shift 2 ;;
		--bin-dir) [ $# -ge 2 ] || die "--bin-dir needs a value"; BIN_DIR="$2"; shift 2 ;;
		--app-dir) [ $# -ge 2 ] || die "--app-dir needs a value"; APP_DIR="$2"; shift 2 ;;
		--uninstall) UNINSTALL=1; shift ;;
		-h|--help)
			cat <<'EOF'
Usage: sh install.sh [--version X.Y.Z] [--bin-dir DIR] [--app-dir DIR] [--uninstall]

Installs Agent DAW from github.com/itsoltech/agent-daw for the current user.
Downloads are checked against the release's SHA256SUMS.
On macOS, the app must also pass code signature and Gatekeeper checks.

  --version   AGENT_DAW_VERSION    X.Y.Z, vX.Y.Z or agent-daw-vX.Y.Z (default latest)
  --bin-dir   AGENT_DAW_BIN_DIR    Directory for agent-daw and agent-daw-gui
                                   (default ~/.local/bin)
  --app-dir   AGENT_DAW_APP_DIR    Linux x86_64 install folder (~/.local/opt/agent-daw)
                                   or macOS parent of Agent DAW.app (~/Applications)
  --uninstall                      Remove this script's installation

Use absolute paths and repeat any custom directories for updates and removal.
EOF
			exit 0 ;;
		*) die "unknown option '$1' (try --help)" ;;
	esac
done

OS=$(uname -s)
ARCH=$(uname -m)
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
DATA_HOME="${DATA_HOME%/}"
case "$OS/$ARCH" in
	Linux/x86_64|Linux/amd64)
		PLATFORM=linux-x86_64
		EXT=tar.gz
		DEST="${APP_DIR:-$HOME/.local/opt/agent-daw}"
		DEST="${DEST%/}"
		COMMANDS="$DEST"
		;;
	Darwin/arm64|Darwin/x86_64)
		PLATFORM=macos-universal
		EXT=dmg
		APP_DIR="${APP_DIR:-$HOME/Applications}"
		DEST="${APP_DIR%/}/Agent DAW.app"
		COMMANDS="$DEST/Contents/MacOS"
		DATA_HOME="$HOME" ;;
	*) die "no release for $OS/$ARCH (use install.ps1 on Windows)" ;;
esac
BIN_DIR="${BIN_DIR%/}"
for dir in "$DEST" "$BIN_DIR" "$DATA_HOME"; do
	case "$dir/" in
		*//*|*/../*|*/./*|*'
'*) die "use absolute directories without repeated slashes, newlines or dot segments" ;;
		/*/) ;;
		*) die "expected an absolute directory, got '$dir'" ;;
	esac
done
PARENT="${DEST%/*}"
[ -n "$PARENT" ] || die "choose a user directory for --app-dir"
MANIFEST="$PARENT/.${DEST##*/}.agent-daw-install"

if command -v sha256sum >/dev/null 2>&1; then
	set -- sha256sum
elif command -v shasum >/dev/null 2>&1; then
	set -- shasum -a 256
else
	die "sha256sum or shasum is required"
fi

TMP=$(mktemp -d "${TMPDIR:-/tmp}/agent-daw.XXXXXXXX")
STAGE=""
MOUNT=""
cleanup() {
	if [ -n "$STAGE" ]; then
		if [ -d "$STAGE/old" ]; then
			say "previous installation retained at $STAGE/old" >&2
		else
			rm -rf "$STAGE"
		fi
	fi
	if [ -n "$MOUNT" ] && ! hdiutil detach -quiet "$MOUNT"; then
		say "could not detach $MOUNT, leaving $TMP in place" >&2
		return
	fi
	rm -rf "$TMP"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Record every file and directory. Compare inventories, never use paths from a
# saved manifest as deletion instructions. Keep the receipt outside signed apps.
inventory() (
	cd "$1"
	shift
	find . ! -type d ! -type f -print > "$TMP/special"
	[ ! -s "$TMP/special" ] || die "unexpected link or special file in $PWD"
	find . -type d -print > "$TMP/entries"
	find . -type f -exec "$@" {} + >> "$TMP/entries"
	printf 'Agent DAW install v1\n%s\n%s\n%s\n' "$DEST" "$BIN_DIR" "$DATA_HOME"
	LC_ALL=C sort "$TMP/entries"
)

exists() { [ -e "$1" ] || [ -L "$1" ]; }

# Resolve symlinked parents even if the remaining path doesn't exist yet.
physical_dir() (
	path=$1
	suffix=""
	while [ ! -d "$path" ]; do
		! exists "$path" || die "expected a directory at $path"
		suffix="/${path##*/}$suffix"
		path=${path%/*}
		path=${path:-/}
	done
	cd -P "$path"
	printf '%s%s\n' "${PWD%/}" "$suffix"
)

check_destination() {
	OWNED=0
	if [ -L "$DEST" ] || [ -L "$MANIFEST" ]; then die "refusing a linked destination or receipt"; fi
	if exists "$MANIFEST"; then
		if [ ! -f "$MANIFEST" ] || [ ! -d "$DEST" ]; then die "incomplete installation in $DEST"; fi
		inventory "$DEST" "$@" > "$TMP/current"
		cmp -s "$MANIFEST" "$TMP/current" ||
			die "contents of $DEST or installation paths changed. Preserve your files and check --app-dir and --bin-dir"
		OWNED=1
	elif exists "$DEST"; then
		[ -d "$DEST" ] || die "$DEST is not a directory"
		ls -A "$DEST" > "$TMP/existing"
		[ ! -s "$TMP/existing" ] ||
			die "$DEST is not empty or belongs to another installation. Choose another --app-dir"
	fi
}

# Commands, launcher and icon are links to files in the verified installation.
# Leave replacements alone on uninstall and never overwrite on install.
link_file() {
	if [ "$1" = check ]; then
		dir=$(physical_dir "${2%/*}")
		case "$dir/${2##*/}/" in "$REAL_DEST/"*) die "cannot place $2 inside $DEST" ;; esac
	fi
	if [ "$OWNED" = 1 ] && [ -L "$2" ] && readlink "$2" > "$TMP/link" &&
		printf '%s\n' "$3" | cmp -s - "$TMP/link"; then
		if [ "$1" = remove ]; then rm "$2"; fi
	elif [ "$1" != remove ]; then
		! exists "$2" || die "$2 already exists and is not owned by this installation"
		if [ "$1" = create ]; then
			mkdir -p "${2%/*}"
			ln -s "$3" "$2"
		fi
	fi
}

links() {
	for b in agent-daw agent-daw-gui; do
		link_file "$1" "$BIN_DIR/$b" "$COMMANDS/$b"
	done
	if [ "$OS" = Linux ]; then
		link_file "$1" "$DATA_HOME/applications/agent-daw.desktop" "$DEST/agent-daw.desktop"
		link_file "$1" "$DATA_HOME/icons/hicolor/scalable/apps/agent-daw.svg" "$DEST/agent-daw.svg"
	fi
}

refresh_desktop() {
	if [ "$OS" = Linux ] && command -v update-desktop-database >/dev/null 2>&1; then
		update-desktop-database "$DATA_HOME/applications" 2>/dev/null || true
	fi
}

if [ "$UNINSTALL" = 1 ]; then
	check_destination "$@"
	if [ "$OWNED" = 1 ]; then
		links remove
		rm -rf "$DEST"
		rm "$MANIFEST"
		refresh_desktop
		say "uninstalled from $DEST"
	else
		say "no installation in $DEST"
	fi
	exit 0
fi

fetch() {
	if command -v curl >/dev/null 2>&1; then
		curl -fsSL --proto '=https' --retry 3 -o "$2" "$1"
	elif command -v wget >/dev/null 2>&1; then
		wget -q --https-only -O "$2" "$1"
	else
		die "curl or wget is required"
	fi
}

# Only an explicit version may use shorthand. Never reinterpret an upstream tag.
case "$VERSION" in
	latest)
		fetch "https://api.github.com/repos/$REPO/releases/latest" "$TMP/latest" ||
			die "no latest release available for $REPO. Check GitHub Releases or use --version"
		TAG=$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$TMP/latest" | head -n1)
		;;
	agent-daw-v*) TAG=$VERSION ;;
	*) TAG=agent-daw-v${VERSION#v} ;;
esac
case "$TAG" in *[!A-Za-z0-9.-]*) die "invalid release tag" ;; esac
printf '%s\n' "$TAG" | LC_ALL=C grep -Eq '^agent-daw-v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$' ||
	die "expected a release tag like agent-daw-v0.2.0"
NAME="agent-daw-${TAG#agent-daw-v}-$PLATFORM"
ASSET="$NAME.$EXT"
BASE="https://github.com/$REPO/releases/download/$TAG"

say "downloading $ASSET ($TAG)"
fetch "$BASE/SHA256SUMS" "$TMP/SHA256SUMS" || die "download failed: $BASE/SHA256SUMS"
EXPECTED=$(awk -v asset="$ASSET" '
	{sub(/\r$/, "")}
	NF == 2 && ($2 == asset || $2 == "*" asset) { count++; hash = $1 }
	END {
		if (count != 1 || length(hash) != 64 || hash !~ /^[[:xdigit:]]+$/) exit 1
		print tolower(hash)
	}
' "$TMP/SHA256SUMS") || die "expected a single checksum for $ASSET in SHA256SUMS"
fetch "$BASE/$ASSET" "$TMP/$ASSET" || die "download failed: $BASE/$ASSET"
ACTUAL=$("$@" < "$TMP/$ASSET")
[ "${ACTUAL%% *}" = "$EXPECTED" ] || die "checksum mismatch for $ASSET"

mkdir -p "$PARENT"
STAGE=$(mktemp -d "$PARENT/.agent-daw.XXXXXXXX")
if [ "$OS" = Linux ]; then
	NEW="$STAGE/new"
	tar -xzf "$TMP/$ASSET" -C "$TMP"
	if [ ! -d "$TMP/$NAME" ] || [ -L "$TMP/$NAME" ]; then die "unexpected archive layout"; fi
	cp -R "$TMP/$NAME" "$NEW"
	BIN="$NEW"
	if [ ! -f "$BIN/agent-daw.svg" ] || [ ! -f "$BIN/agent-daw.desktop" ]; then die "missing desktop files"; fi
	# Escape for both desktop entry strings and the quoted Exec argument.
	EXEC_PATH=$(printf '%s' "$DEST/agent-daw-gui" | sed 's/\\/\\\\\\\\/g; s/["$`]/\\\\&/g; s/%/%%/g')
	EXEC_PATH="$EXEC_PATH" awk '/^Exec=/ {print "Exec=\"" ENVIRON["EXEC_PATH"] "\" %f"; next} {print}' \
		"$BIN/agent-daw.desktop" > "$STAGE/desktop"
	mv "$STAGE/desktop" "$BIN/agent-daw.desktop"
else
	NEW="$STAGE/Agent DAW.app"
	mkdir "$TMP/mnt"
	hdiutil attach -quiet -nobrowse -readonly -mountpoint "$TMP/mnt" "$TMP/$ASSET"
	MOUNT="$TMP/mnt"
	[ ! -L "$MOUNT/Agent DAW.app" ] || die "unexpected disk image layout"
	cp -R "$MOUNT/Agent DAW.app" "$NEW"
	codesign --verify --deep --strict "$NEW"
	spctl --assess --type execute --verbose=4 "$NEW" || die "Gatekeeper could not verify Agent DAW.app"
	BIN="$NEW/Contents/MacOS"
fi
for b in agent-daw agent-daw-gui; do
	if [ ! -f "$BIN/$b" ] || [ ! -x "$BIN/$b" ]; then die "missing executable $b in $ASSET"; fi
done
inventory "$NEW" "$@" > "$STAGE/receipt"

check_destination "$@"
REAL_DEST=$(physical_dir "$DEST")
links check
if [ -d "$DEST" ]; then mv "$DEST" "$STAGE/old"; fi
if ! mv "$NEW" "$DEST" || ! mv "$STAGE/receipt" "$MANIFEST"; then
	if [ -d "$DEST" ]; then mv "$DEST" "$NEW"; fi
	if [ -d "$STAGE/old" ]; then mv "$STAGE/old" "$DEST"; fi
	die "could not install to $DEST"
fi
rm -rf "$STAGE/old"
links create
refresh_desktop
if [ "$OS" = Linux ] && command -v ldconfig >/dev/null 2>&1 && ! ldconfig -p 2>/dev/null | grep -q libasound.so.2; then
	say "warning: ALSA (libasound2 / alsa-lib) is required for audio"
fi
say "installed $TAG in $DEST"
say "commands: $BIN_DIR/agent-daw, $BIN_DIR/agent-daw-gui"
case ":$PATH:" in
	*":$BIN_DIR:"*) ;;
	*) say "add $BIN_DIR to your PATH to use these commands from a terminal" ;;
esac
