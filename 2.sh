export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cat > $RUNNER_TEMP/bld.sh <<'X'
cd $REPO; git fetch -q --depth 1 origin mac-wip && git reset -q --hard FETCH_HEAD; git log --oneline -1
cargo build --release > build.log 2>&1; echo "cargo $?"; tail -1 build.log
X
rm -f $RUNNER_TEMP/bld.done; (nohup bash $RUNNER_TEMP/bld.sh > $RUNNER_TEMP/bld.log 2>&1 </dev/null; touch $RUNNER_TEMP/bld.done) >/dev/null 2>&1 &
