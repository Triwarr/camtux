export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; tail -3 work/ff.log | cut -c1-200
mkdir -p /tmp/fk; for f in ffmpeg ffprobe FFMPEG-LICENSE.txt SOURCES.txt; do printf '#!/bin/sh\nexit 1\n' > /tmp/fk/$f; done
bash packaging/macos/bundle.sh target/release/camtux /tmp/fk /tmp/d1 2>&1 | tail -4
hdiutil attach -nobrowse -mountpoint /tmp/m /tmp/d1/*.dmg >/dev/null; ditto /tmp/m/CamTux.app /Applications/CamTux.app; open /tmp/m; shot dmg 3; hdiutil detach -force /tmp/m
open /Applications/CamTux.app; shot app1 6
pgrep -fl camtux | grep -v desk
