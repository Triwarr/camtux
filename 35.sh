export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
for i in $(seq 1 9); do grep -q "^ff done" $REPO/work/ff.log && break; sleep 10; done; tail -4 $REPO/work/ff.log; ls -la $REPO/ff
