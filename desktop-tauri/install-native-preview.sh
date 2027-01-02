#!/usr/bin/env bash
# Run only from an extracted archive whose external SHA-256 was verified.
set -euo pipefail
# The archive contains Linux x86_64 ELF binaries and uses GNU mv -T for no-target-directory replacement.
host_machine="$(uname -m)"
if [[ "$(uname -s)" != Linux || ( "$host_machine" != x86_64 && "$host_machine" != AMD64 ) ]]; then
    echo "Native preview installation currently supports Linux x86_64 only." >&2; exit 2
fi
if (( EUID == 0 )); then echo "Run as your normal desktop user, not root." >&2; exit 1; fi
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
source_dir="$PWD"
[[ "${HOME:-}" = /* ]] || exit 1
if printf '%s' "$HOME" | LC_ALL=C grep -q '[[:cntrl:]\\"$`%]'; then
    echo "Home path contains characters that cannot be encoded safely." >&2; exit 1
fi
expected=(bin/threadcrest-native-cli bin/threadcrest-native-preview share/icons/threadcrest.png
    share/licenses/LICENSE share/licenses/THIRD_PARTY_NOTICES.md share/licenses/wordmark-font-license.txt
    install-local.sh verify-local.sh manifest.json)
[[ -f SHA256SUMS && ! -L SHA256SUMS ]] || { echo "Missing checksum manifest" >&2; exit 1; }
for entry in "${expected[@]}"; do
    [[ -f "$entry" && ! -L "$entry" ]] || { echo "Missing or unsafe payload: $entry" >&2; exit 1; }
    IFS= read -r digest < <(grep -E "^[a-f0-9]{64}  $entry$" SHA256SUMS) || exit 1
    [[ "$(sha256sum "$entry")" == "$digest" ]] || { echo "Checksum mismatch: $entry" >&2; exit 1; }
done
root="$HOME/.local/opt/threadcrest-native-preview"
bin="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
launcher="$apps/io.github.riverflow96.threadcrest.preview.desktop"
profile="$HOME/.local/share/threadcrest-native-preview"
[[ ! -L "$root" ]] || { echo "Unsafe preview installation root" >&2; exit 1; }
mkdir -p -- "$root" "$bin" "$apps"
if [[ -e "$profile" || -L "$profile" ]]; then
    [[ -d "$profile" && ! -L "$profile" && -O "$profile" ]] || { echo "Unsafe preview profile" >&2; exit 1; }
    if [[ -n "$(find "$profile" -mindepth 1 -maxdepth 1 -print -quit)" ]]; then
        [[ -f "$profile/freehand-native-lab-v1" && ! -L "$profile/freehand-native-lab-v1" ]] \
          && [[ "$(cat "$profile/freehand-native-lab-v1")" == "native lab" ]] \
          && [[ ! -e "$profile/native-bound-session.json" && ! -L "$profile/native-bound-session.json" ]] || {
            echo "Existing preview profile is not a dedicated offline lab; leave it unchanged." >&2; exit 1;
        }
    fi
fi
for name in threadcrest-native-preview threadcrest-native-cli; do
    alias_path="$bin/$name"
    if [[ -e "$alias_path" || -L "$alias_path" ]]; then
        [[ -L "$alias_path" && "$(readlink -- "$alias_path")" == "$root/"* ]] || {
            echo "Refusing to replace unrelated command: $alias_path" >&2; exit 1;
        }
    fi
done
if [[ -e "$launcher" || -L "$launcher" ]]; then
    [[ -f "$launcher" && ! -L "$launcher" ]] && grep -Fxq "X-Threadcrest-NativePreview=true" "$launcher" || {
        echo "Refusing to overwrite an unrelated launcher" >&2; exit 1;
    }
fi
scratch="$(mktemp -d -- "$root/.smoke.XXXXXXXX")"
staging="$(mktemp -d -- "$root/.stage.XXXXXXXX")"
trap 'rm -rf -- "$scratch" "$staging"' EXIT
mkdir -m 700 "$scratch/home"
clean=(env -i "HOME=$scratch/home" "FREEHAND_HOME=$scratch/home" "XDG_CONFIG_HOME=$scratch/home/config"
       "XDG_DATA_HOME=$scratch/home/data" "XDG_CACHE_HOME=$scratch/home/cache" "PATH=/usr/bin:/bin" "LANG=C.UTF-8")
version="$("${clean[@]}" "$source_dir/bin/threadcrest-native-preview" --version)"
[[ "$version" =~ ^Threadcrest\ Rust\ preview\ ([0-9]+\.[0-9]+\.[0-9]+)$ ]] || { echo "Invalid preview identity" >&2; exit 1; }
version="${BASH_REMATCH[1]}"
[[ "$("${clean[@]}" "$source_dir/bin/threadcrest-native-cli" --version)" == "freehand-native $version" ]] || {
    echo "Native CLI and desktop versions differ" >&2; exit 1;
}
"${clean[@]}" "$source_dir/bin/threadcrest-native-preview" --headless-check
"${clean[@]}" "$source_dir/bin/threadcrest-native-preview" --demo-quota --headless-check
target="$root/$version"
[[ ! -e "$target" && ! -L "$target" ]] || { echo "Preview $version is already installed; leave it unchanged." >&2; exit 1; }
for entry in "${expected[@]}" SHA256SUMS; do
    mkdir -p -- "$staging/$(dirname -- "$entry")"
    cp -- "$source_dir/$entry" "$staging/$entry"
done
chmod 755 "$staging/bin/"* "$staging/install-local.sh" "$staging/verify-local.sh"
mv -T -- "$staging" "$target"
if [[ ! -d "$profile" ]]; then mkdir -m 700 -- "$profile"; fi
for name in threadcrest-native-preview threadcrest-native-cli; do
    alias_path="$bin/$name"
    tmp_link="$(mktemp -- "$bin/.$name.XXXXXXXX")"
    rm -- "$tmp_link"
    ln -s -- "$target/bin/$name" "$tmp_link"
    mv -Tf -- "$tmp_link" "$alias_path"
done
tmp_launcher="$(mktemp -- "$apps/.threadcrest-native-preview.XXXXXXXX")"
cat >"$tmp_launcher" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Threadcrest Native Preview
Comment=Independent experimental Rust/Tauri workbench (offline by default)
Exec="$bin/threadcrest-native-preview" --lab "$profile"
Icon=$target/share/icons/threadcrest.png
Terminal=false
Categories=Development;
X-Threadcrest-NativePreview=true
DESKTOP
chmod 644 "$tmp_launcher"
mv -Tf -- "$tmp_launcher" "$launcher"
printf 'Installed Threadcrest Native Preview %s separately.\n' "$version"
printf 'Offline conversations persist in its separate lab.\n'
printf 'Existing Threadcrest/FreeHand application and session data have not been changed.\n'
