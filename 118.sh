export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
open ~/demo/demo.camtux; sleep 7; shot m0; cliclick c:120,12; shot m1 1; cliclick kp:esc; cliclick c:162,12; shot m2 1; cliclick kp:esc
osascript -e 'tell application "System Events" to get name of every menu bar item of menu bar 1 of process "CamTux"'
cliclick c:600,860; shot m3 1
k() { osascript -e "tell application \"System Events\" to keystroke \"$1\" using $2"; }
osascript -e 'tell application "System Events" to key code 51 using shift down'; shot m4 1
k z "command down"; shot m5 1; k z "{command down, shift down}"; shot m6 1;  k z "command down"
cliclick kd:ctrl c:650,860 ku:ctrl; shot m7 1; cliclick kp:esc
k i "command down"; sleep 2; k q "command down"; shot m8 2; pgrep -lx camtux; ls -t ~/Library/Logs/DiagnosticReports | head -2
