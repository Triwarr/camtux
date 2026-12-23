export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
for i in $(seq 1 14); do [ -f $RUNNER_TEMP/bld.done ] && break; sleep 10; done
[ -f $RUNNER_TEMP/bld.done ] && cat $RUNNER_TEMP/bld.log
