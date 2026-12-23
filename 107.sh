export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
~/kb com.apple.keylayout.German; sleep 2
cliclick c:640,686 w:300
k 46; shot Z1 1.5
k 16 "$C"; shot Z2 1.5
k 6 "$C"; shot Z3 1.5
k 6 "$C, $SH"; shot Z4 1.5
k 16 "$C, $SH"; shot Z5 1.5
~/kb com.apple.keylayout.US; sleep 2
k 6 "$C"; shot Z6 1.5
