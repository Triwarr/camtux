export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
printf 'pastedname' | pbcopy
K s "$C,$SH"; sleep 1.5; K v; shot I1 0.6; pbcopy </dev/null; K a; K c; sleep 0.3; echo "copied from dialog: [$(pbpaste)]"
osascript -e 'tell application "System Events" to keystroke "typed"'; K z; shot I2 0.5
osascript -e 'tell application "System Events" to keystroke "q" using command down'; shot I3 1
k 53; shot I4 1; k 53; shot I5 1
pgrep -x camtux
K s "$C,$SH"; sleep 1.5; k 36; sleep 1; shot I6 0.3; k 48; k 49; shot I7 1.5; ls -la ~/t
