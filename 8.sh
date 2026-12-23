export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; for i in $(seq 1 54); do [ -x target/release/camtux ] && break; grep -qE "could not compile|error(\[|:)" build.log && break; sleep 10; done; tail -2 build.log | cut -c1-300; ls -la target/release/camtux; uptime
