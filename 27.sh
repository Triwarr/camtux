export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
tail -45 $REPO/work/ffmpeg-work/build-arm64/ffmpeg.log | cut -c1-260; ls $REPO/work/ffmpeg-work/arm64/lib
