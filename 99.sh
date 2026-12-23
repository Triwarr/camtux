export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
d(){ # drag x y -> x y, shot in the middle
cliclick dd:$1,$2 w:300 dm:$(($1-20)),$(($2+5)) w:100 dm:$(($1-60)),$(($2+20)) w:100 dm:$((($1+$3)/2)),$((($2+$4)/2)) w:200 dm:$(($3+20)),$4 w:200 dm:$3,$4 w:300 dm:$(($3+2)),$4; shot $5a 0.4; cliclick du:$3,$4; shot $5b 2; }
d 1440 155 220 450 R1
d 1440 175 660 860 R2     # b.png onto track 1 at 8 s
d 1440 275 420 750 R3     # g.mov onto track 2 at 4 s
d 1440 295 700 350 R4     # m4a onto the canvas
d 1440 215 900 750 R5     # heic onto timeline
