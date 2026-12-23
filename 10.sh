export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:512,369; sleep 1.5; shot r3; cliclick c:400,593; sleep 8
afplay /System/Library/Sounds/Submarine.aiff; cliclick c:300,300; sleep 1; open -a TextEdit; sleep 2; afplay /System/Library/Sounds/Glass.aiff
osascript -e 'tell application "System Events" to key code 19 using {command down, shift down}'
shot r4 6; osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
for f in ~/Movies/CamTux/*/*.{mp4,wav}; do echo $f; ffprobe -v error -show_entries stream=codec_name,width,height,avg_frame_rate,duration,sample_rate -of csv $f; done
osascript -e 'tell application "System Events" to keystroke "q" using command down'; shot r5 2
