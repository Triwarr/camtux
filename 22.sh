export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:452,341 w:800
mv /Applications/CamTux.app ~/old/CamTux-script.app
cliclick dd:313,150 w:300 dm:250,152 w:200 dm:180,154 w:200 dm:147,155 w:700 du:147,155; shot drag 4
ls -la /Applications | grep -i camtux; xattr -l /Applications/CamTux.app
open -a /Applications/CamTux.app; shot gk1 5
cliclick c:452,341 w:800
open "x-apple.systempreferences:com.apple.preference.security?Security"; shot set1 6
