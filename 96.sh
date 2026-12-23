export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
cd ~/m; ls -la d.heic; open -a CamTux d.heic; shot O1 0.6; shot O2 3
k 53; ffprobe -hide_banner d.heic 2>&1 | tail -5
K i; sleep 1.5; K g "$C,$SH"; sleep 1; cliclick t:"$HOME/m/" w:600 kp:return; sleep 1.5; shot O3 0.3
