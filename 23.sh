export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
osascript -e 'tell application "System Settings" to quit' ; ls -la ~/Desktop
osascript -e 'tell application "Finder" to close window "Applications"'; 
cliclick c:600,450 w:500 dd:313,150 w:200 dm:230,152 dm:160,154 w:100 dm:147,155 w:150 du:147,155; shot drag2 5
ls -la /Applications | grep -i camtux; xattr -lr /Applications/CamTux.app | head -4
open -a /Applications/CamTux.app; shot gk1 5
cliclick c:452,341 w:800
open "x-apple.systempreferences:com.apple.preference.security?Security"; sleep 5; cliclick c:789,522; shot set2 3
