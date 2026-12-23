export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
ls $RUNNER_TEMP/bld.done; sleep 5; codesign -dv /Applications/CamTux.app 2>&1 | grep -i "sign\|ident"
open /Applications/CamTux.app; shot a1 6; cliclick c:657,89; shot a2 3
