export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:258,426; shot v3 1
osascript -e 'tell application "System Events" to keystroke "q" using command down'; sleep 2; ps ax | grep -iE 'camtux|ffmpeg' | grep -v grep; echo quit-checked
hdiutil detach "/Volumes/CamTux 0.11.0" | tail -1
mkdir -p ~/Documents/Apps; ditto /Applications/CamTux.app ~/Documents/Apps/CamTux.app
(nohup open ~/Documents/Apps/CamTux.app >/dev/null 2>&1 &); shot o1 5
osascript -e 'tell application "System Events" to keystroke "q" using command down'; sleep 2; pgrep -lf camtux
rm -rf ~/Documents/Apps
ls -laR ~/Library/Application\ Support/camtux | head -20
