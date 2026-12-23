export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; cd $REPO; bash packaging/macos/ci-setup.sh > /tmp/setup.log 2>&1; cd; sleep 2; open -a CamTux; sleep 5
dock() { osascript -e 'tell application "System Events" to tell process "Dock" to click (first UI element of list 1 whose name is "CamTux")' >/dev/null; }
cliclick c:343,78; shot a0 2.5; cliclick c:400,593; sleep 8; dock; shot a1 2; cliclick c:343,78; shot a2 5; ls ~/Movies/CamTux/
cliclick c:343,78; sleep 2; cliclick c:560,276; shot a3 1
