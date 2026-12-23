export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:849,726; shot count 1.5; sleep 4; shot recg 0.5
afplay /System/Library/Sounds/Submarine.aiff & 
for i in 1 2 3 4 5 6; do cliclick m:$((200+i*150)),300; sleep 0.2; done; cliclick c:600,500; sleep 2; afplay /System/Library/Sounds/Glass.aiff; sleep 1
osascript -e 'tell application "System Events" to key code 19 using {command down, shift down}'
shot stopped 5
find ~/Movies/CamTux -type f | xargs ls -la
for f in ~/Movies/CamTux/*/*.{mp4,wav}; do echo $f; ffprobe -v error -show_entries stream=codec_name,width,height,avg_frame_rate,duration,sample_rate -of csv $f; done
head -c 600 ~/Movies/CamTux/*/*.json
ffmpeg -hide_banner -i ~/Movies/CamTux/*/system-audio.wav -af volumedetect -f null - 2>&1 | grep volume
