export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; T=$(sed -n 's/.*(\(target.*\)).*/\1/p' test-build.log | head -1); echo "$T"; tail -1 test-build.log
[ -n "$T" ] && { export CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1; (nohup bash -c "$T --nocapture --test-threads=1 record:: player:: sound_in > rt.log 2>&1; $T --test-threads=2 > full.log 2>&1; touch full.done" >/dev/null 2>&1 </dev/null &) ; }
