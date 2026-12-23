export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
cliclick c:958,442; sleep 1; pgrep -x camtux
mkdir -p ~/m; ffmpeg -v error -y -f lavfi -i testsrc=s=640x360:r=30 -f lavfi -i sine=440 -t 4 -pix_fmt yuv420p ~/m/a.mp4; ffmpeg -v error -y -f lavfi -i mandelbrot=s=500x300 -frames:v 1 ~/m/b.png
cp ~/m/a.mp4 ~/m/"Müller & 日本 #1.mp4"; cp ~/m/b.png ~/m/"Screenshot 2026-12-23 at 10.00.00 AM.png"; ffmpeg -v error -y -i ~/m/b.png ~/m/c.jpg; sips -s format heic ~/m/b.png --out ~/m/d.heic >/dev/null; sips -s format tiff ~/m/b.png --out ~/m/e.tiff >/dev/null; sips -s format pdf ~/m/b.png --out ~/m/f.pdf >/dev/null; ffmpeg -v error -y -i ~/m/a.mp4 ~/m/g.mov; ffmpeg -v error -y -f lavfi -i sine=300 -t 3 ~/m/h.m4a; echo text > ~/m/i.txt; say -o ~/m/j.aiff "hello there" ; ls ~/m
cd ~/m; open -a CamTux a.mp4 b.png; shot L1 5
open -a CamTux "Müller & 日本 #1.mp4" "Screenshot 2026-12-23 at 10.00.00 AM.png" c.jpg d.heic e.tiff g.mov h.m4a j.aiff; shot L2 4
open -a CamTux f.pdf i.txt; shot L3 2
