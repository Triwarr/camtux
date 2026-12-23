export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
sed -i '' 's/^cp()/fld()/' ~/tx.sh; . ~/tx.sh
cd ~/m; cp a.mp4 "Müller & 日本 #1.mp4"; cp b.png "Screenshot 2026-12-23 at 10.00.00 AM.png"
cliclick c:905,550; shot N1 2
k 53
open -a CamTux "Müller & 日本 #1.mp4" "Screenshot 2026-12-23 at 10.00.00 AM.png" c.jpg d.heic e.tiff g.mov h.m4a j.aiff; shot N2 6
