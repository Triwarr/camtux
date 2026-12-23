export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
k 53
~/scr wheel 450 450 -60 0 15 none pad; shot C1 0.7
~/scr wheel 450 450 -60 0 20 none pad; shot C2 0.7
~/scr wheel 450 450 -60 0 40 none pad; shot C3 0.7
~/scr wheel 1530 400 -40 0 8 none pad; shot C4 0.7
