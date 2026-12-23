export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
t(){ osascript -e "tell application \"System Events\" to keystroke \"$1\""; }
cliclick c:640,907 w:300; k 51 "$SH"; shot m1 0.6; K z
cliclick c:600,686 w:300; t f; shot m2 0.8; K z
k 124; k 124; k 124; shot m3 0.5
k 123; shot m4 0.5
k 119; shot m5 0.5
k 115; shot m6 0.5
t "]"; shot m7 0.5
t "]"; shot m8 0.5
t "["; shot m9 0.5
t j; shot m10 0.5
t l; shot m11 1.5
t k; shot m12 0.5
k 49; shot m13 2; k 49; shot m14 0.5
