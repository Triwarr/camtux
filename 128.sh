export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; cd $REPO; git fetch -q --depth 1 origin mac-wip && git reset -q --hard FETCH_HEAD; rm -f full.* test-build.*
(nohup bash -c 'bash packaging/macos/ci-setup.sh > /tmp/setup.log 2>&1; cargo test --release --no-run > test-build.log 2>&1; T=$(sed -n "s/.*(\(target.*\)).*/\1/p" test-build.log | head -1); CAMTUX_REC_TEST=1 CAMTUX_SOUND_TEST=1 $T --test-threads=2 > full.log 2>&1; touch full.done' >/dev/null 2>&1 </dev/null &)
