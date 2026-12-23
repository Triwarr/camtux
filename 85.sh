export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
~/scr wheel 1530 400 60 0 20 none pad; sleep 0.5
cliclick c:1530,240 w:300; K a; k 51
printf '你好世界 日本語 한국어' | pbcopy; K v; shot B1 0.5; shot B2 1; shot B3 2; K a; k 51
printf 'Hi 😀👩🏽‍💻🇩🇪❤️ ✓' | pbcopy; K v; shot B4 0.5;  shot B5 1; shot B6 2
ps -o %cpu,rss,time -p $(pgrep -x camtux)
