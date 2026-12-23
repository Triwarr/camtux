export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
k 53; osascript -e 'tell application "Finder" to close every window'
open -a CamTux; sleep 0.5
osascript -e 'tell application "System Events" to tell process "camtux" to set position of window 1 to {240,36}' -e 'tell application "System Events" to tell process "camtux" to set size of window 1 to {1440,928}'
open ~/t/"my test.camtux"; sleep 1.5; cliclick c:905,550; shot S0 2
cliclick c:549,653 w:300 rc:900,713; shot S1 0.7; k 53
cliclick rc:275,716; shot S2 0.7; k 53
cliclick rc:1500,770; shot S3 0.7; k 53
cliclick rc:990,350; shot S4 0.7; k 53
cliclick c:275,147 w:400 rc:388,230; shot S5 0.7; k 53
cliclick rc:700,686; shot S6 0.7; k 53
