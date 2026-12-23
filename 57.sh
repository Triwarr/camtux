export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
uptime; sw_vers; ls /Applications | head -50; ls -la ~/demo $RUNNER_TEMP/in/demo; defaults read /Applications/CamTux.app/Contents/Info.plist | head -80; pgrep -lx camtux
shot start 1
