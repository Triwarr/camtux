export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; git fetch -q --depth 1 origin mac-wip && git reset -q --hard FETCH_HEAD; git log --oneline -1
cargo build --release > build.log 2>&1; grep -E "^(error|warning)" -A6 build.log | head -30; tail -1 build.log
F=ff; [ -x ff/ffmpeg ] && [ -f ff/SOURCES.txt ] || F=/tmp/fk
bash packaging/macos/bundle.sh target/release/camtux $F dist > bundle.log 2>&1 || tail -5 bundle.log
pkill -x camtux; sleep 1; hdiutil attach -nobrowse -mountpoint /tmp/m dist/*.dmg >/dev/null; rm -rf /Applications/CamTux.app; ditto /tmp/m/CamTux.app /Applications/CamTux.app; hdiutil detach -force /tmp/m >/dev/null
tail -2 work/ff.log | cut -c1-200; ls -la /Applications/CamTux.app/Contents/MacOS
open /Applications/CamTux.app; shot app1 6
