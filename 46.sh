export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; pkill -f deps/camtux; pkill -x camtux; pkill ffmpeg; uptime
export CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1
nohup target/release/deps/camtux-cfa9a662da67286b --nocapture --test-threads=1 record:: player:: sound_in sound_card > rt.log 2>&1 </dev/null &
sleep 100; tail -30 $REPO/rt.log; uptime; ps aux | sort -nrk3 | head -5 | cut -c1-140; shot t
