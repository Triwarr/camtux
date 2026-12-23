export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
shot r2 0
cliclick c:343,78; sleep 1; cliclick c:400,594; shot r3 1.5; shot r4 3; shot r5 5; shot r6 6
ls ~/Movies/CamTux
