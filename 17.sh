export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
sw_vers; uname -m; uptime; ls -la ~ ~/Desktop ~/demo; ls -la $REPO/dist; ls /Applications; pgrep -lf camtux
SwitchAudioSource -a; ls ~/Library/Application\ Support | head -30
shot start 1
