export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
~/cc 1300 100 ctrl >/dev/null; sleep 0.1; k 53
~/cc 100 700 ctrl; shot V0 0.8; k 53; open -a CamTux; sleep 0.6
~/scr wheel 700 800 0 0 1 none pad
cliclick c:640,840 w:100 c:900,686 w:300; k 115; cliclick c:600,686 w:200
~/scr wheel 330 800 -40 0 20 none pad; shot V1 1
~/scr wheel 460 300 60 0 14 none pad; cliclick c:373,246; shot V2 1.2
for i in 1 2 3 4 5 6; do K z; sleep 0.3; done; shot V3 1
for i in 1 2 3 4 5 6; do K z "$C,$SH"; sleep 0.3; done; shot V4 1
