export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
osascript -e 'tell application "Finder"
open (POSIX file "/Users/runner/m" as alias)
delay 1
set bounds of front Finder window to {1220,60,1900,600}
activate
end tell'; sleep 1
~/cc 1440 175 ctrl; shot W0 1; k 53; sleep 0.3; osascript -e 'tell application "Finder" to close every window'; open -a CamTux; sleep 0.7
~/cc 1000 777 ctrl; shot W1 1; k 53
cliclick rc:1000,810; shot W2 0.8; k 53
