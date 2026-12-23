export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; for i in $(seq 1 16); do grep -q "Executable\|error" test-build.log && break; sleep 10; done; tail -2 test-build.log | cut -c1-200
T=$(sed -n 's/.*(\(target.*\)).*/\1/p' test-build.log | head -1); echo $T; uptime
export CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1
[ -n "$T" ] && $T --nocapture --test-threads=1 record:: player:: sound_in sound_card 2>&1 | tail -70
