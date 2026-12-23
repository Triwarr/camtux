export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:453,429 w:1000; shot set5 1
(nohup osascript -e 'tell application "System Settings" to quit' >/dev/null 2>&1 &)
sleep 1; mkdir -p ~/old/q; mv /Applications/CamTux.app ~/old/q/; mv ~/Desktop/CamTux.app ~/old/q/desktop.app; mv ~/old/CamTux-script.app /Applications/CamTux.app
xattr -l /Applications/CamTux.app; hdiutil detach "/Volumes/CamTux 0.11.0" | tail -1
open $REPO/dist/CamTux-0.11.0-macos.dmg; sleep 4
(nohup open "/Volumes/CamTux 0.11.0/CamTux.app" >/dev/null 2>&1 &); shot v1 2; shot v2 5
ps ax | grep -i camtux | grep -v grep
