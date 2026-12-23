export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; rm packaging/macos/ffmpeg2.sh; git fetch -q --depth 1 origin mac-wip && git reset -q --hard FETCH_HEAD
ls -la work/ffmpeg-work/build-arm64/ffmpeg/ffmpeg
sed 's/^build arm64/#&/' packaging/macos/ffmpeg.sh > packaging/macos/ffmpeg2.sh
sed -i '' '/^(cd ffmpeg/d' work/go2.sh
nohup bash work/go2.sh > work/ff.log 2>&1 </dev/null &
sleep 70; tail -5 $REPO/work/ff.log
