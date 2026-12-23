export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
~/scr wheel 330 800 60 0 30 none pad; ~/scr wheel 330 800 60 0 30 shift pad; sleep 0.5; shot dd0 0.5
cliclick dd:520,475 w:300 dm:600,600 w:200 dm:1200,750 w:300 dm:1420,745 w:300; shot dd1 0.3; cliclick du:1420,745; shot dd2 1.2
K z; sleep 0.5; shot dd3 0.5
K q; sleep 2; pgrep -x camtux; tccutil reset Microphone com.triwarr.camtux; ls ~/Library/Logs/DiagnosticReports | grep camtux
