export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
shot P0 0.3
K g "$C,$SH"; sleep 1; cliclick t:"$HOME/m/b.png" w:900; shot P1 0.3; cliclick kp:return; sleep 1.5; shot P2 0.3
k 125 "$SH"; k 125 "$SH"; sleep 0.5; shot P3 0.3
k 36; shot P4 3
