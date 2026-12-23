export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
cliclick c:1500,780 w:200 kd:ctrl w:100 c:1300,780 w:100 ku:ctrl; shot T1 0.8; k 53
~/scr wheel 700 800 0 0 1 none pad
cliclick c:275,299 w:600; shot T2 0.8       # transitions panel
cliclick c:1500,780 w:300 dc:389,583; shot T3 1.5
cliclick c:275,349 w:600 c:389,240; shot T4 1.5
cliclick c:275,399 w:600 c:389,330; shot T5 1.5
cliclick c:275,449 w:600 c:275,449; shot T6 1
~/scr wheel 450 450 -40 0 14 none pad; shot T7 1
~/scr wheel 450 450 -40 0 20 none pad; shot T8 1
