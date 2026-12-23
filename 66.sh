export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cat > ~/h.sh <<'E'
k(){ if [ -n "$2" ]; then osascript -e "tell application \"System Events\" to key code $1 using {$2}"; else osascript -e "tell application \"System Events\" to key code $1"; fi; }
K(){ osascript -e "tell application \"System Events\" to keystroke \"$1\" using {${2:-command down}}"; }
C="command down"; SH="shift down"; O="option down"
E
. ~/h.sh
k 53
cliclick c:900,778   # callout after end? empty lane
cliclick c:640,907 w:200   # select first screen clip
shot k1 0.8
cliclick c:600,686 w:300  # playhead to 3s
cliclick c:640,907 w:300
K s ""  2>/dev/null; osascript -e 'tell application "System Events" to keystroke "s"'
shot k2 0.8
K z; shot k3 0.8
K z "$C,$SH"; shot k4 0.8
K y; K z; shot k5 0.8
k 117; shot k6 0.8
K z; shot k7 0.8
