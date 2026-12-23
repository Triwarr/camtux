export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; rm -rf ~/Library/Application\ Support/camtux/autosave
tail -4 $REPO/bundle.log; hdiutil attach -mountpoint /Volumes/CT $REPO/dist/*.dmg >/dev/null; open /Volumes/CT; shot e0 3; hdiutil detach -force /Volumes/CT; osascript -e 'tell application "Finder" to close windows'
for db in "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "/Library/Application Support/com.apple.TCC/TCC.db"; do sudo sqlite3 "$db" "delete from access where client='com.triwarr.camtux'"; done; sudo killall tccd; killall tccd; sleep 2
open -a CamTux; sleep 5;  osascript -e 'tell application "System Events" to keystroke "r" using command down'; sleep 2; shot e1; cliclick c:400,593; shot e2 2; shot e3 2
