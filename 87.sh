export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
~/scr wheel 450 450 60 0 60 none pad
~/scr wheel 450 450 -22 0 10 none pad; shot D1 0.7
~/scr wheel 1530 400 -40 0 12 none pad; shot D2 0.7
