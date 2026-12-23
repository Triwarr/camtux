export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
K s "$C,$SH"; shot H1 1.5
osascript -e 'tell application "System Events" to keystroke "my test"'; shot H2 0.5
K g "$C,$SH"; sleep 1; cliclick t:"$HOME/t/" w:500 kp:return; sleep 1.2; shot H3 0.3; k 36; shot H4 1.5
ls -la ~/t
osascript -e 'tell application "System Events" to keystroke "m"'; shot H5 0.6   # does the key work right after the dialog?
K s; shot H6 0.7; ls -la ~/t
K s "$C,$SH"; sleep 1.5;  osascript -e 'tell application "System Events" to keystroke "recovered"'; sleep 0.4; k 36; shot H7 1.5
k 53; shot H8 1; k 53; shot H9 1
