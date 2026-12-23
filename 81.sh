export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
cliclick c:549,653 w:300 c:1300,686 w:300   # playhead near 10.x
cliclick c:275,248 w:500 c:950,980 w:100 c:445,252 
shot x1 1
