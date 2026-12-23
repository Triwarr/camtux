export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd ~/clips
ffmpeg -v error -y -t 15 -i uhd.mp4 -vf scale=1920:1080 -c:v hevc_videotoolbox -allow_sw 1 -b:v 4M -tag:v hvc1 -c:a copy hevc.mp4
ffmpeg -v error -y -f lavfi -i "testsrc2=s=1280x720:r=30:d=8" -c:v hevc_videotoolbox -allow_sw 1 -profile:v main10 -pix_fmt p010le -b:v 4M -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -tag:v hvc1 hdr.mp4
for f in *; do echo $f; ffprobe -v error -show_entries stream=codec_name,width,height,pix_fmt,color_transfer,color_primaries,duration,r_frame_rate -of csv=p=0 $f; done
shot dock2
# play and record
cliclick c:960,350; 
(ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t 14 $OUT/p1.wav) &
sleep 1.5; date +%s.%N; cliclick c:815,612
shot play1 0.3; shot play2 0.8; shot play3 2; shot play4 4; shot play5 5
wait; uptime
