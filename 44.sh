export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; tail -3 test-build.log | cut -c1-200; T=$(ls -t target/release/deps/camtux-* | grep -v '\.d$' | head -1); echo $T; uptime
export CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1
$T --nocapture --test-threads=1 record:: player:: sound_in sound_card 2>&1 | tail -60
