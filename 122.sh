export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; mkdir -p ~/t; cd ~/t; screencapture -x p.png; sips -s format heic p.png --out photo.heic >/dev/null; ls -la photo.heic
open -a CamTux ~/t/photo.heic; shot c0 9; ls ~/Movies/CamTux/Imp*
osascript -e 'tell application "System Events" to keystroke "s" using {command down, shift down}'; sleep 3
echo -n "pasted name" | pbcopy; osascript -e 'tell application "System Events" to keystroke "v" using command down'; shot c1 1.5
osascript -e 'tell application "System Events" to key code 53'; sleep 1
osascript -e 'tell application "System Events" to keystroke "d" using command down'; sleep 1; shot c2
osascript -e 'tell application "System Events" to keystroke "z" using command down'; shot c3 1
cliclick c:70,12; shot c4 1; cliclick c:110,34; shot c5 2
osascript -e 'tell application "System Events" to keystroke "w" using command down'; shot c6 2
