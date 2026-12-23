export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
k 115
cliclick c:640,907 w:200
i=0; for y in 147 198 248 299 349 399 449 498 548 598; do cliclick c:275,$y; shot pan$i 0.8; i=$((i+1)); done
