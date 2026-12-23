export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
sleep 1
cliclick kd:cmd w:100 ku:cmd w:200 c:549,653 w:300; k 115; shot v0 0.5
~/scr wheel 700 800 -40 0 12 none pad; shot v1 0.9
~/scr wheel 700 800 0 -40 12 none pad; shot v2 0.9
~/scr wheel 700 800 0 40 24 none pad; shot v3 0.9
~/scr wheel 700 800 -2 0 3 none; shot v4 0.9
cliclick c:549,653 w:300
~/scr pinch 700 800 1.0 20; shot v5 0.9
~/scr pinch 700 800 -0.5 20; shot v6 0.9
cliclick c:549,653 w:300 kd:cmd; ~/scr wheel 700 800 10 0 10 cmd pad; cliclick ku:cmd; shot v7 0.9
~/scr wheel 700 800 0 -10 10 none pad; shot v8 0.9
